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
}
