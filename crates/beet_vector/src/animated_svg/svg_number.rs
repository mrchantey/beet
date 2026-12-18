//! [`SvgNumber`], how an animated svg writes its numbers and times.
use crate::prelude::*;
use core::time::Duration;

/// How an animated svg's numbers are written: at most four decimals with no
/// leading zero, ie `.3333`, a key time with as many more as place it within
/// a tenth of a millisecond, and times in whole milliseconds, all Firefox
/// keeps, written as SMIL's seconds, ie `1.2`, or css's milliseconds, ie
/// `1200ms`.
pub(crate) struct SvgNumber;

impl SvgNumber {
	/// `number` to four decimals, ie `.5` or `-1.25`.
	pub fn of(number: f32) -> String { Self::rounded(number, 1e4) }

	/// Two numbers apart by a space, ie a translation `1 -.5`.
	pub fn pair(pair: Vec2) -> String {
		format!("{} {}", Self::of(pair.x), Self::of(pair.y))
	}

	/// A scale, one number where both axes agree.
	pub fn scale(scale: Vec2) -> String {
		match Self::of(scale.x) == Self::of(scale.y) {
			true => Self::of(scale.x),
			false => Self::pair(scale),
		}
	}

	/// `share` of `duration` as a key time, to four decimals or as many more
	/// as place it within a tenth of a millisecond.
	pub fn key_time(share: f32, duration: Duration) -> String {
		let tenths = duration.as_secs_f32() * 1e4;
		let scale =
			bevy::math::ops::powf(10., bevy::math::ops::log10(tenths).ceil());
		Self::rounded(share, scale.max(1e4))
	}

	/// `time` as seconds, to the nearest millisecond, ie `1.2`.
	pub fn seconds(time: Duration) -> String {
		Self::rounded(time.as_secs_f32(), 1e3)
	}

	/// `time` as css milliseconds, to the nearest one, ie `1200ms`.
	pub fn millis(time: Duration) -> String {
		format!("{}ms", Self::rounded(time.as_secs_f32() * 1e3, 1.))
	}

	/// `share` of `duration` as a css keyframe's percentage, placed within a
	/// tenth of a millisecond as [`Self::key_time`] places it, ie `37.5%`.
	pub fn percent(share: f32, duration: Duration) -> String {
		let time = Self::key_time(share, duration);
		let digits = time.split_once('.').map_or(0, |(_, rest)| rest.len());
		let scale = bevy::math::ops::powf(10., digits.saturating_sub(2) as f32);
		format!("{}%", Self::rounded(share * 100., scale))
	}

	/// `number` rounded to a `scale`th, its trailing and leading zeros
	/// dropped and a negative zero made plain.
	fn rounded(number: f32, scale: f32) -> String {
		let number = bevy::math::ops::round(number * scale) / scale + 0.;
		let text = number.to_string();
		match text.strip_prefix("0.") {
			Some(rest) => format!(".{rest}"),
			None => match text.strip_prefix("-0.") {
				Some(rest) => format!("-.{rest}"),
				None => text,
			},
		}
	}
}
