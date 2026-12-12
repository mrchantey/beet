//! The page body's classes, resolved per request by every shell.
use beet_core::prelude::*;
use beet_net::prelude::ParamsDeclaration;
use beet_net::prelude::RequestParts;
use beet_net::prelude::SubtreeParams;
use beet_ui::prelude::*;

/// The param [`PageClasses::resolve`] reads, declared under the name
/// `PageClasses` ([`declare_on`](Self::declare_on)) by whatever themes a page
/// through it: a [`Layout`], the [`HelpHandler`] page, a [`TuiServer`].
#[derive(Debug, Default, Clone, Reflect)]
pub struct ColorSchemeParams {
	/// Pin the page's color scheme over the negotiated one.
	pub color_scheme: Option<ColorScheme>,
}

impl ColorSchemeParams {
	/// The [`Installer`] declaring the scheme at subtree scope on every
	/// entity `Extractor` is inserted on, read by [`PageClasses`] beneath it:
	/// leniently, so a scheme no page knows is the negotiated one rather than a
	/// refused request.
	pub fn declare_on<Extractor: Component>() -> impl Installer {
		SubtreeParams::declare_on_with::<Extractor>(ParamsDeclaration::new::<
			PageClasses,
			Self,
		>())
	}

	/// The scheme `parts` pins, if any. Lenient: a scheme no page knows is
	/// the negotiated one rather than a failed render.
	pub fn of(parts: &RequestParts) -> Option<ColorScheme> {
		parts
			.parse_params::<Self>()
			.ok()
			.and_then(|params| params.color_scheme)
	}
}

/// The one page-body class resolution every layout shares: a document root is
/// themed by request, not by host.
///
/// Public so a layout in another crate (eg the chrome-free [`PageShell`]) pins
/// the scheme the same way rather than re-deriving it; the site layout, the
/// help/not-found page and every downstream layout go through this.
pub struct PageClasses;

impl PageClasses {
	/// The page body classes for a request: [`classes::PAGE`] plus the resolved
	/// color-scheme class.
	///
	/// An explicit `?color-scheme=light|dark` pins the scheme on both targets;
	/// absent it, a non-html target (the terminal) uses the [`Theme::scheme`]
	/// of the page's scope, and the web adds no class so its `color_scheme.js`
	/// follows the OS. A bare-rendered page (eg the dev CLI help, with no
	/// layout) is themed the same.
	///
	/// ## Errors
	/// Errors when a non-html request pins no scheme and no theme applies.
	pub fn resolve(
		parts: &RequestParts,
		theme: Option<&Theme>,
	) -> Result<Classes> {
		let mut classes = Classes::new([classes::PAGE]);
		let scheme = match ColorSchemeParams::of(parts) {
			Some(scheme) => Some(scheme),
			None if !parts.accepts(MediaType::Html) => theme
				.map(|theme| theme.scheme)
				.ok_or_else(|| {
					bevyhow!(
						"a terminal page takes the scheme of its theme, and none applies: `MaterialStylePlugin` installs the global one"
					)
				})?
				.xsome(),
			None => None,
		};
		if let Some(scheme) = scheme {
			classes.insert_class(scheme.class());
		}
		classes.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;

	/// A `GET` request pinning the given `Accept` media type, so the html
	/// gate resolves deterministically (an unset `Accept` accepts everything).
	fn request(query: &str, accept: MediaType) -> RequestParts {
		let mut parts = RequestParts::get(query);
		parts.headers_mut().set::<header::Accept>(vec![accept]);
		parts
	}

	/// A scheme no page knows is refused as the declaration reads it, the
	/// check a router makes before a page renders, never swallowed into the
	/// negotiated scheme.
	#[beet_core::test]
	fn refuses_an_unknown_scheme() {
		let declaration =
			ParamsDeclaration::new::<PageClasses, ColorSchemeParams>();
		let validate = |query: &str| {
			declaration.validate(
				&RequestParams::parse_query(query),
				&default(),
				false,
			)
		};
		validate("color-scheme=dark").unwrap();
		validate("color-scheme=purple")
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"`purple` is no color scheme, ie `light` or `dark`",
			);
	}

	/// [`PageClasses`] resolution: a terminal request defaults to the session
	/// scheme (dark), the web adds no scheme class (it follows the OS), and an
	/// explicit `?color-scheme=` pins the scheme on either target.
	#[beet_core::test]
	fn page_classes_resolves_scheme() {
		let theme = Theme::default();
		let has =
			|classes: &Classes, name: &ClassName| classes.contains_name(name);
		// a terminal request with no override → PAGE + the dark session default
		let terminal = PageClasses::resolve(
			&request("", MediaType::AnsiTerm),
			Some(&theme),
		)
		.unwrap();
		has(&terminal, &classes::PAGE).xpect_true();
		has(&terminal, &classes::DARK_SCHEME).xpect_true();
		// the web adds no scheme class, leaving the OS to drive `color_scheme.js`
		let web =
			PageClasses::resolve(&request("", MediaType::Html), Some(&theme))
				.unwrap();
		has(&web, &classes::PAGE).xpect_true();
		has(&web, &classes::DARK_SCHEME).xpect_false();
		has(&web, &classes::LIGHT_SCHEME).xpect_false();
		// an explicit pin wins on both targets
		let pinned = PageClasses::resolve(
			&request("?color-scheme=light", MediaType::Html),
			Some(&theme),
		)
		.unwrap();
		has(&pinned, &classes::LIGHT_SCHEME).xpect_true();
		// a terminal page no theme applies to has no scheme to wear
		PageClasses::resolve(&request("", MediaType::AnsiTerm), None)
			.is_err()
			.xpect_true();
		// ..unless the request pins one
		PageClasses::resolve(
			&request("?color-scheme=dark", MediaType::AnsiTerm),
			None,
		)
		.unwrap();
	}
}
