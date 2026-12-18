use crate::prelude::*;
use beet_core::prelude::*;
use bevy::math::TryStableInterpolate;
use core::time::Duration;

/// Every change to one address, pulled out of a [`Timeline`] or gathered as
/// a run makes them, in the order they start.
///
/// The value at any time is the track's base before its first segment and
/// the newest segment begun otherwise, held at that segment's end once it
/// is over. So a segment starting while another runs takes over from it:
///
/// ```
/// # use beet_scene::prelude::*;
/// # use beet_core::prelude::*;
/// # use core::time::Duration;
/// let mut track = Track::new(0.);
/// track.push(Segment::new(0., 10.).lasting(Duration::from_secs(2)));
/// // interrupts the first halfway, from where it had reached
/// track.push(Segment::new(5., 0.).starting(Duration::from_secs(1)));
/// track.sample(Duration::from_millis(500)).unwrap().xpect_eq(2.5);
/// track.sample(Duration::from_millis(1500)).unwrap().xpect_eq(2.5);
/// track.sample(Duration::from_secs(5)).unwrap().xpect_eq(0.);
/// ```
#[derive(Debug, Clone, PartialEq, Reflect, Get)]
pub struct Track<T> {
	/// The value before any segment begins.
	base: T,
	/// The segments, in the order they start.
	segments: Vec<Segment<T>>,
}

impl<T> Track<T> {
	/// A track holding `base` and no segments.
	pub fn new(base: T) -> Self {
		Self {
			base,
			segments: Vec::new(),
		}
	}

	/// Adds `segment` among those already here by when it starts, after any
	/// starting at the same time, so of two that do the later added wins.
	pub fn push(&mut self, segment: Segment<T>) -> &mut Self {
		let index = self.begun(segment.start);
		self.segments.insert(index, segment);
		self
	}

	/// Drops every segment that the one active at `before` has replaced, so
	/// a loop adding segments forever holds only those still in effect. The
	/// value from `before` on is unchanged, and earlier times no longer
	/// answer what they did.
	pub fn prune(&mut self, before: Duration) -> &mut Self {
		let replaced = self.begun(before).saturating_sub(1);
		self.segments.drain(..replaced);
		self
	}

	/// Drops every segment beginning after `time` that `withdrawn` answers
	/// true for, ie a fade scheduled for the end of a sound that was cut, so
	/// the value from `time` on is what the rest hold.
	pub fn withdraw_after(
		&mut self,
		time: Duration,
		withdrawn: impl Fn(&Segment<T>) -> bool,
	) -> &mut Self {
		self.segments
			.retain(|segment| segment.start <= time || !withdrawn(segment));
		self
	}

	/// How many segments have begun by `time`.
	fn begun(&self, time: Duration) -> usize {
		self.segments
			.partition_point(|segment| segment.start <= time)
	}

	/// When the last change is over, no time at all for an empty track.
	pub fn duration(&self) -> Duration {
		self.segments
			.iter()
			.map(Segment::end)
			.max()
			.unwrap_or_default()
	}

	/// Every segment begun by `time`, in the order they start, of two
	/// starting together the later added last.
	pub fn begun_by(&self, time: Duration) -> &[Segment<T>] {
		&self.segments[..self.begun(time)]
	}

	/// The newest segment begun by `time`, none before the first starts.
	pub fn active(&self, time: Duration) -> Option<&Segment<T>> {
		self.begun(time)
			.checked_sub(1)
			.and_then(|index| self.segments.get(index))
	}
}

impl<T: TryStableInterpolate> Track<T> {
	/// The value at `time`.
	///
	/// # Errors
	/// Errors where the active segment's values cannot be interpolated.
	pub fn sample(&self, time: Duration) -> Result<T, T::Error> {
		match self.active(time) {
			Some(segment) => segment.sample(time),
			None => Ok(self.base.clone()),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use core::time::Duration;

	fn secs(secs: f32) -> Duration { Duration::from_secs_f32(secs) }

	/// Two changes with a rest between them.
	fn track() -> Track<Vec2> {
		let mut track = Track::new(Vec2::ZERO);
		track
			.push(
				Segment::new(Vec2::new(4., 0.), Vec2::new(4., 4.))
					.starting(secs(3.)),
			)
			// pushed out of order
			.push(
				Segment::new(Vec2::ZERO, Vec2::new(4., 0.)).starting(secs(1.)),
			);
		track
	}

	#[beet_core::test]
	fn holds_its_base_then_each_end() {
		let track = track();
		track.duration().xpect_eq(secs(4.));
		track.sample(secs(0.5)).unwrap().xpect_eq(Vec2::ZERO);
		track.sample(secs(1.5)).unwrap().xpect_eq(Vec2::new(2., 0.));
		// resting between the two
		track.sample(secs(2.5)).unwrap().xpect_eq(Vec2::new(4., 0.));
		track.sample(secs(3.5)).unwrap().xpect_eq(Vec2::new(4., 2.));
		track.sample(secs(9.)).unwrap().xpect_eq(Vec2::new(4., 4.));
	}

	#[beet_core::test]
	fn interpolates_rotations() {
		let mut turn = Track::new(Quat::IDENTITY);
		turn.push(Segment::new(
			Quat::IDENTITY,
			Quat::from_rotation_z(core::f32::consts::FRAC_PI_2),
		));
		turn.sample(secs(0.5))
			.unwrap()
			.angle_between(Quat::from_rotation_z(core::f32::consts::FRAC_PI_4))
			.xpect_close_within(0., 1e-3);
	}

	#[beet_core::test]
	fn prunes_what_is_replaced() {
		let mut track = track();
		// nothing has begun, then one has, then the second replaces it
		track.prune(secs(0.5)).segments().len().xpect_eq(2);
		track.prune(secs(1.5)).segments().len().xpect_eq(2);
		track.prune(secs(3.5)).segments().len().xpect_eq(1);
		track.sample(secs(3.5)).unwrap().xpect_eq(Vec2::new(4., 2.));
		// the last is kept however long over, since its end is held
		track.prune(secs(9.)).segments().len().xpect_eq(1);
		track.sample(secs(9.)).unwrap().xpect_eq(Vec2::new(4., 4.));
	}

	#[beet_core::test]
	fn withdraws_what_is_yet_to_begin() {
		let mut track = track();
		// the second is withdrawn, the first having begun
		track.withdraw_after(secs(2.), |_| true);
		track.segments().len().xpect_eq(1);
		track.sample(secs(9.)).unwrap().xpect_eq(Vec2::new(4., 0.));
		// nothing the filter spares is withdrawn
		track
			.withdraw_after(secs(0.), |_| false)
			.segments()
			.len()
			.xpect_eq(1);
	}

	#[beet_core::test]
	fn later_of_two_together_wins() {
		let mut track = Track::new(0.);
		track.push(Segment::new(0., 1.)).push(Segment::new(0., 2.));
		track.sample(secs(1.)).unwrap().xpect_eq(2.);
	}
}
