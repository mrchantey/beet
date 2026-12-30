//! [`RustParser`], a Rust file as its symbols.
//!
//! The syntax tree is rust-analyzer's, which reads a file with errors in it
//! and keeps every comment. None of its types leave this file, so another
//! reader replaces it here alone.
use crate::prelude::*;
use beet_core::prelude::*;
use core::ops::Range;
use ra_ap_parser::Edition;
use ra_ap_parser::LexedStr;
use ra_ap_parser::StrStep;
use ra_ap_parser::TopEntryPoint;
use ra_ap_syntax::AstNode;
use ra_ap_syntax::SyntaxKind;
use ra_ap_syntax::SyntaxNode;
use ra_ap_syntax::TextRange;
use ra_ap_syntax::TextSize;
use ra_ap_syntax::ast;
use rowan::GreenNodeBuilder;

/// Reads Rust as a scene of its [`Symbol`]s, or as the [`SymbolOutline`]
/// alone ([`Self::outline`]).
#[derive(Debug, Default, Clone)]
pub struct RustParser;

impl DocParser for RustParser {
	fn media_types(&self) -> Vec<MediaType> { vec![MediaType::Rust] }

	fn parse(
		&mut self,
		bytes: &MediaBytes,
		_parsers: &DocParsers,
	) -> Result<ParsedDocument, ParseError> {
		Self::outline(bytes.as_utf8()?).into_document()?.xok()
	}
}

impl Installer for RustParser {
	fn install(self, app: &mut App) { DocParsers::register_on(app, self); }
}

impl RustParser {
	/// The symbols of `source`.
	pub fn outline(source: &str) -> SymbolOutline {
		let (file, has_errors) = Self::tree(source);
		SymbolOutline {
			root: OutlinedSymbol {
				symbol: Symbol {
					kind: SymbolKind::Module,
					public: true,
					doc: docs(&file, SyntaxKind::INNER_DOC_COMMENT),
					..default()
				},
				span: 0..source.len() as u32,
				body: None,
				members: Holder::default().items(&file),
			},
			has_errors,
		}
	}

	/// The syntax tree of `source`, and whether the lexer or the parser met an
	/// error in it.
	///
	/// The steps of `SourceFile::parse`, whose `Parse` is dropped on a thread
	/// it spawns, which wasm cannot. It also validates what it parsed, which
	/// finds more errors, ie a malformed literal, in the same tree.
	fn tree(source: &str) -> (SyntaxNode, bool) {
		let edition = Edition::Edition2024;
		let lexed = LexedStr::new(edition, source);
		let output = TopEntryPoint::SourceFile.parse(&lexed.to_input(edition));
		let mut has_errors = lexed.errors().next().is_some();
		let raw = |kind: SyntaxKind| rowan::SyntaxKind(kind.into());
		let mut builder = GreenNodeBuilder::new();
		lexed.intersperse_trivia(&output, &mut |step| match step {
			StrStep::Token { kind, text } => builder.token(raw(kind), text),
			StrStep::Enter { kind } => builder.start_node(raw(kind)),
			StrStep::Exit => builder.finish_node(),
			StrStep::Error { .. } => has_errors = true,
		});
		(SyntaxNode::new_root(builder.finish()), has_errors)
	}
}

/// What a symbol takes from the one holding it.
#[derive(Debug, Default, Clone)]
struct Holder {
	/// Whether it is a type or a trait, whose functions are methods.
	is_type: bool,
	/// Whether a member writing no visibility is public, as a trait's is.
	public: bool,
	cfg: Vec<SmolStr>,
	among_tests: bool,
}

impl Holder {
	/// What `symbol` hands to what it holds.
	fn of(symbol: &Symbol, is_type: bool, public: bool) -> Self {
		Self {
			is_type,
			public,
			cfg: symbol.cfg.clone(),
			among_tests: symbol.among_tests,
		}
	}

	/// Every symbol directly under `list`.
	fn items(&self, list: &SyntaxNode) -> Vec<OutlinedSymbol> {
		list.children()
			.filter_map(|node| self.item(&node))
			.collect()
	}

	/// `node` as a symbol, `None` where it declares nothing of its own, ie a
	/// private import or a macro called.
	fn item(&self, node: &SyntaxNode) -> Option<OutlinedSymbol> {
		let kind = match node.kind() {
			SyntaxKind::FN if self.is_type => SymbolKind::Method,
			SyntaxKind::FN => SymbolKind::Function,
			SyntaxKind::STRUCT | SyntaxKind::UNION => SymbolKind::Struct,
			SyntaxKind::ENUM => SymbolKind::Enum,
			SyntaxKind::VARIANT => SymbolKind::EnumMember,
			SyntaxKind::RECORD_FIELD => SymbolKind::Field,
			SyntaxKind::TRAIT => SymbolKind::Interface,
			SyntaxKind::TYPE_ALIAS => SymbolKind::TypeAlias,
			SyntaxKind::CONST | SyntaxKind::STATIC => SymbolKind::Constant,
			SyntaxKind::MODULE => SymbolKind::Module,
			SyntaxKind::MACRO_RULES | SyntaxKind::MACRO_DEF => {
				SymbolKind::Macro
			}
			SyntaxKind::IMPL => SymbolKind::Implementation,
			SyntaxKind::USE if self.is_public(node) => SymbolKind::Reexport,
			_ => return None,
		};
		let name = Self::name(node, kind)?;
		let start = head_start(node);
		let body = Self::body(node, kind);
		let end = body
			.as_ref()
			.map_or(node.text_range().end(), |body| body.start());
		let mut symbol = Symbol {
			kind,
			name,
			signature: signature(node, start, end),
			..self.annotated(node)
		};
		if kind == SymbolKind::Macro {
			symbol.public |= symbol
				.attributes
				.iter()
				.any(|attr| attr == "#[macro_export]");
		}
		// what holds symbols is read as them, anything else held as text
		let members = child(node, |kind| {
			matches!(
				kind,
				SyntaxKind::RECORD_FIELD_LIST
					| SyntaxKind::VARIANT_LIST
					| SyntaxKind::ASSOC_ITEM_LIST
					| SyntaxKind::ITEM_LIST
			)
		})
		.map(|list| {
			let is_type = matches!(
				kind,
				SymbolKind::Interface | SymbolKind::Implementation
			);
			let public = symbol.public
				&& matches!(
					kind,
					SymbolKind::Interface
						| SymbolKind::Enum | SymbolKind::EnumMember
				);
			Holder::of(&symbol, is_type, public).items(&list)
		});
		if let (None, Some(body)) = (&members, body) {
			symbol.body = text(node, body);
		}
		OutlinedSymbol {
			symbol,
			span: bytes(TextRange::new(start, node.text_range().end())),
			body: body.map(bytes),
			members: members.unwrap_or_default(),
		}
		.xsome()
	}

	/// What `node` is called, an implementation by its trait and type and a
	/// reexport by what it gives out.
	fn name(node: &SyntaxNode, kind: SymbolKind) -> Option<SmolStr> {
		match kind {
			SymbolKind::Implementation => {
				let item = ast::Impl::cast(node.clone())?;
				let owner =
					one_line(&item.self_ty()?.syntax().text().to_string());
				let of = item
					.trait_()
					.map(|of| one_line(&of.syntax().text().to_string()));
				SmolStr::from(match of {
					Some(of) => format!("{of} for {owner}"),
					None => owner,
				})
			}
			SymbolKind::Reexport => {
				child(node, |kind| kind == SyntaxKind::USE_TREE)?
					.text()
					.to_string()
					.xmap(|tree| one_line(&tree))
					.into()
			}
			_ => child(node, |kind| kind == SyntaxKind::NAME)?
				.text()
				.to_string()
				.into(),
		}
		.xsome()
	}

	/// Where the body of `node` is: a block, its members, a constant's value
	/// or a macro's rules.
	fn body(node: &SyntaxNode, kind: SymbolKind) -> Option<TextRange> {
		if kind == SymbolKind::Macro {
			let name = child(node, |kind| kind == SyntaxKind::NAME)?;
			return TextRange::new(
				name.text_range().end(),
				node.text_range().end(),
			)
			.xsome();
		}
		node.children()
			.find(|part| match part.kind() {
				SyntaxKind::BLOCK_EXPR
				| SyntaxKind::RECORD_FIELD_LIST
				| SyntaxKind::VARIANT_LIST
				| SyntaxKind::ASSOC_ITEM_LIST
				| SyntaxKind::ITEM_LIST => kind != SymbolKind::EnumMember,
				part_kind => {
					kind == SymbolKind::Constant
						&& ast::Expr::can_cast(part_kind)
				}
			})
			.map(|part| part.text_range())
	}

	/// What the docs, attributes and visibility of `node` say of it.
	fn annotated(&self, node: &SyntaxNode) -> Symbol {
		let attributes = node
			.children()
			.filter(|part| part.kind() == SyntaxKind::ATTR)
			.map(|attr| SmolStr::from(one_line(&attr.text().to_string())))
			.collect::<Vec<_>>();
		let runs_as_test =
			attributes.iter().any(|attr| is_test_attribute(attr));
		let conditions = attributes
			.iter()
			.filter_map(|attr| attr.strip_prefix("#[cfg(")?.strip_suffix(")]"))
			.map(SmolStr::from)
			.collect::<Vec<_>>();
		Symbol {
			public: self.is_public(node),
			doc: docs(node, SyntaxKind::OUTER_DOC_COMMENT),
			among_tests: self.among_tests
				|| runs_as_test
				|| conditions.iter().any(|cfg| !may_be(cfg, true)),
			runs_as_test,
			cfg: self.cfg.iter().cloned().chain(conditions).collect(),
			attributes,
			..default()
		}
	}

	fn is_public(&self, node: &SyntaxNode) -> bool {
		child(node, |kind| kind == SyntaxKind::VISIBILITY)
			.map_or(self.public, |written| written.text() == "pub")
	}
}

/// The first child of `node` of a kind `matches` takes.
fn child(
	node: &SyntaxNode,
	matches: impl Fn(SyntaxKind) -> bool,
) -> Option<SyntaxNode> {
	node.children().find(|part| matches(part.kind()))
}

/// Where a declaration's own words start, past its docs, comments and
/// attributes.
fn head_start(node: &SyntaxNode) -> TextSize {
	node.children_with_tokens()
		.find(|part| {
			!matches!(
				part.kind(),
				SyntaxKind::ATTR
					| SyntaxKind::DOC_COMMENT
					| SyntaxKind::COMMENT
					| SyntaxKind::WHITESPACE
			)
		})
		.map_or(node.text_range().start(), |part| part.text_range().start())
}

fn bytes(range: TextRange) -> Range<u32> {
	range.start().into()..range.end().into()
}

/// The source of `node` in `range`.
fn text(node: &SyntaxNode, range: TextRange) -> String {
	node.text()
		.slice(range - node.text_range().start())
		.to_string()
}

/// The source of `node` from `start` to `end` on one line, comments left out
/// and the mark ending or opening what follows it with them.
fn signature(node: &SyntaxNode, start: TextSize, end: TextSize) -> SmolStr {
	node.descendants_with_tokens()
		.filter_map(|part| part.into_token())
		.filter(|token| {
			token.text_range().start() >= start
				&& token.text_range().end() <= end
		})
		.map(|token| match token.kind() {
			SyntaxKind::COMMENT
			| SyntaxKind::OUTER_DOC_COMMENT
			| SyntaxKind::INNER_DOC_COMMENT => " ".to_string(),
			_ => token.text().to_string(),
		})
		.collect::<String>()
		.xmap(|source| one_line(&source))
		.trim_end_matches([';', '=', ' '])
		.into()
}

/// `source` with each run of whitespace one space, and none inside a bracket
/// or before the comma a wrapped list ends with.
pub(super) fn one_line(source: &str) -> String {
	source
		.split_whitespace()
		.collect::<Vec<_>>()
		.join(" ")
		.replace("( ", "(")
		.replace(", )", ")")
		.replace(" )", ")")
		.replace("< ", "<")
		.replace(", >", ">")
}

/// The doc comments of one `kind` directly under `node`, markers left out.
fn docs(node: &SyntaxNode, kind: SyntaxKind) -> String {
	node.children()
		.filter(|part| part.kind() == SyntaxKind::DOC_COMMENT)
		.flat_map(|doc| {
			doc.children_with_tokens()
				.filter_map(|part| part.into_token())
				.filter(|token| token.kind() == kind)
				.map(|token| doc_text(token.text()))
				.collect::<Vec<_>>()
		})
		.collect::<Vec<_>>()
		.join("\n")
}

/// What one doc comment says, a line's or a block's.
fn doc_text(comment: &str) -> String {
	match comment
		.strip_prefix("/**")
		.or_else(|| comment.strip_prefix("/*!"))
	{
		Some(block) => block
			.trim_end_matches("*/")
			.lines()
			.map(|line| line.trim_start().trim_start_matches('*').trim_start())
			.collect::<Vec<_>>()
			.join("\n")
			.trim()
			.to_string(),
		None => {
			let line =
				comment.trim_start_matches("///").trim_start_matches("//!");
			line.strip_prefix(' ')
				.unwrap_or(line)
				.trim_end()
				.to_string()
		}
	}
}

/// Whether `attribute` has what it is on run as a test or a bench, by any
/// path, ie `#[beet_core::test]`.
fn is_test_attribute(attribute: &str) -> bool {
	attribute
		.trim_start_matches("#[")
		.split(['(', ']', '='])
		.next()
		.and_then(|path| path.rsplit("::").next())
		.is_some_and(|name| matches!(name.trim(), "test" | "bench"))
}

/// Whether the condition `cfg` may come out as `wanted` in a build that is no
/// test's, any other option it names being on or off.
fn may_be(cfg: &str, wanted: bool) -> bool {
	let cfg = cfg.trim();
	let list = |name: &str| {
		cfg.strip_prefix(name)?
			.trim_start()
			.strip_prefix('(')?
			.strip_suffix(')')
			.map(conditions)
	};
	if let Some(parts) = list("not") {
		parts.into_iter().all(|part| may_be(part, !wanted))
	} else if let Some(parts) = list("all") {
		match wanted {
			true => parts.into_iter().all(|part| may_be(part, true)),
			false => parts.into_iter().any(|part| may_be(part, false)),
		}
	} else if let Some(parts) = list("any") {
		match wanted {
			true => parts.into_iter().any(|part| may_be(part, true)),
			false => parts.into_iter().all(|part| may_be(part, false)),
		}
	} else {
		cfg != "test" || !wanted
	}
}

/// The conditions `list` holds, split at each comma outside any bracket or
/// string.
fn conditions(list: &str) -> Vec<&str> {
	let (mut depth, mut quoted) = (0, false);
	list.split(move |letter: char| {
		match letter {
			'"' => quoted = !quoted,
			'(' if !quoted => depth += 1,
			')' if !quoted => depth -= 1,
			_ => {}
		}
		letter == ',' && depth == 0 && !quoted
	})
	.filter(|part| !part.trim().is_empty())
	.collect()
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// The tree is the one the library builds, natively, where it can.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	fn builds_the_librarys_tree() {
		for source in [
			include_str!("rust_parser.rs"),
			"#!/usr/bin/env run\n//! docs\nfn main() { 1.max(2) }\n",
			"struct Till { coins: \nfn ring( {",
			"fn main() { \"unended }",
			"",
		] {
			let parsed = ra_ap_syntax::SourceFile::parse(
				source,
				ra_ap_syntax::Edition::Edition2024,
			);
			let (tree, has_errors) = RustParser::tree(source);
			(*tree.green() == *parsed.syntax_node().green()).xpect_true();
			has_errors.xpect_eq(!parsed.errors().is_empty());
		}
	}

	/// REGRESSION: a condition naming tests was read as needing them, so what
	/// is built for anything but a test was told as a test's.
	#[beet_core::test]
	fn tells_what_only_a_test_builds() {
		for (cfg, among_tests) in [
			("test", true),
			("all(test, unix)", true),
			("all(unix, any(test))", true),
			("not(not(test))", true),
			("not(any(not(test), unix))", true),
			("not(test)", false),
			("any(test, feature = \"std\")", false),
			("not(all(test, unix))", false),
			("feature = \"test\"", false),
			("any(feature = \"a,(b\", test)", false),
			("unix", false),
		] {
			symbols(&format!("#[cfg({cfg})] fn ring() {{}}"))[0]
				.symbol
				.among_tests
				.xpect_eq(among_tests);
		}
	}

	/// The symbols `source` holds at its top.
	fn symbols(source: &str) -> Vec<OutlinedSymbol> {
		let outline = RustParser::outline(source);
		outline.has_errors.xpect_false();
		outline.root.members
	}

	#[beet_core::test]
	fn outlines_a_type_with_its_members() {
		let source = r#"
//! A shopping list.

/// Something to buy.
#[derive(Debug)]
pub struct Item {
	/// What it is.
	pub name: String,
	count: u32,
}

impl Item {
	/// Buy `count` of it.
	pub fn buy(
		&mut self,
		count: u32, // at least one
	) -> bool { self.count >= count }
}
"#;
		let outline = RustParser::outline(source);
		outline
			.root
			.symbol
			.doc
			.as_str()
			.xpect_eq("A shopping list.");
		let [item, buying] = outline.root.members.as_slice() else {
			panic!("a struct and its implementation");
		};
		item.symbol.kind.xpect_eq(SymbolKind::Struct);
		item.symbol.signature.as_str().xpect_eq("pub struct Item");
		item.symbol.doc.as_str().xpect_eq("Something to buy.");
		source[item.span.start as usize..]
			.starts_with("pub struct Item {")
			.xpect_true();
		item.members
			.iter()
			.map(|field| (field.symbol.name.as_str(), field.symbol.public))
			.collect::<Vec<_>>()
			.xpect_eq(vec![("name", true), ("count", false)]);
		buying.symbol.kind.xpect_eq(SymbolKind::Implementation);
		let buy = &buying.members[0].symbol;
		buy.kind.xpect_eq(SymbolKind::Method);
		buy.signature
			.as_str()
			.xpect_eq("pub fn buy(&mut self, count: u32) -> bool");
		buy.body.as_str().xpect_eq("{ self.count >= count }");
	}

	#[beet_core::test]
	fn names_each_kind() {
		symbols(
			"pub trait Shop { type Currency; fn open(&self); }
			enum Aisle { Fruit, Named { name: String } }
			impl Default for Aisle { fn default() -> Self { Self::Fruit } }
			const LIMIT: u32 = 3;
			type Basket = Vec<Item>;
			mod till { fn ring() {} }
			macro_rules! total { () => {}; }
			pub use till::*;
			use std::fmt;",
		)
		.into_iter()
		.map(|item| (item.symbol.kind, item.symbol.name.to_string()))
		.collect::<Vec<_>>()
		.xpect_eq(vec![
			(SymbolKind::Interface, "Shop".into()),
			(SymbolKind::Enum, "Aisle".into()),
			(SymbolKind::Implementation, "Default for Aisle".into()),
			(SymbolKind::Constant, "LIMIT".into()),
			(SymbolKind::TypeAlias, "Basket".into()),
			(SymbolKind::Module, "till".into()),
			(SymbolKind::Macro, "total".into()),
			(SymbolKind::Reexport, "till::*".into()),
		]);
	}

	#[beet_core::test]
	fn a_condition_reaches_what_it_holds() {
		let items = symbols(
			r#"#[cfg(unix)] impl Till { fn open() {} }
			#[cfg(windows)] impl Till { fn open() {} }
			struct Counter { #[cfg(test)] rings: u32 }"#,
		);
		items[0].members[0]
			.symbol
			.cfg
			.xpect_eq(vec![SmolStr::from("unix")]);
		items[1].members[0]
			.symbol
			.cfg
			.xpect_eq(vec![SmolStr::from("windows")]);
		items[2].members[0].symbol.among_tests.xpect_true();
		items[2].symbol.among_tests.xpect_false();
	}

	#[beet_core::test]
	fn reads_syntax_a_macro_takes() {
		// `symbols` refuses a document read with an error
		let items = symbols(
			"#[extend::ext] pub impl World { fn todo(&self) {} }
			type Handler = Box<dyn 'static + Send + Fn(u32) -> bool>;
			fn drive(#[field] speed: f32) {}",
		);
		items[0].members[0].symbol.name.as_str().xpect_eq("todo");
		items.len().xpect_eq(3);
	}

	#[beet_core::test]
	fn parses_to_a_scene() {
		let source = "/// A list.\npub struct List { pub items: u32 }";
		let document = RustParser
			.parse(
				&MediaBytes::new(MediaType::Rust, source.as_bytes().to_vec()),
				&ScenePlugin::parsers(),
			)
			.unwrap();
		let keys = document.body.entities.keys().cloned().collect::<Vec<_>>();
		keys.len().xpect_eq(3);
		let list = &document.body.entities[&keys[1]];
		list.get_typed::<Symbol>()
			.unwrap()
			.name
			.as_str()
			.xpect_eq("List");
		document.body.entities[&keys[2]]
			.get(DefId::of::<ChildOf>().as_str())
			.unwrap()
			.xpect_eq(keys[1].reference());
		let span = document.spans.get(&keys[1]).unwrap().clone();
		(&source[span.start as usize..span.end as usize])
			.xpect_eq("pub struct List { pub items: u32 }");
	}
}
