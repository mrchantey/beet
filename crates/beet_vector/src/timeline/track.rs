use crate::prelude::*;
use bevy::math::TryStableInterpolate;
use core::time::Duration;

/// The segments changing one value, in the order they start.
///
/// The value at any time is the track's base before its first segment and
/// the newest segment begun otherwise, held at that segment's end once it
/// is over. So a segment starting while another runs takes over from it:
///
/// ```
/// # use beet_vector::prelude::*;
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
		let index = self
			.segments
			.partition_point(|other| other.start <= segment.start);
		self.segments.insert(index, segment);
		self
	}

	/// When the last change is over, no time at all for an empty track.
	pub fn duration(&self) -> Duration {
		self.segments
			.iter()
			.map(Segment::end)
			.max()
			.unwrap_or_default()
	}

	/// The newest segment begun by `time`, none before the first starts.
	pub fn active(&self, time: Duration) -> Option<&Segment<T>> {
		self.segments
			.partition_point(|segment| segment.start <= time)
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
			.push(Segment::new(Vec2::ZERO, Vec2::new(4., 0.)).starting(secs(1.)));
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
	fn interpolates_rotations_and_colors() {
		let mut turn = Track::new(Quat::IDENTITY);
		turn.push(Segment::new(
			Quat::IDENTITY,
			Quat::from_rotation_z(core::f32::consts::FRAC_PI_2),
		));
		turn.sample(secs(0.5))
			.unwrap()
			.angle_between(Quat::from_rotation_z(core::f32::consts::FRAC_PI_4))
			.xpect_close_within(0., 1e-3);

		let mut fade = Track::new(LinearRgba::BLACK);
		fade.push(Segment::new(LinearRgba::BLACK, LinearRgba::WHITE));
		fade.sample(secs(0.5)).unwrap().red.xpect_close(0.5);
	}

	#[beet_core::test]
	fn later_of_two_together_wins() {
		let mut track = Track::new(0.);
		track
			.push(Segment::new(0., 1.))
			.push(Segment::new(0., 2.));
		track.sample(secs(1.)).unwrap().xpect_eq(2.);
	}
}
