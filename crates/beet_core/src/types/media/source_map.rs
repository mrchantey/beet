//! Where a document's entities were written: [`SourceMap`], the
//! [`ParsedDocument`] it sits beside, and the [`SourcePosition`] an error or a
//! diagnostic names, a [`SourceError`]'s offset shown.
//!
//! A position is never component data, so whitespace changes no body and no
//! content id. A parser counts byte offsets, and a line and column are
//! computed from the source when one is shown.
use crate::prelude::*;
use core::ops::Range;

/// Where each entity of a document was written, the byte range it was authored
/// at. Empty where its format has no positions.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SourceMap {
	/// The range of each entity, by its key in the body.
	pub spans: HashMap<EntityKey, Range<u32>>,
	/// Where the fields of the root's components were written, by the name each
	/// is keyed by in the body: those a frontmatter block declares.
	pub fields: HashMap<SmolStr, WrittenFields>,
}

impl SourceMap {
	/// Record that the entity keyed `key` was written at `span`.
	pub fn insert(&mut self, key: EntityKey, span: Range<u32>) {
		self.spans.insert(key, span);
	}

	/// Count every span from `offset` further back, for a document that is
	/// part of another.
	pub fn shift(&mut self, offset: u32) {
		for span in self.spans.values_mut() {
			*span = span.start + offset..span.end + offset;
		}
		for fields in self.fields.values_mut() {
			fields.shift(offset);
		}
	}

	/// Where the entity keyed `key` was written.
	pub fn get(&self, key: &EntityKey) -> Option<&Range<u32>> {
		self.spans.get(key)
	}

	/// The spans the reader of a structured format gives of the scene body
	/// `bytes` are: TOML's, each entity its own table's, json's and postcard's
	/// giving none.
	pub fn of_structured(bytes: &MediaBytes) -> Result<Self> {
		match bytes.media_type() {
			#[cfg(feature = "toml")]
			MediaType::Toml => Self::of_toml(bytes.as_utf8()?).xok(),
			_ => Self::default().xok(),
		}
	}

	/// The spans of the entities a TOML scene body holds, none for any other
	/// document.
	#[cfg(feature = "toml")]
	fn of_toml(text: &str) -> Self {
		let Ok(table) = toml::de::DeTable::parse(text) else {
			return default();
		};
		let Some(entities) = table
			.get_ref()
			.get("entities")
			.and_then(|entities| entities.get_ref().as_table())
		else {
			return default();
		};
		Self {
			spans: entities
				.iter()
				.filter_map(|(key, value)| {
					let span = value.span();
					EntityKey::parse(key.get_ref())
						.ok()
						.map(|key| (key, span.start as u32..span.end as u32))
				})
				.collect(),
			..default()
		}
	}
}

/// A document as its parser read it: its scene body and, beside it, where each
/// entity of it was written.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ParsedDocument {
	/// The scene the document is.
	pub body: SceneBody,
	/// Where its entities were written.
	pub spans: SourceMap,
}

/// A body whose format has no positions.
impl From<SceneBody> for ParsedDocument {
	fn from(body: SceneBody) -> Self {
		Self {
			body,
			spans: default(),
		}
	}
}

/// A document as it was read, and what it was read from, so whatever it
/// becomes answers where it was written.
#[derive(Debug, Clone)]
pub struct DocumentSource {
	body: SceneBody,
	positions: DocumentPositions,
}

impl DocumentSource {
	/// `document`, read from `bytes`, the file at `path` of its package.
	pub fn new(
		path: Option<FwdPath>,
		bytes: MediaBytes,
		document: ParsedDocument,
	) -> Self {
		Self {
			body: document.body,
			positions: DocumentPositions {
				path,
				bytes,
				spans: document.spans,
			},
		}
	}

	/// The document's path in its package, if it has one.
	pub fn path(&self) -> Option<&FwdPath> { self.positions.path.as_ref() }

	/// What it was read from.
	pub fn bytes(&self) -> &MediaBytes { &self.positions.bytes }

	/// The scene the document is.
	pub fn body(&self) -> &SceneBody { &self.body }

	/// Where its entities were written.
	pub fn spans(&self) -> &SourceMap { &self.positions.spans }

	/// Where the entity keyed `key` was written, `None` when the format says
	/// nothing of it.
	pub fn position(&self, key: &EntityKey) -> Option<SourcePosition> {
		self.positions.position(key)
	}

	/// Where the document was written, whatever its scene.
	pub fn positions(&self) -> &DocumentPositions { &self.positions }

	/// The scene the document is, and where it was written, for a reader that
	/// changes the scene and still places its errors, or keeps the places alone.
	pub fn into_parts(self) -> (SceneBody, DocumentPositions) {
		let Self {
			body,
			mut positions,
		} = self;
		// nothing is placed in a format with no positions
		if positions.spans.spans.is_empty() {
			positions.bytes = default();
		}
		(body, positions)
	}
}

/// Where each entity of a document was written, with the text a line and
/// column are counted in: a [`DocumentSource`] less its scene.
#[derive(Debug, Clone)]
pub struct DocumentPositions {
	path: Option<FwdPath>,
	bytes: MediaBytes,
	spans: SourceMap,
}

impl DocumentPositions {
	/// The document's path in its package, if it has one.
	pub fn path(&self) -> Option<&FwdPath> { self.path.as_ref() }

	/// Whether nothing of the document is placed, its format having no
	/// positions.
	pub fn is_empty(&self) -> bool { self.spans.spans.is_empty() }

	/// Where the entity keyed `key` was written, `None` when the format says
	/// nothing of it.
	pub fn position(&self, key: &EntityKey) -> Option<SourcePosition> {
		self.spans.get(key).map(|span| {
			SourcePosition::new(self.path.as_ref(), &self.bytes, span.start)
		})
	}

	/// Where the field at `path` of the component `component` of the entity
	/// keyed `key` was written, as close as is known: the entity where only it
	/// is.
	pub fn field_position(
		&self,
		key: &EntityKey,
		component: &str,
		path: &FieldPath,
	) -> Option<SourcePosition> {
		match self
			.spans
			.fields
			.get(component)
			.filter(|_| *key == EntityKey::ROOT)
			.and_then(|fields| fields.get(path))
		{
			Some(offset) => {
				SourcePosition::new(self.path.as_ref(), &self.bytes, offset)
					.xsome()
			}
			None => self.position(key),
		}
	}

	/// The name of the tag the entity keyed `key` was written as, ie `Route`,
	/// `None` when the format says nothing of it or writes no tag there.
	pub fn tag(&self, key: &EntityKey) -> Option<SmolStr> {
		let start = self.spans.get(key)?.start as usize;
		let written = self.bytes.as_utf8().ok()?.get(start..)?;
		let name = written.strip_prefix('<')?;
		let end = name
			.find(|char: char| {
				!char.is_alphanumeric()
					&& !matches!(char, '_' | '-' | ':' | '.')
			})
			.unwrap_or(name.len());
		(end > 0).then(|| name[..end].into())
	}
}

/// A place in a document as a person reads one, `routes/index.md:3:5`: its
/// path where it has one, and its line and column where they are known.
/// Serialized as that string, the form an editor and a terminal link read.
#[derive(Debug, Default, Clone, PartialEq, Eq, Reflect)]
pub struct SourcePosition {
	/// The document's path in its package.
	pub path: Option<FwdPath>,
	/// The line and column, [`LineCol`]'s column counting from zero.
	pub line_col: Option<LineCol>,
}

impl SourcePosition {
	/// The place `offset` bytes into `source`, the document at `path`.
	pub fn new(path: Option<&FwdPath>, source: &[u8], offset: u32) -> Self {
		let before = &source[..(offset as usize).min(source.len())];
		let line = before.iter().filter(|byte| **byte == b'\n').count() + 1;
		let start = before
			.iter()
			.rposition(|byte| *byte == b'\n')
			.map_or(0, |newline| newline + 1);
		// a column counts characters, each one leading byte
		let col = before[start..]
			.iter()
			.filter(|byte| !matches!(byte, 0x80..0xC0))
			.count();
		Self {
			path: path.cloned(),
			line_col: Some(LineCol::new(line as u32, col as u32)),
		}
	}

	/// The document at `path`, nowhere in particular.
	pub fn document(path: FwdPath) -> Self {
		Self {
			path: Some(path),
			line_col: None,
		}
	}
}

/// `path:line:col`, the column counted from one, less whatever is unknown.
impl core::fmt::Display for SourcePosition {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match (&self.path, &self.line_col) {
			(Some(path), Some(position)) => {
				write!(f, "{path}:{}:{}", position.line, position.col + 1)
			}
			(Some(path), None) => write!(f, "{path}"),
			(None, Some(position)) => {
				write!(f, "{}:{}", position.line, position.col + 1)
			}
			(None, None) => Ok(()),
		}
	}
}

#[cfg(feature = "serde")]
impl serde::Serialize for SourcePosition {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		serializer.collect_str(self)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn a_position_counts_from_one() {
		let show = |offset: u32| {
			SourcePosition::new(
				Some(&fwd_path!("a.md")),
				"één\nb\u{1F331}c".as_bytes(),
				offset,
			)
			.to_string()
		};
		show(0).xpect_eq("a.md:1:1");
		// a column is a character, however many bytes it takes
		show(2).xpect_eq("a.md:1:2");
		show(6).xpect_eq("a.md:2:1");
		show(11).xpect_eq("a.md:2:3");
		// past the end is the end
		show(99).xpect_eq("a.md:2:4");
		SourcePosition::document(fwd_path!("a.md"))
			.to_string()
			.xpect_eq("a.md");
	}
}
