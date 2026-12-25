//! [`ScriptParser`], a javascript document as a script.
use crate::prelude::*;
use beet_core::prelude::*;

/// Reads javascript as one entity carrying [`RunScript`] with its source as
/// its [`Value`], the shape every script takes.
#[derive(Debug, Default, Clone)]
pub struct ScriptParser;

impl DocParser for ScriptParser {
	fn media_types(&self) -> Vec<MediaType> { vec![MediaType::Javascript] }

	/// Held as one value, copied into its scene and its blob.
	const MEMORY_PER_BYTE: u64 = 5;

	fn parse(
		&mut self,
		bytes: &MediaBytes,
		_parsers: &DocParsers,
	) -> Result<ParsedDocument, ParseError> {
		let source = Value::new(bytes.as_utf8()?.to_string());
		ParsedDocument::from(SceneBody::root(
			EntityBody::default()
				.with_typed(&RunScript)?
				.with_typed(&source)?,
		))
		.xok()
	}
}

impl Installer for ScriptParser {
	fn install(self, app: &mut App) { DocParsers::register_on(app, self); }
}
