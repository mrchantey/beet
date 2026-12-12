use crate::prelude::*;
use bevy::platform::hash::FixedHasher;
use core::fmt::Display;
use core::hash::Hash;
use core::time::Duration;
use indexmap::IndexMap;

/// What one run did and when, a pure function of time: every timestamp at
/// which something began, and the edits beginning then.
///
/// Its base holds each changed value as it was before any edit, so any
/// instant can be computed, forward or back, from the timeline alone.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// # use core::time::Duration;
/// let angle = Segment::new(TimelineValue::Angle(0.), TimelineValue::Angle(360.));
/// let mut timeline = Timeline::default();
/// timeline
/// 	.insert_base("logo", TimelineValue::Angle(0.))
/// 	.push_change("logo", angle.starting(Duration::from_secs(1)))
/// 	.unwrap();
/// timeline.duration().xpect_eq(Duration::from_secs(2));
/// timeline.edits().len().xpect_eq(1);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Timeline<K: Eq + Hash = SceneAddress> {
	/// When the run ended, past the last edit where it ended on a wait.
	duration: Duration,
	/// Each changed value as it was before any edit, none for an attribute
	/// not yet there.
	base: IndexMap<K, Option<TimelineValue>, FixedHasher>,
	/// Each timestamp and the edits beginning then, in order.
	edits: Vec<(Duration, Vec<TimelineEdit<K>>)>,
}

/// One thing a run did, beginning at its timestamp.
#[derive(Debug, Clone, PartialEq)]
pub enum TimelineEdit<K = SceneAddress> {
	/// One value eased from one to another, a set where it has no duration.
	Change {
		/// The value changed.
		address: K,
		/// The value as the change begins.
		from: TimelineValue,
		/// The value once the change is over.
		to: TimelineValue,
		/// How long the change takes.
		duration: Duration,
		/// The shape of the change.
		ease: EaseFunction,
	},
	/// An entity sounding or speaking.
	Play {
		/// The entity playing.
		address: K,
		/// How long it plays.
		duration: Duration,
	},
}

/// A value a [`Timeline`] holds.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub enum TimelineValue {
	/// A value in its type's own serde form.
	Value(Value),
	/// An angle about Z in degrees, a rotation that may pass a full turn.
	Angle(f32),
}

impl<K: Eq + Hash> Default for Timeline<K> {
	fn default() -> Self {
		Self {
			duration: Duration::ZERO,
			base: default(),
			edits: default(),
		}
	}
}

impl<K: Eq + Hash> Timeline<K> {
	/// When the run ended, which may be past its last edit.
	pub fn duration(&self) -> Duration { self.duration }

	/// Each changed value as it was before any edit, `None` for an attribute
	/// not yet there.
	pub fn base(
		&self,
	) -> impl ExactSizeIterator<Item = (&K, Option<&TimelineValue>)> {
		self.base.iter().map(|(key, value)| (key, value.as_ref()))
	}

	/// Each timestamp in order, and the edits beginning then in the order
	/// they were made. Of two changing one address at once, the later wins.
	pub fn edits(&self) -> &[(Duration, Vec<TimelineEdit<K>>)] { &self.edits }

	/// Every instant something starts or ends, in order: its start, the
	/// start and end of each edit, and its end, what a timeline frame sheet shows
	/// by default.
	pub fn boundaries(&self) -> Vec<Duration> {
		let mut times = self
			.edits
			.iter()
			.flat_map(|(start, edits)| {
				edits
					.iter()
					.flat_map(move |edit| [*start, *start + edit.duration()])
			})
			.chain([Duration::ZERO, self.duration])
			.collect::<Vec<_>>();
		times.sort();
		times.dedup();
		times
	}

	/// Holds `address` at `value` until its first edit, `None` for an
	/// attribute not yet there. Only the first value given is kept, since
	/// any after it is no longer from before every edit.
	pub fn insert_base(
		&mut self,
		address: K,
		value: impl Into<Option<TimelineValue>>,
	) -> &mut Self {
		self.base.entry(address).or_insert_with(|| value.into());
		self
	}

	/// Lasts until `time` at least, ie a wait after the last edit.
	pub fn extend_to(&mut self, time: Duration) -> &mut Self {
		self.duration = self.duration.max(time);
		self
	}
}

impl<K: Eq + Hash + Display> Timeline<K> {
	/// Adds `edit` beginning at `time`, after any already there, lasting
	/// until it is over at least.
	///
	/// # Errors
	/// Errors where a change has no base, or is an angle at one end only.
	pub fn push(
		&mut self,
		time: Duration,
		edit: TimelineEdit<K>,
	) -> Result<&mut Self> {
		if let TimelineEdit::Change {
			address, from, to, ..
		} = &edit
		{
			if !self.base.contains_key(address) {
				bevybail!(
					"`{address}` changes with no base, its value before any edit"
				);
			}
			if from.is_angle() != to.is_angle() {
				bevybail!(
					"`{address}` changes from {from} to {to}, an angle needs one \
					 at both ends"
				);
			}
		}
		self.extend_to(time.saturating_add(edit.duration()));
		match self.edits.binary_search_by_key(&time, |(time, _)| *time) {
			Ok(index) => self.edits[index].1.push(edit),
			Err(index) => self.edits.insert(index, (time, vec![edit])),
		}
		Ok(self)
	}

	/// Adds `segment` as a change of `address`, see [`Self::push`].
	///
	/// # Errors
	/// Errors as [`Self::push`] does.
	pub fn push_change(
		&mut self,
		address: K,
		segment: Segment<TimelineValue>,
	) -> Result<&mut Self> {
		self.push(segment.start, TimelineEdit::Change {
			address,
			from: segment.from,
			to: segment.to,
			duration: segment.duration,
			ease: segment.ease,
		})
	}
}

impl<K> TimelineEdit<K> {
	/// What the edit changes or plays.
	pub fn address(&self) -> &K {
		match self {
			Self::Change { address, .. } | Self::Play { address, .. } => {
				address
			}
		}
	}

	/// How long the edit takes.
	pub fn duration(&self) -> Duration {
		match self {
			Self::Change { duration, .. } | Self::Play { duration, .. } => {
				*duration
			}
		}
	}
}

impl TimelineValue {
	/// Whether this is an angle.
	pub fn is_angle(&self) -> bool { matches!(self, Self::Angle(_)) }
}

impl From<Value> for TimelineValue {
	fn from(value: Value) -> Self { Self::Value(value) }
}

/// For an error naming the value.
impl Display for TimelineValue {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Value(value) => write!(f, "`{value}`"),
			Self::Angle(degrees) => write!(f, "`{degrees}` degrees"),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use core::time::Duration;

	fn secs(secs: f32) -> Duration { Duration::from_secs_f32(secs) }

	fn change(to: f32) -> Segment<TimelineValue> {
		Segment::new(Value::from(0.).into(), Value::from(to).into())
	}

	#[beet_core::test]
	fn gathers_edits_by_timestamp() {
		let mut timeline = Timeline::default();
		timeline
			.insert_base("leaf", TimelineValue::from(Value::from(0.)))
			.push_change("leaf", change(1.).starting(secs(2.)))
			.unwrap()
			.push_change("leaf", change(2.).lasting(secs(0.5)))
			.unwrap()
			.push(secs(2.), TimelineEdit::Play {
				address: "boop",
				duration: secs(3.),
			})
			.unwrap();
		timeline
			.edits()
			.iter()
			.map(|(time, edits)| {
				let addresses =
					edits.iter().map(|edit| *edit.address()).collect();
				(*time, addresses)
			})
			.collect::<Vec<(Duration, Vec<&str>)>>()
			.xpect_eq(vec![
				(secs(0.), vec!["leaf"]),
				(secs(2.), vec!["leaf", "boop"]),
			]);
	}

	#[beet_core::test]
	fn outlasts_its_edits() {
		let mut timeline = Timeline::default();
		timeline
			.insert_base("leaf", None)
			.push_change("leaf", change(1.).starting(secs(1.)))
			.unwrap();
		timeline.duration().xpect_eq(secs(2.));
		timeline.extend_to(secs(5.)).duration().xpect_eq(secs(5.));
		timeline.extend_to(secs(3.)).duration().xpect_eq(secs(5.));
	}

	#[beet_core::test]
	fn keeps_the_first_base() {
		let mut timeline = Timeline::default();
		timeline
			.insert_base("leaf", None)
			.insert_base("leaf", TimelineValue::from(Value::from(1.)));
		timeline
			.base()
			.collect::<Vec<_>>()
			.xpect_eq(vec![(&"leaf", None)]);
	}

	#[beet_core::test]
	fn refuses_a_change_it_cannot_seek() {
		Timeline::default()
			.push_change("leaf", change(1.))
			.unwrap_err()
			.to_string()
			.xpect_contains("`leaf` changes with no base");
	}

	#[beet_core::test]
	fn refuses_half_an_angle() {
		Timeline::default()
			.insert_base("leaf", TimelineValue::Angle(0.))
			.push_change(
				"leaf",
				Segment::new(TimelineValue::Angle(0.), Value::from(1.).into()),
			)
			.unwrap_err()
			.to_string()
			.xpect_contains("`leaf` changes from `0` degrees to `1`");
	}
}
