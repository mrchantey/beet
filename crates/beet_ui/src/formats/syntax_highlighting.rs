//! Tree-sitter based syntax highlighting for code blocks.
//!
//! [`SyntaxHighlighting`] holds a per-language [`Language`] grammar and
//! highlight query source, the query compiled when the language first
//! highlights. Given a language identifier and a source slice,
//! [`SyntaxHighlighting::highlight`] returns a sequence of [`HighlightSpan`]s
//! covering every byte of the input exactly once.
//!
//! Where several patterns capture the same range the last one wins, as in
//! tree-sitter-highlight, so queries list general patterns before specific ones.
//!
//! Capture names are emitted verbatim, with no color resolution: the
//! renderer is responsible for mapping `hl-<capture>` classes to styles.
//!
//! Registered as a [`Resource`] by [`StylePlugin`], and applied via the
//! [`apply_syntax_highlighting`] system in the [`PostParseTree`] schedule.
//!
//! Only enabled with the `syntax_highlighting` feature.

use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::OnceLock;
use streaming_iterator::StreamingIterator;
use tree_sitter::Language;
use tree_sitter::Parser;
use tree_sitter::Query as TsQuery;
use tree_sitter::QueryCursor;
use tree_sitter::QueryError;

/// Registry of tree-sitter grammars used to tokenize fenced code blocks.
///
/// [`Default`] returns a registry pre-populated with rust, javascript,
/// typescript, json, html, bash and diff grammars; this is what [`StylePlugin`]
/// inserts via `init_resource`.
#[derive(Clone, Resource)]
pub struct SyntaxHighlighting {
	languages: HashMap<SmolStr, LanguageEntry>,
}

impl Default for SyntaxHighlighting {
	fn default() -> Self { Self::with_defaults() }
}

impl core::fmt::Debug for SyntaxHighlighting {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("SyntaxHighlighting")
			.field("languages", &self.languages.keys().collect::<Vec<_>>())
			.finish()
	}
}

#[derive(Clone)]
struct LanguageEntry {
	language: Language,
	/// The highlight query's source, compiled into [`Self::query`] on first use.
	query_source: SmolStr,
	/// Compiled when the language first highlights, then shared (`Arc`) by
	/// every later [`highlight`](SyntaxHighlighting::highlight) call and every
	/// clone of the registry. Compiling the large grammar queries (eg rust) is
	/// a quarter of a native launch, so a process that highlights nothing, or
	/// one language, pays for none or one; per code block it dominated a
	/// markdown page's render.
	query: Arc<OnceLock<Result<TsQuery, QueryError>>>,
	aliases: Vec<SmolStr>,
}

impl LanguageEntry {
	/// The compiled highlight query, compiled on the first call.
	fn query(&self) -> Result<&TsQuery, &QueryError> {
		self.query
			.get_or_init(|| TsQuery::new(&self.language, &self.query_source))
			.as_ref()
	}
}

/// A contiguous slice of highlighted source text.
#[derive(Debug, Clone, PartialEq)]
pub struct HighlightSpan {
	/// Owned slice of the original source for this span.
	pub text: SmolStr,
	/// Recognised capture name like `keyword`, or `None` for unstyled
	/// regions between captures.
	pub capture: Option<SmolStr>,
}

impl SyntaxHighlighting {
	/// A highlighter pre-registered with `rust`, `javascript`, `typescript`,
	/// `tsx`, `json`, `html`, `bash` and `diff` (plus common aliases like `rs`,
	/// `ts`, `jsonc`, `sh` and `patch`).
	pub fn with_defaults() -> Self {
		let mut this = Self {
			languages: HashMap::default(),
		};
		this.add_rust();
		this.add_javascript();
		this.add_typescript();
		this.add_json();
		this.add_html();
		this.add_bash();
		this.add_diff();
		this
	}

	/// Register the rust grammar. Upstream's all-caps constant pattern carries
	/// a stray `'` that never matches, so a working one is appended.
	pub fn add_rust(&mut self) -> &mut Self {
		self.add_language(
			"rust",
			tree_sitter_rust::LANGUAGE.into(),
			format!(
				"{}\n{}",
				tree_sitter_rust::HIGHLIGHTS_QUERY,
				r#"((identifier) @constant (#match? @constant "^[A-Z][A-Z\\d_]+$"))"#
			),
			&["rs"],
		)
	}

	/// Register the javascript grammar, the closest there is to BSX.
	pub fn add_javascript(&mut self) -> &mut Self {
		self.add_language(
			"javascript",
			tree_sitter_javascript::LANGUAGE.into(),
			tree_sitter_javascript::HIGHLIGHT_QUERY,
			&["js", "jsx", "mjs", "bsx"],
		)
	}

	/// Register the typescript and tsx grammars. The typescript query covers only
	/// what typescript adds, so it is layered last over the javascript query.
	pub fn add_typescript(&mut self) -> &mut Self {
		let query = format!(
			"{}\n{}",
			tree_sitter_javascript::HIGHLIGHT_QUERY,
			tree_sitter_typescript::HIGHLIGHTS_QUERY
		);
		self.add_language(
			"typescript",
			tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
			query.as_str(),
			&["ts", "mts", "cts"],
		)
		.add_language(
			"tsx",
			tree_sitter_typescript::LANGUAGE_TSX.into(),
			query,
			&[],
		)
	}

	/// Register the json grammar. The grammar treats comments as extras, so
	/// `jsonc` resolves to it too. Upstream lists its key pattern before the
	/// `(string)` pattern that would shadow it, so it is repeated last.
	pub fn add_json(&mut self) -> &mut Self {
		self.add_language(
			"json",
			tree_sitter_json::LANGUAGE.into(),
			format!(
				"{}\n(pair key: (_) @string.special.key)",
				tree_sitter_json::HIGHLIGHTS_QUERY
			),
			&["jsonc"],
		)
	}

	/// Register the html grammar.
	pub fn add_html(&mut self) -> &mut Self {
		self.add_language(
			"html",
			tree_sitter_html::LANGUAGE.into(),
			tree_sitter_html::HIGHLIGHTS_QUERY,
			&["htm"],
		)
	}

	/// Register the bash grammar, covering the posix-shell family.
	pub fn add_bash(&mut self) -> &mut Self {
		self.add_language(
			"bash",
			tree_sitter_bash::LANGUAGE.into(),
			tree_sitter_bash::HIGHLIGHT_QUERY,
			&["sh", "shell", "zsh", "console"],
		)
	}

	/// Register the diff grammar, its lines captured by what they do rather
	/// than upstream's borrowed `string` and `keyword`: `diff.plus` added,
	/// `diff.minus` removed, so a theme colors them as a diff reads.
	pub fn add_diff(&mut self) -> &mut Self {
		self.add_language(
			"diff",
			tree_sitter_diff::LANGUAGE.into(),
			"[(addition) (new_file)] @diff.plus\n\
			 [(deletion) (old_file)] @diff.minus\n\
			 (commit) @constant\n\
			 (location) @attribute\n\
			 (command) @keyword",
			&["patch"],
		)
	}

	/// Register a tree-sitter [`Language`] under `name` with a highlight query,
	/// compiled when the language first highlights, so a query that does not
	/// compile against the language is an error of that
	/// [`highlight`](Self::highlight). Optional `aliases` map alternate
	/// identifiers (eg `rs`) to the same entry.
	pub fn add_language(
		&mut self,
		name: impl Into<SmolStr>,
		language: Language,
		query: impl Into<SmolStr>,
		aliases: &[&str],
	) -> &mut Self {
		let aliases = aliases.iter().map(|s| SmolStr::from(*s)).collect();
		self.languages.insert(name.into(), LanguageEntry {
			language,
			query_source: query.into(),
			query: default(),
			aliases,
		});
		self
	}

	/// Resolve a code-block info string (eg `rust` or `rs`) to a registered
	/// language entry.
	fn resolve_language(&self, name: &str) -> Option<&LanguageEntry> {
		let lower = name.to_ascii_lowercase();
		if let Some(entry) = self.languages.get(lower.as_str()) {
			return Some(entry);
		}
		self.languages
			.values()
			.find(|entry| entry.aliases.iter().any(|a| a.as_str() == lower))
	}

	/// Tokenize `source` for `lang`, returning a complete cover of the input
	/// where each byte appears in exactly one [`HighlightSpan`].
	///
	/// Returns a single unstyled span ([`HighlightSpan::plain`]) if the
	/// language is unknown or parsing produced no tree, so callers can always
	/// render the result.
	///
	/// # Errors
	///
	/// Errors when the language's highlight query does not compile against
	/// its grammar.
	pub fn highlight(
		&self,
		lang: &str,
		source: &str,
	) -> Result<Vec<HighlightSpan>> {
		let Some(entry) = self.resolve_language(lang) else {
			return Ok(vec![HighlightSpan::plain(source)]);
		};
		let query = match entry.query() {
			Ok(query) => query,
			Err(err) => bevybail!(
				"the `{lang}` highlight query does not compile: {err}"
			),
		};
		let mut parser = Parser::new();
		if parser.set_language(&entry.language).is_err() {
			return Ok(vec![HighlightSpan::plain(source)]);
		}
		let Some(tree) = parser.parse(source.as_bytes(), None) else {
			return Ok(vec![HighlightSpan::plain(source)]);
		};

		let capture_names: Vec<&str> = query.capture_names().to_vec();

		// 1. collect captures sorted by start byte (BTreeMap keeps order)
		let mut events: BTreeMap<usize, (usize, u32)> = BTreeMap::new();
		let mut cursor = QueryCursor::new();
		let mut matches =
			cursor.captures(query, tree.root_node(), source.as_bytes());
		while let Some((m, _)) = matches.next() {
			for cap in m.captures {
				let node = cap.node;
				let start = node.start_byte();
				let end = node.end_byte();
				if end <= start {
					continue;
				}
				// keep the longest run for any starting byte; captures of one
				// range arrive in pattern order and the last one wins, as in
				// tree-sitter-highlight, so a query lists general patterns
				// before specific ones
				let entry = events.entry(start).or_insert((end, cap.index));
				if end >= entry.0 {
					*entry = (end, cap.index);
				}
			}
		}

		// 2. flatten to non-overlapping spans by skipping ranges contained
		// inside the previously emitted span.
		let mut spans = Vec::new();
		let mut cursor_byte = 0usize;
		for (start, (end, capture_index)) in events {
			if start < cursor_byte {
				continue;
			}
			if start > cursor_byte {
				spans.push(HighlightSpan {
					text: source[cursor_byte..start].into(),
					capture: None,
				});
			}
			let name = capture_names
				.get(capture_index as usize)
				.copied()
				.unwrap_or("");
			spans.push(HighlightSpan {
				text: source[start..end].into(),
				capture: Some(name.into()),
			});
			cursor_byte = end;
		}
		if cursor_byte < source.len() {
			spans.push(HighlightSpan {
				text: source[cursor_byte..].into(),
				capture: None,
			});
		}
		Ok(spans)
	}
}

impl HighlightSpan {
	/// One unstyled run of `text`.
	pub fn plain(text: &str) -> Self {
		Self {
			text: text.into(),
			capture: None,
		}
	}
}

/// Walk every `<code class="language-X">` element in the world whose only
/// child is a text node, and replace that text node with one span element
/// per highlight run.
///
/// Each emitted span has:
/// - tag `span`
/// - attribute `class="hl-<capture>"` for captured runs (omitted for plain runs)
/// - a single text child carrying the original slice of source
///
/// Idempotent: once a code element's text child has been replaced with
/// span elements, [`ElementView::inner_text`] no longer matches, so the
/// system skips it on subsequent runs. A language whose query does not compile
/// raises its error and leaves the block one unstyled span, and a block in a
/// tree never shown ([`Undrawn`]) stays its text.
pub(crate) fn apply_syntax_highlighting(
	mut commands: Commands,
	highlighter: Res<SyntaxHighlighting>,
	elements: ElementQuery,
	undrawn: AncestorQuery<(), With<Undrawn>>,
) {
	for view in elements.iter() {
		if view.tag() != "code" {
			continue;
		}
		let Some((text_entity, value)) = view.inner_text else {
			continue;
		};
		let Ok(source) = value.as_str() else { continue };
		let Some(lang) = view.iter_classes().find_map(|c| {
			let name = c.strip_prefix("language-").unwrap_or(&c);
			(!name.is_empty()).then(|| SmolStr::from(name))
		}) else {
			continue;
		};
		if undrawn.contains(view.entity) {
			continue;
		}
		let spans =
			highlighter.highlight(&lang, source).unwrap_or_else(|err| {
				commands.handle_command_error::<SyntaxHighlighting>(err);
				vec![HighlightSpan::plain(source)]
			});
		commands.entity(text_entity).despawn();
		for span in spans {
			spawn_highlight_span(&mut commands, view.entity, span);
		}
	}
}

/// Spawn a single highlight span as a child of `parent`. When `span.capture`
/// is set, an `Attribute("class") = "hl-<capture>"` entity is also spawned.
fn spawn_highlight_span(
	commands: &mut Commands,
	parent: Entity,
	span: HighlightSpan,
) {
	let element = commands.spawn((Element::new("span"), ChildOf(parent))).id();
	if let Some(capture) = &span.capture {
		let class = format!("hl-{capture}");
		commands.spawn((
			Attribute::new("class"),
			Value::str(class),
			AttributeOf::new(element),
		));
	}
	commands.spawn((Value::Str(span.text), ChildOf(element)));
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::prelude::StylePlugin;

	#[beet_core::test]
	fn highlights_simple_rust() {
		let hl = SyntaxHighlighting::with_defaults();
		let spans = hl.highlight("rust", "fn main() {}").unwrap();
		// must cover entire source
		spans
			.iter()
			.map(|s| s.text.as_str())
			.collect::<String>()
			.xpect_eq("fn main() {}");
		// fn keyword captured
		spans
			.iter()
			.any(|s| s.capture.as_deref() == Some("keyword"))
			.xpect_true();
	}

	/// A code block is colored where its tree is shown, and left as its text
	/// in one never shown.
	#[beet_core::test]
	fn colors_only_what_is_shown() {
		let mut world = StylePlugin.into_world();
		let shown = world.spawn_empty().id();
		let undrawn = world.spawn(Undrawn).id();
		let mut spans = |page: Entity| {
			world.spawn((
				Element::new("code"),
				Classes::new(["language-rust"]),
				ChildOf(page),
				children![Value::str("fn main() {}")],
			));
			world.run_schedule(PostParseTree);
			world.with_state::<(Query<&Children>, Query<&Element>), _>(
				|(children, elements)| {
					children
						.iter_descendants(page)
						.filter_map(|entity| elements.get(entity).ok())
						.filter(|element| element.tag() == "span")
						.count()
				},
			)
		};
		spans(shown).xpect_greater_than(0);
		spans(undrawn).xpect_eq(0);
	}

	/// Whether `lang`'s query has compiled.
	fn compiled(hl: &SyntaxHighlighting, lang: &str) -> bool {
		hl.resolve_language(lang).unwrap().query.get().is_some()
	}

	/// No query compiles until its language highlights, and then once,
	/// shared by every later block and every clone of the registry.
	#[beet_core::test]
	fn compiles_on_first_use() {
		let hl = SyntaxHighlighting::with_defaults();
		for lang in [
			"rust",
			"javascript",
			"typescript",
			"tsx",
			"json",
			"html",
			"bash",
		] {
			compiled(&hl, lang).xpect_false();
		}
		let clone = hl.clone();
		hl.highlight("rs", "fn main() {}").unwrap();
		let query = hl.resolve_language("rust").unwrap().query().unwrap()
			as *const TsQuery;
		hl.highlight("rust", "let x = 1;").unwrap();
		clone.highlight("rust", "struct Foo;").unwrap();
		(clone.resolve_language("rust").unwrap().query().unwrap()
			as *const TsQuery)
			.xpect_eq(query);
		compiled(&hl, "rust").xpect_true();
		compiled(&hl, "javascript").xpect_false();
	}

	/// Every default grammar's query compiles, now that registration no
	/// longer compiles it.
	#[beet_core::test]
	fn default_queries_compile() {
		let hl = SyntaxHighlighting::with_defaults();
		for lang in [
			"rust",
			"javascript",
			"typescript",
			"tsx",
			"json",
			"html",
			"bash",
			"diff",
		] {
			hl.resolve_language(lang).unwrap().query().unwrap();
		}
	}

	/// A query that does not compile is an error of its first highlight, not
	/// of its registration.
	#[beet_core::test]
	fn bad_query_errors_on_highlight() {
		let mut hl = SyntaxHighlighting::with_defaults();
		hl.add_language(
			"broken",
			tree_sitter_json::LANGUAGE.into(),
			"(nonesuch) @x",
			&[],
		);
		hl.highlight("broken", "{}")
			.unwrap_err()
			.to_string()
			.xpect_contains("`broken` highlight query does not compile");
	}

	#[beet_core::test]
	fn highlights_unknown_lang_passthrough() {
		let hl = SyntaxHighlighting::with_defaults();
		let spans = hl.highlight("nonesuch", "abc").unwrap();
		spans.len().xpect_eq(1);
		spans[0].text.as_str().xpect_eq("abc");
		spans[0].capture.is_none().xpect_true();
	}

	#[beet_core::test]
	fn aliases_resolve() {
		let hl = SyntaxHighlighting::with_defaults();
		hl.highlight("rs", "fn main() {}")
			.unwrap()
			.iter()
			.any(|s| s.capture.as_deref() == Some("keyword"))
			.xpect_true();
	}

	#[beet_core::test]
	fn highlights_jsonc() {
		let hl = SyntaxHighlighting::with_defaults();
		let spans = hl.highlight("jsonc", "{\n\t// hi\n\t\"a\": 1\n}").unwrap();
		let captured = |name: &str| {
			spans.iter().any(|s| s.capture.as_deref() == Some(name))
		};
		captured("comment").xpect_true();
		captured("string.special.key").xpect_true();
		captured("number").xpect_true();
	}

	#[beet_core::test]
	fn highlights_diff() {
		let hl = SyntaxHighlighting::with_defaults();
		let spans = hl
			.highlight("diff", "- pub(crate) fn a()\n+ pub fn a()\n")
			.unwrap();
		let captured = |name: &str, text: &str| {
			spans.iter().any(|span| {
				span.capture.as_deref() == Some(name)
					&& span.text.contains(text)
			})
		};
		captured("diff.minus", "pub(crate)").xpect_true();
		captured("diff.plus", "pub fn").xpect_true();
	}

	#[beet_core::test]
	fn highlights_bash() {
		let hl = SyntaxHighlighting::with_defaults();
		let spans = hl
			.highlight("sh", "# build\nif true; then\n\techo \"hi\"\nfi\n")
			.unwrap();
		let captured = |name: &str| {
			spans.iter().any(|s| s.capture.as_deref() == Some(name))
		};
		captured("comment").xpect_true();
		captured("keyword").xpect_true();
		captured("string").xpect_true();
	}

	#[beet_core::test]
	fn highlights_typescript() {
		let hl = SyntaxHighlighting::with_defaults();
		let spans = hl.highlight(
			"ts",
			"interface Doc {\n\t// hi\n\tcontent?: string\n}\nfunction foo(bar: Doc) {}\n",
		).unwrap();
		let captured = |name: &str, text: &str| {
			spans.iter().any(|s| {
				s.capture.as_deref() == Some(name) && s.text.as_str() == text
			})
		};
		captured("keyword", "interface").xpect_true();
		captured("type", "Doc").xpect_true();
		captured("type.builtin", "string").xpect_true();
		captured("comment", "// hi").xpect_true();
		captured("function", "foo").xpect_true();
		captured("variable.parameter", "bar").xpect_true();
	}

	#[beet_core::test]
	fn last_pattern_wins() {
		let hl = SyntaxHighlighting::with_defaults();
		let captures = |lang: &str, src: &str| {
			hl.highlight(lang, src)
				.unwrap()
				.into_iter()
				.filter_map(|s| Some(format!("{} {}\n", s.capture?, s.text)))
				.collect::<String>()
		};
		// javascript lists its catch-all `(identifier) @variable` first
		captures("js", "new Foo(); baz();")
			.xpect_contains("constructor Foo\n")
			.xpect_contains("function baz\n");
		captures("rust", "/// doc\nconst MAX_LEN: u8 = Foo::BAR;")
			.xpect_contains("comment.documentation /// doc\n")
			.xpect_contains("constant MAX_LEN\n")
			.xpect_contains("type Foo\n");
	}

	#[beet_core::test]
	fn spans_cover_source() {
		let hl = SyntaxHighlighting::with_defaults();
		let src = "let x = 42;\n// comment\n";
		hl.highlight("rust", src)
			.unwrap()
			.iter()
			.map(|s| s.text.as_str())
			.collect::<String>()
			.xpect_eq(src);
	}

	#[cfg(feature = "markdown")]
	#[beet_core::test]
	fn syntax_highlighting_replaces_text_with_spans() {
		use crate::prelude::*;
		use beet_scene::prelude::*;
		let mut app = App::new();
		app.add_plugins(StylePlugin);
		let entity = app.world_mut().spawn_empty().id();
		let bytes = MediaBytes::new_markdown("```rust\nfn main() {}\n```");
		// highlighting is a post-parse pass, which the media parse runs
		ParseContext::new(&mut app.world_mut().entity_mut(entity), &bytes)
			.parse()
			.unwrap();

		// root -> pre -> code -> spans (no plain text child)
		let world = app.world_mut();
		let pre = world.entity_mut(entity).child(0).unwrap().id();
		let code = world.entity_mut(pre).child(0).unwrap().id();
		let code_children: Vec<_> = world
			.entity(code)
			.get::<Children>()
			.map(|c| c.iter().collect())
			.unwrap_or_default();
		(code_children.len() >= 2).xpect_true();
		// every direct child of the code element is a span element
		for child in code_children {
			world
				.entity(child)
				.get::<Element>()
				.unwrap()
				.tag()
				.xpect_eq("span");
		}
	}
}
