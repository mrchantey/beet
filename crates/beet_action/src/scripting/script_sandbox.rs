//! [`ScriptSandbox`]: the document a page frames to run a script it does not
//! trust.
use beet_core::prelude::*;
use bevy::platform::sync::LazyLock;

/// Where a page's sandbox document is served, held by every router serving
/// pages, which answers it ([`SandboxDocument::file`]). A [`SandboxDocument`] is
/// the realm a script runs in when no engine is compiled in: a frame of an opaque
/// origin, a worker inside it, and a policy that fetches nothing.
///
/// ## The walls
///
/// Three, each the browser's to enforce and none depending on what a script
/// can name:
///
/// - **The frame** is sandboxed with [`SANDBOX`](Self::SANDBOX) and never
///   `allow-same-origin`, so its origin is opaque: no cookie, no storage and no
///   reach into the page.
/// - **The policy** ([`SandboxDocument::policy`]) starts at
///   `default-src 'none'`, so no request leaves, and a realm the worker makes
///   inherits it.
/// - **The worker** has no document and cannot navigate, where the frame's own
///   realm could leave by its `location` or a link, which no policy covers. So
///   the frame's realm runs its own fixed script and a script runs in the worker.
///
/// The worker also deletes every global QuickJS lacks
/// ([`SandboxDocument::worker`]), so a script reaching for `fetch` fails alike on
/// every backend. That is parity, never a wall.
///
/// ## Its lines
///
/// The frame posts [`READY`](Self::READY), then takes one `ScriptRequest` as a
/// line of JSON and posts a `ScriptEvent` a line, taking a `WorldReply` for each
/// `world` call among them. A page's thin runtime speaks them as the iframe
/// backend does, so the document holds all a run needs and is one file, cached
/// for good.
///
/// ## Served, or inline
///
/// A served document has a policy of its own. A world with no router, so no
/// [`ScriptSandbox`], frames the same document inline
/// ([`SandboxDocument::inline_html`]), as a runtime on a page no beet server
/// answered does. The page's own policy bounds that one too: under one forbidding
/// `eval` or inline script it never starts, and the run fails.
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component)]
pub struct ScriptSandbox {
	/// The document's address, on the page's own origin.
	pub src: SmolStr,
}

/// The document every router answers.
impl Default for ScriptSandbox {
	fn default() -> Self {
		static SRC: LazyLock<SmolStr> = LazyLock::new(|| {
			SandboxDocument::default()
				.file()
				.map(|file| file.src())
				.unwrap_or_default()
		});
		Self::new(SRC.clone())
	}
}

impl ScriptSandbox {
	/// The frame's first message, asking for its request.
	pub const READY: &str = "beet:ready";
	/// What the frame may do, its `sandbox` attribute and the policy's own
	/// directive: run script, and nothing else.
	pub const SANDBOX: &str = "allow-scripts";
	/// How long after its document loads a frame has to announce itself. Its
	/// script runs before the load event does, so this covers only a message
	/// overtaken by it.
	pub const GRACE: Duration = Duration::from_secs(1);
	/// The script reading a thrown value as one message, every engine's.
	pub(crate) const DESCRIBE: &str = include_str!("describe.js");
	/// The script reading what a console line says of an argument, every
	/// engine's, so its output is one shape whatever ran it.
	pub(crate) const SHOW: &str = include_str!("show.js");

	/// A sandbox document served at `src`.
	pub fn new(src: impl Into<SmolStr>) -> Self { Self { src: src.into() } }
}

/// The document a [`ScriptSandbox`] serves: one script, making its worker and
/// relaying lines, the worker's source held in it. Its default is the worker a
/// page runs scripts in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxDocument {
	/// The frame's whole script.
	frame: String,
}

impl Default for SandboxDocument {
	fn default() -> Self { Self::new(Self::worker()) }
}

impl SandboxDocument {
	/// The document whose worker is `worker`.
	pub fn new(worker: &str) -> Self {
		Self {
			frame: format!(
				"const READY={},WORKER={};\n{}",
				js_ext::literal(ScriptSandbox::READY),
				js_ext::literal(worker),
				js_ext::compact(include_str!("dynamic/sandbox_frame.js"))
			),
		}
	}

	/// The worker's own source, fixed: it deletes what QuickJS lacks and runs the
	/// one request it is sent, the script itself always data.
	pub fn worker() -> &'static str {
		static WORKER: LazyLock<String> = LazyLock::new(|| {
			include_str!("dynamic/sandbox_worker.js")
				.replace("__DESCRIBE__", ScriptSandbox::DESCRIBE)
				.replace("__SHOW__", ScriptSandbox::SHOW)
				.replace(
					"__WORLD_SHIM__",
					include_str!("dynamic/world_shim.js"),
				)
				.xmap(|worker| js_ext::compact(&worker))
		});
		&WORKER
	}

	/// The document as a page frames it, under its [`policy`](Self::policy).
	pub fn file(&self) -> Result<BeetFile> {
		BeetFile::new("script-sandbox", MediaType::Html, self.html())
			.with_policy(self.policy()?)
			.xok()
	}

	/// The document's body, answered with [`policy`](Self::policy) in its
	/// header.
	pub fn html(&self) -> String { self.html_with("") }

	/// The document carrying its policy in its own markup, for a frame's
	/// `srcdoc`.
	pub fn inline_html(&self) -> Result<String> {
		self.html_with(&format!(
			r#"<meta http-equiv="content-security-policy" content="{}">"#,
			self.sources()?
		))
		.xok()
	}

	/// The document's `Content-Security-Policy`: nothing is fetched, the one
	/// script is the frame's by its hash, a program is evaluated and a worker is
	/// made from a `blob:`.
	///
	/// Its `sandbox` directive holds wherever the document is opened, which the
	/// frame's attribute does not: at the top level it would otherwise be a page
	/// of the site's own origin.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_action::prelude::*;
	/// SandboxDocument::default()
	/// 	.policy()
	/// 	.unwrap()
	/// 	.xpect_starts_with("default-src 'none'; script-src 'sha256-")
	/// 	.xpect_ends_with("'unsafe-eval'; worker-src blob:; sandbox allow-scripts");
	/// ```
	pub fn policy(&self) -> Result<String> {
		format!("{}; sandbox {}", self.sources()?, ScriptSandbox::SANDBOX).xok()
	}

	/// The policy less its `sandbox` directive, which a browser ignores in a
	/// meta tag.
	fn sources(&self) -> Result<String> {
		format!(
			"default-src 'none'; script-src '{}' 'unsafe-eval'; worker-src blob:",
			Cid::raw(self.frame.as_bytes()).integrity()?
		)
		.xok()
	}

	/// The document, `head` before the script it may bound.
	fn html_with(&self, head: &str) -> String {
		format!(
			"<!doctype html><meta charset=\"utf-8\">{head}<script>{}</script>",
			self.frame
		)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The policy names the frame's script by the hash of what the document
	/// holds, and a meta tag precedes what it bounds.
	#[beet_core::test]
	fn the_policy_names_the_documents_script() {
		let document = SandboxDocument::default();
		let policy = document.policy().unwrap();
		let served = document.html();
		let document = document.inline_html().unwrap();
		let (head, rest) = document.split_once("<script>").unwrap();
		let script = rest.strip_suffix("</script>").unwrap();
		let integrity = Cid::raw(script.as_bytes()).integrity().unwrap();
		head.xpect_contains(&integrity);
		policy.xpect_contains(&integrity);
		served.xnot().xpect_contains("content-security-policy");
	}

	/// The worker holds the one shared shim, and nothing in it ends the element
	/// the document is in.
	#[beet_core::test]
	fn the_worker_is_whole() {
		SandboxDocument::worker()
			.xpect_contains("globalThis.world={")
			.xpect_contains("const describe=")
			.xpect_contains("const show=")
			.xnot()
			.xpect_contains("__DESCRIBE__")
			.xnot()
			.xpect_contains("__SHOW__")
			.xnot()
			.xpect_contains("__WORLD_SHIM__");
		SandboxDocument::default()
			.html()
			.matches('<')
			.count()
			// the doctype, the charset and the script's own two
			.xpect_eq(4);
	}

	/// The worker keeps exactly the globals QuickJS has, so neither tier holds a
	/// name the other lacks.
	#[cfg(feature = "quickjs")]
	#[beet_core::test]
	async fn the_worker_keeps_what_quickjs_has() {
		use crate::scripting::test_ext::*;
		let held = run_script_with::<(), Vec<String>>(
			SCRIPT_GLOBALS,
			(),
			crate::prelude::ScriptConfig::default().without_world(),
		)
		.await
		.unwrap();
		held.xpect_eq(kept_globals());
	}
}
