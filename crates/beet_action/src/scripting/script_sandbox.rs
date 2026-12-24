//! [`ScriptSandbox`]: the document a page frames to run a script it does not
//! trust.
use beet_core::prelude::*;

/// Where a page's sandbox document is served, spawned by the route serving it.
/// The document is the realm a script runs in when no engine is compiled in: a
/// frame of an opaque origin, a worker inside it, and a policy that fetches
/// nothing.
///
/// ## The walls
///
/// Three, each the browser's to enforce and none depending on what a script
/// can name:
///
/// - **The frame** is sandboxed with [`SANDBOX`](Self::SANDBOX) and never
///   `allow-same-origin`, so its origin is opaque: no cookie, no storage and no
///   reach into the page.
/// - **The policy** ([`policy`](Self::policy)) starts at `default-src 'none'`,
///   so no request leaves, and a realm the worker makes inherits it.
/// - **The worker** has no document and cannot navigate, where the frame's own
///   realm could leave by its `location` or a link, which no policy covers. So
///   the frame's realm runs [`FRAME`](Self::FRAME) alone and a script runs in
///   the worker.
///
/// The worker also deletes every global QuickJS lacks ([`WORKER`](Self::WORKER)),
/// so a script reaching for `fetch` fails alike on every backend. That is
/// parity, never a wall.
///
/// ## Served, or inline
///
/// A served document has a policy of its own. Where the world holds no
/// [`ScriptSandbox`] the page frames the same document inline
/// ([`inline_document`](Self::inline_document)), which the page's own policy
/// bounds too: under one forbidding `eval` or inline script it never starts, and
/// the run fails.
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component)]
pub struct ScriptSandbox {
	/// The document's address, on the page's own origin.
	pub src: SmolStr,
}

impl ScriptSandbox {
	/// The frame's whole script, fixed: it makes the worker and relays lines.
	pub const FRAME: &str = include_str!("dynamic/sandbox_frame.js");
	/// The worker's own source, fixed: it deletes what QuickJS lacks and runs
	/// the one program it is sent. Handed to the frame as data.
	pub const WORKER: &str = include_str!("dynamic/sandbox_worker.js");
	/// The frame's first message, asking for its worker and program.
	pub const READY: &str = "beet:ready";
	/// What the frame may do, its `sandbox` attribute and the policy's own
	/// directive: run script, and nothing else.
	pub const SANDBOX: &str = "allow-scripts";

	/// A sandbox document served at `src`.
	pub fn new(src: impl Into<SmolStr>) -> Self { Self { src: src.into() } }

	/// The document's body, the one a route answers with
	/// [`policy`](Self::policy) in its header.
	pub fn document() -> String { Self::document_with("") }

	/// The document carrying its policy in its own markup, for a frame's
	/// `srcdoc`.
	pub fn inline_document() -> Result<String> {
		Self::document_with(&format!(
			r#"<meta http-equiv="content-security-policy" content="{}">"#,
			Self::sources()?
		))
		.xok()
	}

	/// The document's `Content-Security-Policy`: nothing is fetched, the one
	/// script is [`FRAME`](Self::FRAME) by its hash, a program is evaluated and
	/// a worker is made from a `blob:`.
	///
	/// Its `sandbox` directive holds wherever the document is opened, which the
	/// frame's attribute does not: at the top level it would otherwise be a page
	/// of the site's own origin.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_action::prelude::*;
	/// ScriptSandbox::policy()
	/// 	.unwrap()
	/// 	.xpect_starts_with("default-src 'none'; script-src 'sha256-")
	/// 	.xpect_ends_with("'unsafe-eval'; worker-src blob:; sandbox allow-scripts");
	/// ```
	pub fn policy() -> Result<String> {
		format!("{}; sandbox {}", Self::sources()?, Self::SANDBOX).xok()
	}

	/// The policy less its `sandbox` directive, which a browser ignores in a
	/// meta tag.
	fn sources() -> Result<String> {
		format!(
			"default-src 'none'; script-src '{}' 'unsafe-eval'; worker-src blob:",
			Cid::raw(Self::FRAME.as_bytes()).integrity()?
		)
		.xok()
	}

	/// The document, `head` before the script it may bound.
	fn document_with(head: &str) -> String {
		format!(
			"<!doctype html><meta charset=\"utf-8\">{head}<script>{}</script>",
			Self::FRAME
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
		let document = ScriptSandbox::inline_document().unwrap();
		let (head, rest) = document.split_once("<script>").unwrap();
		let script = rest.strip_suffix("</script>").unwrap();
		let integrity = Cid::raw(script.as_bytes()).integrity().unwrap();
		head.xpect_contains(&integrity);
		ScriptSandbox::policy().unwrap().xpect_contains(&integrity);
		ScriptSandbox::document()
			.xnot()
			.xpect_contains("content-security-policy");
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
