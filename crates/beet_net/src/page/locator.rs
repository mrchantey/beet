use crate::prelude::*;
use beet_core::prelude::*;

/// How a node is found: a css selector where one is written as text, ie
/// `page.find("#count")`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Locator {
	/// A css selector, ie `#count`.
	Css(SmolStr),
	/// The innermost element whose rendered text is exactly this, one that
	/// shows nothing never matching.
	Text(SmolStr),
	/// What assistive technology announces, ie a button named "Send". Needs
	/// [`PageAbility::RoleLocator`](crate::prelude::PageAbility::RoleLocator).
	Role {
		/// The computed role, ie `button`.
		role: SmolStr,
		/// The exact accessible name, any where `None`.
		name: Option<SmolStr>,
	},
}

impl Locator {
	/// Finds the nodes of [`Self::Text`], the same in every provider since
	/// browsers differ in having their own: called with the text, the root to
	/// search below or null for the document's body, and how many to answer.
	pub(crate) const FIND_TEXT: PageFunction = PageFunction::new("beet/find-text", "function(text, root, limit){
		const read = (node) => node.innerText ?? node.textContent;
		const shows = (node) => {
			const range = document.createRange();
			range.selectNodeContents(node);
			return range.getClientRects().length > 0;
		};
		const found = [];
		const search = (node) => {
			if (found.length >= limit || !read(node).includes(text)) return;
			const before = found.length;
			for (const child of node.children) search(child);
			if (found.length === before && read(node) === text && shows(node))
				found.push(node);
		};
		for (const child of (root ?? document.body ?? document.documentElement).children)
			search(child);
		return found.slice(0, limit);
	}");

	/// The elements matching a css selector.
	pub fn css(selector: impl Into<SmolStr>) -> Self {
		Self::Css(selector.into())
	}

	/// The innermost elements whose rendered text is exactly `text`.
	pub fn text(text: impl Into<SmolStr>) -> Self { Self::Text(text.into()) }

	/// The elements announced as `role`, whatever they are called.
	pub fn role(role: impl Into<SmolStr>) -> Self {
		Self::Role {
			role: role.into(),
			name: None,
		}
	}

	/// This locator's role called exactly `name`, any other locator as it is.
	pub fn named(self, name: impl Into<SmolStr>) -> Self {
		match self {
			Self::Role { role, .. } => Self::Role {
				role,
				name: Some(name.into()),
			},
			other => other,
		}
	}
}

impl From<&str> for Locator {
	fn from(selector: &str) -> Self { Self::css(selector) }
}

impl From<&String> for Locator {
	fn from(selector: &String) -> Self { Self::css(selector.as_str()) }
}

impl From<String> for Locator {
	fn from(selector: String) -> Self { Self::css(selector) }
}

impl From<&Locator> for Locator {
	fn from(locator: &Locator) -> Self { locator.clone() }
}
