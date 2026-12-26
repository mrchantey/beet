use super::*;
use crate::prelude::*;
use crate::render::AUTO_GROW_VIEWPORT_HEIGHT;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::UVec2;

/// A surface of pixels, a screen's frame or a picture rendered to a file: its
/// tree is laid out in pixels ([`SurfaceMetrics::pixel`]), its text set in a
/// bitmap face, and each frame listed as the primitives it paints
/// ([`Self::display_list`]), the rectangles it changed left as [`Self::damage`].
///
/// The list is painted into [`Self::bytes`] in the surface's [`PixelFormat`],
/// unless what shows the surface paints the list itself, ie a gpu
/// ([`Self::set_rastered`]).
#[derive(Component)]
#[require(
	MediaViewport,
	Medium = Medium::Pixels,
	SurfaceMetrics = SurfaceMetrics::pixel(PixelBuffer::REM_PX),
	TextMeasure = TextMeasure::Bitmap(BitmapFace::Fixed10x20)
)]
pub struct PixelBuffer {
	size: UVec2,
	format: PixelFormat,
	/// The color beneath every box, a page's paper.
	paper: Rgba8,
	/// The color of text and borders that set none.
	ink: Rgba8,
	bytes: Vec<u8>,
	/// Whether each frame's list is painted into the bytes.
	is_rastered: bool,
	/// The rectangles that changed since the damage was last taken.
	damage: Vec<IRect>,
	/// The last frame's list, compared with the next to find its damage.
	painted: Option<DisplayList>,
}

impl PixelBuffer {
	/// The css px a rem is worth.
	pub const REM_PX: f32 = 16.;

	/// The metrics of a surface on a screen of `scale` device pixels to the
	/// css px, inserted beside it where that is not one.
	pub fn metrics(scale: f32) -> SurfaceMetrics {
		SurfaceMetrics::pixel(Self::REM_PX).with_scale(scale)
	}

	/// A `size` surface in `format`, black text on white paper as a page
	/// starts, painted whole by its first frame.
	pub fn new(size: UVec2, format: PixelFormat) -> Self {
		Self {
			size,
			format,
			paper: Rgba8::WHITE,
			ink: Rgba8::BLACK,
			bytes: vec![0; format.len(size)],
			is_rastered: true,
			damage: Vec::new(),
			painted: None,
		}
	}

	/// A surface `width` wide and unbounded in height, which lays out its
	/// tree but paints nothing until [resized](Self::resize) to the height
	/// it measured, as a picture of a whole page is drawn.
	pub fn unbounded(width: u32, format: PixelFormat) -> Self {
		Self {
			size: UVec2::new(width, AUTO_GROW_VIEWPORT_HEIGHT),
			format,
			paper: Rgba8::WHITE,
			ink: Rgba8::BLACK,
			bytes: Vec::new(),
			is_rastered: true,
			damage: Vec::new(),
			painted: None,
		}
	}

	/// Whether this surface is still [unbounded](Self::unbounded), so it
	/// paints nothing.
	pub fn is_unbounded(&self) -> bool {
		self.size.y >= AUTO_GROW_VIEWPORT_HEIGHT
	}

	/// Whether the next frame paints this surface whole.
	pub(crate) fn is_unpainted(&self) -> bool {
		self.painted.is_none() && !self.is_unbounded()
	}

	/// The color beneath every box.
	pub fn with_paper(mut self, color: Color) -> Self {
		self.paper = Rgba8::from(color);
		self.painted = None;
		self
	}

	/// The color of text and borders that set none.
	pub fn with_ink(mut self, color: Color) -> Self {
		self.ink = Rgba8::from(color);
		self.painted = None;
		self
	}

	/// The extent in pixels.
	pub fn size(&self) -> UVec2 { self.size }

	/// The layout of each pixel in [`Self::bytes`].
	pub fn format(&self) -> PixelFormat { self.format }

	/// The color beneath every box.
	pub fn paper(&self) -> Rgba8 { self.paper }

	/// The color of text and borders that set none.
	pub fn ink(&self) -> Rgba8 { self.ink }

	/// Whether each frame is painted into [`Self::bytes`], and not only
	/// listed.
	pub fn is_rastered(&self) -> bool { self.is_rastered }

	/// Paint each frame into [`Self::bytes`], or only list it for what shows
	/// the surface to paint, which leaves no bytes. A change is painted whole
	/// by the next frame.
	pub fn set_rastered(&mut self, is_rastered: bool) {
		if is_rastered != self.is_rastered {
			self.is_rastered = is_rastered;
			self.restart();
		}
	}

	/// The frame, row by row in [`Self::format`], ready for a screen, and empty
	/// where it is not [rastered](Self::is_rastered).
	pub fn bytes(&self) -> &[u8] { &self.bytes }

	/// Resize to `size`, painted whole by the next frame.
	pub fn resize(&mut self, size: UVec2) {
		if size == self.size {
			return;
		}
		self.size = size;
		self.restart();
	}

	/// Forget what was painted, so the next frame paints it whole.
	fn restart(&mut self) {
		self.bytes = match self.is_rastered && !self.is_unbounded() {
			true => vec![0; self.format.len(self.size)],
			false => Vec::new(),
		};
		self.damage.clear();
		self.painted = None;
	}

	/// The color at `pos`, `None` outside the surface or where it is not
	/// [rastered](Self::is_rastered).
	pub fn rgb(&self, pos: UVec2) -> Option<[u8; 3]> {
		if pos.cmpge(self.size).any() {
			return None;
		}
		let index = self.format.index(self.size, pos);
		self.bytes
			.get(index..)
			.filter(|bytes| !bytes.is_empty())
			.map(|bytes| self.format.read(bytes))
	}

	/// The frame as straight rgba, row by row, as an image encoder takes it,
	/// painted from its list here where the surface is not
	/// [rastered](Self::is_rastered).
	pub fn to_rgba(&self) -> Vec<u8> {
		if !self.is_rastered {
			let mut raster = Self::new(self.size, PixelFormat::Rgb888);
			raster.paper = self.paper;
			if let Some(list) = &self.painted {
				raster.paint(list.clone(), &mut default(), None);
			}
			return raster.to_rgba();
		}
		let mut rgba =
			Vec::with_capacity((self.size.x * self.size.y * 4) as usize);
		for pixel in self.bytes.chunks_exact(self.format.bytes_per_pixel()) {
			let [red, green, blue] = self.format.read(pixel);
			rgba.extend_from_slice(&[red, green, blue, 255]);
		}
		rgba
	}

	/// The rectangles that changed since the damage was last taken.
	pub fn damage(&self) -> &[IRect] { &self.damage }

	/// Takes the rectangles that changed since the damage was last taken, the
	/// regions a screen is sent.
	pub fn take_damage(&mut self) -> Vec<IRect> {
		core::mem::take(&mut self.damage)
	}

	/// Every primitive of the last frame, `None` before the first, whether or
	/// not it was [rastered](Self::is_rastered).
	pub fn display_list(&self) -> Option<&DisplayList> { self.painted.as_ref() }

	/// Paint `list`, repainting only what differs from the last list painted,
	/// or everything on the first paint, or where nothing is
	/// [rastered](Self::is_rastered) leaving only the damage.
	pub(crate) fn paint(
		&mut self,
		list: DisplayList,
		scratch: &mut PaintScratch,
		costs: Option<&SurfaceCosts>,
	) {
		if self.is_unbounded() {
			return;
		}
		let surface = IRect::from_corners(IVec2::ZERO, self.size.as_ivec2());
		let start = Instant::now();
		let damage = match &self.painted {
			Some(painted) => list.damage(painted, surface),
			None => vec![surface],
		};
		let damaged = start.elapsed();
		let start = Instant::now();
		if self.is_rastered {
			let mut canvas =
				Canvas::new(&mut self.bytes, self.size, self.format);
			for &region in &damage {
				canvas.clear(region, self.paper);
				for paint in list.paints() {
					canvas.draw(paint, region, scratch);
				}
			}
		}
		if let Some(costs) = costs {
			costs.add(|costs| {
				costs.damage += damaged;
				costs.raster += start.elapsed();
				costs.regions += damage.len();
			});
		}
		self.damage.extend(damage);
		self.painted = Some(list);
	}
}

/// How a surface lays out each pixel in its bytes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
pub enum PixelFormat {
	/// Five bits of red, six of green and five of blue in two bytes, most
	/// significant first, as a screen's controller takes them over its bus.
	#[default]
	Rgb565,
	/// A byte each of red, green and blue.
	Rgb888,
	/// A byte each of blue, green and red, then one opaque: what a Linux
	/// screen scans out as `XRGB8888`, its name reading a little endian word,
	/// and what a window's texture takes as `Bgra8UnormSrgb`, both unchanged.
	Bgra8888,
}

impl PixelFormat {
	/// The bytes a pixel takes.
	pub const fn bytes_per_pixel(&self) -> usize {
		match self {
			Self::Rgb565 => 2,
			Self::Rgb888 => 3,
			Self::Bgra8888 => 4,
		}
	}

	/// The bytes a `size` frame takes.
	pub fn len(&self, size: UVec2) -> usize {
		(size.x * size.y) as usize * self.bytes_per_pixel()
	}

	/// The index of the pixel at `pos` in a `size` frame.
	pub fn index(&self, size: UVec2, pos: UVec2) -> usize {
		(pos.y * size.x + pos.x) as usize * self.bytes_per_pixel()
	}

	/// The color of the pixel `bytes` begins with.
	pub fn read(&self, bytes: &[u8]) -> [u8; 3] {
		match self {
			Self::Rgb565 => {
				let packed = u16::from_be_bytes([bytes[0], bytes[1]]);
				let red = (packed >> 11) as u8 & 0x1f;
				let green = (packed >> 5) as u8 & 0x3f;
				let blue = packed as u8 & 0x1f;
				// widen each channel so full intensity reads 255
				[
					red << 3 | red >> 2,
					green << 2 | green >> 4,
					blue << 3 | blue >> 2,
				]
			}
			Self::Rgb888 => [bytes[0], bytes[1], bytes[2]],
			Self::Bgra8888 => [bytes[2], bytes[1], bytes[0]],
		}
	}

	/// Write `rgb` to the pixel `bytes` begins with.
	pub fn write(&self, bytes: &mut [u8], [red, green, blue]: [u8; 3]) {
		match self {
			Self::Rgb565 => {
				let packed = (red as u16 >> 3) << 11
					| (green as u16 >> 2) << 5
					| blue as u16 >> 3;
				bytes[..2].copy_from_slice(&packed.to_be_bytes());
			}
			Self::Rgb888 => bytes[..3].copy_from_slice(&[red, green, blue]),
			Self::Bgra8888 => {
				bytes[..4].copy_from_slice(&[blue, green, red, 255])
			}
		}
	}
}

/// A straight alpha srgb color, a byte a channel, as a surface composites
/// it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
pub struct Rgba8(pub [u8; 4]);

impl Rgba8 {
	/// Opaque black.
	pub const BLACK: Self = Self([0, 0, 0, 255]);
	/// Opaque white.
	pub const WHITE: Self = Self([255, 255, 255, 255]);

	/// The opacity, 0 to 255.
	pub fn alpha(&self) -> u8 { self.0[3] }

	/// This color with its opacity scaled by `opacity`, 0 to 1.
	pub fn fade(self, opacity: f32) -> Self {
		let [red, green, blue, alpha] = self.0;
		let alpha = ops::round(alpha as f32 * opacity.clamp(0., 1.)) as u8;
		Self([red, green, blue, alpha])
	}
}

impl From<Rgba8> for Color {
	fn from(Rgba8([red, green, blue, alpha]): Rgba8) -> Self {
		Color::srgba_u8(red, green, blue, alpha)
	}
}

impl From<Color> for Rgba8 {
	fn from(color: Color) -> Self {
		let srgba = color.to_srgba();
		let byte =
			|channel: f32| ops::round(channel.clamp(0., 1.) * 255.) as u8;
		Self([
			byte(srgba.red),
			byte(srgba.green),
			byte(srgba.blue),
			byte(srgba.alpha),
		])
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn rgb565_round_trips_full_and_zero() {
		let format = PixelFormat::Rgb565;
		let mut bytes = [0; 2];
		format.write(&mut bytes, [255, 255, 255]);
		format.read(&bytes).xpect_eq([255, 255, 255]);
		format.write(&mut bytes, [255, 0, 0]);
		bytes.xpect_eq([0xf8, 0x00]);
		format.read(&bytes).xpect_eq([255, 0, 0]);
	}

	/// The word a screen scans out is opaque red as `XRGB8888` names it.
	#[beet_core::test]
	fn bgra8888_is_a_little_endian_xrgb_word() {
		let format = PixelFormat::Bgra8888;
		let mut bytes = [0; 4];
		format.write(&mut bytes, [255, 1, 2]);
		u32::from_le_bytes(bytes).xpect_eq(0xff_ff_01_02);
		format.read(&bytes).xpect_eq([255, 1, 2]);
	}
}
