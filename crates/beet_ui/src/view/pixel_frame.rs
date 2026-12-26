//! [`PixelFrame`], a picture in memory that says what changed in it.
use alloc::collections::VecDeque;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::math::URect;
use bevy::math::UVec2;
use core::sync::atomic::AtomicUsize;
use core::sync::atomic::Ordering;

/// A frame of straight alpha srgb pixels: what a
/// [`Subject`](crate::prelude::Subject) giving pixels shows, ie a window's
/// contents, and the picture an `<img>` is drawn from on a surface of pixels.
///
/// Each write leaves the rectangles it changed under a revision of its own,
/// so every surface showing the frame repaints what changed since it last
/// painted ([`Self::damage_since`]), each at its own pace. A clone shares the
/// pixels until either is written, and a frame written while what was last
/// painted shares them, as each frame of a window is, turns between two
/// buffers, so a write costs what it changes. It costs the whole frame where
/// neither buffer is free, ie as a surface starts showing one or falls behind.
#[derive(Debug, Component)]
pub struct PixelFrame {
	size: UVec2,
	pixels: Arc<Vec<u8>>,
	/// The buffer last shared as it was written, and the revision it holds,
	/// written again once nothing shares it.
	spare: Option<(usize, Arc<Vec<u8>>)>,
	revision: usize,
	/// Each of the last writes, the revision it was made to and what it
	/// changed, the oldest first.
	writes: VecDeque<(usize, Vec<URect>)>,
}

/// Two frames are equal where they are one frame at one revision, whatever
/// their pixels.
impl PartialEq for PixelFrame {
	fn eq(&self, other: &Self) -> bool { self.revision == other.revision }
}

/// Shares the pixels and not the spare, which is written again once this one
/// alone holds it.
impl Clone for PixelFrame {
	fn clone(&self) -> Self {
		Self {
			size: self.size,
			pixels: self.pixels.clone(),
			spare: None,
			revision: self.revision,
			writes: self.writes.clone(),
		}
	}
}

impl PixelFrame {
	/// The bytes a pixel takes: red, green, blue and alpha.
	pub const BYTES_PER_PIXEL: usize = 4;
	/// How many writes a frame remembers, past which a surface that painted
	/// before them repaints it whole.
	const REMEMBERED_WRITES: usize = 16;

	/// A `size` frame of `pixels`, rgba row by row.
	///
	/// # Errors
	/// Errors where `pixels` is not four bytes for each of `size`.
	pub fn new(size: UVec2, pixels: Vec<u8>) -> Result<Self> {
		let expected =
			size.x as usize * size.y as usize * Self::BYTES_PER_PIXEL;
		if pixels.len() != expected {
			bevybail!(
				"a {}x{} frame takes {expected} bytes of rgba, not {}",
				size.x,
				size.y,
				pixels.len()
			);
		}
		Self {
			size,
			pixels: Arc::new(pixels),
			spare: None,
			revision: Self::next_revision(),
			writes: VecDeque::new(),
		}
		.xok()
	}

	/// A `size` frame, every pixel `color` in rgba.
	pub fn filled(size: UVec2, color: [u8; 4]) -> Self {
		Self {
			size,
			pixels: Arc::new(color.repeat(size.x as usize * size.y as usize)),
			spare: None,
			revision: Self::next_revision(),
			writes: VecDeque::new(),
		}
	}

	/// The extent in pixels.
	pub fn size(&self) -> UVec2 { self.size }

	/// The pixels, rgba row by row.
	pub fn pixels(&self) -> &[u8] { &self.pixels }

	/// The rgba of the pixel at `position`, which lies in the frame.
	pub fn pixel(&self, position: UVec2) -> [u8; 4] {
		let start = self.index(position);
		let bytes = &self.pixels[start..start + Self::BYTES_PER_PIXEL];
		[bytes[0], bytes[1], bytes[2], bytes[3]]
	}

	/// What it is known by, another after every write and never another
	/// frame's.
	pub fn revision(&self) -> usize { self.revision }

	/// Writes the pixels with `func`, which changes none outside `damage`.
	pub fn write(
		&mut self,
		damage: impl IntoIterator<Item = URect>,
		func: impl FnOnce(&mut [u8]),
	) {
		self.unshare();
		func(Arc::<Vec<u8>>::make_mut(&mut self.pixels));
		let bounds = URect::from_corners(UVec2::ZERO, self.size);
		let damage = damage
			.into_iter()
			.map(|rect| rect.intersect(bounds))
			.filter(|rect| !rect.is_empty())
			.collect();
		if self.writes.len() == Self::REMEMBERED_WRITES {
			self.writes.pop_front();
		}
		self.writes.push_back((self.revision, damage));
		self.revision = Self::next_revision();
	}

	/// Copies `pixels`, rgba row by row, over `rect` of the frame.
	///
	/// # Errors
	/// Errors where `rect` leaves the frame, or `pixels` is not four bytes for
	/// each pixel of it.
	pub fn copy_from(&mut self, rect: URect, pixels: &[u8]) -> Result {
		let row = rect.width() as usize * Self::BYTES_PER_PIXEL;
		if rect.max.cmpgt(self.size).any() {
			bevybail!(
				"{rect:?} leaves a {}x{} frame",
				self.size.x,
				self.size.y
			);
		}
		if pixels.len() != row * rect.height() as usize {
			bevybail!("{} bytes of rgba do not fill {rect:?}", pixels.len());
		}
		if rect.is_empty() {
			return OK;
		}
		let starts = (rect.min.y..rect.max.y)
			.map(|y| self.index(UVec2::new(rect.min.x, y)))
			.collect::<Vec<_>>();
		self.write([rect], |frame| {
			for (start, from) in
				starts.into_iter().zip(pixels.chunks_exact(row))
			{
				frame[start..start + row].copy_from_slice(from);
			}
		});
		OK
	}

	/// What changed since `revision`, empty where that is this one, and
	/// `None` where it is another frame's or too long ago to say, so all of
	/// it may have.
	pub fn damage_since(&self, revision: usize) -> Option<Vec<URect>> {
		if revision == self.revision {
			return Some(Vec::new());
		}
		let first = self.writes.iter().position(|(to, _)| *to == revision)?;
		self.writes
			.iter()
			.skip(first)
			.flat_map(|(_, damage)| damage.iter().copied())
			.collect::<Vec<_>>()
			.xsome()
	}

	/// Leaves the pixels held by this frame alone, brought up to date in its
	/// spare where that is free, else copied whole.
	fn unshare(&mut self) {
		if Arc::get_mut(&mut self.pixels).is_some() {
			return;
		}
		let next = self
			.spare
			.take()
			.and_then(|(revision, mut spare)| {
				let behind = self.damage_since(revision)?;
				let pixels = Arc::get_mut(&mut spare)?;
				for rect in behind {
					let row = rect.width() as usize * Self::BYTES_PER_PIXEL;
					for y in rect.min.y..rect.max.y {
						let start = self.index(UVec2::new(rect.min.x, y));
						pixels[start..start + row]
							.copy_from_slice(&self.pixels[start..start + row]);
					}
				}
				Some(spare)
			})
			.unwrap_or_else(|| Arc::new(self.pixels.to_vec()));
		let shared = core::mem::replace(&mut self.pixels, next);
		self.spare = Some((self.revision, shared));
	}

	/// The byte the pixel at `position` starts at.
	pub(crate) fn index(&self, position: UVec2) -> usize {
		(position.y as usize * self.size.x as usize + position.x as usize)
			* Self::BYTES_PER_PIXEL
	}

	/// A revision no frame has had.
	fn next_revision() -> usize {
		static NEXT: AtomicUsize = AtomicUsize::new(0);
		NEXT.fetch_add(1, Ordering::Relaxed)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Two surfaces painting one frame at their own pace are each told what
	/// changed since they last did, and one too far behind to repaint it all.
	#[beet_core::test]
	fn says_what_changed_since() {
		let mut frame = PixelFrame::filled(UVec2::new(8, 8), [0; 4]);
		let (first, before) = (frame.revision(), frame.clone());
		let left = URect::new(0, 0, 2, 2);
		let right = URect::new(6, 6, 8, 8);
		frame.copy_from(left, &[255; 16]).unwrap();
		let second = frame.revision();
		frame.copy_from(right, &[255; 16]).unwrap();
		frame
			.damage_since(first)
			.unwrap()
			.xpect_eq(vec![left, right]);
		frame.damage_since(second).unwrap().xpect_eq(vec![right]);
		frame
			.damage_since(frame.revision())
			.unwrap()
			.xpect_eq(vec![]);
		// the clone kept its pixels
		before.pixel(UVec2::ZERO).xpect_eq([0; 4]);
		frame.pixel(UVec2::ONE).xpect_eq([255; 4]);
		// another frame, whatever its pixels
		(before == PixelFrame::filled(UVec2::new(8, 8), [0; 4])).xpect_false();
		for _ in 0..PixelFrame::REMEMBERED_WRITES {
			frame.write([left], |_| {});
		}
		frame.damage_since(first).xpect_none();
	}

	/// Written while its last frame is still shown, it turns between two
	/// buffers, each as the last left it but for what is written.
	#[beet_core::test]
	fn turns_between_two_buffers() {
		let size = UVec2::new(4, 4);
		let mut frame = PixelFrame::filled(size, [0; 4]);
		let mut expected = frame.pixels().to_vec();
		let mut shown = frame.clone();
		let mut buffers = Vec::new();
		for index in 0..8_u32 {
			let position = UVec2::new(index % 4, index / 4);
			let color = [index as u8 + 1; 4];
			frame
				.copy_from(URect::from_corners(position, position + 1), &color)
				.unwrap();
			let start = frame.index(position);
			expected[start..start + 4].copy_from_slice(&color);
			frame.pixels().xpect_eq(expected.as_slice());
			buffers.push(frame.pixels().as_ptr());
			// what was shown is let go as this is
			shown = frame.clone();
		}
		drop(shown);
		buffers.sort();
		buffers.dedup();
		buffers.len().xpect_eq(2);
	}

	#[beet_core::test]
	fn refuses_pixels_that_do_not_fit() {
		let size = UVec2::new(2, 2);
		PixelFrame::new(size, vec![0; 15]).unwrap_err();
		let mut frame = PixelFrame::filled(size, [0; 4]);
		frame
			.copy_from(URect::new(1, 1, 3, 2), &[0; 8])
			.unwrap_err();
	}
}
