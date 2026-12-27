//! [`RedirectChain`], the redirects of a url asked for within a runtime.
use beet_core::prelude::*;

/// A url asked for within a runtime, and the redirects followed from it as a
/// browser follows them, never out of the url space it was asked in.
pub(crate) struct RedirectChain {
	url: Url,
	followed: usize,
}

impl RedirectChain {
	/// The most followed, as many as a browser does.
	const LIMIT: usize = 20;

	/// A url yet to redirect.
	pub fn new(url: Url) -> Self { Self { url, followed: 0 } }

	/// The url to ask for now.
	pub fn url(&self) -> &Url { &self.url }

	/// Whether it is not the one first asked for.
	#[cfg(feature = "workspace")]
	pub fn has_followed(&self) -> bool { self.followed > 0 }

	/// Follows a redirect to `location`, relative to the url that redirected.
	///
	/// # Errors
	/// Errors where it leads out of the runtime, or is one redirect too many.
	pub fn follow(&mut self, location: Url) -> Result {
		if self.followed == Self::LIMIT {
			bevybail!(
				"{} redirected more than {} times",
				self.url,
				Self::LIMIT
			);
		}
		let next = self.url.join(location);
		if next.authority() != self.url.authority() {
			bevybail!("{} redirects off-site to {next}", self.url);
		}
		self.url = next;
		self.followed += 1;
		OK
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A relative location resolves against the url redirecting, and one off
	/// the site or without end is refused.
	#[beet_core::test]
	fn follows_within_its_runtime() {
		let mut redirects = RedirectChain::new(Url::coerce("/docs/old"));
		redirects.follow(Url::coerce("new")).unwrap();
		redirects.url().to_string().xpect_eq("/docs/new");
		redirects
			.follow(Url::coerce("https://example.com/new"))
			.unwrap_err()
			.to_string()
			.xpect_contains("off-site");
		for _ in 1..RedirectChain::LIMIT {
			redirects.follow(Url::coerce("/docs/new")).unwrap();
		}
		redirects
			.follow(Url::coerce("/docs/new"))
			.unwrap_err()
			.to_string()
			.xpect_contains("more than");
	}
}
