//! [`BeetScript`]: an inline script beet itself wrote.
use beet_core::prelude::*;

/// Marks a `<script>` beet wrote into a page inline, so the page's policy runs
/// it ([`PageScripts`](beet_net::prelude::PageScripts)): the html renderer takes
/// the digest of what it writes for each.
///
/// Never reflected, so no document, record or script can say it of a script of
/// theirs, which runs sandboxed (`bx:run`, `bx:event`) or from a file. A widget
/// in rust carries it only on a program it holds itself, never on text it was
/// given.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_ui::prelude::*;
/// rsx! { <script {BeetScript::default()}>{include_str!("beet_script.rs")}</script> };
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Component)]
pub struct BeetScript {
	/// The program of a second script this one writes into the page, `None`
	/// where it writes none.
	pub(crate) holds: Option<String>,
}

impl BeetScript {
	/// A script that writes the script `program` into its page.
	pub fn holding(program: impl Into<String>) -> Self {
		Self {
			holds: Some(program.into()),
		}
	}
}
