//! The stored form of a [`Timeline`], each edit its target and one op
//! beside it, as a patch record holds one, and each time a unit suffixed
//! string:
//!
//! ```json
//! {
//! 	"duration": "2s",
//! 	"edits": [{ "time": "1.2s", "edits": [
//! 		{ "target": "1/Parallel.1", "call": { "duration": "600ms" } },
//! 		{ "target": "right/org.beet.vnd.bevytransform#transform.scale",
//! 		  "ease": { "from": [0, 0, 1], "to": [1, 1, 1], "duration": "600ms", "ease": "BackOut" } },
//! 		{ "target": "bottom/@fill", "set": "#006C4F" }
//! 	] }]
//! }
//! ```
//!
//! A format that names no fields, ie postcard, holds each edit as its target
//! and the op as a variant, the same edits.
use crate::prelude::*;
use beet_core::prelude::duration_str;
use beet_core::prelude::*;
use core::time::Duration;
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
	edits: Vec<StoredEdits>,
}

#[derive(Serialize, Deserialize)]
struct StoredEdits {
	#[serde(with = "duration_str")]
	time: Duration,
	edits: Vec<StoredEdit>,
}

/// One edit as a format naming no fields holds it: its target's text and
/// its op.
struct StoredEdit(SmolStr, StoredOp);

/// The op of a [`StoredEdit`].
#[derive(Serialize, Deserialize)]
enum StoredOp {
	Set(Value),
	Remove,
	Insert {
		after: Option<EntityKey>,
		components: EntityBody,
	},
	Move {
		parent: Option<EntityKey>,
		after: Option<EntityKey>,
	},
	Ease {
		from: Value,
		to: Value,
		#[serde(with = "duration_str")]
		duration: Duration,
		ease: EaseFunction,
	},
	Call {
		#[serde(default)]
		duration: Option<StoredDuration>,
	},
}

/// A duration as its unit suffixed text.
#[derive(Serialize, Deserialize)]
#[serde(transparent)]
struct StoredDuration(#[serde(with = "duration_str")] Duration);

impl Serialize for Timeline {
	fn serialize<S: Serializer>(
		&self,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		StoredTimeline {
			duration: self.duration(),
			edits: self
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
				.collect::<Result<_>>()
				.map_err(S::Error::custom)?,
		}
		.serialize(serializer)
	}
}

impl<'de> Deserialize<'de> for Timeline {
	fn deserialize<D: Deserializer<'de>>(
		deserializer: D,
	) -> Result<Self, D::Error> {
		let stored = StoredTimeline::deserialize(deserializer)?;
		let mut timeline = Timeline::default();
		for StoredEdits { time, edits } in stored.edits {
			for edit in edits {
				timeline.push(time, edit.read().map_err(D::Error::custom)?);
			}
		}
		timeline.extend_to(stored.duration);
		Ok(timeline)
	}
}

impl StoredEdit {
	fn write(edit: &TimelineEdit) -> Result<Self> {
		let target = Self::write_target(edit.target())?;
		let op = match edit.clone() {
			TimelineEdit::Patch { op, .. } => match op {
				PatchOp::Set(value) => StoredOp::Set(value),
				PatchOp::Remove => StoredOp::Remove,
				PatchOp::Insert { after, components } => {
					StoredOp::Insert { after, components }
				}
				PatchOp::Move { parent, after } => {
					StoredOp::Move { parent, after }
				}
			},
			TimelineEdit::Ease {
				from,
				to,
				duration,
				ease,
				..
			} => StoredOp::Ease {
				from,
				to,
				duration,
				ease,
			},
			TimelineEdit::Call { duration, .. } => StoredOp::Call {
				duration: duration.map(StoredDuration),
			},
		};
		Self(target, op).xok()
	}

	fn read(self) -> Result<TimelineEdit> {
		let target = SceneAddress::parse(&self.0, AddressRoot::Compiled)?;
		let patch = |op| TimelineEdit::Patch {
			target: target.clone(),
			op,
		};
		match self.1 {
			StoredOp::Set(value) => patch(PatchOp::Set(value)),
			StoredOp::Remove => patch(PatchOp::Remove),
			StoredOp::Insert { after, components } => {
				patch(PatchOp::Insert { after, components })
			}
			StoredOp::Move { parent, after } => {
				patch(PatchOp::Move { parent, after })
			}
			StoredOp::Ease {
				from,
				to,
				duration,
				ease,
			} => TimelineEdit::Ease {
				target,
				from,
				to,
				duration,
				ease,
			},
			StoredOp::Call { duration } => TimelineEdit::Call {
				target,
				duration: duration.map(|duration| duration.0),
			},
		}
		.xok()
	}

	/// The text of `target` within its document, its component a def id
	/// since a type name means nothing outside the document that wrote it.
	fn write_target(target: &SceneAddress) -> Result<SmolStr> {
		if target.scene().is_some() {
			bevybail!(
				"`{target}` names a document, and a timeline is one document's"
			);
		}
		if let Some(AddressComponent::Named(name)) = target.component() {
			bevybail!(
				"`{target}` names its component `{name}`, and a timeline holds \
				 def ids"
			);
		}
		SmolStr::from(target.to_string()).xok()
	}
}

/// A format naming its fields holds the target and one op beside it, ie
/// `{ "target": .., "set": .. }`, any other the target and the op's
/// variant.
impl Serialize for StoredEdit {
	fn serialize<S: Serializer>(
		&self,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		if !serializer.is_human_readable() {
			return (&self.0, &self.1).serialize(serializer);
		}
		let (name, body) = self.1.named().map_err(S::Error::custom)?;
		let mut map = Map::default();
		map.insert("target", Value::str(self.0.as_str()));
		map.insert(name, body);
		Value::Map(map).serialize(serializer)
	}
}

impl<'de> Deserialize<'de> for StoredEdit {
	fn deserialize<D: Deserializer<'de>>(
		deserializer: D,
	) -> Result<Self, D::Error> {
		if !deserializer.is_human_readable() {
			let (target, op) =
				<(SmolStr, StoredOp)>::deserialize(deserializer)?;
			return Ok(Self(target, op));
		}
		let value = Value::deserialize(deserializer)?;
		Self::read_named(value).map_err(D::Error::custom)
	}
}

impl StoredEdit {
	/// The edit a format naming its fields holds: a target and exactly one
	/// op beside it.
	fn read_named(value: Value) -> Result<Self> {
		let Value::Map(mut map) = value else {
			bevybail!("a timeline edit is a map of its target and one op");
		};
		let target = match map.remove("target") {
			Some(Value::Str(target)) => target,
			_ => bevybail!("a timeline edit names no `target`"),
		};
		let mut ops = map.0.into_iter();
		let (name, body) = match (ops.next(), ops.next()) {
			(Some(op), None) => op,
			(None, _) => bevybail!(
				"the edit at `{target}` makes none of set, remove, insert, \
				 move, ease and call"
			),
			(Some(_), Some(_)) => bevybail!(
				"the edit at `{target}` makes more than one of set, remove, \
				 insert, move, ease and call"
			),
		};
		Self(target, StoredOp::read_named(&name, body)?).xok()
	}
}

impl StoredOp {
	/// The op's name and its body as a format naming its fields holds them.
	fn named(&self) -> Result<(&'static str, Value)> {
		let body = |value: Value| match value {
			// the variant's own fields, its name the key beside the target
			Value::Map(mut map) => map.0.pop().map(|(_, body)| body),
			_ => None,
		};
		match self {
			Self::Set(value) => ("set", value.clone()),
			Self::Remove => ("remove", Value::Map(default())),
			op => {
				let name = match op {
					Self::Insert { .. } => "insert",
					Self::Move { .. } => "move",
					Self::Ease { .. } => "ease",
					_ => "call",
				};
				let body = body(Value::from_serde(op)?).ok_or_else(|| {
					bevyhow!("the op `{name}` holds no fields")
				})?;
				(name, Self::without_nulls(body))
			}
		}
		.xok()
	}

	/// `value` with each field holding nothing left out, as a patch record
	/// leaves out an absent `after`.
	fn without_nulls(value: Value) -> Value {
		match value {
			Value::Map(mut map) => {
				map.0.retain(|_, value| *value != Value::Null);
				Value::Map(map)
			}
			value => value,
		}
	}

	/// The op named `name` holding `body`.
	fn read_named(name: &str, body: Value) -> Result<Self> {
		let variant = |variant: &str| {
			let mut map = Map::default();
			map.insert(variant, body.clone());
			Value::Map(map).into_serde::<Self>()
		};
		match name {
			"set" => Self::Set(body).xok(),
			"remove" => Self::Remove.xok(),
			"insert" => variant("Insert"),
			"move" => variant("Move"),
			"ease" => variant("Ease"),
			"call" => variant("Call"),
			other => bevybail!(
				"`{other}` is no edit, each being one of set, remove, insert, \
				 move, ease and call"
			),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use core::time::Duration;

	fn address(text: &str) -> SceneAddress {
		SceneAddress::parse(text, AddressRoot::Compiled).unwrap()
	}

	/// `secs` seconds to the millisecond, so each writes as it reads.
	fn secs(secs: f64) -> Duration {
		Duration::from_millis((secs * 1000.).round() as u64)
	}

	/// One of everything a timeline can hold.
	fn timeline() -> Timeline {
		let mut timeline = Timeline::default();
		timeline
			.push_ease(
				address("leaf/com.example.garden#plant.scale"),
				Segment::new(value!([0., 0.5, 1.]), value!([1., 1., 1.]))
					.starting(Duration::from_millis(1200))
					.lasting(Duration::from_nanos(600_000_001))
					.eased(EaseFunction::Elastic(12.)),
			)
			.push_ease(
				address("0/svg.0/com.example.garden#plant.turn:z"),
				Segment::new(Value::from(0.), Value::from(360.))
					.starting(Duration::from_millis(1200))
					.eased(EaseFunction::Steps(4, JumpAt::Both)),
			)
			.push(secs(1.2), TimelineEdit::Call {
				target: address("0/Parallel.1"),
				duration: Some(secs(0.6)),
			})
			.push(secs(3.), TimelineEdit::Patch {
				target: address("leaf/@fill"),
				op: PatchOp::Set(Value::str("#006C4F")),
			})
			.push(secs(3.), TimelineEdit::Patch {
				target: address("leaf/com.example.garden#plant"),
				op: PatchOp::Remove,
			})
			.push(secs(3.5), TimelineEdit::Patch {
				target: address("0/+3lf2a7kq3xc2a"),
				op: PatchOp::Insert {
					after: Some(EntityKey::parse("leaf").unwrap()),
					components: EntityBody::default(),
				},
			})
			.push(secs(4.), TimelineEdit::Patch {
				target: address("leaf"),
				op: PatchOp::Move {
					parent: Some(EntityKey::parse("0/+3lf2a7kq3xc2a").unwrap()),
					after: None,
				},
			})
			.push(secs(5.), TimelineEdit::Call {
				target: address("0/Repeat.0"),
				duration: None,
			})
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

	/// Each edit is its target and one op beside it, as a patch record
	/// holds one.
	#[beet_core::test]
	fn reads_as_a_patch_does() {
		let value = Value::from_serde(timeline()).unwrap();
		value
			.field("duration")
			.unwrap()
			.xpect_eq(Value::str("5.5s"));
		let edits = value.field("edits").unwrap().as_list().unwrap().clone();
		edits[0].field("time").unwrap().xpect_eq(Value::str("1.2s"));
		edits[0].field("edits").unwrap().as_list().unwrap()[2]
			.clone()
			.xpect_eq(value!({
				"target": "0/Parallel.1",
				"call": { "duration": "0.6s" }
			}));
		edits[1].xpect_eq(value!({
			"time": "3s",
			"edits": [
				{ "target": "leaf/@fill", "set": "#006C4F" },
				{ "target": "leaf/com.example.garden#plant", "remove": {} }
			]
		}));
		edits[3].field("edits").unwrap().as_list().unwrap()[0]
			.clone()
			.xpect_eq(value!({
				"target": "leaf",
				"move": { "parent": "0/+3lf2a7kq3xc2a" }
			}));
		edits[4].field("edits").unwrap().as_list().unwrap()[0]
			.clone()
			.xpect_eq(value!({ "target": "0/Repeat.0", "call": {} }));
	}

	#[beet_core::test]
	fn refuses_none_or_two() {
		let refusal = |edit: Value| {
			value!({
				"duration": "1s",
				"edits": [{ "time": "0s", "edits": [(edit)] }]
			})
			.into_serde::<Timeline>()
			.unwrap_err()
			.to_string()
		};
		refusal(value!({ "target": "leaf" })).xpect_contains("makes none");
		refusal(value!({ "target": "leaf", "remove": {}, "call": {} }))
			.xpect_contains("more than one");
		refusal(value!({ "target": "", "remove": {} }))
			.xpect_contains("names nothing");
	}

	#[beet_core::test]
	fn refuses_an_address_meaning_nothing_stored() {
		for (text, root, expected) in [
			("main.bsx#leaf", AddressRoot::Scene, "names a document"),
			("leaf/Plant.turn", AddressRoot::Entities, "holds def ids"),
		] {
			let mut timeline = Timeline::default();
			timeline.push(Duration::ZERO, TimelineEdit::Patch {
				target: SceneAddress::parse(text, root).unwrap(),
				op: PatchOp::Remove,
			});
			Value::from_serde(timeline)
				.unwrap_err()
				.to_string()
				.xpect_contains(expected);
		}
	}
}
