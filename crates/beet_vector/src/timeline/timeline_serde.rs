//! The stored form of a [`Timeline`], each address its text and each time a
//! unit suffixed string, the same shape in every format:
//!
//! ```json
//! {
//! 	"duration": "2s",
//! 	"base": { "leaf/org.beet.vnd.bevytransform#transform.scale": { "value": [0, 0, 1] } },
//! 	"edits": [{ "time": "1s", "edits": [{ "change": { .. } }] }]
//! }
//! ```
use crate::prelude::*;
use beet_core::prelude::duration_str;
use bevy::platform::hash::FixedHasher;
use core::time::Duration;
use indexmap::IndexMap;
use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use serde::Serializer;
use serde::de::Error as _;
use serde::ser::Error as _;

#[derive(Serialize, Deserialize)]
struct StoredTimeline {
	#[serde(with = "duration_str")]
	duration: Duration,
	base: IndexMap<SmolStr, StoredBase, FixedHasher>,
	edits: Vec<StoredEdits>,
}

/// A base value, its absence named since not every format has a null.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum StoredBase {
	Absent,
	Value(Value),
	Angle(f32),
}

#[derive(Serialize, Deserialize)]
struct StoredEdits {
	#[serde(with = "duration_str")]
	time: Duration,
	edits: Vec<StoredEdit>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum StoredEdit {
	Change {
		address: SmolStr,
		from: TimelineValue,
		to: TimelineValue,
		#[serde(with = "duration_str")]
		duration: Duration,
		ease: EaseFunction,
	},
	Play {
		address: SmolStr,
		#[serde(with = "duration_str")]
		duration: Duration,
	},
}

impl Serialize for Timeline {
	fn serialize<S: Serializer>(
		&self,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		StoredTimeline::write(self)
			.map_err(S::Error::custom)?
			.serialize(serializer)
	}
}

impl<'de> Deserialize<'de> for Timeline {
	fn deserialize<D: Deserializer<'de>>(
		deserializer: D,
	) -> Result<Self, D::Error> {
		StoredTimeline::deserialize(deserializer)?
			.read()
			.map_err(D::Error::custom)
	}
}

impl StoredTimeline {
	fn write(timeline: &Timeline) -> Result<Self> {
		Self {
			duration: timeline.duration(),
			base: timeline
				.base()
				.map(|(address, value)| {
					let value = match value.cloned() {
						None => StoredBase::Absent,
						Some(TimelineValue::Value(value)) => {
							StoredBase::Value(value)
						}
						Some(TimelineValue::Angle(angle)) => {
							StoredBase::Angle(angle)
						}
					};
					(write_address(address)?, value).xok()
				})
				.collect::<Result<_>>()?,
			edits: timeline
				.edits()
				.iter()
				.map(|(time, edits)| {
					StoredEdits {
						time: *time,
						edits: edits
							.iter()
							.map(StoredEdit::write)
							.collect::<Result<_>>()?,
					}
					.xok()
				})
				.collect::<Result<_>>()?,
		}
		.xok()
	}

	/// The timeline, every edit pushed again so one that was never valid is
	/// refused.
	fn read(self) -> Result<Timeline> {
		let mut timeline = Timeline::default();
		for (address, value) in self.base {
			let value = match value {
				StoredBase::Absent => None,
				StoredBase::Value(value) => Some(TimelineValue::Value(value)),
				StoredBase::Angle(angle) => Some(TimelineValue::Angle(angle)),
			};
			timeline.insert_base(read_address(&address)?, value);
		}
		for StoredEdits { time, edits } in self.edits {
			for edit in edits {
				timeline.push(time, edit.read()?)?;
			}
		}
		timeline.extend_to(self.duration);
		timeline.xok()
	}
}

impl StoredEdit {
	fn write(edit: &TimelineEdit) -> Result<Self> {
		match edit.clone() {
			TimelineEdit::Change {
				address,
				from,
				to,
				duration,
				ease,
			} => Self::Change {
				address: write_address(&address)?,
				from,
				to,
				duration,
				ease,
			},
			TimelineEdit::Play { address, duration } => Self::Play {
				address: write_address(&address)?,
				duration,
			},
		}
		.xok()
	}

	fn read(self) -> Result<TimelineEdit> {
		match self {
			Self::Change {
				address,
				from,
				to,
				duration,
				ease,
			} => TimelineEdit::Change {
				address: read_address(&address)?,
				from,
				to,
				duration,
				ease,
			},
			Self::Play { address, duration } => TimelineEdit::Play {
				address: read_address(&address)?,
				duration,
			},
		}
		.xok()
	}
}

/// The text of `address` within its document, its component a def id since
/// a type name means nothing outside the document that wrote it.
fn write_address(address: &SceneAddress) -> Result<SmolStr> {
	if address.scene().is_some() {
		bevybail!(
			"`{address}` names a document, and a timeline is one document's"
		);
	}
	if let Some(AddressComponent::Named(name)) = address.component() {
		bevybail!(
			"`{address}` names its component `{name}`, and a timeline holds \
			 def ids"
		);
	}
	SmolStr::from(address.to_string()).xok()
}

fn read_address(text: &str) -> Result<SceneAddress> {
	SceneAddress::parse(text, AddressRoot::Compiled)
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use core::time::Duration;

	fn address(text: &str) -> SceneAddress {
		SceneAddress::parse(text, AddressRoot::Compiled).unwrap()
	}

	fn secs(secs: f32) -> Duration { Duration::from_secs_f32(secs) }

	/// One of everything a timeline can hold.
	fn timeline() -> Timeline {
		let scale = address("leaf/com.example.garden#plant.scale");
		let turn = address("0/svg.0/com.example.garden#plant.turn");
		let mut timeline = Timeline::default();
		timeline
			.insert_base(
				scale.clone(),
				TimelineValue::Value(value!([0., 0.5, 1.])),
			)
			.insert_base(turn.clone(), TimelineValue::Angle(30.))
			.insert_base(address("leaf/@fill"), None)
			.insert_base(
				address("@stroke-width"),
				TimelineValue::Value(1.5.into()),
			)
			.push_change(
				scale,
				Segment::new(
					value!([0., 0.5, 1.]).into(),
					value!([1., 1., 1.]).into(),
				)
				.starting(Duration::from_millis(1200))
				.lasting(Duration::from_nanos(600_000_001))
				.eased(EaseFunction::Elastic(12.)),
			)
			.unwrap()
			.push_change(
				turn,
				Segment::new(
					TimelineValue::Angle(0.),
					TimelineValue::Angle(360.),
				)
				.starting(Duration::from_millis(1200))
				.eased(EaseFunction::Steps(4, JumpAt::Both)),
			)
			.unwrap()
			.push(secs(3.), TimelineEdit::Play {
				address: address("boop"),
				duration: secs(0.25),
			})
			.unwrap()
			.extend_to(secs(5.5));
		timeline
	}

	#[beet_core::test]
	fn survives_every_format() {
		for media_type in [MediaType::Json, MediaType::Postcard] {
			let bytes = media_type.serialize(&timeline()).unwrap();
			media_type
				.deserialize::<Timeline>(&bytes)
				.unwrap()
				.xpect_eq(timeline());
		}
		Value::from_serde(timeline())
			.unwrap()
			.into_serde::<Timeline>()
			.unwrap()
			.xpect_eq(timeline());
	}

	#[beet_core::test]
	fn reads_as_it_is_spoken() {
		let value = Value::from_serde(timeline()).unwrap();
		value
			.field("duration")
			.unwrap()
			.xpect_eq(Value::str("5.5s"));
		let edits = value.field("edits").unwrap().as_list().unwrap();
		edits[0].field("time").unwrap().xpect_eq(Value::str("1.2s"));
		edits[1].xpect_eq(value!({
			"time": "3s",
			"edits": [{"play": {"address": "boop", "duration": "0.25s"}}]
		}));
		value
			.field("base")
			.unwrap()
			.field("leaf/@fill")
			.unwrap()
			.xpect_eq(Value::str("absent"));
	}

	#[beet_core::test]
	fn refuses_what_could_not_be_pushed() {
		let refusal = |value: Value| {
			value.into_serde::<Timeline>().unwrap_err().to_string()
		};
		let change = |address: &str| {
			value!({
				"duration": "1s",
				"base": {},
				"edits": [{"time": "0s", "edits": [{"change": {
					"address": (address),
					"from": {"angle": 0.},
					"to": {"angle": 1.},
					"duration": "1s",
					"ease": "Linear"
				}}]}]
			})
		};
		refusal(change("leaf/com.example.garden#plant.turn"))
			.xpect_contains("no base");
		refusal(change("")).xpect_contains("names nothing");
	}

	#[beet_core::test]
	fn refuses_an_address_meaning_nothing_stored() {
		for (text, root, expected) in [
			("main.bsx#leaf", AddressRoot::Scene, "names a document"),
			("leaf/Plant.turn", AddressRoot::Entities, "holds def ids"),
		] {
			let mut timeline = Timeline::default();
			timeline
				.insert_base(SceneAddress::parse(text, root).unwrap(), None);
			Value::from_serde(timeline)
				.unwrap_err()
				.to_string()
				.xpect_contains(expected);
		}
	}
}
