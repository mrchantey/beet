//! [`Storyboard`], one sheet of a picture's stills, each labeled with its
//! time.
use crate::prelude::*;
use beet_ui::style::material::colors;
use core::fmt::Write;
use core::time::Duration;

/// One sheet of a picture's stills at chosen times, in rows of
/// [`Self::columns`], each labeled with its time beneath it, ie `1.2s`.
///
/// A label is drawn in stroked segments rather than set in a font, so a
/// sheet is the same on every machine whatever fonts its stills are given.
/// The sheet wears the scheme's `Background` and its labels the
/// `OnSurfaceVariant` tone, from the tones in the picture's scope.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// # use beet_ui::prelude::*;
/// # use beet_ui::style::material::MaterialStylePlugin;
/// # use core::time::Duration;
/// let mut world = (MinimalPlugins, MaterialStylePlugin::default(), VectorPlugin).into_world();
/// let view = world.spawn(ShapeView::default()).id();
/// let stills = StillRenderer::new(view).with_frame(RasterFrame::Width(100));
/// let sheet = Storyboard::new([Duration::ZERO, Duration::from_millis(1200)])
/// 	.render(&mut world, &stills)
/// 	.unwrap();
/// let cell = Storyboard::GAP + 100;
/// sheet.width().xpect_eq(Storyboard::GAP + 2 * cell);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Storyboard {
	/// The instants shown, in order.
	times: Vec<Duration>,
	/// How many stills a row holds.
	columns: u32,
}

impl Storyboard {
	/// How many stills a row holds by default.
	pub const COLUMNS: u32 = 4;
	/// The width one still is drawn at by default.
	pub const WIDTH: u32 = 480;
	/// The pixels around and between stills.
	pub const GAP: u32 = 16;
	/// The height of a label's digits in pixels.
	const LABEL: u32 = 16;

	/// A sheet of the stills at `times`, sorted, in rows of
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

	/// This in rows of `columns`, at least one.
	pub fn with_columns(mut self, columns: u32) -> Self {
		self.columns = columns.max(1);
		self
	}

	/// The instants shown.
	pub fn times(&self) -> &[Duration] { &self.times }

	/// The sheet of `stills` at each time.
	///
	/// # Errors
	/// Errors where it shows no time, or as [`StillRenderer::still`] does.
	pub fn render(
		&self,
		world: &mut World,
		stills: &StillRenderer,
	) -> Result<Raster> {
		if self.times.is_empty() {
			bevybail!("a storyboard shows at least one time");
		}
		let frames = self
			.times
			.iter()
			.map(|time| stills.still(world, *time))
			.collect::<Result<Vec<_>>>()?;
		let cell = frames.iter().fold(UVec2::ZERO, |cell, frame| {
			cell.max(UVec2::new(frame.width(), frame.height()))
		});
		let columns = self.columns.min(frames.len() as u32);
		let rows = (frames.len() as u32).div_ceil(columns);
		let pitch = cell
			+ UVec2::new(Self::GAP, Self::GAP + Self::LABEL + Self::GAP / 2);
		let size = UVec2::new(Self::GAP, Self::GAP)
			+ pitch * UVec2::new(columns, rows);
		let (background, ink) = Self::colors(world, stills);

		let mut sheet = Raster::new(size)?;
		sheet.fill(background);
		let mut labels = String::new();
		for (index, (time, frame)) in self.times.iter().zip(&frames).enumerate()
		{
			let index = index as u32;
			let corner = UVec2::new(Self::GAP, Self::GAP)
				+ pitch * UVec2::new(index % columns, index / columns);
			sheet.draw(frame, corner.as_ivec2());
			TimeLabel::write(
				&mut labels,
				*time,
				Vec2::new(
					corner.x as f32,
					(corner.y + cell.y + Self::GAP / 2) as f32,
				),
				Self::LABEL as f32,
			);
		}
		let labels = format!(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="{0}" height="{1}" viewBox="0 0 {0} {1}"><path d="{labels}" fill="none" stroke="{2}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
			size.x,
			size.y,
			ink.to_srgba().to_hex()
		);
		let labels = SvgRasterizer::default()
			.parse(&labels)?
			.render(RasterFrame::Scale(1.))?;
		sheet.draw(&labels, IVec2::ZERO);
		sheet.xok()
	}

	/// The sheet's background and its labels' ink, from the tones in the
	/// picture's scope in its scheme, else black on white.
	fn colors(world: &mut World, stills: &StillRenderer) -> (Color, Color) {
		let scheme = stills.scheme().unwrap_or(ColorScheme::Light);
		let view = stills.view();
		world
			.with_state::<AncestorQuery<&ThemeTones>, _>(|tones| {
				let tones = tones.get(view).ok()?;
				(
					tones.resolve(scheme, colors::Background).ok()?,
					tones.resolve(scheme, colors::OnSurfaceVariant).ok()?,
				)
					.xsome()
			})
			.unwrap_or((Color::WHITE, Color::BLACK))
	}
}

/// A time written as unit suffixed seconds, ie `1.2s`, in stroked
/// segments.
struct TimeLabel;

impl TimeLabel {
	/// The text of `time`, its seconds to the millisecond, trailing zeros
	/// dropped.
	fn text(time: Duration) -> String {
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

	/// The segments of `time`'s text as path data, its top left at
	/// `corner`, `height` pixels tall.
	fn write(path: &mut String, time: Duration, corner: Vec2, height: f32) {
		// a glyph is drawn on a grid 4 wide and 8 tall
		let unit = height / 8.;
		let mut pen = corner.x;
		for glyph in Self::text(time).chars() {
			for (from, to) in Self::strokes(glyph) {
				let at = |point: Vec2| Vec2::new(pen, corner.y) + point * unit;
				let (from, to) = (at(from), at(to));
				let _ =
					write!(path, "M{} {}L{} {}", from.x, from.y, to.x, to.y);
			}
			pen += Self::advance(glyph) * unit;
		}
	}

	/// How far the pen moves past `glyph`, in grid units.
	fn advance(glyph: char) -> f32 {
		match glyph {
			'.' => 2.,
			_ => 5.5,
		}
	}

	/// The strokes of `glyph` on its grid, seven segments for a digit.
	fn strokes(glyph: char) -> Vec<(Vec2, Vec2)> {
		let (left, right, top, middle, bottom) = (0.5, 3.5, 0.5, 4., 7.5);
		let segment = |name: char| match name {
			'a' => (Vec2::new(left, top), Vec2::new(right, top)),
			'b' => (Vec2::new(right, top), Vec2::new(right, middle)),
			'c' => (Vec2::new(right, middle), Vec2::new(right, bottom)),
			'd' => (Vec2::new(left, bottom), Vec2::new(right, bottom)),
			'e' => (Vec2::new(left, middle), Vec2::new(left, bottom)),
			'f' => (Vec2::new(left, top), Vec2::new(left, middle)),
			_ => (Vec2::new(left, middle), Vec2::new(right, middle)),
		};
		let segments = match glyph {
			'0' => "abcdef",
			'1' => "bc",
			'2' => "abged",
			'3' => "abgcd",
			'4' => "fgbc",
			'5' => "afgcd",
			'6' => "afgedc",
			'7' => "abc",
			'8' => "abcdefg",
			'9' => "abcdfg",
			'.' => {
				return vec![(
					Vec2::new(0.75, bottom),
					Vec2::new(0.75, bottom),
				)];
			}
			// a short `s`, its top at the middle
			's' => {
				let quarter = (middle + bottom) / 2.;
				return [
					(right, middle, left, middle),
					(left, middle, left, quarter),
					(left, quarter, right, quarter),
					(right, quarter, right, bottom),
					(right, bottom, left, bottom),
				]
				.map(|(x0, y0, x1, y1)| (Vec2::new(x0, y0), Vec2::new(x1, y1)))
				.to_vec();
			}
			_ => "",
		};
		segments.chars().map(segment).collect()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn writes_a_time_as_seconds() {
		TimeLabel::text(Duration::ZERO).xpect_eq("0s");
		TimeLabel::text(Duration::from_millis(1200)).xpect_eq("1.2s");
		TimeLabel::text(Duration::from_millis(2650)).xpect_eq("2.65s");
		TimeLabel::text(Duration::from_millis(250)).xpect_eq("0.25s");
	}
}
