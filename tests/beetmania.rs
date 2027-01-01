//! The on-disk `beetmania` example rendered as a fixture: its real `main.bsx`
//! entry, `templates/`, and `routes/` loaded through a [`BlobStore`] over an
//! [`FsStore`] (the same store-backed build the `beet` binary runs), then served.
//!
//! Where `crates/beet_router/tests/beetmania.rs` asserts the no-code mechanics from
//! inline `const` BSX, this proves the *committed example files* render: the home
//! and a markdown route inside the layout, and the no-code counter's bindings
//! painting, over the web and the terminal.
beet::test_main!();

use beet::prelude::*;

#[path = "beetmania/mod.rs"]
mod beetmania;
use beetmania::build_site;

/// A world with the render substrate the on-disk site loads against, then the built
/// site root and its dispatch router: `RouterPlugin` brings the BSX engine + spread
/// server/middleware types (+ `AsyncPlugin`), `ProjectPlugin` the cook-off's board, and the style rules the
/// `Theme`/`<Rule>` declarations resolve against.
///
/// The entry root is a command dispatcher whose `serve` route holds the servers,
/// so a render addresses the [`Router`] that serves pages beneath it.
async fn site_world() -> (World, Entity, Entity) {
	let mut world = (AsyncPlugin, RouterPlugin, ProjectPlugin).into_world();
	let root = build_site(&mut world).await;
	let router = world
		.run_system_cached_with::<_, Result<Entity>, _, _>(find_router, root)
		.unwrap()
		.unwrap();
	(world, root, router)
}

/// A `GET {path}` request negotiating HTML (the web render target).
fn html_get(path: &str) -> Request {
	Request::get(path).with_header::<header::Accept>(vec![MediaType::Html])
}

/// Render `path` against `router`, negotiating HTML.
async fn render(world: &mut World, router: Entity, path: &str) -> String {
	world.entity_mut(router).exchange_str(html_get(path)).await
}

#[beet::test]
async fn entry_lands_on_root() {
	let (world, root, router) = site_world().await;
	// the entry declares its package beside the command dispatcher; the
	// servers sit on the `serve` route, the site's router their child
	let dispatcher = world
		.entity(root)
		.get::<Children>()
		.unwrap()
		.iter()
		.find(|child| world.entity(*child).contains::<CliServer>())
		.unwrap();
	world
		.entity(dispatcher)
		.contains::<CallOnReady>()
		.xpect_true();
	let serve = world.entity(router).get::<ChildOf>().unwrap().parent();
	world.entity(serve).contains::<HttpServer>().xpect_true();
	world.entity(serve).contains::<PathPartial>().xpect_true();
	// the spread middleware stacks on the router beside its dispatch
	world.entity(router).contains::<Router>().xpect_true();
	world
		.entity(router)
		.contains::<RequestLogger>()
		.xpect_true();
	world.entity(router).contains::<Layout>().xpect_true();
	// the markup `<RuntimeConfig/>` patched the live resource
	world
		.resource::<RuntimeConfig>()
		.title
		.as_str()
		.xpect_eq("Beetmania");
	// the on-disk routes assembled into the router's own url space, resolved from
	// the held root rather than read off it: the tree lives on the `Router` child.
	let tree = RouteTree::of(&world, root).unwrap();
	tree.find(&["guides", "moderation"]).xpect_some();
	tree.find(&["blog", "welcome-to-beetmania"]).xpect_some();
	tree.find(&["counter"]).xpect_some();
}

#[beet::test]
async fn home_renders_in_layout() {
	let (mut world, _root, router) = site_world().await;
	render(&mut world, router, "")
		.await
		.as_str()
		// the `templates/Layout.bsx` doctype leads the document, so the served page
		// is a standards-mode HTML document
		.xpect_starts_with("<!DOCTYPE html><html")
		// the `templates/Layout.bsx` document wraps the page in the shell's head
		.xpect_contains(r#"<meta charset="UTF-8""#)
		// the markdown home body, parsed to elements and transcluded into <main>
		.xpect_contains("The home of the humble beet")
		.xpect_contains("Browse the recipes")
		// the markup-declared title surfaces through the default head's og:site_name
		.xpect_contains("Beetmania");
}

#[beet::test]
async fn markdown_route_renders_in_layout() {
	let (mut world, _root, router) = site_world().await;
	render(&mut world, router, "guides/moderation")
		.await
		.as_str()
		// the layout chrome
		.xpect_contains(r#"<meta charset="UTF-8""#)
		// the frontmatter title lifted into the document <title>
		.xpect_contains("<title>How Not to Eat Too Many Beets</title>")
		// the markdown body, parsed to elements
		.xpect_contains("It is called beeturia")
		// `RouteSidebar` collects the tree, marking the active link
		.xpect_contains("aria-current=\"page\"");
}

#[beet::test]
async fn blog_markdown_route_renders() {
	let (mut world, _root, router) = site_world().await;
	render(&mut world, router, "blog/welcome-to-beetmania")
		.await
		.as_str()
		.xpect_contains("<title>Welcome to Beetmania</title>")
		.xpect_contains("The first post, served straight");
}

/// The cook-off's page holds the board of its work, a card in each column, and
/// a piece with nothing beneath it holds none.
#[beet::test]
async fn the_cook_off_has_a_board() {
	let (mut world, _root, router) = site_world().await;
	render(&mut world, router, "contest")
		.await
		.as_str()
		.xpect_contains("The Beetmania cook-off</h1>")
		.xpect_contains("Doing (2)")
		.xpect_contains("Needs attention (2)")
		.xpect_contains("Done (1)")
		.xpect_contains("href=\"/contest/washing-up\"")
		.xpect_contains("Hazel Ladle");
	render(&mut world, router, "contest/washing-up")
		.await
		.as_str()
		.xpect_contains("Wash up</h1>")
		.xnot()
		.xpect_contains("Needs attention (");
}

/// The no-code counter page paints its bindings from the committed files: the
/// Card template's `$prop:title` and the scoped `$record:count=0` init, with the
/// `bx:click` script staying a directive rather than an emitted attribute. The
/// Rust counter's web mirror, but authored entirely in `routes/counter.bsx`.
#[beet::test]
async fn counter_page_renders_its_bindings() {
	let (mut world, _root, router) = site_world().await;
	let html = render(&mut world, router, "counter").await;
	html.as_str()
		// the Card template's `$prop:title` binds the caller's prop into the heading
		.xpect_contains("<h2>Today</h2>")
		// the scoped `$record:count=0` init paints its value
		.xpect_contains("Beets eaten today: 0")
		.xnot()
		.xpect_contains("bx:click");
}

/// No page boots the browser runtime on load, each from the one layout: it
/// carries the table its thin runtime shows and answers it by, the home page's
/// for its scheme toggle alone, and holds the loader until its user asks for
/// more, its launch saying the page may reach its own origin alone.
#[beet::test]
async fn a_page_holds_its_loader() {
	let (mut world, _root, router) = site_world().await;
	let is_table = r#"<script type="application/vnd.beet.page+json">"#;
	// a build sending its store's changes has the page's runtime watch them
	let watch = if cfg!(feature = "client_io") {
		" --watch"
	} else {
		""
	};
	render(&mut world, router, "counter")
		.await
		.xpect_contains(is_table)
		.xpect_contains(PreBoot::GLOBAL)
		.xpect_contains("import(\\\"/runtime/beet-ui/browser/main.js")
		.xpect_contains(format!(
			">serve --entry=main.bsx --package=http:package --page-sources= --server=dom{watch}<",
		))
		.xnot()
		.xpect_contains("await import(\"/runtime/beet-ui");
	render(&mut world, router, "")
		.await
		.xpect_contains("The home of the humble beet")
		.xpect_contains(is_table)
		.xpect_contains(r#""name":"data-color-scheme-toggle""#)
		.xnot()
		.xpect_contains("await import(\"/runtime/beet-ui");
}

#[beet::test]
async fn repeated_requests_are_stable() {
	let (mut world, _root, router) = site_world().await;
	// the shared layout/route content must survive request after request: each
	// render byte-identical (the layout despawn-hazard regression).
	let first = world.entity_mut(router).exchange_str(html_get("")).await;
	let second = world.entity_mut(router).exchange_str(html_get("")).await;
	first.xpect_eq(second);
}

#[beet::test]
async fn terminal_renders_full_layout() {
	let (mut world, _root, router) = site_world().await;
	// the terminal target negotiates text, not HTML, but renders the *full* layout
	// around the body; the non-visual `<head>`/`<style>` simply does not paint.
	world
		.entity_mut(router)
		.exchange_str(
			Request::get("")
				.with_header::<header::Accept>(vec![MediaType::Text]),
		)
		.await
		// the page body is present ...
		.xpect_contains("The home of the humble beet")
		// ... while the non-visual document head never leaks as text
		.xnot()
		.xpect_contains("<meta charset")
		.xnot()
		.xpect_contains("box-sizing");
}

/// Each page carries a policy naming the hosts it needs of those the site
/// declares, so a browser refuses any other: the home page only its own
/// origin, and a post that names no picture, its comments' avatars' too.
#[beet::test]
async fn a_page_reaches_the_hosts_it_needs() {
	let (mut world, _root, router) = site_world().await;
	for (path, hosts) in [
		("/", ""),
		("/blog/welcome-to-beetmania", " https://cdn.bsky.app"),
	] {
		world
			.entity_mut(router)
			.exchange(html_get(path))
			.await
			.headers
			.get::<header::ContentSecurityPolicy>()
			.unwrap()
			.unwrap()
			.xpect_starts_with(&format!(
				"default-src 'self'{hosts} 'unsafe-inline' data: blob:; script-src 'self' 'wasm-unsafe-eval'"
			));
	}
}
