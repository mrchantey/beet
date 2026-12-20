//! [`Raster`], a picture's pixels, and [`Agreement`], how far two sit apart.
use beet_core::prelude::*;
use resvg::tiny_skia;

/// A picture's pixels, drawn by [`SvgPicture::render`](super::SvgPicture::render)
/// or read from a png or a decoder's rgba, compared by the metrics of
/// [`Agreement`] and kept as a png snapshot compared pixel for pixel.
#[derive(Clone, PartialEq)]
pub struct Raster(tiny_skia::Pixmap);

/// How far two pictures of one scene sit apart, each channel 0 to 255.
/// Two renderers drawing one picture right stay under the first two
/// metrics ([`Self::agrees_as_shapes`]): renderers differ along edges,
/// where one right pixel may differ by 90, so neither a largest difference
/// nor a share of changed pixels can be the test. Compare at 1080 square
/// with strokes 2px or wider, since `resvg` draws a hairline differently.
/// A picture and its lossy encode stay under the third
/// ([`Self::agrees_as_encoded`]), since the encode moves every edge a
/// little.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Agreement {
	/// How far a pixel lies outside the range the other picture takes over
	/// the 3x3 around it, the larger of both ways, then the largest mean
	/// over any 5x5: blind below about 1.5px, it catches a fill off by 8.
	pub unexplained: f32,
	/// The largest absolute mean of the signed difference over any 5x5:
	/// blind to a fill off by less than about 20, it catches half a pixel,
	/// and is the one metric for text, compared as outlines.
	pub smeared: f32,
	/// The mean absolute difference of every channel over the whole
	/// picture: blind to any one edge, it catches a picture that moved.
	pub mean: f32,
}

impl core::fmt::Debug for Raster {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "Raster({}x{})", self.width(), self.height())
	}
}

impl Raster {
	/// `size` of nothing, transparent.
	///
	/// # Errors
	/// Errors where a side is zero.
	pub fn new(size: UVec2) -> Result<Self> {
		tiny_skia::Pixmap::new(size.x, size.y)
			.map(Self)
			.ok_or_else(|| bevyhow!("no {}x{} raster", size.x, size.y))
	}

	pub(super) fn from_pixmap(pixmap: tiny_skia::Pixmap) -> Self {
		Self(pixmap)
	}

	/// The straight alpha rgba `bytes` of a `size` picture, row by row, as
	/// an image or a decoder holds them.
	///
	/// # Errors
	/// Errors where a side is zero or `bytes` hold another size.
	pub fn from_rgba(size: UVec2, bytes: &[u8]) -> Result<Self> {
		let expected = size.x as usize * size.y as usize * 4;
		if bytes.len() != expected {
			bevybail!(
				"{} bytes are no {}x{} rgba raster, which holds {expected}",
				bytes.len(),
				size.x,
				size.y
			);
		}
		let mut raster = Self::new(size)?;
		for (pixel, rgba) in
			raster.0.pixels_mut().iter_mut().zip(bytes.chunks_exact(4))
		{
			*pixel = tiny_skia::ColorU8::from_rgba(
				rgba[0], rgba[1], rgba[2], rgba[3],
			)
			.premultiply();
		}
		raster.xok()
	}

	/// The png in `bytes`.
	///
	/// # Errors
	/// Errors where `bytes` are no png.
	pub fn from_png(bytes: &[u8]) -> Result<Self> {
		Self(tiny_skia::Pixmap::decode_png(bytes)?).xok()
	}

	/// This as png bytes.
	///
	/// # Errors
	/// Errors where the encoder fails.
	pub fn to_png(&self) -> Result<Vec<u8>> { self.0.encode_png()?.xok() }

	/// Its width in pixels.
	pub fn width(&self) -> u32 { self.0.width() }

	/// Its height in pixels.
	pub fn height(&self) -> u32 { self.0.height() }

	/// The straight alpha rgba of the pixel at `x`, `y`.
	///
	/// # Panics
	/// Panics where it lies outside.
	pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
		let color = self.0.pixel(x, y).expect("within the raster").demultiply();
		[color.red(), color.green(), color.blue(), color.alpha()]
	}

	/// Every pixel's straight alpha rgba, row by row, as an image holds it.
	pub fn to_rgba(&self) -> Vec<u8> {
		self.0
			.pixels()
			.iter()
			.flat_map(|pixel| {
				let color = pixel.demultiply();
				[color.red(), color.green(), color.blue(), color.alpha()]
			})
			.collect()
	}

	/// This drawn over `background`.
	pub fn over(&self, background: Color) -> Self {
		let mut under = self.clone();
		under.0.fill(Self::skia_color(background));
		under.draw(self, IVec2::ZERO);
		under
	}

	/// `other` drawn over this with its top left at `offset`.
	pub fn draw(&mut self, other: &Raster, offset: IVec2) -> &mut Self {
		self.0.draw_pixmap(
			offset.x,
			offset.y,
			other.0.as_ref(),
			&tiny_skia::PixmapPaint::default(),
			tiny_skia::Transform::identity(),
			None,
		);
		self
	}

	/// This filled with `color`.
	pub fn fill(&mut self, color: Color) -> &mut Self {
		self.0.fill(Self::skia_color(color));
		self
	}

	fn skia_color(color: Color) -> tiny_skia::Color {
		let color = color.to_srgba();
		tiny_skia::Color::from_rgba(
			color.red.clamp(0., 1.),
			color.green.clamp(0., 1.),
			color.blue.clamp(0., 1.),
			color.alpha.clamp(0., 1.),
		)
		.unwrap_or(tiny_skia::Color::TRANSPARENT)
	}

	/// How far this and `other` sit apart, both drawn over white.
	///
	/// # Errors
	/// Errors where the two differ in size.
	pub fn agreement(&self, other: &Raster) -> Result<Agreement> {
		if (self.width(), self.height()) != (other.width(), other.height()) {
			bevybail!(
				"a {}x{} raster is compared with a {}x{} one",
				self.width(),
				self.height(),
				other.width(),
				other.height()
			);
		}
		let (left, right) =
			(Channels::on_white(self), Channels::on_white(other));
		Agreement {
			unexplained: left
				.reach(&right)
				.zip_max(&right.reach(&left))
				.window_mean_max(5, f32::max),
			smeared: left
				.minus(&right)
				.window_mean_max(5, |max, mean| max.max(mean.abs())),
			mean: left.minus(&right).mean_abs(),
		}
		.xok()
	}
}

/// Compared by its pixels, so a new png encoder writing the same picture
/// otherwise still matches.
#[cfg(feature = "testing")]
impl FileSnapshot for Raster {
	const EXTENSION: &'static str = "png";

	fn to_snapshot(&self) -> Result<Vec<u8>> { self.to_png() }

	fn matches_snapshot(&self, saved: &[u8]) -> Result<bool> {
		let saved = Self::from_png(saved)?;
		((saved.width(), saved.height()) == (self.width(), self.height())
			&& saved.to_rgba() == self.to_rgba())
		.xok()
	}
}

impl Agreement {
	/// The most [`Self::unexplained`] two right pictures of shapes reach,
	/// the worst over 754 such pairs being 2.64.
	pub const UNEXPLAINED: f32 = 5.;
	/// The most [`Self::smeared`] two right pictures reach, the worst over
	/// outlined text being 15.6 and over shapes 20.8.
	pub const SMEARED: f32 = 24.;
	/// The most [`Self::mean`] a picture and its H.264 encode reach, the
	/// splash at 540 square reaching 2.03.
	pub const ENCODED_MEAN: f32 = 3.;

	/// Whether two pictures of shapes agree, by both edge metrics, since
	/// each misses what the other catches.
	pub fn agrees_as_shapes(&self) -> bool {
		self.unexplained < Self::UNEXPLAINED && self.smeared < Self::SMEARED
	}

	/// Whether a picture and its lossy encode agree, by [`Self::mean`].
	pub fn agrees_as_encoded(&self) -> bool { self.mean < Self::ENCODED_MEAN }
}

/// Asserting two pictures of one scene agree.
#[cfg(any(test, feature = "testing"))]
#[extend::ext(name=MatcherRaster)]
pub impl Raster {
	/// Asserts this and `other` agree as two pictures of shapes do, by both
	/// metrics, since each misses what the other catches.
	///
	/// # Panics
	/// Panics where they differ in size or either metric reaches its limit.
	#[track_caller]
	fn xpect_agrees_with(&self, other: &Raster) -> &Self {
		let agreement = self.agreement(other).unwrap();
		if !agreement.agrees_as_shapes() {
			panic_ext::panic_expected_received_display_debug(
				&format!(
					"unexplained under {} and smeared under {}",
					Agreement::UNEXPLAINED,
					Agreement::SMEARED
				),
				&agreement,
			);
		}
		self
	}

	/// Asserts this and `other` agree as two pictures of outlined text do,
	/// by [`Agreement::smeared`] alone, since text drawn by two renderers
	/// is laid out a little apart.
	///
	/// # Panics
	/// Panics where they differ in size or the metric reaches its limit.
	#[track_caller]
	fn xpect_smears_within(&self, other: &Raster) -> &Self {
		let agreement = self.agreement(other).unwrap();
		if agreement.smeared >= Agreement::SMEARED {
			panic_ext::panic_expected_received_display_debug(
				&format!("smeared under {}", Agreement::SMEARED),
				&agreement,
			);
		}
		self
	}
}

/// A picture's three color channels as numbers, row by row.
struct Channels {
	width: usize,
	height: usize,
	/// Each pixel's red, green and blue.
	values: Vec<[f32; 3]>,
}

impl Channels {
	/// `raster` drawn over white.
	fn on_white(raster: &Raster) -> Self {
		let values = raster
			.over(Color::WHITE)
			.to_rgba()
			.chunks_exact(4)
			.map(|pixel| [pixel[0] as f32, pixel[1] as f32, pixel[2] as f32])
			.collect();
		Self {
			width: raster.width() as usize,
			height: raster.height() as usize,
			values,
		}
	}

	fn map(&self, func: impl Fn(usize, usize, usize) -> f32) -> Self {
		let values = (0..self.height)
			.flat_map(|y| (0..self.width).map(move |x| (x, y)))
			.map(|(x, y)| [0, 1, 2].map(|channel| func(x, y, channel)))
			.collect();
		Self {
			width: self.width,
			height: self.height,
			values,
		}
	}

	fn at(&self, x: usize, y: usize, channel: usize) -> f32 {
		self.values[y * self.width + x][channel]
	}

	/// The least and most of `channel` over the 3x3 around `x`, `y`, an
	/// edge pixel repeating past the edge.
	fn range(&self, x: usize, y: usize, channel: usize) -> (f32, f32) {
		let near = |center: usize, len: usize| {
			center.saturating_sub(1)..=(center + 1).min(len - 1)
		};
		near(y, self.height)
			.flat_map(|y| near(x, self.width).map(move |x| (x, y)))
			.map(|(x, y)| self.at(x, y, channel))
			.fold((f32::MAX, f32::MIN), |(least, most), value| {
				(least.min(value), most.max(value))
			})
	}

	/// How far each of this pixel's channels lies outside the range
	/// `other` takes around it.
	fn reach(&self, other: &Self) -> Self {
		self.map(|x, y, channel| {
			let (least, most) = other.range(x, y, channel);
			let value = self.at(x, y, channel);
			(value - most).max(least - value).max(0.)
		})
	}

	fn zip_max(&self, other: &Self) -> Self {
		self.map(|x, y, channel| {
			self.at(x, y, channel).max(other.at(x, y, channel))
		})
	}

	fn minus(&self, other: &Self) -> Self {
		self.map(|x, y, channel| {
			self.at(x, y, channel) - other.at(x, y, channel)
		})
	}

	/// The mean absolute value of every channel of every pixel.
	fn mean_abs(&self) -> f32 {
		let sum = self
			.values
			.iter()
			.flatten()
			.map(|value| value.abs() as f64)
			.sum::<f64>();
		(sum / (self.values.len() * 3).max(1) as f64) as f32
	}

	/// The mean of each channel over every `side` square window within the
	/// picture, folded by `fold` from zero, through a summed area table.
	fn window_mean_max(
		&self,
		side: usize,
		fold: impl Fn(f32, f32) -> f32,
	) -> f32 {
		if self.width < side || self.height < side {
			return 0.;
		}
		let stride = self.width + 1;
		let mut most = 0f32;
		for channel in 0..3 {
			let mut sums = vec![0f64; stride * (self.height + 1)];
			for y in 0..self.height {
				for x in 0..self.width {
					sums[(y + 1) * stride + x + 1] = self.at(x, y, channel)
						as f64 + sums
						[y * stride + x + 1]
						+ sums[(y + 1) * stride + x]
						- sums[y * stride + x];
				}
			}
			let area = (side * side) as f64;
			for y in side..=self.height {
				for x in side..=self.width {
					let sum = sums[y * stride + x]
						- sums[(y - side) * stride + x]
						- sums[y * stride + x - side]
						+ sums[(y - side) * stride + x - side];
					most = fold(most, (sum / area) as f32);
				}
			}
		}
		most
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A 60 square of white holding a 20 square of `fill` at `x`, `y`.
	fn square(x: f32, y: f32, fill: &str) -> Raster {
		SvgRasterizer::default()
			.parse(&format!(
				r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 60"><rect x="{x}" y="{y}" width="20" height="20" fill="{fill}"/></svg>"#
			))
			.unwrap()
			.render(RasterFit::Scale(1.))
			.unwrap()
	}

	#[beet_core::test]
	fn agrees_with_itself() {
		let raster = square(20., 20., "#006C4F");
		raster.agreement(&raster).unwrap().xpect_eq(Agreement {
			unexplained: 0.,
			smeared: 0.,
			mean: 0.,
		});
		raster.xpect_agrees_with(&raster);
	}

	/// Each metric catches what its limit is set for: a move of 2px by both,
	/// a fill off by 8 by the first alone.
	#[beet_core::test]
	fn catches_a_move_and_a_fill() {
		let right = square(20., 20., "#006C4F");
		let moved = right.agreement(&square(22., 20., "#006C4F")).unwrap();
		moved.unexplained.xpect_greater_than(Agreement::UNEXPLAINED);
		moved.smeared.xpect_greater_than(Agreement::SMEARED);
		let off = right.agreement(&square(20., 20., "#00744F")).unwrap();
		off.unexplained.xpect_greater_than(Agreement::UNEXPLAINED);
		off.smeared.xpect_less_than(Agreement::SMEARED);
		// half a pixel is an edge two renderers may draw apart
		right
			.agreement(&square(20.5, 20., "#006C4F"))
			.unwrap()
			.unexplained
			.xpect_less_than(Agreement::UNEXPLAINED);
	}

	/// The mean forgives an edge an encode moves, never a picture that moved.
	#[beet_core::test]
	fn the_mean_holds_an_encode_to_its_picture() {
		let right = square(20., 20., "#006C4F");
		right
			.agreement(&square(20.5, 20., "#006C4F"))
			.unwrap()
			.agrees_as_encoded()
			.xpect_true();
		right
			.agreement(&square(30., 20., "#006C4F"))
			.unwrap()
			.agrees_as_encoded()
			.xpect_false();
	}

	#[beet_core::test]
	fn reads_back_its_rgba() {
		let raster = square(10., 30., "red");
		let size = UVec2::new(raster.width(), raster.height());
		Raster::from_rgba(size, &raster.to_rgba())
			.unwrap()
			.xpect_eq(raster.clone());
		Raster::from_rgba(size, &[0; 4]).xpect_err();
	}

	#[beet_core::test]
	fn reads_back_its_png() {
		let raster = square(10., 30., "red");
		Raster::from_png(&raster.to_png().unwrap())
			.unwrap()
			.to_rgba()
			.xpect_eq(raster.to_rgba());
	}
}
