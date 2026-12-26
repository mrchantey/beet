use crate::prelude::*;
use beet_core::prelude::*;

/// What stops work on a page, typed so a caller tells one from another.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BrowserError {
	/// The provider has no such ability, which [`Page::supports`] says ahead.
	#[error("{provider} has no {ability:?}")]
	Unsupported {
		/// The provider, as it describes itself.
		provider: SmolStr,
		/// What it lacks.
		ability: PageAbility,
	},
	/// No tab is open on a site and the browser opens none.
	#[error("no tab is open on {site}")]
	NoTab {
		/// The site wanted.
		site: SmolStr,
	},
	/// A name a site's adapter knows it by finds nothing, so the site has
	/// changed since the adapter was written.
	#[error("{site} has changed: nothing matches its {name}")]
	SiteChanged {
		/// The site.
		site: SmolStr,
		/// What the adapter calls the thing it looked for.
		name: SmolStr,
	},
	/// The site asks for its user: a sign-in, a captcha, a security check.
	#[error("{site} needs its user: {reason}")]
	NeedsUser {
		/// The site.
		site: SmolStr,
		/// What it asks.
		reason: SmolStr,
	},
	/// The browser's user took back the site the page is on.
	#[error("the browser's user took the page's site back")]
	TakenBack,
	/// The document or node was gone or not there yet, the state a page holds
	/// while it navigates or renders again. The waiting calls try again on it.
	#[error("the page moved under the call: {0}")]
	Stale(SmolStr),
}

impl BrowserError {
	/// The answer of a provider lacking `ability`.
	pub fn refuse<T: 'static + Send>(
		provider: &(impl PageProvider + ?Sized),
		ability: PageAbility,
	) -> SendBoxedFuture<Result<T>> {
		let err = Self::Unsupported {
			provider: provider.describe().into(),
			ability,
		};
		Box::pin(async move { Err(err.into()) })
	}

	/// Whether `err` is a [`Self::Stale`], which a poll tries again.
	pub fn is_stale(err: &BevyError) -> bool {
		matches!(err.downcast_ref::<Self>(), Some(Self::Stale(_)))
	}

	/// Whether `err` is an [`Self::Unsupported`].
	pub fn is_unsupported(err: &BevyError) -> bool {
		matches!(err.downcast_ref::<Self>(), Some(Self::Unsupported { .. }))
	}
}
