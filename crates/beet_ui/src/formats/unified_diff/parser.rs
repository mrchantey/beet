//! [`UnifiedDiffParser`], a patch document as the article that shows it.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// Reads a unified diff or git patch, ie `changes.patch`, as an `<article>`
/// carrying its [`UnifiedDiff`], drawn as the page's view of it once it is on a
/// page (`draw_unified_diffs`). A ```` ```diff ```` fence stays a code sample unless
/// it says `render=scene`.
#[derive(Debug, Default, Clone)]
pub struct UnifiedDiffParser;

impl DocParser for UnifiedDiffParser {
	fn media_types(&self) -> Vec<MediaType> { vec![MediaType::Diff] }

	fn parse(
		&mut self,
		bytes: &MediaBytes,
		_parsers: &DocParsers,
	) -> Result<ParsedDocument, ParseError> {
		let patch = UnifiedDiff::parse(bytes.as_utf8()?)?;
		EntityBody::default()
			.with_typed(&Element::new("article"))?
			.with_typed(&patch)?
			.xmap(SceneBody::root)
			.xmap(ParsedDocument::from)
			.xok()
	}
}

impl Installer for UnifiedDiffParser {
	fn install(self, app: &mut App) { DocParsers::register_on(app, self); }
}
