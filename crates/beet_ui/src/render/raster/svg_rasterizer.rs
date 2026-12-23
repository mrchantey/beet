//! [`SvgRasterizer`], an svg drawn to pixels by `resvg`.
use super::*;
use beet_core::prelude::*;
use resvg::tiny_skia;
use resvg::usvg;
use resvg::usvg::fontdb;
use std::sync::Arc;

/// Draws svg to pixels with `resvg`, the one raster path of the terminal,
/// the social cards, the icon set and a timeline frame.
///
/// What it draws with is its own: the faces it sets text in, the system's
/// ([`Self::system`]) or only the fonts given ([`Self::with_font`]), so a
/// picture is the same on every machine, and the images an `href` names.
/// `resvg` reads no css variable, `color-mix()` or `@media` and draws an
/// unread paint black in silence, so a picture holding `var(` or
/// `color-mix(` is refused, resolved to plain hex first by its writer
/// ([`SvgRasterMarkup`]).
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_ui::prelude::*;
/// let raster = SvgRasterizer::default()
/// 	.parse(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 2 1"><rect width="1" height="1" fill="red"/></svg>"#)
/// 	.unwrap()
/// 	.render(RasterFit::Width(40))
/// 	.unwrap();
/// (raster.width(), raster.height()).xpect_eq((40, 20));
/// raster.pixel(10, 10).xpect_eq([255, 0, 0, 255]);
/// raster.pixel(30, 10).xpect_eq([0, 0, 0, 0]);
/// ```
#[derive(Clone)]
pub struct SvgRasterizer {
	/// The faces text is set in.
	fonts: Arc<fontdb::Database>,
	/// The family unstyled text is set in, the first font given.
	family: Option<String>,
	/// The images an `href` names, each a png.
	images: Vec<(SmolStr, Arc<Vec<u8>>)>,
}

/// How large a picture is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RasterFit {
	/// Its own size times this many pixels per unit, ie `2.` for a crisp
	/// terminal raster.
	Scale(f32),
	/// This many pixels wide, as tall as its aspect makes it.
	Width(u32),
	/// This many pixels tall, as wide as its aspect makes it.
	Height(u32),
	/// Fit within this many pixels and centered, transparent around a
	/// picture of another aspect.
	Within(UVec2),
}

/// A picture read by [`SvgRasterizer::parse`], drawn at any size.
pub struct SvgPicture(usvg::Tree);

/// No fonts, so a picture drawing text is refused.
impl Default for SvgRasterizer {
	fn default() -> Self {
		Self {
			fonts: Arc::new(fontdb::Database::new()),
			family: None,
			images: Vec::new(),
		}
	}
}

impl SvgRasterizer {
	/// The largest side drawn, so a pathological view cannot allocate an
	/// unbounded pixmap.
	pub const MAX_PX: u32 = 4096;

	/// Sets text in the system's fonts, loaded once, each generic family
	/// pointed at a face the system has ([`Self::generic_family`]), as the
	/// terminal draws a page's pictures in the faces its machine holds.
	pub fn system() -> Self {
		static FONTS: std::sync::OnceLock<Arc<fontdb::Database>> =
			std::sync::OnceLock::new();
		let fonts = FONTS.get_or_init(|| {
			let mut db = fontdb::Database::new();
			db.load_system_fonts();
			let generics = [
				(
					&[
						"Times New Roman",
						"Liberation Serif",
						"DejaVu Serif",
						"Noto Serif",
					],
					fontdb::Database::set_serif_family
						as fn(&mut fontdb::Database, String),
				),
				(
					&["Arial", "Liberation Sans", "DejaVu Sans", "Noto Sans"],
					fontdb::Database::set_sans_serif_family,
				),
				(
					&[
						"Courier New",
						"Liberation Mono",
						"DejaVu Sans Mono",
						"Noto Sans Mono",
					],
					fontdb::Database::set_monospace_family,
				),
			];
			for (candidates, set) in generics {
				if let Some(family) = Self::generic_family(&db, candidates) {
					set(&mut db, family);
				}
			}
			Arc::new(db)
		});
		Self {
			fonts: fonts.clone(),
			..default()
		}
	}

	/// The first of `candidates` `db` holds, else any family it holds.
	/// fontdb's generic families name Microsoft fonts a linux system often
	/// lacks, and usvg drops a `<text>` whose family, unnamed or generic,
	/// has no face: unstyled svg text falls back to serif, ie Times New
	/// Roman.
	fn generic_family(
		db: &fontdb::Database,
		candidates: &[&str],
	) -> Option<String> {
		let families = || {
			db.faces()
				.flat_map(|face| face.families.iter().map(|(name, _)| name))
		};
		candidates
			.iter()
			.find(|candidate| families().any(|name| name == *candidate))
			.map(|candidate| candidate.to_string())
			.or_else(|| families().next().cloned())
	}

	/// This, also setting text in the font in `bytes`, a TTF or OTF, the
	/// first given the family unstyled text and each generic family
	/// (`sans-serif`, ..) is set in, so a typeface naming faces this holds
	/// not falls back to one it does.
	///
	/// Shared bytes are never copied, so a scope's faces are loaded once
	/// however many pictures they set.
	///
	/// # Errors
	/// Errors where `bytes` hold no face `fontdb` reads, ie a woff.
	pub fn with_font(mut self, bytes: impl Into<Arc<Vec<u8>>>) -> Result<Self> {
		let fonts = Arc::make_mut(&mut self.fonts);
		let bytes: Arc<Vec<u8>> = bytes.into();
		let ids = fonts.load_font_source(fontdb::Source::Binary(bytes));
		let family = ids
			.first()
			.and_then(|id| fonts.face(*id))
			.and_then(|face| face.families.first())
			.map(|(family, _)| family.clone())
			.ok_or_else(|| {
				bevyhow!(
					"the font holds no face `fontdb` reads: a picture is set \
					 in a TTF or OTF, never a woff"
				)
			})?;
		if self.family.is_none() {
			fonts.set_serif_family(family.clone());
			fonts.set_sans_serif_family(family.clone());
			fonts.set_monospace_family(family.clone());
			self.family = Some(family);
		}
		self.xok()
	}

	/// This, drawing the png `bytes` wherever an `href` names `name`.
	pub fn with_image(
		mut self,
		name: impl Into<SmolStr>,
		bytes: Vec<u8>,
	) -> Self {
		self.images.push((name.into(), Arc::new(bytes)));
		self
	}

	/// The family unstyled text is set in, the first font given's.
	pub fn family(&self) -> Option<&str> { self.family.as_deref() }

	/// `svg` read for drawing.
	///
	/// # Errors
	/// Errors where `svg` does not parse, holds a paint `resvg` would draw
	/// black (`var(` or `color-mix(`), or writes text with no font to set
	/// it in.
	pub fn parse(&self, svg: &str) -> Result<SvgPicture> {
		if let Some(unread) = ["var(", "color-mix("]
			.into_iter()
			.find(|unread| svg.contains(unread))
		{
			let start = svg.find(unread).unwrap_or_default();
			let excerpt = svg[start..].chars().take(48).collect::<String>();
			bevybail!(
				"the picture holds `{excerpt}`, which a raster draws black: \
				 resolve every variable and mix to a color first"
			);
		}
		if self.fonts.is_empty() && Self::writes_text(svg) {
			bevybail!(
				"the picture sets text and the raster holds no font to set \
				 it in"
			);
		}
		let images = self.images.clone();
		let options = usvg::Options {
			fontdb: self.fonts.clone(),
			font_family: self.family.clone().unwrap_or_default(),
			image_href_resolver: usvg::ImageHrefResolver {
				resolve_data: Box::new(|_, _, _| None),
				resolve_string: Box::new(move |href, _| {
					images
						.iter()
						.find(|(name, _)| name == href)
						.map(|(_, png)| usvg::ImageKind::PNG(png.clone()))
				}),
			},
			..default()
		};
		SvgPicture(usvg::Tree::from_str(svg, &options)?).xok()
	}

	/// Whether any `<text>` in `svg` writes something, its content more than
	/// whitespace, so an empty one, ie subtitles between cues, needs no font.
	fn writes_text(svg: &str) -> bool {
		svg.match_indices("<text").any(|(start, _)| {
			let rest = &svg[start..];
			let Some(open) = rest.find('>') else {
				return false;
			};
			if rest[..open].ends_with('/') {
				return false;
			}
			let content = &rest[open + 1..];
			let end = content.find("</text>").unwrap_or(content.len());
			// markup between, ie a `<tspan>`, holds text of its own
			!content[..end].trim().is_empty()
		})
	}
}

impl SvgPicture {
	/// Its own size, in its units.
	pub fn size(&self) -> Vec2 {
		let size = self.0.size();
		Vec2::new(size.width(), size.height())
	}

	/// Drawn as `fit` asks, transparent where it draws nothing.
	///
	/// # Errors
	/// Errors where the picture has no size to draw.
	pub fn render(&self, fit: RasterFit) -> Result<Raster> {
		let size = self.size();
		if size.x <= 0. || size.y <= 0. {
			bevybail!("the picture is {}x{}, drawing nothing", size.x, size.y);
		}
		let side = |side: f32| {
			(side.round().max(1.) as u32).min(SvgRasterizer::MAX_PX)
		};
		let (pixels, scale, offset) = match fit {
			RasterFit::Scale(scale) => {
				let pixels =
					UVec2::new(side(size.x * scale), side(size.y * scale));
				(pixels, Vec2::splat(scale), Vec2::ZERO)
			}
			RasterFit::Width(width) => {
				let scale = width as f32 / size.x;
				(
					UVec2::new(side(width as f32), side(size.y * scale)),
					Vec2::splat(scale),
					Vec2::ZERO,
				)
			}
			RasterFit::Height(height) => {
				let scale = height as f32 / size.y;
				(
					UVec2::new(side(size.x * scale), side(height as f32)),
					Vec2::splat(scale),
					Vec2::ZERO,
				)
			}
			RasterFit::Within(box_size) => {
				let pixels = UVec2::new(
					side(box_size.x as f32),
					side(box_size.y as f32),
				);
				let scale =
					(pixels.x as f32 / size.x).min(pixels.y as f32 / size.y);
				let offset = (pixels.as_vec2() - size * scale) / 2.;
				(pixels, Vec2::splat(scale), offset)
			}
		};
		let mut pixmap = tiny_skia::Pixmap::new(pixels.x, pixels.y)
			.ok_or_else(|| bevyhow!("no {}x{} pixmap", pixels.x, pixels.y))?;
		resvg::render(
			&self.0,
			tiny_skia::Transform::from_scale(scale.x, scale.y)
				.post_translate(offset.x, offset.y),
			&mut pixmap.as_mut(),
		);
		Raster::from_pixmap(pixmap).xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"><rect width="1" height="1" fill="blue"/></svg>"#;

	#[beet_core::test]
	fn fits_a_picture_centered() {
		let raster = SvgRasterizer::default()
			.parse(SQUARE)
			.unwrap()
			.render(RasterFit::Within(UVec2::new(40, 20)))
			.unwrap();
		(raster.width(), raster.height()).xpect_eq((40, 20));
		raster.pixel(5, 10).xpect_eq([0, 0, 0, 0]);
		raster.pixel(20, 10).xpect_eq([0, 0, 255, 255]);
	}

	/// `resvg` draws an unread paint black, so it is refused by name.
	#[beet_core::test]
	fn refuses_what_draws_black() {
		let refusal = |fill: &str| {
			SvgRasterizer::default()
				.parse(&SQUARE.replace("blue", fill))
				.err()
				.unwrap()
				.to_string()
		};
		refusal("var(--primary, #006C4F)").xpect_contains("var(--primary");
		refusal("color-mix(in srgb, red, blue)").xpect_contains("color-mix(");
	}

	/// Text naming no family, or a generic one, paints in whichever face the
	/// system has, rather than vanishing where Times New Roman or Arial is
	/// missing. Inert on a system with no fonts at all.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	fn paints_text_in_a_present_face() {
		let rasterizer = SvgRasterizer::system();
		if rasterizer.fonts.is_empty() {
			return;
		}
		let painted = |family: &str| {
			rasterizer
				.parse(&format!(
					r#"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="20"><text x="0" y="16" font-size="16"{family}>beet</text></svg>"#
				))
				.unwrap()
				.render(RasterFit::Scale(1.))
				.unwrap()
				.to_rgba()
				.chunks_exact(4)
				.any(|pixel| pixel[3] > 0)
		};
		painted("").xpect_true();
		painted(r#" font-family="serif""#).xpect_true();
		painted(r#" font-family="sans-serif""#).xpect_true();
		painted(r#" font-family="monospace""#).xpect_true();
	}

	/// Text with no font to set it in would be dropped, so it is refused.
	#[beet_core::test]
	fn refuses_text_with_no_font() {
		SvgRasterizer::default()
			.parse(&SQUARE.replace("<rect", "<text>Beetmania</text><rect"))
			.err()
			.unwrap()
			.to_string()
			.xpect_contains("holds no font");
	}

	/// Text writing nothing needs no font.
	#[beet_core::test]
	fn draws_empty_text_with_no_font() {
		for empty in ["<text/>", "<text x=\"1\"> </text>"] {
			SvgRasterizer::default()
				.parse(&SQUARE.replace("<rect", &format!("{empty}<rect")))
				.unwrap();
		}
	}
}
