//! Where the glyphs of a face are in the texture a gpu reads them from.
use crate::prelude::BitmapFace;
use crate::prelude::BitmapGlyph;
use beet_core::prelude::*;
use beet_net::prelude::Uuid;
use bevy::asset::AssetId;
use bevy::image::Image;
use bevy::math::URect;
use bevy::math::UVec2;

/// The glyphs of a [`BitmapFace`] a gpu has drawn, each added as it is first
/// drawn, so a face of thousands takes a texture of what a page says.
///
/// One texture holds them all, so a line of text is one node, and it grows only
/// downward, so a glyph stays where nodes already read it.
pub(super) struct GlyphAtlas {
	/// The texture's id, the same through every size it grows to.
	pub image: AssetId<Image>,
	face: BitmapFace,
	/// A column of the face, by its line.
	cell: UVec2,
	/// How many lines of cells the texture holds.
	lines: u32,
	/// The first cell no glyph has.
	next: UVec2,
	places: HashMap<BitmapGlyph, URect>,
	/// The place of each character drawn over so many columns, `None` for a
	/// blank, so one drawn again is found without its glyph.
	chars: HashMap<(char, u32), Option<URect>>,
}

/// What a texture needs to hold a glyph just placed in it.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum AtlasOp {
	/// Nothing, the glyph being there.
	Keep,
	/// The glyph written.
	Write,
	/// The texture made again at its new size, and every glyph written.
	Grow,
}

impl GlyphAtlas {
	/// The cells across the texture, one line of them holding all of ASCII in
	/// the 2048 pixels the least gpu can make. Every glyph of the largest face
	/// fits below them in the 8192 a desktop's can.
	const COLUMNS: u32 = 204;

	/// An empty atlas of `face`, one line high, its texture not yet made.
	pub fn new(face: BitmapFace) -> Self {
		Self {
			image: AssetId::Uuid {
				uuid: Uuid::new_v4(),
			},
			face,
			cell: face.cell_size(),
			lines: 1,
			next: UVec2::ZERO,
			places: default(),
			chars: default(),
		}
	}

	/// The size of the texture in pixels.
	pub fn size(&self) -> UVec2 {
		UVec2::new(Self::COLUMNS, self.lines) * self.cell
	}

	/// Every glyph it holds, with its place in the texture.
	pub fn glyphs(&self) -> impl Iterator<Item = (&BitmapGlyph, URect)> {
		self.places.iter().map(|(glyph, place)| (glyph, *place))
	}

	/// The place of `ch` over `columns` columns, `None` for a blank, or an
	/// error of its glyph where that is still to be [placed](Self::place).
	pub fn find(
		&mut self,
		ch: char,
		columns: u32,
	) -> Result<Option<URect>, BitmapGlyph> {
		if let Some(place) = self.chars.get(&(ch, columns)) {
			return Ok(*place);
		}
		let place = match self.face.glyph(ch, columns) {
			Some(glyph) => match self.places.get(&glyph) {
				Some(place) => Some(*place),
				None => return Err(glyph),
			},
			None => None,
		};
		self.chars.insert((ch, columns), place);
		Ok(place)
	}

	/// The place of `glyph` in the texture, given one if it has none, and what
	/// the texture needs for it to be there.
	pub fn place(&mut self, glyph: BitmapGlyph) -> (URect, AtlasOp) {
		if let Some(place) = self.places.get(&glyph) {
			return (*place, AtlasOp::Keep);
		}
		let columns = glyph.size().x / self.cell.x;
		if self.next.x + columns > Self::COLUMNS {
			self.next = UVec2::new(0, self.next.y + 1);
		}
		let corner = self.next * self.cell;
		let place = URect::from_corners(corner, corner + glyph.size());
		self.next.x += columns;
		self.places.insert(glyph, place);
		if self.next.y < self.lines {
			return (place, AtlasOp::Write);
		}
		self.lines *= 2;
		(place, AtlasOp::Grow)
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::render::text_ext;

	const FACE: BitmapFace = BitmapFace::Fixed10x20;

	fn place(atlas: &mut GlyphAtlas, ch: char) -> (URect, AtlasOp) {
		let columns = text_ext::unicode_width(ch).max(1) as u32;
		atlas.place(FACE.glyph(ch, columns).unwrap())
	}

	/// ASCII is one line, a glyph keeps its place as the texture grows, and
	/// each character the face lacks is the one box.
	#[beet_core::test]
	fn places_a_glyph_once() {
		let mut atlas = GlyphAtlas::new(FACE);
		let (first, op) = place(&mut atlas, '!');
		op.xpect_eq(AtlasOp::Write);
		for ch in '"'..='~' {
			place(&mut atlas, ch).1.xpect_eq(AtlasOp::Write);
		}
		atlas.size().xpect_eq(UVec2::new(2040, 20));
		place(&mut atlas, '🦀').1.xpect_eq(AtlasOp::Write);
		place(&mut atlas, '🌱').1.xpect_eq(AtlasOp::Keep);
		for ch in '一'..='龥' {
			place(&mut atlas, ch);
		}
		(atlas.size().y > 20).xpect_true();
		place(&mut atlas, '!').xpect_eq((first, AtlasOp::Keep));
	}

	/// Every glyph of a face has a place of its own inside a texture a desktop
	/// can make.
	#[beet_core::test]
	fn holds_a_whole_face() {
		let mut atlas = GlyphAtlas::new(FACE);
		for ch in ('\0'..='\u{FFFF}').filter(|ch| !text_ext::is_blank(*ch)) {
			place(&mut atlas, ch);
		}
		let size = atlas.size();
		(size.max_element() <= 8192).xpect_true();
		let mut cells = HashSet::<UVec2>::default();
		for (_, place) in atlas.glyphs() {
			place.max.cmple(size).all().xpect_true();
			for x in (place.min.x..place.max.x).step_by(10) {
				cells.insert(UVec2::new(x, place.min.y)).xpect_true();
			}
		}
	}
}
