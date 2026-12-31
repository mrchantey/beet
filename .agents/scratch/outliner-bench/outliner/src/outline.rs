//! A Rust source file as its symbols: kinds, containment, signatures and docs,
//! a body a text leaf.
use ra_ap_syntax::{
	AstNode, Edition, SourceFile, SyntaxKind, SyntaxNode, TextRange, TextSize,
	ast::{self, HasModuleItem, HasName, HasVisibility},
};
use serde::Serialize;

/// Every symbol of one source file, in source order.
#[derive(Debug, Default, Serialize)]
pub struct Outline {
	/// The `//!` docs of the file.
	pub module_doc: String,
	/// Whether the file parsed with errors.
	pub broken: bool,
	pub symbols: Vec<Symbol>,
}

/// One item, or a field or variant of one.
#[derive(Debug, Serialize)]
pub struct Symbol {
	pub kind: &'static str,
	pub name: String,
	/// The inline modules it sits in.
	pub scope: Vec<String>,
	/// The type or trait holding it, empty for a free item.
	pub container: String,
	pub public: bool,
	/// The source before its name and between its name and body, comments left out.
	pub before: String,
	pub after: String,
	pub doc: String,
	pub attrs: Vec<String>,
	pub body: String,
	/// Its first line past docs and attributes, counted from one.
	pub line: usize,
	/// Whether it is among tests, and whether it runs as one.
	pub test: bool,
	pub is_case: bool,
	pub members: Vec<Symbol>,
}

impl Outline {
	/// Parse `source`, every symbol a test's where `all_tests`.
	pub fn parse(source: &str, all_tests: bool) -> Self {
		let parsed = SourceFile::parse(source, Edition::Edition2024);
		let file = parsed.tree();
		let mut reader = Reader { source, symbols: Vec::new() };
		let scope = Scope { test: all_tests, ..Default::default() };
		for item in file.items() {
			reader.item(item.syntax(), &scope);
		}
		Self {
			module_doc: docs(file.syntax(), SyntaxKind::INNER_DOC_COMMENT),
			broken: !parsed.errors().is_empty(),
			symbols: reader.symbols,
		}
	}
}

/// Where the items being read sit, and what they take from it.
#[derive(Debug, Default, Clone)]
struct Scope {
	modules: Vec<String>,
	container: String,
	test: bool,
	/// The visibility of an item that writes none, a trait's.
	public: bool,
}

struct Reader<'a> {
	source: &'a str,
	symbols: Vec<Symbol>,
}

impl Reader<'_> {
	fn item(&mut self, node: &SyntaxNode, scope: &Scope) {
		if let Some(item) = ast::Impl::cast(node.clone()) {
			return self.implementation(&item, scope);
		}
		if ast::Use::can_cast(node.kind()) {
			if is_public(node, false) {
				let mut symbol = self.symbol("use", String::new(), node, node.text_range().end(), scope);
				symbol.name = symbol.before.trim_start_matches("pub use ").trim_end_matches(';').into();
				self.symbols.push(symbol);
			}
			return;
		}
		let kind = match node.kind() {
			SyntaxKind::FN => "fn",
			SyntaxKind::STRUCT => "struct",
			SyntaxKind::ENUM => "enum",
			SyntaxKind::UNION => "union",
			SyntaxKind::TRAIT => "trait",
			SyntaxKind::TYPE_ALIAS => "type",
			SyntaxKind::CONST => "const",
			SyntaxKind::STATIC => "static",
			SyntaxKind::MODULE => "mod",
			SyntaxKind::MACRO_RULES | SyntaxKind::MACRO_DEF => "macro",
			_ => return,
		};
		let Some(name) = child(node, SyntaxKind::NAME) else { return };
		// the body is a leaf: what follows the head, whichever node holds it
		let body = node.children().find(|part| {
			part.text_range().start() >= name.text_range().end()
				&& (matches!(
					part.kind(),
					SyntaxKind::BLOCK_EXPR
						| SyntaxKind::RECORD_FIELD_LIST
						| SyntaxKind::VARIANT_LIST
						| SyntaxKind::ASSOC_ITEM_LIST
						| SyntaxKind::ITEM_LIST
				) || (matches!(kind, "const" | "static") && ast::Expr::can_cast(part.kind())))
		});
		let head_end = match (kind, &body) {
			("macro", _) => name.text_range().end(),
			(_, Some(body)) => body.text_range().start(),
			_ => node.text_range().end(),
		};
		let mut symbol = self.symbol(kind, name.text().to_string(), node, head_end, scope);
		symbol.public |= kind == "macro" && symbol.attrs.iter().any(|attr| attr == "#[macro_export]");
		let inner = Scope { test: symbol.test, ..scope.clone() };
		match (kind, body) {
			("macro", _) => {
				symbol.body = self.text(TextRange::new(head_end, node.text_range().end())).into();
			}
			(_, None) => {}
			("struct" | "union", Some(body)) => symbol.members = self.members(&body, "field", false),
			("enum", Some(body)) => symbol.members = self.members(&body, "variant", symbol.public),
			("trait", Some(body)) => {
				let inner = Scope { container: symbol.name.clone(), public: symbol.public, ..inner };
				self.symbols.push(symbol);
				return self.items(&body, &inner);
			}
			("mod", Some(body)) => {
				let mut inner = Scope { container: String::new(), public: false, ..inner };
				inner.modules.push(symbol.name.clone());
				self.symbols.push(symbol);
				return self.items(&body, &inner);
			}
			(_, Some(body)) => symbol.body = self.text(body.text_range()).into(),
		}
		self.symbols.push(symbol);
	}

	fn items(&mut self, list: &SyntaxNode, scope: &Scope) {
		for node in list.children() {
			self.item(&node, scope);
		}
	}

	/// An inherent impl lends its type's name to its items, a trait's is one symbol.
	fn implementation(&mut self, item: &ast::Impl, scope: &Scope) {
		let node = item.syntax();
		let body = item.assoc_item_list();
		let owner = item.self_ty().map(|ty| ty.syntax().text().to_string()).unwrap_or_default();
		let head_end = body.as_ref().map_or(node.text_range().end(), |body| body.syntax().text_range().start());
		let mut symbol = self.symbol("impl", String::new(), node, head_end, scope);
		let Some(of) = item.trait_() else {
			if let Some(body) = body {
				let container = owner.split('<').next().unwrap_or_default().to_string();
				let inner = Scope { container, test: symbol.test, public: false, ..scope.clone() };
				self.items(body.syntax(), &inner);
			}
			return;
		};
		symbol.name = format!("{} for {owner}", of.syntax().text());
		symbol.public = true;
		symbol.body = body.map(|body| body.syntax().text().to_string()).unwrap_or_default();
		self.symbols.push(symbol);
	}

	/// A type's fields or variants, each with its own doc.
	fn members(&self, list: &SyntaxNode, kind: &'static str, public: bool) -> Vec<Symbol> {
		let scope = Scope { public, ..Default::default() };
		list.children()
			.filter_map(|node| {
				let name = child(&node, SyntaxKind::NAME)?.text().to_string();
				Some(self.symbol(kind, name, &node, node.text_range().end(), &scope))
			})
			.collect()
	}

	/// `node` as a symbol whose head runs to `head_end`, its body and members unread.
	fn symbol(&self, kind: &'static str, name: String, node: &SyntaxNode, head_end: TextSize, scope: &Scope) -> Symbol {
		let start = head_start(node);
		let named = child(node, SyntaxKind::NAME).map(|name| name.text_range());
		let (before, after) = match named {
			Some(named) => (code(node, start, named.start()), code(node, named.end(), head_end)),
			None => (code(node, start, head_end), String::new()),
		};
		let attrs = node
			.children()
			.filter(|part| part.kind() == SyntaxKind::ATTR)
			.map(|attr| attr.text().to_string())
			.collect::<Vec<_>>();
		let is_case = attrs.iter().any(|attr| runs_as_test(attr));
		Symbol {
			kind,
			name,
			scope: scope.modules.clone(),
			container: scope.container.clone(),
			public: is_public(node, scope.public),
			before,
			after,
			doc: docs(node, SyntaxKind::OUTER_DOC_COMMENT),
			test: scope.test || is_case || attrs.iter().any(|attr| is_test_cfg(attr)),
			is_case,
			attrs,
			body: String::new(),
			line: self.source[..usize::from(start)].matches('\n').count() + 1,
			members: Vec::new(),
		}
	}

	fn text(&self, range: TextRange) -> &str { &self.source[range] }
}

fn child(node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxNode> {
	node.children().find(|part| part.kind() == kind)
}

/// Where an item's own words start, past its docs, comments and attributes.
fn head_start(node: &SyntaxNode) -> TextSize {
	node.children_with_tokens()
		.find(|part| {
			!matches!(
				part.kind(),
				SyntaxKind::ATTR | SyntaxKind::DOC_COMMENT | SyntaxKind::COMMENT | SyntaxKind::WHITESPACE
			)
		})
		.map_or(node.text_range().start(), |part| part.text_range().start())
}

/// The source of a span of `node`, a space where each comment was.
fn code(node: &SyntaxNode, start: TextSize, end: TextSize) -> String {
	node.descendants_with_tokens()
		.filter_map(|part| part.into_token())
		.filter(|token| token.text_range().start() >= start && token.text_range().end() <= end)
		.map(|token| match token.kind() {
			SyntaxKind::COMMENT | SyntaxKind::OUTER_DOC_COMMENT | SyntaxKind::INNER_DOC_COMMENT => " ".into(),
			_ => token.text().to_string(),
		})
		.collect()
}

fn is_public(node: &SyntaxNode, inherited: bool) -> bool {
	match child(node, SyntaxKind::VISIBILITY) {
		Some(written) => written.text() == "pub",
		None => inherited,
	}
}

/// The doc comments of one `kind` directly under `node`, their markers taken off.
fn docs(node: &SyntaxNode, kind: SyntaxKind) -> String {
	node.children()
		.filter(|part| part.kind() == SyntaxKind::DOC_COMMENT)
		.flat_map(|doc| doc.children_with_tokens().filter_map(|part| part.into_token()).collect::<Vec<_>>())
		.filter(|token| token.kind() == kind)
		.map(|token| doc_text(token.text()))
		.collect::<Vec<_>>()
		.join("\n")
}

fn doc_text(comment: &str) -> String {
	if let Some(block) = comment.strip_prefix("/**").or(comment.strip_prefix("/*!")) {
		return block
			.trim_end_matches("*/")
			.lines()
			.map(|line| line.trim_start().trim_start_matches('*').trim_start())
			.collect::<Vec<_>>()
			.join("\n")
			.trim()
			.into();
	}
	let line = &comment[3..];
	line.strip_prefix(' ').unwrap_or(line).trim_end().into()
}

/// Whether an attribute marks a test or bench, by any path, ie `#[beet_core::test]`.
fn runs_as_test(attr: &str) -> bool {
	let path = attr.trim_start_matches("#[").split(['(', ']', '=']).next().unwrap_or_default();
	matches!(path.rsplit("::").next().unwrap_or_default().trim(), "test" | "bench")
}

/// Whether an attribute holds what it is on for a test build.
fn is_test_cfg(attr: &str) -> bool {
	attr.contains("cfg(")
		&& attr.split(|letter: char| !letter.is_alphanumeric() && letter != '_').any(|word| word == "test")
}
