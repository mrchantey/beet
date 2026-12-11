//! [`VideoFrame`], one picture from a camera, the [`VideoFormat`] it
//! carries, and the still a consumer asks for ([`StillOptions`]).
use crate::prelude::*;

/// One picture from a camera: its pixels, their [`VideoFormat`], and the
/// instant it was captured.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoFrame {
	/// The size and pixel layout of [`Self::data`].
	pub format: VideoFormat,
	/// The pixels, row major from the top left, or the encoded picture where
	/// [`PixelFormat::Jpeg`].
	pub data: Vec<u8>,
	/// When it was captured.
	pub captured: Instant,
}

/// A frame's size and how its pixels are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VideoFormat {
	/// Pixels across.
	pub width: u32,
	/// Pixels down.
	pub height: u32,
	/// How the pixels are laid out.
	pub pixel: PixelFormat,
}

/// How a frame's pixels are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelFormat {
	/// Three bytes a pixel, red, green and blue.
	Rgb8,
	/// Four bytes a pixel, red, green, blue and alpha.
	Rgba8,
	/// An encoded jpeg, as a camera offering `MJPG` captures it.
	Jpeg,
}

/// How a still is taken from a frame ([`VideoInput::still`]): the longest
/// edge it may have, and the jpeg quality any encode uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StillOptions {
	/// The longest edge in pixels, a larger frame scaled down to fit; `None`
	/// keeps the frame's size.
	pub max_edge: Option<u32>,
	/// The jpeg quality, `1..=100`, where the still is encoded here.
	pub quality: u8,
}

impl Default for StillOptions {
	fn default() -> Self {
		Self {
			max_edge: None,
			quality: 80,
		}
	}
}

impl StillOptions {
	/// These options with the longest edge bounded to `max_edge`.
	pub fn with_max_edge(mut self, max_edge: u32) -> Self {
		self.max_edge = Some(max_edge);
		self
	}

	/// The size a `width` by `height` frame is taken at: bounded to
	/// [`Self::max_edge`] keeping its aspect, never scaled up.
	pub fn fit(&self, width: u32, height: u32) -> (u32, u32) {
		let Some(max_edge) = self.max_edge else {
			return (width, height);
		};
		let longest = width.max(height);
		if longest <= max_edge || longest == 0 {
			return (width, height);
		}
		// rounded to the nearest pixel, without std's `round`
		let scale = |edge: u32| {
			((edge as u64 * max_edge as u64 + longest as u64 / 2)
				/ longest as u64)
				.max(1) as u32
		};
		(scale(width), scale(height))
	}
}

impl PixelFormat {
	/// Bytes a pixel, `None` for an encoded format.
	pub fn bytes_per_pixel(&self) -> Option<usize> {
		match self {
			Self::Rgb8 => Some(3),
			Self::Rgba8 => Some(4),
			Self::Jpeg => None,
		}
	}
}

impl VideoFrame {
	/// A frame of `data` in `format`, captured at `captured`.
	///
	/// ## Errors
	///
	/// Errors when raw pixels do not fill the format exactly.
	pub fn new(
		format: VideoFormat,
		data: Vec<u8>,
		captured: Instant,
	) -> Result<Self> {
		if let Some(bytes) = format.pixel.bytes_per_pixel() {
			let expected =
				format.width as usize * format.height as usize * bytes;
			if data.len() != expected {
				bevybail!(
					"a {}x{} {:?} frame holds {expected} bytes, not {}",
					format.width,
					format.height,
					format.pixel,
					data.len()
				);
			}
		}
		Self {
			format,
			data,
			captured,
		}
		.xok()
	}

	/// A frame of an encoded jpeg, its size read from its header.
	///
	/// ## Errors
	///
	/// Errors when `data` is not a jpeg with a frame header.
	pub fn from_jpeg(data: Vec<u8>, captured: Instant) -> Result<Self> {
		let (width, height) = jpeg_size(&data)?;
		Self {
			format: VideoFormat {
				width,
				height,
				pixel: PixelFormat::Jpeg,
			},
			data,
			captured,
		}
		.xok()
	}

	/// A frame of one `color`, ie a test pattern.
	pub fn solid(width: u32, height: u32, color: [u8; 3]) -> Self {
		let data = core::iter::repeat_n(color, (width * height) as usize)
			.flatten()
			.collect();
		Self {
			format: VideoFormat {
				width,
				height,
				pixel: PixelFormat::Rgb8,
			},
			data,
			captured: Instant::now(),
		}
	}

	/// This frame as a jpeg still: a jpeg within `options`' bounds answers
	/// its own bytes, anything else is scaled and encoded (`jpeg`).
	///
	/// ## Errors
	///
	/// Errors when the frame must be encoded and this build has no `jpeg`
	/// feature, or the encode fails.
	pub fn into_still(self, options: StillOptions) -> Result<MediaBytes> {
		let (width, height) =
			options.fit(self.format.width, self.format.height);
		if self.format.pixel == PixelFormat::Jpeg
			&& (width, height) == (self.format.width, self.format.height)
		{
			return MediaBytes::new(MediaType::Jpeg, self.data).xok();
		}
		cfg_if! {
			if #[cfg(feature = "jpeg")] {
				self.encode_jpeg(width, height, options.quality)
			} else {
				let _ = (width, height);
				bevybail!(
					"a {:?} frame is encoded as a still by the `jpeg` \
					 feature, which this build lacks",
					self.format.pixel
				)
			}
		}
	}

	/// This frame as raw `Rgb8` pixels, decoding a jpeg (`jpeg`).
	///
	/// ## Errors
	///
	/// Errors when a jpeg must be decoded and this build has no `jpeg`
	/// feature, or the decode fails.
	pub fn into_rgb8(self) -> Result<Self> {
		match self.format.pixel {
			PixelFormat::Rgb8 => self.xok(),
			PixelFormat::Rgba8 => {
				let data = self
					.data
					.chunks_exact(4)
					.flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
					.collect();
				Self {
					format: VideoFormat {
						pixel: PixelFormat::Rgb8,
						..self.format
					},
					data,
					captured: self.captured,
				}
				.xok()
			}
			PixelFormat::Jpeg => {
				cfg_if! {
					if #[cfg(feature = "jpeg")] {
						let image = image::load_from_memory_with_format(
							&self.data,
							image::ImageFormat::Jpeg,
						)?
						.into_rgb8();
						Self::new(
							VideoFormat {
								width: image.width(),
								height: image.height(),
								pixel: PixelFormat::Rgb8,
							},
							image.into_raw(),
							self.captured,
						)
					} else {
						bevybail!(
							"a jpeg frame is decoded by the `jpeg` feature, \
							 which this build lacks"
						)
					}
				}
			}
		}
	}

	/// The average color of the frame's raw pixels, `None` for an encoded
	/// one: how a test tells which picture it was shown.
	pub fn mean_color(&self) -> Option<[f32; 3]> {
		let bytes = self.format.pixel.bytes_per_pixel()?;
		let mut sum = [0f64; 3];
		let pixels = self.data.len() / bytes;
		for pixel in self.data.chunks_exact(bytes) {
			for channel in 0..3 {
				sum[channel] += pixel[channel] as f64;
			}
		}
		let count = pixels.max(1) as f64;
		Some(sum.map(|total| (total / count) as f32))
	}

	#[cfg(feature = "jpeg")]
	fn encode_jpeg(
		self,
		width: u32,
		height: u32,
		quality: u8,
	) -> Result<MediaBytes> {
		let rgb = self.into_rgb8()?;
		let mut image = image::RgbImage::from_raw(
			rgb.format.width,
			rgb.format.height,
			rgb.data,
		)
		.ok_or_else(|| bevyhow!("the frame does not fill its size"))?;
		if (width, height) != (image.width(), image.height()) {
			image = image::imageops::resize(
				&image,
				width,
				height,
				image::imageops::FilterType::Triangle,
			);
		}
		let mut bytes = Vec::new();
		image::codecs::jpeg::JpegEncoder::new_with_quality(
			&mut bytes,
			quality.clamp(1, 100),
		)
		.encode_image(&image)?;
		MediaBytes::new(MediaType::Jpeg, bytes).xok()
	}
}

/// A jpeg's width and height, from its first frame header (`SOFn`).
fn jpeg_size(data: &[u8]) -> Result<(u32, u32)> {
	if data.get(..2) != Some(&[0xFF, 0xD8]) {
		bevybail!("not a jpeg: no start of image marker");
	}
	let mut offset = 2;
	while offset + 4 <= data.len() {
		if data[offset] != 0xFF {
			bevybail!("a corrupt jpeg: no marker at byte {offset}");
		}
		let marker = data[offset + 1];
		// fill bytes pad between markers
		if marker == 0xFF {
			offset += 1;
			continue;
		}
		let length =
			u16::from_be_bytes([data[offset + 2], data[offset + 3]]) as usize;
		// every start of frame but the huffman table (C4), the arithmetic
		// conditioning (CC) and the jpeg extension (C8)
		if matches!(marker, 0xC0..=0xCF)
			&& !matches!(marker, 0xC4 | 0xC8 | 0xCC)
		{
			let header = data
				.get(offset + 5..offset + 9)
				.ok_or_else(|| bevyhow!("a truncated jpeg frame header"))?;
			let height = u16::from_be_bytes([header[0], header[1]]) as u32;
			let width = u16::from_be_bytes([header[2], header[3]]) as u32;
			return (width, height).xok();
		}
		offset += 2 + length;
	}
	bevybail!("a jpeg with no frame header")
}


#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[beet_core::test]
	fn fits_the_longest_edge() {
		let options = StillOptions::default().with_max_edge(1024);
		options.fit(4032, 3024).xpect_eq((1024, 768));
		options.fit(3024, 4032).xpect_eq((768, 1024));
		options.fit(640, 480).xpect_eq((640, 480));
		StillOptions::default()
			.fit(4032, 3024)
			.xpect_eq((4032, 3024));
	}

	#[beet_core::test]
	fn refuses_a_short_frame() {
		VideoFrame::new(
			VideoFormat {
				width: 2,
				height: 2,
				pixel: PixelFormat::Rgb8,
			},
			vec![0; 11],
			Instant::now(),
		)
		.xpect_err();
	}

	#[cfg(feature = "jpeg")]
	#[beet_core::test]
	fn a_still_decodes_as_its_frame() {
		let red = VideoFrame::solid(64, 48, [220, 30, 30]);
		let still = red.clone().into_still(StillOptions::default()).unwrap();
		still.media_type().clone().xpect_eq(MediaType::Jpeg);
		let frame =
			VideoFrame::from_jpeg(still.bytes().to_vec(), Instant::now())
				.unwrap();
		(frame.format.width, frame.format.height).xpect_eq((64, 48));
		let color = frame.into_rgb8().unwrap().mean_color().unwrap();
		color[0].xpect_close_within(220., 4.);
		color[1].xpect_close_within(30., 4.);
		color[2].xpect_close_within(30., 4.);
	}

	#[cfg(feature = "jpeg")]
	#[beet_core::test]
	fn scales_a_jpeg_down_to_fit() {
		let still = VideoFrame::solid(200, 100, [10, 200, 10])
			.into_still(StillOptions::default())
			.unwrap();
		let frame =
			VideoFrame::from_jpeg(still.bytes().to_vec(), Instant::now())
				.unwrap()
				.into_still(StillOptions::default().with_max_edge(50))
				.unwrap()
				.xmap(|still| {
					VideoFrame::from_jpeg(
						still.bytes().to_vec(),
						Instant::now(),
					)
				})
				.unwrap();
		(frame.format.width, frame.format.height).xpect_eq((50, 25));
	}

	#[beet_core::test]
	fn a_jpeg_within_bounds_is_its_own_still() {
		// the smallest header a reader needs: start of image, then a frame
		// header of 3x2
		let jpeg = vec![
			0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x02, 0x00, 0x03,
		];
		let frame =
			VideoFrame::from_jpeg(jpeg.clone(), Instant::now()).unwrap();
		(frame.format.width, frame.format.height).xpect_eq((3, 2));
		frame
			.into_still(StillOptions::default())
			.unwrap()
			.bytes()
			.to_vec()
			.xpect_eq(jpeg);
	}
}
