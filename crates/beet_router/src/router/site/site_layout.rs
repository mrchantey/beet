//! The shipped document-shell layout: a zero-config beet site chrome a no-code
//! BSX author wraps their pages in, with every region an overridable slot.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::ParamsDeclaration;
use beet_net::prelude::RequestParts;
use beet_net::prelude::SubtreeParams;
use beet_ui::prelude::*;
// the document-chrome widgets, imported by name so the tags resolve regardless of
// which feature set's glob (`crate::prelude` vs `beet_ui::prelude`) also defines a
// `Reset`/`Header`.
use beet_ui::prelude::Header;
use beet_ui::prelude::Reset;

/// The shipped document shell wrapping every route's body, slot-driven so a
/// zero-config author writes `<SiteLayout>` and gets the full beet look, while a
/// customizing author fills only the slot they want.
///
/// Reproduces the reference `BeetLayout`: the `<body>` carries [`classes::PAGE`]
/// plus a resolved color-scheme class, and the web-only `<head>` chrome (the
/// [`Stylesheet`] CSS bake, preflight/reset, color-scheme script) is
/// emitted only for the HTML target. The terminal's `<head>` is `display: none`,
/// so baking the whole rule set to CSS there is pure cost; the gate is a perf
/// guard, never a visual one.
///
/// Color scheme resolution mirrors the reference: an explicit
/// `?color-scheme=light|dark` pins the scheme on both targets; absent it, a
/// non-html target (the terminal) uses the session [`Theme::scheme`] defaulting
/// to [`ColorScheme::Dark`], and the web adds no class (the browser's
/// `color_scheme.js` follows the OS).
///
/// The page's channel script ([`ClientIoScript`]) is injected into the head
/// centrally, so every page served through this shell reloads on a watched
/// change without opting in; it renders nothing unless a launch watches its
/// store (`--watch`) and the entry declares the channel's route.
///
/// Slots, each defaulting to the standard chrome:
/// - `head`: EXTRA head content appended to the always-emitted chrome inside
///   [`RouteHead`] (eg a page-view beacon or a font), so a site adds to the
///   head without losing the chrome. The site's icons are not slot content:
///   [`RouteHead`] links the [`IconSet`] the entry declares.
/// - `header`: defaults to the library [`Header`] with a [`MenuButton`], the
///   `nav` slot's links, a [`RepositoryLink`] when the package names a
///   repository, then a [`ColorSchemeToggle`]. The shell links nothing of its own,
///   since it cannot know the site's routes. A site replacing the header to
///   fill its `title` slot (a logo) restates these.
/// - `nav`: the default header's navigation links, ie
///   `<Link slot="nav" href="/blog" variant=ButtonVariant::Text>Blog</Link>`,
///   so a site adds links without restating the header.
/// - `sidebar`: defaults to the route-tree [`RouteSidebar`] (`home=false`).
/// - `footer`: defaults to the library [`Footer`].
/// - the default `<slot/>` inside `<main>` holds the page body, transcluded by
///   the layout middleware.
///
/// Registered by name (see [`RouterPlugin`](crate::prelude::RouterPlugin)), so a
/// BSX site declares `<SiteLayout>`. Builds inside a layout render (it reads
/// [`RequestContextStack`]).
#[template(system)]
pub fn SiteLayout(
	entity: Entity,
	stack: Res<RequestContextStack>,
	// the scheme default a TUI session seeds from `--color-scheme` (see
	// `TuiServer`), the theme's of the layout's scope; the web ignores it and
	// follows the OS.
	themes: AncestorQuery<&Theme>,
) -> Result<impl Bundle> {
	let cx = stack.current();
	// `PAGE` plus the resolved scheme class (an explicit `?color-scheme=` on both
	// targets, else the session default on the terminal, else none on the web so
	// `color_scheme.js` follows the OS); shared with the help/not-found page.
	let body_classes =
		PageClasses::resolve(cx.parts(), themes.get(entity).ok())?;
	// The web `<head>` chrome (the `<Stylesheet/>` CSS bake, preflight/reset,
	// color-scheme script) is non-visual in the terminal, where `<head>` is
	// `display: none`. Baking the whole rule set to CSS on every navigation is
	// pure cost there, so only emit it for the HTML target.
	let html_head = cx.parts().accepts(MediaType::Html).then(|| {
		rsx! {
			<Preflight/>
			<Reset/>
			<Stylesheet/>
			<ColorSchemeScript/>
		}
	});
	// the page's channel script, injected centrally so every page served
	// through `SiteLayout` reloads on a watched change; it renders nothing
	// unless a launch watches its store, and compiles to nothing without the
	// channel's server half
	#[cfg(all(
		feature = "client_io",
		feature = "http",
		not(target_arch = "wasm32")
	))]
	let client_io = rsx! { <ClientIoScript/> };
	#[cfg(not(all(
		feature = "client_io",
		feature = "http",
		not(target_arch = "wasm32")
	)))]
	let client_io = ();
	rsx! {
		<!DOCTYPE html>
		<html lang="en">
			<RouteHead>
				{html_head}
				{client_io}
				<slot name="head"/>
			</RouteHead>
			<body {body_classes}>
				<slot name="header">
					<Header>
						<MenuButton slot="leading"/>
						<slot name="nav" slot="nav"/>
						<RepositoryLink slot="nav"/>
						<ColorSchemeToggle slot="nav"/>
					</Header>
				</slot>
				<div {Classes::new([classes::CONTAINER])}>
					<slot name="sidebar">
						<RouteSidebar home=false/>
					</slot>
					<main>
						<slot/>
					</main>
				</div>
				<slot name="footer">
					<Footer/>
				</slot>
			</body>
		</html>
	}
	.xok()
}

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
/// Public so a layout in another crate (eg the chrome-free [`AppShell`]) pins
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

	/// A router world (which installs the [`RequestContextStack`] and registers the
	/// layout widgets) seeded with the request-scoped facts a layout reads: a
	/// one-route tree the default [`RouteSidebar`] collects against, doubling as the
	/// context's content/route/router anchor. The router installs the Material
	/// rule set, so `<Stylesheet/>` bakes the same rules a deployed site serves.
	fn layout_world(parts: RequestParts) -> World {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		// the `Header`/`RouteHead` chrome reads the site name off `PackageConfig`;
		// the live middleware seeds it, so a bare render world must too.
		world.init_resource::<PackageConfig>();
		let route = world
			.spawn((
				render_action::fixed_func_route("", || rsx! { <p>"body"</p> }),
				PageRoute,
			))
			.flush();
		world
			.resource_mut::<RequestContextStack>()
			.push(RequestContext::new(parts, route, route, route).unwrap());
		world
	}

	/// A `GET` request pinning the given `Accept` media type, so the layout's
	/// HTML-gate resolves deterministically (an unset `Accept` accepts everything).
	fn request(query: &str, accept: MediaType) -> RequestParts {
		let mut parts = RequestParts::get(query);
		parts.headers_mut().set::<header::Accept>(vec![accept]);
		parts
	}

	/// Render `<SiteLayout>` (with a page-body slot child) to HTML for the given
	/// request parts.
	fn render(parts: RequestParts) -> String {
		render_world(&mut layout_world(parts))
	}

	/// Render `<SiteLayout>` (with a page-body slot child) to HTML in `world`, so a
	/// test can seed the world first (eg spawn a `ClientIo` channel).
	fn render_world(world: &mut World) -> String {
		render_template(world, rsx! {
			<SiteLayout>
				<p>"page body"</p>
			</SiteLayout>
		})
	}

	/// Render `template` to HTML in `world`.
	fn render_template(
		world: &mut World,
		template: impl bevy::ecs::template::Template<Output = ()>,
	) -> String {
		let entity = world.spawn_template(template).unwrap().id();
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				world,
				entity,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	/// The page's channel script is injected into the head centrally: with
	/// the channel's route declared and a directory watched (`--watch`),
	/// `<SiteLayout>` emits it, so every site served through the shell
	/// reloads without opting in. Otherwise it renders nothing.
	#[cfg(all(
		feature = "client_io",
		feature = "http",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	fn injects_the_channel_script_when_watching() {
		let mut world = layout_world(request("", MediaType::Html));
		let dir = TempDir::new_ws().unwrap();
		world.spawn(ClientIoRoute);
		world.spawn(WatchDir {
			dir: dir.path().clone(),
			base: BlobStore::temp(),
		});
		render_world(&mut world).xpect_contains("CLIENT_IO_PATH");
		render(request("", MediaType::Html))
			.xnot()
			.xpect_contains("CLIENT_IO_PATH");
	}

	/// With social cards declared, a listed page previews as its own card and
	/// an unlisted one as the root route's, each an absolute url filling the
	/// large summary card.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn head_previews_the_declared_social_card() {
		let mut world = syndication_world(Some("https://beet.org"));
		let store = BlobStore::temp();
		store
			.insert(
				&fwd_path!("HeadLayout.bsx"),
				"<html><RouteHead/><body><slot/></body></html>",
			)
			.await
			.unwrap();
		let linked = test_package::link(&mut world, &store).await;
		let root = spawn_syndication_router(&mut world, rsx! {
			<SocialCards font="fonts/inter.ttf"/>
		});
		world.entity_mut(root).insert((
			store,
			linked,
			Layout::document(fwd_path!("HeadLayout.bsx")),
		));
		let mut head = async |path: &str| {
			world
				.entity_mut(root)
				.exchange(Request::get(path))
				.await
				.unwrap_str()
				.await
		};
		let card = "https://beet.org/assets/og/blog/ecs-router.png";
		head("blog/ecs-router")
			.await
			.xpect_contains(format!(
				r#"<meta property="og:image" content="{card}" />"#
			))
			.xpect_contains(format!(
				r#"<meta name="twitter:image" content="{card}" />"#
			))
			.xpect_contains(
				r#"<meta name="twitter:card" content="summary_large_image" />"#,
			)
			.xpect_contains(r#"<meta property="og:image:alt" content="#)
			.xpect_contains(r#"<meta name="twitter:image:alt" content="#);
		head("blog/hidden").await.xpect_contains(
			r#"content="https://beet.org/assets/og/index.png""#,
		);
	}

	/// The head links the declared icon set, and no icon without one.
	#[beet_core::test]
	fn head_links_the_declared_icon_set() {
		render(request("", MediaType::Html))
			.xnot()
			.xpect_contains("rel=\"icon\"");
		let mut world = layout_world(request("", MediaType::Html));
		world.spawn(IconSet::new(fwd_path!("assets/logo/logo.png")));
		render_world(&mut world)
			.xpect_contains("href=\"/assets/logo/favicon.ico\"")
			.xpect_contains("href=\"/assets/logo/icon-180-background.png\"")
			.xpect_contains("href=\"/assets/logo/site.webmanifest\"");
	}

	/// The shell links nothing of its own: a site's `nav` content lands in the
	/// default header, followed by the package's repository link.
	#[beet_core::test]
	fn header_carries_the_site_nav_then_the_repository() {
		let mut world = layout_world(request("", MediaType::Html));
		world.insert_resource(PackageConfig {
			repository: Some(Url::coerce("https://github.com/mrchantey/beet")),
			..default()
		});
		let html = render_template(&mut world, rsx! {
			<SiteLayout>
				<Link slot="nav" href="/blog" variant=ButtonVariant::Text>"Blog"</Link>
				<p>"page body"</p>
			</SiteLayout>
		});
		html.find("href=\"/blog\"")
			.unwrap()
			.xpect_less_than(html.find("GitHub").unwrap());
		html.xpect_contains("page body")
			.xnot()
			.xpect_contains("href=\"/docs\"");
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
			.xpect_contains("expected one of: Light, Dark");
	}

	/// A pinned `?color-scheme=light` request paints `page` plus the light-scheme
	/// class on the body.
	#[beet_core::test]
	fn pinned_scheme_on_body() {
		render(request("?color-scheme=light", MediaType::Html))
			.xpect_contains(classes::PAGE.as_selector().as_str())
			.xpect_contains(classes::LIGHT_SCHEME.as_selector().as_str());
	}

	/// The web-only chrome (`<Stylesheet/>` bakes a `<style>`) is emitted for an
	/// HTML request.
	#[beet_core::test]
	fn chrome_present_for_html() {
		render(request("", MediaType::Html)).xpect_contains("<style");
	}

	/// A wildcard `Accept` (`*/*`, the curl/bot default) gets the same styled
	/// chrome: it renders the html page, so it must ship the html head.
	/// Regression: the bare variant was cacheable html, so one wildcard request
	/// poisoned the edge cache with an unstyled page for every browser.
	#[beet_core::test]
	fn chrome_present_for_wildcard() {
		render(request("", MediaType::from_content_type("*/*")))
			.xpect_contains("<style");
	}

	/// No-flash sidebar: the served `<nav id="sidebar">` carries no `aria-hidden`
	/// attribute, and the baked stylesheet hides the rail below the breakpoint
	/// unless `sidebar.js` has set `aria-hidden="false"` - so a narrow-screen
	/// first paint never shows the rail while the script defers.
	#[beet_core::test]
	fn sidebar_hidden_before_script() {
		let html = render(request("", MediaType::Html));
		// the nav's open tag ships without an aria-hidden attribute
		let idx = html.find("id=\"sidebar\"").unwrap();
		let open = html[..idx].rfind('<').unwrap();
		let close = idx + html[idx..].find('>').unwrap();
		html[open..close].xnot().xpect_contains("aria-hidden");
		// the stylesheet's CSS-first collapse rule is baked into the page
		html.as_str()
			.xpect_contains(&format!(
				"(max-width: {}px)",
				classes::SIDEBAR_BREAKPOINT_PX
			))
			.xpect_contains(":not([aria-hidden=");
	}

	/// The same chrome is gated off for a non-html (terminal) request: baking the
	/// rule set to CSS there is wasted, since the terminal's `<head>` is hidden.
	#[beet_core::test]
	fn chrome_absent_for_non_html() {
		render(request("", MediaType::AnsiTerm))
			.xpect_contains("page")
			.xnot()
			.xpect_contains("<style");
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
