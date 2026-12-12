//! [`ScopeFonts`], the faces a raster sets an entity's text in.
use crate::prelude::*;
use beet_core::prelude::*;

/// The faces declared in an entity's scope ([`FontFace`]) whose files have
/// loaded ([`FontFaceBytes`]), nearest scope first, so a picture's text is
/// set in what its package declares and never in what a machine happens to
/// hold.
#[derive(SystemParam)]
pub struct ScopeFonts<'w, 's> {
	rule_sets: AncestorQuery<'w, 's, &'static RuleSet>,
	bytes: Query<'w, 's, &'static FontFaceBytes>,
}

impl ScopeFonts<'_, '_> {
	/// A rasterizer holding every face in `entity`'s scope, the nearest
	/// scope's first declared the family unstyled text is set in.
	///
	/// # Errors
	/// Errors where a face's file holds no face a raster reads.
	pub fn rasterizer(&self, entity: Entity) -> Result<SvgRasterizer> {
		let mut rasterizer = SvgRasterizer::default();
		for bytes in self
			.rule_sets
			.get_all(entity)
			.into_iter()
			.flat_map(|rule_set| rule_set.font_faces())
			.filter_map(|(owner, _)| self.bytes.get(owner?).ok())
			.flat_map(|bytes| bytes.0.iter())
		{
			rasterizer = rasterizer.with_font(bytes.clone())?;
		}
		rasterizer.xok()
	}
}
