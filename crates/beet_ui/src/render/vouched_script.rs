//! [`VouchedScript`]: an inline script beet itself wrote.
use beet_core::prelude::*;
use beet_net::prelude::VouchedScripts;

/// Marks a `<script>` beet wrote into a page inline with the program it wrote, so
/// the page's policy runs that program and no other ([`VouchedScripts`]): a text
/// changed since is blocked, whoever changed it.
///
/// Never reflected, so no document, record or script can say it of a script of
/// theirs, which runs sandboxed (`bx:run`, `bx:event`) or from a file. A widget
/// in rust carries it only on a program it holds itself, never on text it was
/// given.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_ui::prelude::*;
/// let program = "document.documentElement.dataset.ready = true";
/// rsx! { <script {VouchedScript::new(program)}>{program}</script> };
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Component)]
pub struct VouchedScript {
	/// The program its element holds.
	program: SmolStr,
	/// The program of a second script that one writes into the page, `None`
	/// where it writes none.
	written: Option<SmolStr>,
}

impl VouchedScript {
	/// Vouch for `program`, the text of the element this is on.
	pub fn new(program: impl Into<SmolStr>) -> Self {
		Self {
			program: program.into(),
			written: None,
		}
	}

	/// Vouch too for `written`, a script this one writes into its page.
	pub fn with_written(self, written: impl Into<SmolStr>) -> Self {
		Self {
			written: Some(written.into()),
			..self
		}
	}

	/// Add each program to what the page's policy runs.
	pub(crate) fn vouch(&self, vouched: &mut VouchedScripts) -> Result {
		for program in core::iter::once(&self.program).chain(&self.written) {
			vouched.vouch(program)?;
		}
		OK
	}
}
