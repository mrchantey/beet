//! [`TimelineFrameSheet`], one sheet of a timeline's frames, each labeled
//! with its time.
use crate::prelude::*;
use core::fmt::Write;
use core::time::Duration;

/// One sheet of a timeline's frames at chosen times, in rows of
/// [`Self::columns`], each labeled with its time beneath it, ie `1.2s`,
/// drawn by [`TimelineRenderer::sheet`].
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_vector::prelude::*;
/// # use core::time::Duration;
/// let sheet = TimelineFrameSheet::new([
/// 	Duration::from_millis(1200),
/// 	Duration::ZERO,
/// 	Duration::ZERO,
/// ])
/// .with_columns(2);
/// sheet
/// 	.times()
/// 	.to_vec()
/// 	.xpect_eq(vec![Duration::ZERO, Duration::from_millis(1200)]);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineFrameSheet {
	/// The instants shown, in order.
	times: Vec<Duration>,
	/// How many frames a row holds.
	columns: u32,
}

/// Where a sheet's frames and labels sit.
pub(crate) struct SheetLayout {
	/// The whole sheet in pixels.
	pub size: UVec2,
	/// The largest frame, the size of every cell.
	cell: UVec2,
	/// From one cell's corner to the next's, a frame and its label.
	pitch: UVec2,
	/// How many cells a row holds.
	columns: u32,
}

impl SheetLayout {
	/// The top left corner of the `index`th cell.
	pub fn corner(&self, index: u32) -> UVec2 {
		UVec2::splat(TimelineFrameSheet::GAP)
			+ self.pitch
				* UVec2::new(index % self.columns, index / self.columns)
	}
}

impl TimelineFrameSheet {
	/// How many frames a row holds by default.
	pub const COLUMNS: u32 = 4;
	/// The width one frame is drawn at by default.
	pub const WIDTH: u32 = 480;
	/// The pixels around and between frames.
	pub const GAP: u32 = 16;
	/// The size of a label's text in pixels.
	pub const LABEL: u32 = 16;

	/// A sheet of the frames at `times`, sorted and each once, in rows of
	/// [`Self::COLUMNS`].
	pub fn new(times: impl IntoIterator<Item = Duration>) -> Self {
		let mut times = times.into_iter().collect::<Vec<_>>();
		times.sort();
		times.dedup();
		Self {
			times,
			columns: Self::COLUMNS,
		}
	}

	/// The frames every `step` from zero through `duration`.
	pub fn every(step: Duration, duration: Duration) -> Self {
		let step = step.max(Duration::from_millis(1));
		let count = (duration.as_nanos() / step.as_nanos()) as u32;
		Self::new((0..=count).map(|index| step * index))
	}

	/// This in rows of `columns`, at least one.
	pub fn with_columns(mut self, columns: u32) -> Self {
		self.columns = columns.max(1);
		self
	}

	/// The instants shown.
	pub fn times(&self) -> &[Duration] { &self.times }

	/// The text of `time`, its seconds to the millisecond with trailing
	/// zeros dropped, unit suffixed, ie `1.2s`.
	pub fn label(time: Duration) -> String {
		let millis = time.as_millis();
		let mut text = format!("{}.{:03}", millis / 1000, millis % 1000);
		while text.ends_with('0') {
			text.pop();
		}
		if text.ends_with('.') {
			text.pop();
		}
		text.push('s');
		text
	}

	/// Where `count` frames of `cell` pixels sit.
	pub(crate) fn layout(&self, cell: UVec2, count: u32) -> SheetLayout {
		let columns = self.columns.min(count).max(1);
		let rows = count.div_ceil(columns);
		let pitch = cell
			+ UVec2::new(Self::GAP, Self::GAP + Self::LABEL + Self::GAP / 2);
		SheetLayout {
			size: UVec2::splat(Self::GAP) + pitch * UVec2::new(columns, rows),
			cell,
			pitch,
			columns,
		}
	}

	/// Every frame's label as an svg the size of the sheet, in `typeface`,
	/// a css `font-family`, and `ink`.
	pub(crate) fn labels(
		&self,
		layout: &SheetLayout,
		typeface: &str,
		ink: Color,
	) -> String {
		let mut text = String::new();
		for (index, time) in self.times.iter().enumerate() {
			let corner = layout.corner(index as u32);
			let baseline =
				corner.y + layout.cell.y + Self::GAP / 2 + Self::LABEL;
			let _ = write!(
				text,
				r#"<text x="{}" y="{baseline}">{}</text>"#,
				corner.x,
				Self::label(*time)
			);
		}
		let family = match typeface {
			"" => String::new(),
			typeface => {
				format!(" font-family='{}'", typeface.replace('\'', "&apos;"))
			}
		};
		format!(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="{0}" height="{1}" viewBox="0 0 {0} {1}"><g font-size="{2}"{family} fill="{3}">{text}</g></svg>"#,
			layout.size.x,
			layout.size.y,
			Self::LABEL,
			ink.to_srgba().to_hex()
		)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn writes_a_time_as_seconds() {
		TimelineFrameSheet::label(Duration::ZERO).xpect_eq("0s");
		TimelineFrameSheet::label(Duration::from_millis(1200)).xpect_eq("1.2s");
		TimelineFrameSheet::label(Duration::from_millis(2650))
			.xpect_eq("2.65s");
		TimelineFrameSheet::label(Duration::from_millis(250)).xpect_eq("0.25s");
	}

	#[beet_core::test]
	fn takes_a_frame_every_step() {
		TimelineFrameSheet::every(
			Duration::from_millis(250),
			Duration::from_millis(600),
		)
		.times()
		.xpect_eq(&[0, 250, 500].map(Duration::from_millis)[..]);
	}
}
