//! [`Timeline`], what happened to one scene and when, and
//! [`TimelineEdit`], one thing it records.
use crate::prelude::*;
use beet_core::prelude::*;
use core::time::Duration;

/// What happened to one scene and when, a pure function of time over the
/// scene it was made against: every timestamp at which something began, and
/// the edits beginning then.
///
/// It holds no value from before its edits: it is sampled over its scene
/// ([`TimelineSampler`](crate::prelude::TimelineSampler)), so any instant,
/// earlier or later, is computed forward from the two. Every target is a
/// [`SceneAddress`] within the scene, its component a def id.
///
/// ```
/// # use beet_scene::prelude::*;
/// # use beet_core::prelude::*;
/// # use core::time::Duration;
/// let turn = SceneAddress::parse(
/// 	"logo/org.beet.vnd.bevytransform#transform.rotation:z",
/// 	AddressRoot::Compiled,
/// )
/// .unwrap();
/// let mut timeline = Timeline::default();
/// timeline.push_ease(
/// 	turn,
/// 	Segment::new(Value::from(0.), Value::from(360.))
/// 		.starting(Duration::from_secs(1)),
/// );
/// timeline.duration().xpect_eq(Duration::from_secs(2));
/// timeline.edits().len().xpect_eq(1);
/// ```
#[derive(Debug, Default, Clone, PartialEq, Reflect)]
#[reflect(opaque, Debug, Default, Clone, PartialEq)]
pub struct Timeline {
	/// When it ended, past its last edit where a run ended on a wait.
	duration: Duration,
	/// Each timestamp and the edits beginning then, in order.
	edits: Vec<(Duration, Vec<TimelineEdit>)>,
}

/// One thing a [`Timeline`] records, beginning at its timestamp.
#[derive(Debug, Clone, PartialEq)]
pub enum TimelineEdit {
	/// A patch op at its target, as a stored patch holds it.
	Patch {
		/// What the op is made at.
		target: SceneAddress,
		/// What it does there.
		op: PatchOp,
	},
	/// A set eased from one value to another over a duration, a
	/// [`PatchOp::Set`] of `to` once it is over.
	Ease {
		/// The value eased, a component, a field within one, a part of a
		/// field or an attribute.
		target: SceneAddress,
		/// The value as the ease begins, in its type's stored form.
		from: Value,
		/// The value once it is over, in its type's stored form.
		to: Value,
		/// How long it takes.
		duration: Duration,
		/// Its shape.
		ease: EaseFunction,
	},
	/// An action called, running from its timestamp for its duration.
	Call {
		/// The action called, a place alone.
		target: SceneAddress,
		/// How long it ran, `None` where it was still running as the
		/// timeline ended.
		duration: Option<Duration>,
	},
}

impl Timeline {
	/// When it ended, which may be past its last edit.
	pub fn duration(&self) -> Duration { self.duration }

	/// Each timestamp in order, and the edits beginning then in the order
	/// they were made, each applied after the one before it, so of two
	/// setting one value at once the later wins.
	pub fn edits(&self) -> &[(Duration, Vec<TimelineEdit>)] { &self.edits }

	/// Every edit and its timestamp, in order.
	pub fn iter(&self) -> impl Iterator<Item = (Duration, &TimelineEdit)> {
		self.edits.iter().flat_map(|(start, edits)| {
			edits.iter().map(move |edit| (*start, edit))
		})
	}

	/// Every instant something starts or ends, in order: its start, the
	/// start and end of each edit, and its end, what a timeline frame sheet
	/// shows by default.
	pub fn boundaries(&self) -> Vec<Duration> {
		let mut times = self
			.iter()
			.flat_map(|(start, edit)| {
				[start, start + edit.duration().unwrap_or_default()]
			})
			.chain([Duration::ZERO, self.duration])
			.collect::<Vec<_>>();
		times.sort();
		times.dedup();
		times
	}

	/// Lasts until `time` at least, ie a wait after the last edit.
	pub fn extend_to(&mut self, time: Duration) -> &mut Self {
		self.duration = self.duration.max(time);
		self
	}

	/// Adds `edit` beginning at `time`, after any already there, lasting
	/// until it is over at least.
	pub fn push(&mut self, time: Duration, edit: TimelineEdit) -> &mut Self {
		self.extend_to(
			time.saturating_add(edit.duration().unwrap_or_default()),
		);
		match self.edits.binary_search_by_key(&time, |(time, _)| *time) {
			Ok(index) => self.edits[index].1.push(edit),
			Err(index) => self.edits.insert(index, (time, vec![edit])),
		}
		self
	}

	/// Drops every edit beginning after `time`, the timeline then ending
	/// where the edits it keeps do.
	pub fn truncate_after(&mut self, time: Duration) -> &mut Self {
		let kept = self.edits.partition_point(|(start, _)| *start <= time);
		self.edits.truncate(kept);
		self.duration = self
			.iter()
			.map(|(start, edit)| start + edit.duration().unwrap_or_default())
			.max()
			.unwrap_or_default();
		self
	}

	/// Drops every set and ease of `target` beginning after `time` at a start
	/// `scheduled` names, ie a fade scheduled for the end of a sound that was
	/// cut, leaving what others scheduled, the timeline then ending where the
	/// edits it keeps do, and at `time` at least. A call is never withdrawn,
	/// having begun when it was recorded.
	pub fn withdraw_after(
		&mut self,
		target: &SceneAddress,
		time: Duration,
		scheduled: impl Fn(Duration) -> bool,
	) -> &mut Self {
		let first = self.edits.partition_point(|(start, _)| *start <= time);
		for (start, edits) in &mut self.edits[first..] {
			if !scheduled(*start) {
				continue;
			}
			edits.retain(|edit| {
				matches!(edit, TimelineEdit::Call { .. })
					|| edit.target() != target
			});
		}
		self.edits.retain(|(_, edits)| !edits.is_empty());
		self.duration = self
			.iter()
			.map(|(start, edit)| start + edit.duration().unwrap_or_default())
			.chain([time])
			.max()
			.unwrap_or_default();
		self
	}

	/// Removes the first timestamp and the edits beginning then, its end
	/// unchanged.
	pub fn pop_first(&mut self) -> Option<(Duration, Vec<TimelineEdit>)> {
		match self.edits.is_empty() {
			true => None,
			false => Some(self.edits.remove(0)),
		}
	}

	/// Adds `segment` as an ease of `target`, see [`Self::push`].
	pub fn push_ease(
		&mut self,
		target: SceneAddress,
		segment: Segment<Value>,
	) -> &mut Self {
		self.push(segment.start, TimelineEdit::Ease {
			target,
			from: segment.from,
			to: segment.to,
			duration: segment.duration,
			ease: segment.ease,
		})
	}

	/// Ends the first call of `action` begun at `began` still running, at
	/// `ended`.
	///
	/// # Errors
	/// Errors where no such call is running.
	pub fn end_call(
		&mut self,
		began: Duration,
		action: &SceneAddress,
		ended: Duration,
	) -> Result<&mut Self> {
		let running = self
			.edits
			.binary_search_by_key(&began, |(time, _)| *time)
			.ok()
			.and_then(|index| {
				self.edits[index].1.iter_mut().find_map(|edit| match edit {
					TimelineEdit::Call {
						target: called,
						duration: duration @ None,
					} if called == action => Some(duration),
					_ => None,
				})
			});
		let Some(duration) = running else {
			bevybail!(
				"`{action}` has no call begun at {began:?} still running"
			);
		};
		*duration = Some(ended.saturating_sub(began));
		self.extend_to(ended);
		self.xok()
	}
}

impl TimelineEdit {
	/// What the edit is made at, or the action called.
	pub fn target(&self) -> &SceneAddress {
		match self {
			Self::Patch { target, .. }
			| Self::Ease { target, .. }
			| Self::Call { target, .. } => target,
		}
	}

	/// How long the edit takes, none at all for a patch, `None` for a call
	/// still running as its timeline ended.
	pub fn duration(&self) -> Option<Duration> {
		match self {
			Self::Patch { .. } => Some(Duration::ZERO),
			Self::Ease { duration, .. } => Some(*duration),
			Self::Call { duration, .. } => *duration,
		}
	}

	/// Whether this changes the scene's structure: an entity inserted,
	/// removed or moved, or a component removed.
	pub fn is_structural(&self) -> bool {
		matches!(self, Self::Patch {
			op: PatchOp::Insert { .. } | PatchOp::Move { .. } | PatchOp::Remove,
			..
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use core::time::Duration;

	fn secs(secs: f32) -> Duration { Duration::from_secs_f32(secs) }

	fn address(text: &str) -> SceneAddress {
		SceneAddress::parse(text, AddressRoot::Compiled).unwrap()
	}

	fn change(to: f32) -> Segment<Value> {
		Segment::new(Value::from(0.), Value::from(to))
	}

	#[beet_core::test]
	fn gathers_edits_by_timestamp() {
		let leaf = address("leaf/com.example.garden#plant.height");
		let mut timeline = Timeline::default();
		timeline
			.push_ease(leaf.clone(), change(1.).starting(secs(2.)))
			.push_ease(leaf.clone(), change(2.).lasting(secs(0.5)))
			.push(secs(2.), TimelineEdit::Call {
				target: address("boop"),
				duration: Some(secs(3.)),
			});
		timeline
			.edits()
			.iter()
			.map(|(time, edits)| {
				let targets = edits
					.iter()
					.map(|edit| edit.target().to_string())
					.collect();
				(*time, targets)
			})
			.collect::<Vec<(Duration, Vec<String>)>>()
			.xpect_eq(vec![
				(secs(0.), vec![leaf.to_string()]),
				(secs(2.), vec![leaf.to_string(), "boop".into()]),
			]);
	}

	#[beet_core::test]
	fn outlasts_its_edits() {
		let mut timeline = Timeline::default();
		timeline.push_ease(
			address("leaf/com.example.garden#plant.height"),
			change(1.).starting(secs(1.)),
		);
		timeline.duration().xpect_eq(secs(2.));
		timeline.extend_to(secs(5.)).duration().xpect_eq(secs(5.));
		timeline.extend_to(secs(3.)).duration().xpect_eq(secs(5.));
	}

	/// Only the target's sets and eases beginning after the instant at a
	/// start the caller scheduled go.
	#[beet_core::test]
	fn withdraws_what_is_yet_to_begin() {
		let gain = address("boop/com.example.audio#play.gain");
		let boop = address("boop");
		let mut timeline = Timeline::default();
		timeline
			.push_ease(gain.clone(), change(1.).lasting(secs(0.5)))
			.push(secs(1.), TimelineEdit::Call {
				target: boop.clone(),
				duration: Some(secs(1.)),
			})
			.push_ease(gain.clone(), change(0.5).starting(secs(2.5)))
			.push_ease(gain.clone(), change(0.).starting(secs(3.)));
		timeline.duration().xpect_eq(secs(4.));
		let starts = |timeline: &Timeline| {
			timeline
				.iter()
				.map(|(time, edit)| (time, edit.target().to_string()))
				.collect::<Vec<_>>()
		};
		// another's change at 2.5s is left
		timeline.withdraw_after(&gain, secs(1.5), |start| start == secs(3.));
		starts(&timeline).xpect_eq(vec![
			(secs(0.), gain.to_string()),
			(secs(1.), boop.to_string()),
			(secs(2.5), gain.to_string()),
		]);
		timeline.duration().xpect_eq(secs(3.5));
		timeline.withdraw_after(&gain, secs(1.5), |_| true);
		starts(&timeline).xpect_eq(vec![
			(secs(0.), gain.to_string()),
			(secs(1.), boop.to_string()),
		]);
		timeline.duration().xpect_eq(secs(2.));
	}

	/// A call still running lasts nothing until it ends, then as long as it
	/// ran.
	#[beet_core::test]
	fn ends_a_running_call() {
		let boop = address("boop");
		let mut timeline = Timeline::default();
		timeline.push(secs(1.), TimelineEdit::Call {
			target: boop.clone(),
			duration: None,
		});
		timeline.duration().xpect_eq(secs(1.));
		timeline.end_call(secs(1.), &boop, secs(3.)).unwrap();
		timeline.duration().xpect_eq(secs(3.));
		timeline.edits()[0].1[0].duration().xpect_eq(Some(secs(2.)));
		timeline
			.end_call(secs(1.), &boop, secs(4.))
			.unwrap_err()
			.to_string()
			.xpect_contains("no call begun at 1s still running");
	}
}
