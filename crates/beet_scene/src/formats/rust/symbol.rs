//! [`Symbol`], a declaration inside a source document, and the
//! [`SymbolOutline`] a parser reads a whole document into.
use beet_core::prelude::*;
use core::ops::Range;

/// What a [`Symbol`] is, in LSP's words where it has one, so a reader needs
/// none of the language's own, which [`Symbol::signature`] holds.
#[derive(
	Debug,
	Default,
	Clone,
	Copy,
	PartialEq,
	Eq,
	Hash,
	Reflect,
	Serialize,
	Deserialize,
)]
#[reflect(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SymbolKind {
	/// A module, a source document itself among them.
	#[default]
	Module,
	/// A struct or a union.
	Struct,
	/// An enum.
	Enum,
	/// A variant of an enum.
	EnumMember,
	/// A named field.
	Field,
	/// A trait.
	Interface,
	/// A function no type holds.
	Function,
	/// A function a type or a trait holds.
	Method,
	/// A constant or a static.
	Constant,
	/// Another name for a type, or a trait's associated one.
	TypeAlias,
	/// A macro.
	Macro,
	/// What a type implements, of a trait or of its own.
	Implementation,
	/// Another module's symbols, given out as this one's.
	Reexport,
}

/// A declaration inside a source document. What it holds are its children, and
/// where it was written the document's [`SourceMap`].
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Symbol {
	/// What it is.
	pub kind: SymbolKind,
	/// Its name, an implementation's the type's, after its trait's where it
	/// is of one, ie `Default for Todo`. Empty for the document itself, whose
	/// name is its path's.
	pub name: SmolStr,
	/// Whether it is public without condition, ie `pub` and never
	/// `pub(crate)`.
	pub public: bool,
	/// The source declaring it, on one line, without its docs, attributes,
	/// comments, members or body.
	pub signature: SmolStr,
	/// Its attributes as written, docs left out.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub attributes: Vec<SmolStr>,
	/// Its docs, comment markers left out.
	pub doc: String,
	/// The conditions it is built under, outermost first: those of every
	/// symbol holding it, then its own. Part of its identity, one name being
	/// declared once per target.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub cfg: Vec<SmolStr>,
	/// Whether it is built for tests alone.
	pub among_tests: bool,
	/// Whether it runs as a test or a bench.
	pub runs_as_test: bool,
	/// Its body as written, empty where it has none or its members are
	/// symbols.
	pub body: String,
}

/// A source document as its symbols, the shape every language's parser
/// answers. Read with no world by a tool, and lowered to a scene
/// ([`Self::into_document`]) for a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolOutline {
	/// The document itself, a [`SymbolKind::Module`] holding every other.
	pub root: OutlinedSymbol,
	/// Whether part of the document could not be read.
	pub has_errors: bool,
}

/// A [`Symbol`], where it was written and what it holds.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct OutlinedSymbol {
	/// The symbol.
	pub symbol: Symbol,
	/// Its bytes in the document, docs and attributes left out.
	pub span: Range<u32>,
	/// The bytes of its body or its members, brackets included, `None` where
	/// it has neither.
	pub body: Option<Range<u32>>,
	/// What it holds, in source order.
	pub members: Vec<OutlinedSymbol>,
}

impl Symbol {
	/// The first sentence of its docs, a link in them reading as its text.
	pub fn summary(&self) -> String {
		/// The longest a sentence runs, in characters.
		const MAX: usize = 200;
		let paragraph = self
			.doc
			.lines()
			.map(str::trim)
			.filter(|line| !line.starts_with('#'))
			.skip_while(|line| line.is_empty())
			.take_while(|line| !line.is_empty())
			.collect::<Vec<_>>()
			.join(" ")
			.xmap(|text| unlinked(&text));
		let sentence = paragraph
			.char_indices()
			.zip(paragraph.chars().skip(1))
			.find(|((_, mark), next)| {
				matches!(mark, '.' | '!' | '?') && next.is_whitespace()
			})
			.map_or(paragraph.as_str(), |((index, _), _)| &paragraph[..=index]);
		match sentence.char_indices().nth(MAX) {
			None => sentence.to_string(),
			Some(_) => {
				let kept = sentence.chars().take(MAX - 2).collect::<String>();
				format!("{}..", kept.trim_end())
			}
		}
	}

	/// The trait and the type of an implementation of one.
	pub fn implements(&self) -> Option<(&str, &str)> {
		match self.kind {
			SymbolKind::Implementation => self.name.split_once(" for "),
			_ => None,
		}
	}

	/// Its signature either side of its name.
	pub fn around_name(&self) -> Option<(&str, &str)> {
		let is_word = |letter: char| letter.is_alphanumeric() || letter == '_';
		self.signature
			.match_indices(self.name.as_str())
			.map(|(start, name)| {
				(
					&self.signature[..start],
					&self.signature[start + name.len()..],
				)
			})
			.find(|(before, after)| {
				(before.is_empty() || before.ends_with(' '))
					&& !after.starts_with(is_word)
			})
	}
}

/// `text` with each link to a symbol or to no web page as its text, its
/// target meaning nothing outside the docs it was written in.
fn unlinked(text: &str) -> String {
	let mut out = String::new();
	let mut rest = text;
	while let Some(open) = rest.find('[') {
		out.push_str(&rest[..open]);
		rest = &rest[open..];
		let Some(close) = rest.find(']') else { break };
		let (label, after) = (&rest[1..close], &rest[close + 1..]);
		// what the label names, in brackets of either kind
		let target = match after.chars().next() {
			Some('(') => after.find(')'),
			Some('[') => after.find(']'),
			_ => None,
		}
		.map(|end| &after[..=end]);
		let is_code =
			label.len() > 2 && label.starts_with('`') && label.ends_with('`');
		let is_local = target.is_some_and(|target| {
			target.starts_with('(')
				&& !target.starts_with("(http:")
				&& !target.starts_with("(https:")
		});
		match is_code || is_local {
			true => {
				out.push_str(label);
				rest = &after[target.map_or(0, str::len)..];
			}
			false => {
				out.push('[');
				rest = &rest[1..];
			}
		}
	}
	out.push_str(rest);
	out
}

impl SymbolOutline {
	/// A scene of an entity per symbol, each a child of the one holding it.
	pub fn into_document(self) -> Result<ParsedDocument> {
		let mut document = ParsedDocument::default();
		self.root.lower(None, &mut document)?;
		document.xok()
	}
}

impl OutlinedSymbol {
	fn lower(
		self,
		parent: Option<&EntityKey>,
		document: &mut ParsedDocument,
	) -> Result {
		let key = EntityKey::minted(document.body.entities.len() as u32);
		let mut entity = EntityBody::default().with_typed(&self.symbol)?;
		if let Some(parent) = parent {
			entity.insert(DefId::of::<ChildOf>().as_str(), parent.reference());
		}
		document.body.entities.insert(key.clone(), entity);
		document.spans.insert(key.clone(), self.span);
		for member in self.members {
			member.lower(Some(&key), document)?;
		}
		Ok(())
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	fn a_summary_is_a_sentence() {
		let summary = |doc: &str| {
			Symbol {
				doc: doc.into(),
				..default()
			}
			.summary()
		};
		summary("").xpect_eq("");
		summary("# Beets\n\nA red\nroot. It keeps.\n\nMore.")
			.xpect_eq("A red root.");
		summary(
			"Reads [`Beet`](super::Beet), a [root](self::root) or [`Red`].",
		)
		.xpect_eq("Reads `Beet`, a root or `Red`.");
		summary("On [the web](https://beet.org), ie v1.2")
			.as_str()
			.xpect_eq("On [the web](https://beet.org), ie v1.2");
		summary(&"a ".repeat(200)).len().xpect_eq(199);
	}

	#[beet_core::test]
	fn a_signature_opens_at_its_name() {
		let symbol = Symbol {
			name: "read".into(),
			signature: "pub(crate) fn read(ready: bool) -> read".into(),
			..default()
		};
		symbol
			.around_name()
			.xpect_eq(Some(("pub(crate) fn ", "(ready: bool) -> read")));
	}
}
