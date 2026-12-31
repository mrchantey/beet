//! The page shell: the document around every page, themed, with no chrome.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_ui::prelude::material::colors;
use beet_ui::prelude::*;
// the head-chrome widget, imported by name so the tag resolves regardless of
// which glob (`crate::prelude` vs `beet_ui::prelude`) also defines a `Reset`.
use beet_ui::prelude::Reset;

/// The html document a layout wraps its pages in: the route's head and a
/// themed body, and no chrome of its own, so a site composes its header,
/// sidebar and footer in its own layout document:
///
/// ```bsx
/// <PageShell flow=ShellFlow::Document>
/// 	<Header>..</Header>
/// 	<main><slot/></main>
/// 	<Footer/>
/// </PageShell>
/// ```
///
/// The head is the route's [`RouteHead`] (its title, meta, icons and social
/// card), with the web-only chrome (the [`Stylesheet`] CSS bake,
/// preflight/reset) emitted only for the HTML
/// target, since `<head>` is `display: none` in the terminal and baking the
/// rule set there is pure cost. The page's channel script
/// ([`ClientIoScript`]) joins it, so every page served through the shell
/// reloads on a watched change without opting in; it renders nothing unless a
/// launch watches its store (`--watch`) and the entry declares the channel's
/// route.
///
/// The page wears the scheme `?color-scheme` pins, else the one its user set,
/// else the OS's: on the web a class of the document's root
/// ([`ColorScheme::user_class`]), on a terminal the body's
/// ([`PageClasses`]). [`SessionTheme`] lays the theme keys its url sets over
/// its sheet.
///
/// One named slot, `head`: extra head content appended to the chrome (a
/// page's `<Wasm>` launch, a font). The default slot is the body.
///
/// # Flow
///
/// [`ShellFlow::Viewport`], the default, is a tool's: the body is a *fixed*
/// `100vh` flex column stretching its children to the full width, so a page
/// pins a composer to the bottom or fills the window with a table, and
/// [`page_shell_rules`] gives a `<main>` inside it `overflow-y: auto`, so the
/// content region scrolls rather than the page. A page wanting the scroll
/// elsewhere (a thread pinning its composer) scrolls that element instead,
/// and one that authors no `<main>` is clipped to the viewport.
/// [`ShellFlow::Document`] is a site's: the body grows with its content and
/// the page scrolls.
///
/// Registered by name (see [`RouterPlugin`](crate::prelude::RouterPlugin)), so
/// a tool wraps its routes in it with `<Router {Layout(Template("PageShell"))}>`.
/// Builds inside a layout render (it reads [`RequestContextStack`]).
#[template(system)]
pub fn PageShell(
	/// How the body meets the viewport.
	#[prop(default)]
	flow: ShellFlow,
	entity: Entity,
	stack: Res<RequestContextStack>,
	// the scheme a terminal page defaults to, the theme of the shell's scope,
	// its user's laid over it as it changes; the web ignores it and follows
	// the OS or its user's pin.
	themes: AncestorQuery<&Theme>,
	registry: Res<AppTypeRegistry>,
) -> Result<impl Bundle> {
	let cx = stack.current()?;
	let theme = themes.get(entity).ok();
	let is_html = cx.parts().accepts(MediaType::Html);
	// a document's scheme is its root's, where the browser's own paint and
	// the OS's preference meet it, a terminal page's the body's
	let body_classes = match is_html {
		true => Classes::new([classes::PAGE]),
		false => PageClasses::resolve(cx.parts(), theme)?,
	};
	let scheme = ColorScheme::user_class().into_attribute(
		"class",
		ColorSchemeParams::of(cx.parts()).map(ColorScheme::into_pin),
	);
	let html_head = match is_html {
		true => {
			// the keys the page's url sets, over the sheet its scope bakes
			let url_theme = theme
				.map(|theme| {
					SessionTheme::css(cx.parts().params(), theme, &registry)
				})
				.transpose()?
				.flatten()
				.map(|css| rsx! { <style>{css}</style> });
			rsx! {
				<Preflight/>
				<Reset/>
				<Stylesheet/>
				{url_theme}
			}
			.xsome()
		}
		false => None,
	};
	// the page's channel script, compiled to nothing without the channel's
	// server half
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
	// a tool's body is the viewport's column, a site's the document's flow
	let (body_classes, column) = match flow {
		ShellFlow::Viewport => {
			let mut classes = body_classes;
			classes.insert_class(PAGE_SHELL);
			(classes, Some(page_column()))
		}
		ShellFlow::Document => (body_classes, None),
	};
	let body = (
		body_classes,
		OnSpawn::insert_option(column),
		OnSpawn::insert_option(PageClasses::user_scheme(cx.parts())),
	);
	rsx! {
		<!DOCTYPE html>
		<html lang="en" {scheme}>
			<RouteHead>
				{html_head}
				{client_io}
				<slot name="head"/>
			</RouteHead>
			<body {body}>
				<slot/>
			</body>
		</html>
	}
	.xok()
}

/// How an [`PageShell`]'s body meets the viewport.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum ShellFlow {
	/// A tool's: a fixed viewport-height column whose `<main>` scrolls.
	#[default]
	Viewport,
	/// A site's: the body grows with its content and the page scrolls.
	Document,
}

/// The page body's column: a viewport-height flex column tinted with the surface
/// palette, so content grows and a footer row pins to the bottom.
///
/// The shipped `.page` rule expresses the same column, but only once a rule set
/// is registered ([`MaterialStylePlugin`](beet_ui::prelude::material::MaterialStylePlugin));
/// declaring it inline keeps a bare page laid out correctly either way. Cascade
/// styling (`inline_class!`), since `resolve_styles` rebuilds every node's
/// `LayoutStyle` from the cascade, which would clobber a set component.
fn page_column() -> impl Bundle {
	inline_class![
		(style::properties::DisplayProp, style::Display::Flex),
		(
			style::properties::FlexDirectionProp,
			style::Direction::Vertical
		),
		// stretch children across the full width, so a table and a footer row
		// (and its top-border separator) span the terminal
		(
			style::properties::AlignItemsProp,
			style::AlignItems::Stretch
		),
		(
			style::properties::Height,
			style::Length::ViewportHeight(100.)
		),
		Declaration::token(style::properties::BackgroundColor, colors::Surface),
		Declaration::token(
			style::properties::ForegroundColor,
			colors::OnSurface
		),
	]
}

/// The shell's own class, marking a body whose height is the viewport's.
///
/// Scopes [`page_shell_rules`] to this shell: the shipped `.page` is a
/// *document-flow* body (`min-height: 100vh`) whose content grows and whose
/// page-host scrollport scrolls, and giving its `<main>` a scroll region too
/// would put two scrollbars on every site page.
pub const PAGE_SHELL: ClassName = ClassName::new_static("page-shell");

/// The shell's scroll region: a `<main>` inside an [`PageShell`] scrolls its own
/// content, since the shell's body cannot grow past the viewport.
///
/// Contributed by [`RouterPlugin`](crate::prelude::RouterPlugin) through
/// [`RuleSet::extend_rules`], the way the card-stack rules are, so it composes
/// with the material set and overrides `main` on a tie.
pub(crate) fn page_shell_rules() -> Vec<Rule> {
	vec![
		Rule::new()
			.with_selector(Selector::descendant(
				Selector::class(PAGE_SHELL),
				Selector::tag("main"),
			))
			.with_value(
				style::properties::OverflowYProp,
				style::Overflow::Auto,
			),
	]
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;

	/// A router world (which installs the [`RequestContextStack`] and the
	/// Material rule set) seeded with the request-scoped facts the shell
	/// reads: a one-route tree, doubling as the context's
	/// content/route/router anchor.
	fn shell_world(parts: RequestParts) -> World {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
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

	/// A `GET` request pinning the given `Accept` media type, so the html
	/// gate resolves deterministically (an unset `Accept` accepts everything).
	fn request(query: &str, accept: MediaType) -> RequestParts {
		let mut parts = RequestParts::get(query);
		parts.headers_mut().set::<header::Accept>(vec![accept]);
		parts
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

	/// A site's shell around a page body and a head-slot fill, rendered in
	/// `world`.
	fn render_world(world: &mut World) -> String {
		render_template(world, rsx! {
			<PageShell flow=ShellFlow::Document>
				<meta name="page-launch" slot="head"/>
				<p>"page body"</p>
			</PageShell>
		})
	}

	/// [`render_world`] for a request.
	fn render(parts: RequestParts) -> String {
		render_world(&mut shell_world(parts))
	}

	/// The web head declares its charset before anything else, so a served
	/// page's box-drawing guides never read as latin-1, and a wrapping
	/// layout's head-slot content lands in it, on the terminal too.
	#[beet_core::test]
	fn the_head_names_its_charset_and_takes_the_slot() {
		render(request("", MediaType::Html))
			.as_str()
			.xpect_contains("<!DOCTYPE html>")
			.xpect_contains("<head><meta charset=\"UTF-8\" />")
			.xpect_contains("<meta name=\"page-launch\" />")
			.xpect_contains("<p>page body</p>");
		render(request("", MediaType::Text))
			.xpect_contains("<meta name=\"page-launch\" />");
	}

	/// A tool's body is the viewport's column, a site's the document's flow.
	#[beet_core::test]
	fn the_flow_shapes_the_body() {
		/// The `<body ..>` open tag of `html`.
		fn body_tag(html: &str) -> String {
			let open = html.find("<body").unwrap();
			html[open..open + html[open..].find('>').unwrap()].to_string()
		}
		let app = render_template(
			&mut shell_world(request("", MediaType::Html)),
			rsx! { <PageShell><p>"page body"</p></PageShell> },
		);
		body_tag(&app).xpect_contains(PAGE_SHELL.as_selector().as_str());
		body_tag(&render(request("", MediaType::Html)))
			.xpect_contains(classes::PAGE.as_selector().as_str())
			.xnot()
			.xpect_contains(PAGE_SHELL.as_selector().as_str());
	}

	/// The web-only chrome (`<Stylesheet/>` bakes a `<style>`) is emitted for
	/// an HTML request.
	#[beet_core::test]
	fn chrome_present_for_html() {
		render(request("", MediaType::Html)).xpect_contains("<style");
	}

	/// A wildcard `Accept` (`*/*`, the curl/bot default) gets the same styled
	/// chrome: it renders the html page, so it must ship the html head.
	/// Regression: the bare variant was cacheable html, so one wildcard
	/// request poisoned the edge cache with an unstyled page for every
	/// browser.
	#[beet_core::test]
	fn chrome_present_for_wildcard() {
		render(request("", MediaType::from_content_type("*/*")))
			.xpect_contains("<style");
	}

	/// The same chrome is gated off for a non-html (terminal) request: baking
	/// the rule set to CSS there is wasted, since the terminal's `<head>` is
	/// hidden.
	#[beet_core::test]
	fn chrome_absent_for_non_html() {
		render(request("", MediaType::AnsiTerm))
			.xpect_contains("page")
			.xnot()
			.xpect_contains("<style");
	}

	/// A pinned `?color-scheme=light` request paints `page` plus the
	/// light-scheme class on the body.
	#[beet_core::test]
	fn pinned_scheme_on_body() {
		render(request("?color-scheme=light", MediaType::Html))
			.xpect_contains(classes::PAGE.as_selector().as_str())
			.xpect_contains(classes::LIGHT_SCHEME.as_selector().as_str());
	}

	/// A theme key in the url is declared after the sheet it lays over.
	#[beet_core::test]
	fn a_url_theme_follows_the_sheet() {
		let red = "?theme.primary=%23ff0000";
		let html = render(request(red, MediaType::Html));
		let sheet = html.find("data-beet-sheet").unwrap();
		let laid = html.rfind("<style>:root{--org-beet-ui-themeTones").unwrap();
		(laid > sheet).xpect_true();
		render(request("", MediaType::Html))
			.xnot()
			.xpect_contains("<style>:root{--org-beet-ui-themeTones");
	}

	/// The head links the declared icon set, and no icon without one.
	#[beet_core::test]
	fn head_links_the_declared_icon_set() {
		render(request("", MediaType::Html))
			.xnot()
			.xpect_contains("rel=\"icon\"");
		let mut world = shell_world(request("", MediaType::Html));
		world.spawn(IconSet::new(fwd_path!("assets/logo/logo.png")));
		render_world(&mut world)
			.xpect_contains("href=\"/assets/logo/favicon.ico\"")
			.xpect_contains("href=\"/assets/logo/icon-180-background.png\"")
			.xpect_contains("href=\"/assets/logo/site.webmanifest\"");
	}

	/// The page's channel script is injected into the head centrally: with
	/// the channel's route declared and a directory watched (`--watch`),
	/// the shell emits it, so every page served through it reloads without
	/// opting in. Otherwise it renders nothing.
	#[cfg(all(
		feature = "client_io",
		feature = "http",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	fn injects_the_channel_script_when_watching() {
		let mut world = shell_world(request("", MediaType::Html));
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

	/// No-flash sidebar: the served `<nav id="sidebar">` carries no
	/// `aria-hidden` attribute, and the baked stylesheet hides the rail below
	/// the breakpoint unless `sidebar.js` has set `aria-hidden="false"`, so a
	/// narrow-screen first paint never shows the rail while the script defers.
	#[beet_core::test]
	fn sidebar_hidden_before_script() {
		let html = render_template(
			&mut shell_world(request("", MediaType::Html)),
			rsx! {
				<PageShell flow=ShellFlow::Document>
					<RouteSidebar home=false/>
				</PageShell>
			},
		);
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

	/// With social cards declared, a listed page previews as its own card and
	/// an unlisted one as the root route's, each an absolute url filling the
	/// large summary card.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn head_previews_the_declared_social_card() {
		let mut world = syndication_world(Some("https://beetmania.beet.org"));
		let store = BlobStore::temp();
		store
			.insert(
				&fwd_path!("HeadLayout.bsx"),
				"<html><RouteHead/><body><slot/></body></html>",
			)
			.await
			.unwrap();
		let linked = test_package::link(&mut world, &store).await;
		world.global_mut().insert(store);
		let root = spawn_syndication_router(&mut world, rsx! {
			<SocialCards font="fonts/inter.ttf"/>
		});
		world.entity_mut(root).insert((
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
		let card = "https://beetmania.beet.org/assets/og/blog/ecs-router.png";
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
			r#"content="https://beetmania.beet.org/assets/og/index.png""#,
		);
	}
}
