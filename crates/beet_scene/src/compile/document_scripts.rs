//! [`DocumentScripts`]: a document's scripts are sandboxed, or files.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy_reflect::TypeRegistry;
use core::any::TypeId;

/// What a document may hold of script, checked as it compiles.
///
/// A beet script is sandboxed and runs wherever beet does, so markup that would
/// run one in the page itself is refused where it is written: an inline `<script>`, an
/// `on*` attribute, a `srcdoc` and a literal `javascript:` address, none of which
/// a browser would run under the policy its router answers it with. A script file
/// is the exception, for the browser alone.
///
/// Neither a script a type of its element runs ([`ScriptRunner`], ie `bx:run`) nor
/// a block of data, ie `application/ld+json`, is one. An element holding a
/// component this binary never registered is passed over, since that may be what
/// runs it.
pub(super) struct DocumentScripts {
	written: BodyElements,
	bound: HashSet<EntityKey>,
}

impl DocumentScripts {
	/// How to write what was refused.
	const INSTEAD: &'static str = "a beet script is sandboxed and runs wherever beet does: \
		answer an event with `bx:event:click=\"..\"` on its element, or run one as the scene \
		loads with `<script bx:run>`. A script file is the exception, for the browser alone, \
		and has all the page's access: `<script src=\"/scripts/tree.js\"></script>`";

	/// Refuse `body` where it runs a script in its page, with the entity that
	/// would.
	pub fn refuse(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		body: &SceneBody,
	) -> core::result::Result<(), (EntityKey, BevyError)> {
		let at_root = |err: BevyError| (EntityKey::ROOT, err);
		let scripts = Self::new(registry, def_ids, body).map_err(at_root)?;
		for (key, attribute, _, element) in scripts.written.attributes() {
			let text = match scripts.bound.contains(key) {
				true => default(),
				false => scripts
					.written
					.value(key)
					.map(ToString::to_string)
					.unwrap_or_default(),
			};
			let tag = element.tag();
			if html_ext::attribute_runs_script(tag, attribute, &text) {
				let name = attribute.as_str();
				let is = match name.eq_ignore_ascii_case("srcdoc") {
					true => "is a document that may hold scripts",
					false => "is a script of the page's own",
				};
				return Err((
					key.clone(),
					bevyhow!(
						"the `{name}` of a `<{tag}>` {is}, which no page runs: {}",
						Self::INSTEAD
					),
				));
			}
		}
		for (key, element) in scripts.written.elements() {
			if element.tag().eq_ignore_ascii_case("script")
				&& !Self::is_run_by_beet(registry, def_ids, body, key)
				&& scripts.is_inline(key)
			{
				return Err((
					key.clone(),
					bevyhow!(
						"this is an inline `<script>`, which no page runs: {}",
						Self::INSTEAD
					),
				));
			}
		}
		Ok(())
	}

	fn new(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		body: &SceneBody,
	) -> Result<Self> {
		Self {
			written: BodyElements::new(registry, def_ids, body)?,
			bound: SceneMetaHoist::components::<FieldRef>(
				registry, def_ids, body,
			)?
			.into_iter()
			.map(|(key, _)| key)
			.collect(),
		}
		.xok()
	}

	/// Whether a component of the entity at `key` runs its text, or may.
	fn is_run_by_beet(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		body: &SceneBody,
		key: &EntityKey,
	) -> bool {
		body.entities.get(key).is_some_and(|entity| {
			entity.iter().any(|(name, _)| {
				match def_ids.resolve_key(registry, name) {
					Ok(Some(registration)) => {
						registration.data::<ReflectScriptRunner>().is_some()
							|| registration.type_id()
								== TypeId::of::<Unregistered>()
					}
					_ => true,
				}
			})
		})
	}

	/// Whether the `<script>` at `key` holds a program the browser would run: no
	/// address, which an svg's names by its `href`, no type saying it is data, and
	/// text of its own.
	fn is_inline(&self, key: &EntityKey) -> bool {
		let addresses: &[&str] = match self.written.is_within(key, "svg") {
			true => &["href", "xlink:href"],
			false => &["src"],
		};
		if addresses
			.iter()
			.any(|name| self.written.attribute(key, name).is_some())
		{
			return false;
		}
		let is_data = self
			.written
			.attribute(key, "type")
			.filter(|key| !self.bound.contains(*key))
			.and_then(|key| self.written.text(key))
			.is_some_and(|name| !html_ext::script_type_runs(name));
		!is_data
			&& self.written.content(key).any(|part| {
				self.bound.contains(part)
					|| self.written.value(part).is_some_and(|value| {
						!value.to_string().trim().is_empty()
					})
			})
	}

	/// Call names that only set a field on the record the entity reads, in place,
	/// so a runtime keeping one inline record answers them without the `records`
	/// feature: the field-setter convention (`set_field`/`with_field`).
	const FIELD_SETTERS: &'static [&'static str] = &["set_field", "with_field"];

	/// Keywords that take a parenthesized head without being a call.
	const KEYWORDS: &'static [&'static str] = &[
		"if", "for", "while", "switch", "catch", "return", "function", "await",
		"yield", "typeof", "delete", "void", "new", "do", "in", "of", "with",
	];

	/// Whether a script's source asks for more than setting a field, so the
	/// runtime it loads into needs the `records` feature to answer it. Every call
	/// must name a field-setter ([`FIELD_SETTERS`](Self::FIELD_SETTERS)); a call
	/// by any other name, or one made through a computed member (`target[x]()`),
	/// wins `records`, so a verb added later is kept without anyone listing it.
	fn source_needs_records(source: &str) -> bool {
		let bytes = source.as_bytes();
		let mut i = 0;
		while i < bytes.len() {
			match bytes[i] {
				quote @ (b'"' | b'\'' | b'`') => {
					i += 1;
					while i < bytes.len() && bytes[i] != quote {
						i += if bytes[i] == b'\\' { 2 } else { 1 };
					}
					i += 1;
				}
				b'/' if bytes.get(i + 1) == Some(&b'/') => {
					while i < bytes.len() && bytes[i] != b'\n' {
						i += 1;
					}
				}
				b'/' if bytes.get(i + 1) == Some(&b'*') => {
					i += 2;
					while i + 1 < bytes.len()
						&& (bytes[i], bytes[i + 1]) != (b'*', b'/')
					{
						i += 1;
					}
					i += 2;
				}
				b'(' if Self::call_wins_records(bytes, i) => return true,
				_ => i += 1,
			}
		}
		false
	}

	/// Whether the `(` at `open` begins a call that needs `records`: one made
	/// through a computed member, or naming anything but a field-setter or a
	/// keyword that merely takes a parenthesized head.
	fn call_wins_records(bytes: &[u8], open: usize) -> bool {
		let is_ident = |byte: u8| {
			byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
		};
		let mut end = open;
		while end > 0 && bytes[end - 1].is_ascii_whitespace() {
			end -= 1;
		}
		match end.checked_sub(1).map(|prev| bytes[prev]) {
			// a computed member call, ie `target[verb]()`, whose name we cannot read
			Some(b']') => true,
			// an identifier: the call's name, read back to its start
			Some(byte) if is_ident(byte) => {
				let mut start = end;
				while start > 0 && is_ident(bytes[start - 1]) {
					start -= 1;
				}
				// a number before `(` is not a call
				if bytes[start].is_ascii_digit() {
					return false;
				}
				let name =
					core::str::from_utf8(&bytes[start..end]).unwrap_or("");
				!Self::FIELD_SETTERS.contains(&name)
					&& !Self::KEYWORDS.contains(&name)
			}
			// a grouping or arrow-parameter paren, nothing called
			_ => false,
		}
	}

	/// Whether any script `body` holds asks for more than setting a field, so the
	/// runtime it loads into needs the `records` feature. Only a beet script
	/// ([`RunsScript`], ie a `bx:event` handler or `<script bx:run>`) reaches the
	/// record verbs; a browser script file runs in the page and does not. A
	/// handler whose source is bound to a record is read at runtime, not here, so
	/// it wins `records`; a readable one is scanned
	/// ([`source_needs_records`](Self::source_needs_records)).
	pub fn needs_records(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		body: &SceneBody,
	) -> Result<bool> {
		let scripts = Self::new(registry, def_ids, body)?;
		for key in body.entities.keys() {
			if !Self::runs_a_beet_script(registry, def_ids, body, key) {
				continue;
			}
			let (source, bound) = scripts.source_of(key);
			if bound || Self::source_needs_records(&source) {
				return Ok(true);
			}
		}
		Ok(false)
	}

	/// Whether a component of the entity at `key` runs its text as a beet
	/// script ([`ScriptRunner`], ie [`OnEvent`] or `bx:run`). Unlike
	/// [`is_run_by_beet`](Self::is_run_by_beet) this passes over an unregistered
	/// component, whose text is not known to be a script to scan.
	fn runs_a_beet_script(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		body: &SceneBody,
		key: &EntityKey,
	) -> bool {
		body.entities.get(key).is_some_and(|entity| {
			entity.iter().any(|(name, _)| {
				matches!(
					def_ids.resolve_key(registry, name),
					Ok(Some(registration))
						if registration.data::<ReflectScriptRunner>().is_some()
				)
			})
		})
	}

	/// The text of the script at `key`, its own [`Value`] and that of every part
	/// of its content, and whether any part is bound to a record, ie its source
	/// is written only at runtime.
	fn source_of(&self, key: &EntityKey) -> (String, bool) {
		let mut source = String::new();
		let mut bound = false;
		for part in core::iter::once(key).chain(self.written.content(key)) {
			if self.bound.contains(part) {
				bound = true;
			} else if let Some(value) = self.written.value(part) {
				source.push_str(&value.to_string());
				source.push('\n');
			}
		}
		(source, bound)
	}
}

#[cfg(all(test, feature = "bsx", feature = "markdown"))]
mod test {
	use super::*;
	use crate::compile::document::CompiledDocument;
	use crate::compile::document::Namespace;

	fn compile(path: &str, text: &str) -> Result {
		let bytes = MediaBytes::new_string(
			FwdPath::new(path)?.media_type().unwrap(),
			text.to_string(),
		);
		CompiledDocument::compile(
			&DocParsers::of(&ScenePlugin::world()),
			&Namespace::default(),
			&FwdPath::new(path)?,
			&bytes,
		)?;
		OK
	}

	/// Whatever runs in the page itself refuses its document where it was
	/// written, naming what a script is instead.
	#[beet_core::test]
	fn refuses_what_runs_in_the_page() {
		for (text, named) in [
			("<script>run()</script>", "an inline `<script>`"),
			(
				r#"<main><script type="module">run()</script></main>"#,
				"an inline `<script>`",
			),
			("<script>{$record:program}</script>", "an inline `<script>`"),
			(r#"<button onclick="run()"/>"#, "`onclick` of a `<button>`"),
			(r#"<svg ONLOAD="run()"/>"#, "`ONLOAD` of a `<svg>`"),
			(
				r#"<button onclick=$record:program/>"#,
				"`onclick` of a `<button>`",
			),
			(r#"<a href="javascript:run()"/>"#, "`href` of a `<a>`"),
			(
				r#"<iframe srcdoc="<p>hi</p>"/>"#,
				"`srcdoc` of a `<iframe>` is a document",
			),
			// an address no element of its kind reads
			(
				r#"<script href="/scripts/tree.js">run()</script>"#,
				"an inline `<script>`",
			),
			(
				r#"<svg><script src="/scripts/tree.js">run()</script></svg>"#,
				"an inline `<script>`",
			),
		] {
			compile("routes/farm.bsx", text)
				.err()
				.map(|err| err.to_string())
				.unwrap_or_else(|| panic!("`{text}` compiled"))
				.xpect_contains("routes/farm.bsx:1:")
				.xpect_contains(named)
				.xpect_contains("a beet script is sandboxed")
				.xpect_contains("bx:event:click")
				.xpect_contains("<script bx:run>")
				.xpect_contains("<script src=");
		}
		for (text, named) in [
			("<script>run()</script>\n", "an inline `<script>`"),
			("[farm](javascript:run())\n", "`href` of a `<a>`"),
		] {
			compile("routes/farm.md", text)
				.unwrap_err()
				.to_string()
				.xpect_contains("routes/farm.md")
				.xpect_contains(named);
		}
	}

	/// A script beet runs, a script file, a block of data and one only shown are
	/// none, nor is an element holding what this binary has no type for.
	#[beet_core::test]
	fn passes_what_does_not() {
		for text in [
			"<script bx:run>run()</script>",
			r#"<button bx:event:click="run()"/>"#,
			"<script {FarmRunner}>run()</script>",
			r#"<script src="/scripts/tree.js" defer></script>"#,
			r#"<svg><script href="/scripts/tree.js"/></svg>"#,
			r#"<script type="application/ld+json">{"@type":"Farm"}</script>"#,
			"<script> </script>",
			r#"<a href=$record:link title="javascript: a history"/>"#,
		] {
			compile("routes/farm.bsx", text)
				.map_err(|err| bevyhow!("{text}: {err}"))
				.unwrap();
		}
		compile("routes/farm.md", "```html\n<script>run()</script>\n```\n")
			.unwrap();
	}

	/// A handler setting a field needs nothing; a record verb, a made-up method
	/// or a call through a computed name wins `records`. The empty-list
	/// assertions name any offending handler.
	#[beet_core::test]
	fn scans_a_handler_for_records() {
		let setters_only = [
			"target.with_field('count', count => count + 1)",
			"target.with_field('count', count => count - 1)",
			"target.set_field('name', 'Ada')",
			"$record:count += 1",
			"if (count > 0) target.with_field('count', c => c - 1)",
			"",
			"   ",
		];
		setters_only
			.into_iter()
			.filter(|source| DocumentScripts::source_needs_records(source))
			.collect::<Vec<_>>()
			.xpect_eq(Vec::<&str>::new());
		let wins_records = [
			"target.create_record({title: 'x'})",
			"target.open_record(id)",
			"target.frobnicate()",
			"run()",
			"target[verb]()",
			"target.with_field('c', c => c + 1); target.sign_in()",
		];
		wins_records
			.into_iter()
			.filter(|source| !DocumentScripts::source_needs_records(source))
			.collect::<Vec<_>>()
			.xpect_eq(Vec::<&str>::new());
	}
}
