//! Unit tests for the `beet_ui::widgets`.
//!
//! Each test spawns a widget into a minimal template world and asserts the
//! shape of the produced entity tree — root tag, semantic classes, attribute
//! presence, slotted content. Renderer tests live with the renderer.
//!
//! Gated behind `feature = "template"` (matching `Cargo.toml`'s
//! `required-features`).
#![cfg(feature = "template")]
beet_core::test_main!();

use beet_core::prelude::*;
use beet_net::prelude::RequestParts;
use beet_ui::prelude::classes;
use beet_ui::prelude::*;
// pin beet_ui's widget over bevy's deprecated `Button`, which `beet_core::prelude`
// carries under `bevy_default`
use beet_ui::prelude::Button;

/// A scene world with a [`PackageConfig`] resource. The document-layout widgets
/// read this synchronously at template build via `#[template(system)]`.
/// The widgets, the global palette and the package config a layout reads.
fn layout_world() -> World {
	let mut app = world_ext::ui_app();
	app.add_plugins(material::MaterialStylePlugin);
	with_package_config(core::mem::take(app.world_mut()))
}

/// `world` with the package config a layout reads.
fn with_package_config(mut world: World) -> World {
	world.insert_resource(PackageConfig {
		title: "Beet UI".into(),
		description: "test".into(),
		app_name: "beet_ui".into(),
		version: "0.0.0".into(),
		homepage: Some("https://example.test".into()),
		..default()
	});
	world
}

/// Every widget the set defines resolves by name, not just the ones an `rsx!`
/// call site reaches directly: `<Error>` is authored in markup and documented as
/// such, but was absent from the registration list while its sibling
/// `ErrorText` was present.
#[beet_core::test]
fn widgets_resolve_by_name() {
	let world = world_ext::ui_world();
	let registry = world.resource::<AppTypeRegistry>().read();
	for tag in ["Error", "ErrorText", "Button", "Toast"] {
		ReflectTemplate::registration_named(&registry, tag)
			.or_else(|| registry.get_with_short_type_path(tag))
			.is_some()
			.xpect_true();
	}
}

#[beet_core::test]
fn head_emits_charset_meta() {
	let mut world = layout_world();
	let root = world.spawn_template(rsx! { <Head/> }).unwrap().id();

	world.with_state::<ElementQuery, _>(|query| {
		query.get(root).unwrap().tag().xpect_eq("head");
		query
			.iter_descendants_inclusive(root)
			.find(|el| el.attribute("charset").is_some())
			.unwrap()
			.attribute_string("charset")
			.xpect_eq("UTF-8");
	});
}

#[beet_core::test]
fn head_title_defaults_to_package_config() {
	// the standalone head renders its own `<title>` seeded from the package title.
	let mut world = layout_world();
	let root = world.spawn_template(rsx! { <Head/> }).unwrap().id();
	let html = render_html(&mut world, root);
	html.as_str().xpect_contains("<title>Beet UI</title>");
}

#[beet_core::test]
fn head_omit_title_drops_own_title() {
	// `omit_title` lets a layout own the single `<title>`: the head renders none.
	let mut world = layout_world();
	let root = world
		.spawn_template(rsx! { <Head omit_title=true/> })
		.unwrap()
		.id();
	let html = render_html(&mut world, root);
	html.matches("<title>").count().xpect_eq(0);
}

#[beet_core::test]
fn head_includes_pwa_meta_beyond_twelve_children() {
	// the PWA/Twitter block pushes Head past 12 children; chunking keeps them
	let mut world = layout_world();
	let root = world.spawn_template(rsx! { <Head/> }).unwrap().id();
	world.with_state::<ElementQuery, _>(|query| {
		let names: Vec<String> = query
			.iter_descendants_inclusive(root)
			.filter(|el| el.attribute("name").is_some())
			.map(|el| el.attribute_string("name"))
			.collect();
		names
			.iter()
			.any(|n| n == "apple-mobile-web-app-capable")
			.xpect_true();
		names.iter().any(|n| n == "twitter:card").xpect_true();
	});
}

#[beet_core::test]
fn head_emits_single_og_site_name_from_package_config() {
	// the default head owns og:site_name, bound to `PackageConfig.title`; the
	// seeded value renders the title even before any document sync.
	let mut world = layout_world();
	let root = world.spawn_template(rsx! { <Head/> }).unwrap().id();
	let html = render_html(&mut world, root);
	// exactly one tag, carrying the resource title
	html.matches("og:site_name").count().xpect_eq(1);
	html.as_str()
		.xpect_contains("property=\"og:site_name\" content=\"Beet UI\"");
}

/// The page's own metadata reaches the tags a search result and a link preview
/// read: the description, the canonical url and the `article:*` block, each
/// falling back to the site only where the page declares nothing.
#[beet_core::test]
fn head_prefers_doc_metadata() {
	let mut world = layout_world();
	let meta = DocMeta {
		title: Some("ECS Router".into()),
		description: Some("routing as a tree of entities".into()),
		created: Date::parse("2025-08-09").ok(),
		updated: Date::parse("2025-09-01").ok(),
		authors: vec!["Pete Hayman".into()],
		video_url: Some("https://youtu.be/7koepBSRoUI".into()),
		..default()
	};
	let root = world
		.spawn_template(rsx! {
			<Head meta=meta url="https://example.test/blog/ecs-router"/>
		})
		.unwrap()
		.id();
	let html = render_html(&mut world, root);
	// the page description, not the package one, is what a result snippet shows
	html.as_str()
		.xpect_contains(
			r#"name="description" content="routing as a tree of entities""#,
		)
		// per-page canonical and og:url, not the site homepage
		.xpect_contains(
			r#"rel="canonical" href="https://example.test/blog/ecs-router""#,
		)
		.xpect_contains(
			r#"property="og:url" content="https://example.test/blog/ecs-router""#,
		)
		// a dated page is an article, with its dates and byline
		.xpect_contains(r#"property="og:type" content="article""#)
		.xpect_contains(
			r#"property="article:published_time" content="2025-08-09T00:00:00.000Z""#,
		)
		.xpect_contains(
			r#"property="article:modified_time" content="2025-09-01T00:00:00.000Z""#,
		)
		.xpect_contains(r#"property="article:author" content="Pete Hayman""#)
		// the companion video's poster frame is the social card, with no
		// `image_url` frontmatter at all
		.xpect_contains(
			r#"property="og:image" content="https://i.ytimg.com/vi/7koepBSRoUI/hqdefault.jpg""#,
		)
		.xpect_contains(r#"name="twitter:card" content="summary_large_image""#)
		// ..and the same facts again as structured data, which is what earns a
		// search result its byline and date
		.xpect_contains(r#"<script type="application/ld+json">"#)
		.xpect_contains(r#""@type":"Article""#)
		.xpect_contains(r#""headline":"ECS Router""#)
		.xpect_contains(r#""datePublished":"2025-08-09T00:00:00.000Z""#)
		.xpect_contains(r#""dateModified":"2025-09-01T00:00:00.000Z""#)
		.xpect_contains(r#""author":{"@type":"Person","name":"Pete Hayman"}"#)
		.xpect_contains(r#""publisher":{"@type":"Organization","name":"Beet UI"}"#)
		.xnot()
		.xpect_contains(r#"name="robots""#);
}

/// A page declaring no metadata still names the site: the description, the
/// canonical url and `og:type` all fall back, and no article tag is invented.
#[beet_core::test]
fn head_falls_back_to_the_site() {
	let mut world = layout_world();
	let root = world.spawn_template(rsx! { <Head/> }).unwrap().id();
	let html = render_html(&mut world, root);
	html.as_str()
		.xpect_contains(r#"name="description" content="test""#)
		// an origin with no path canonicalizes with its root slash, as a
		// browser normalizes one
		.xpect_contains(r#"rel="canonical" href="https://example.test/""#)
		.xpect_contains(r#"property="og:type" content="website""#)
		// an undated page is a `WebPage`, not an `Article`
		.xpect_contains(r#""@type":"WebPage""#)
		.xpect_contains(r#""headline":"Beet UI""#)
		.xnot()
		.xpect_contains("article:")
		.xnot()
		.xpect_contains("datePublished");
}

/// A page with no address of its own, ie a `404`, claims no url: no canonical,
/// no `og:url` and no JSON-LD `url`, rather than falling back to the site's.
#[beet_core::test]
fn head_omits_canonical() {
	let mut world = layout_world();
	let root = world
		.spawn_template(rsx! {
			<Head url="https://example.test/missing" omit_canonical=true/>
		})
		.unwrap()
		.id();
	render_html(&mut world, root)
		.as_str()
		.xpect_contains(r#"<script type="application/ld+json">"#)
		.xnot()
		.xpect_contains(r#"rel="canonical""#)
		.xnot()
		.xpect_contains("og:url")
		.xnot()
		.xpect_contains(r#""url":"#);
}

/// A `noindex` head asks crawlers not to index the page.
#[beet_core::test]
fn head_marks_noindex() {
	let mut world = layout_world();
	let root = world
		.spawn_template(rsx! { <Head noindex=true/> })
		.unwrap()
		.id();
	render_html(&mut world, root)
		.as_str()
		.xpect_contains(r#"name="robots" content="noindex""#);
}

/// The browser chrome takes a tint per scheme, each naming its scheme for the
/// pin in `color_scheme.js`: the light scheme's primary tone, which for a key
/// color at tone 40 is that color itself, and the dark scheme's primary
/// container. The tile, with no media query, takes the light.
#[beet_core::test]
fn head_tints_with_the_theme() {
	let mut world = layout_world();
	GlobalScope::insert(&mut world, Theme {
		color: Srgba::hex("#006c4f").unwrap().into(),
		..default()
	});
	let root = world.spawn_template(rsx! { <Head/> }).unwrap().id();
	render_html(&mut world, root)
		.as_str()
		.xpect_contains(
			r##"name="theme-color" media="(prefers-color-scheme: light)" content="#006C4F" data-scheme="light""##,
		)
		.xpect_contains(
			r##"name="theme-color" media="(prefers-color-scheme: dark)" content="#00513B" data-scheme="dark""##,
		)
		.xpect_contains(
			r##"name="msapplication-TileColor" content="#006C4F""##,
		);
}

/// A world with no theme has no tint to name, an error rather than an
/// invented one.
#[beet_core::test]
fn head_without_a_theme_errors() {
	with_package_config(world_ext::ui_world())
		.spawn_template(rsx! { <Head/> })
		.unwrap()
		.contains::<TemplateError>()
		.xpect_true();
}

#[beet_core::test]
fn header_renders_title_from_package_config() {
	let mut world = layout_world();
	let root = world.spawn_template(rsx! { <Header/> }).unwrap().id();

	world.with_state::<ElementQuery, _>(|query| {
		query.get(root).unwrap().tag().xpect_eq("header");
		query
			.iter_descendant_values(root)
			.any(|v| v.as_str().ok() == Some("Beet UI"))
			.xpect_true();
	});
}

#[beet_core::test]
fn footer_includes_version() {
	let mut world = layout_world();
	let root = world.spawn_template(rsx! { <Footer/> }).unwrap().id();

	world.with_state::<ElementQuery, _>(|query| {
		query.get(root).unwrap().tag().xpect_eq("footer");
		query
			.iter_descendant_values(root)
			.filter_map(|v| v.as_str().ok())
			.any(|s| s.contains("v0.0.0"))
			.xpect_true();
	});
}

/// Render `root` to an HTML string (layout widgets emit `<head>` etc).
fn render_html(world: &mut World, root: Entity) -> String {
	HtmlRenderer::new()
		.render(&mut RenderContext::new(
			world,
			root,
			&RequestParts::default(),
		))
		.unwrap()
		.to_string()
}

#[beet_core::test]
fn header_places_children_and_nav() {
	// a `#[template(system)]` widget receiving children: default content sits after
	// the title, `slot="nav"` content fills the <nav>. Proves the cloned-props
	// path carries slot children through a system template.
	let mut world = layout_world();
	let root = world
		.spawn_template(rsx! {
			<Header>
				<span slot="nav">"NavLink"</span>
				"HeaderExtra"
			</Header>
		})
		.unwrap()
		.id();
	render_html(&mut world, root)
		.as_str()
		.xpect_contains("HeaderExtra")
		.xpect_contains(
			"<nav class=\"app-bar-nav\"><span>NavLink</span></nav>",
		);
}

#[beet_core::test]
fn page_layout_forwards_through_nested_composition() {
	// the headline fix: PageLayout forwards head/header_nav/body through
	// HtmlDocument into Head/Header — multi-level forwarding the old `<slot>`
	// system could not do.
	let mut world = layout_world();
	let root = world
		.spawn_template(rsx! {
			<PageLayout>
				<meta slot="head" name="custom" content="x"/>
				<a slot="header-nav" href="/docs">"Docs"</a>
				"PageBody"
			</PageLayout>
		})
		.unwrap()
		.id();
	render_html(&mut world, root)
		.as_str()
		// the custom meta forwarded into <head> (Head's children), the nav link
		// into <nav> (Header's nav), and the body between header and footer.
		.xpect_contains("name=\"custom\"")
		.xpect_contains(">Docs</a>")
		.xpect_contains("PageBody");
}

#[beet_core::test]
fn html_document_root_is_html() {
	let mut world = layout_world();
	let root = world.spawn_template(rsx! { <HtmlDocument/> }).unwrap().id();
	world
		.entity(root)
		.get::<Element>()
		.unwrap()
		.tag()
		.xpect_eq("html");
}

#[beet_core::test]
fn page_layout_root_is_html() {
	let mut world = layout_world();
	let root = world.spawn_template(rsx! { <PageLayout/> }).unwrap().id();
	// PageLayout wraps HtmlDocument, whose root is <html>
	world
		.entity(root)
		.get::<Element>()
		.unwrap()
		.tag()
		.xpect_eq("html");
}

#[beet_core::test]
fn content_layout_root_is_html() {
	let mut world = layout_world();
	let root = world
		.spawn_template(rsx! { <ContentLayout/> })
		.unwrap()
		.id();
	world
		.entity(root)
		.get::<Element>()
		.unwrap()
		.tag()
		.xpect_eq("html");
}

#[beet_core::test]
fn text_field_uses_input_classes() {
	let mut world = world_ext::ui_world();
	let root = world
		.spawn_template(rsx! { <TextField name="username"/> })
		.unwrap()
		.id();

	world.with_state::<ElementQuery, _>(|query| {
		let view = query.get(root).unwrap();
		view.tag().xpect_eq("input");
		view.contains_class_name(&classes::INPUT).xpect_true();
		view.contains_class_name(&classes::INPUT_OUTLINED)
			.xpect_true();
	});
}

#[beet_core::test]
fn text_field_variant_changes_class() {
	let mut world = world_ext::ui_world();
	let root = world
		.spawn_template(rsx! {
			<TextField name="x" variant=TextFieldVariant::Filled/>
		})
		.unwrap()
		.id();
	world.with_state::<ElementQuery, _>(|query| {
		let view = query.get(root).unwrap();
		view.contains_class_name(&classes::INPUT_FILLED)
			.xpect_true();
		view.contains_class_name(&classes::INPUT_OUTLINED)
			.xpect_false();
	});
}

#[beet_core::test]
fn text_field_field_attaches_field_ref() {
	let mut world = world_ext::ui_world();
	// supplied: the FieldRef component attaches to the input entity
	let root = world
		.spawn_template(rsx! {
			<TextField name="email" field=FieldRef::new("email")/>
		})
		.unwrap()
		.id();
	world.entity(root).get::<FieldRef>().unwrap();

	// omitted: no FieldRef
	let bare = world
		.spawn_template(rsx! { <TextField name="email"/> })
		.unwrap()
		.id();
	world.entity(bare).get::<FieldRef>().is_none().xpect_true();
}

#[beet_core::test]
fn text_field_omits_unset_optional_attrs() {
	let mut world = world_ext::ui_world();
	// omitted: no `name`/`placeholder` attributes (not an empty `name=""`)
	let bare = world.spawn_template(rsx! { <TextField/> }).unwrap().id();
	// supplied: the attribute is present with its value
	let named = world
		.spawn_template(rsx! { <TextField name="email"/> })
		.unwrap()
		.id();
	world.with_state::<ElementQuery, _>(|query| {
		let bare = query.get(bare).unwrap();
		bare.attribute("name").is_none().xpect_true();
		bare.attribute("placeholder").is_none().xpect_true();
		query
			.get(named)
			.unwrap()
			.attribute_string("name")
			.xpect_eq("email");
	});
}

#[beet_core::test]
fn text_area_root_is_textarea() {
	let mut world = world_ext::ui_world();
	let root = world
		.spawn_template(rsx! { <TextArea name="bio"/> })
		.unwrap()
		.id();
	world
		.entity(root)
		.get::<Element>()
		.unwrap()
		.tag()
		.xpect_eq("textarea");
}

#[beet_core::test]
fn select_root_is_select() {
	let mut world = world_ext::ui_world();
	let root = world
		.spawn_template(rsx! { <Select name="country"/> })
		.unwrap()
		.id();
	world.with_state::<ElementQuery, _>(|query| {
		let view = query.get(root).unwrap();
		view.tag().xpect_eq("select");
		view.contains_class_name(&classes::SELECT).xpect_true();
		view.contains_class_name(&classes::SELECT_OUTLINED)
			.xpect_true();
	});
}

#[beet_core::test]
fn form_root_is_form() {
	let mut world = world_ext::ui_world();
	let root = world
		.spawn_template(rsx! { <Form name="signup"/> })
		.unwrap()
		.id();
	world
		.entity(root)
		.get::<Element>()
		.unwrap()
		.tag()
		.xpect_eq("form");
}

#[beet_core::test]
fn error_text_carries_class() {
	let mut world = world_ext::ui_world();
	let root = world
		.spawn_template(rsx! { <ErrorText message="oops"/> })
		.unwrap()
		.id();
	world.with_state::<ElementQuery, _>(|query| {
		let view = query.get(root).unwrap();
		view.tag().xpect_eq("span");
		view.contains_class_name(&classes::ERROR_TEXT).xpect_true();
		query
			.iter_descendant_values(root)
			.any(|v| v.as_str().ok() == Some("oops"))
			.xpect_true();
	});
}

/// A `<Table>` is its scroll wrapper around a `<table>` with every section.
#[beet_core::test]
fn table_has_head_body_foot_sections() {
	let mut world = world_ext::ui_world();
	let root = world.spawn_template(rsx! { <Table/> }).unwrap().id();

	world.with_state::<ElementQuery, _>(|query| {
		let wrapper = query.get(root).unwrap();
		wrapper.tag().xpect_eq("div");
		wrapper
			.contains_class_name(&classes::TABLE_SCROLL)
			.xpect_true();
		let tags: Vec<_> = query
			.iter_descendants_inclusive(root)
			.map(|el| el.tag().to_string())
			.collect();
		tags.contains(&"table".to_string()).xpect_true();
		tags.contains(&"thead".to_string()).xpect_true();
		tags.contains(&"tbody".to_string()).xpect_true();
		tags.contains(&"tfoot".to_string()).xpect_true();
	});
}

#[beet_core::test]
fn sidebar_renders_nav() {
	let mut world = world_ext::ui_world();
	let nodes = vec![SidebarNode {
		display_name: "Home".into(),
		path: Some(FwdPath::default()),
		..default()
	}];
	let root = world
		.spawn_template(rsx! { <Sidebar nodes=nodes/> })
		.unwrap()
		.id();
	world.with_state::<ElementQuery, _>(|query| {
		let view = query.get(root).unwrap();
		view.tag().xpect_eq("nav");
		view.contains_class_name(&classes::SIDEBAR).xpect_true();
	});
}

#[beet_core::test]
fn sidebar_branch_renders_details() {
	let mut world = world_ext::ui_world();
	let nodes = vec![SidebarNode {
		display_name: "Docs".into(),
		path: None,
		children: vec![SidebarNode {
			display_name: "Intro".into(),
			path: Some(fwd_path!("docs/intro")),
			..default()
		}],
		expanded: true,
		..default()
	}];
	let root = world
		.spawn_template(rsx! { <Sidebar nodes=nodes/> })
		.unwrap()
		.id();

	world.with_state::<ElementQuery, _>(|query| {
		let tags: Vec<_> = query
			.iter_descendants_inclusive(root)
			.map(|el| el.tag().to_string())
			.collect();
		tags.contains(&"details".to_string()).xpect_true();
		tags.contains(&"summary".to_string()).xpect_true();
	});
}

#[beet_core::test]
fn sidebar_active_leaf_marks_aria_current() {
	let mut world = world_ext::ui_world();
	let nodes = vec![SidebarNode {
		display_name: "About".into(),
		path: Some(fwd_path!("about")),
		active: true,
		..default()
	}];
	let root = world
		.spawn_template(rsx! { <Sidebar nodes=nodes/> })
		.unwrap()
		.id();
	// the active leaf carries an `aria-current` attribute
	world.with_state::<ElementQuery, _>(|query| {
		query
			.iter_descendants_inclusive(root)
			.filter_map(|el| {
				el.attribute("aria-current").map(|a| a.value.clone())
			})
			.any(|value| value == Value::str("page"))
			.xpect_true();
	});
}

#[beet_core::test]
fn preflight_emits_style() {
	let mut world = world_ext::ui_world();
	let root = world.spawn_template(rsx! { <Preflight/> }).unwrap().id();
	world
		.entity(root)
		.get::<Element>()
		.unwrap()
		.tag()
		.xpect_eq("style");
	world.with_state::<ElementQuery, _>(|query| {
		query
			.iter_descendant_values(root)
			.filter_map(|v| v.as_str().ok())
			.any(|s| s.contains("box-sizing: border-box"))
			.xpect_true();
	});
}

#[beet_core::test]
fn color_scheme_script_emits_scheme_classes() {
	let mut world = world_ext::ui_world();
	let root = world
		.spawn_template(rsx! { <ColorSchemeScript/> })
		.unwrap()
		.id();
	world
		.entity(root)
		.get::<Element>()
		.unwrap()
		.tag()
		.xpect_eq("script");
	world.with_state::<ElementQuery, _>(|query| {
		let body = query
			.iter_descendant_values(root)
			.filter_map(|v| v.as_str().ok())
			.collect::<String>();
		// the script references both scheme classes and keeps its pin in
		// the `preferences` store's layout, keyed by the short theme path
		body.as_str()
			.xpect_contains(&*classes::LIGHT_SCHEME.as_selector())
			.xpect_contains(&*classes::DARK_SCHEME.as_selector())
			.xpect_contains("prefers-color-scheme")
			.xpect_contains("setColorScheme")
			.xpect_contains("store:preferences:")
			.xpect_contains(Theme::type_path());
	});
}

#[beet_core::test]
fn render_console_emits_panel() {
	let mut world = world_ext::ui_world();
	let root = world
		.spawn_template(rsx! { <RenderConsole/> })
		.unwrap()
		.id();
	// the `#beet-console` panel the captured console lines append to: the
	// styling now lives in the global rule set (emitted by `<Stylesheet>`), so
	// the widget only carries the script handle (`id` + panel class) and the
	// console-wrapping `<script>`.
	world.with_state::<ElementQuery, _>(|query| {
		let view = query.get(root).unwrap();
		view.tag().xpect_eq("div");
		view.attribute_string("id").xpect_eq("beet-console");
		// the panel class consts are `pub(crate)`, so assert via the class string
		view.contains_class_name(&ClassName::new_static("beet-console-panel"))
			.xpect_true();
		query
			.iter_descendant_values(root)
			.filter_map(|v| v.as_str().ok())
			.collect::<String>()
			.as_str()
			.xpect_contains("getElementById(\"beet-console\")");
	});
}

#[cfg(feature = "net")]
#[beet_core::test]
fn analytics_emits_script() {
	let mut world = world_ext::ui_world();
	let root = world.spawn_template(rsx! { <Analytics/> }).unwrap().id();
	world
		.entity(root)
		.get::<Element>()
		.unwrap()
		.tag()
		.xpect_eq("script");
}

#[beet_core::test]
fn page_break_emits_page_break_class() {
	let mut world = world_ext::ui_world();
	let root = world.spawn_template(rsx! { <PageBreak/> }).unwrap().id();
	world.with_state::<ElementQuery, _>(|query| {
		query
			.get(root)
			.unwrap()
			.contains_class_name(&classes::PAGE_BREAK)
			.xpect_true();
	});
}

#[beet_core::test]
fn button_emits_base_and_variant_class() {
	let mut world = world_ext::ui_world();
	let root = world
		.spawn_template(
			rsx! { <Button variant=ButtonVariant::Error>"Save"</Button> },
		)
		.unwrap()
		.id();
	world.with_state::<ElementQuery, _>(|query| {
		let view = query.get(root).unwrap();
		view.tag().xpect_eq("button");
		view.contains_class_name(&classes::BTN).xpect_true();
		view.contains_class_name(&classes::BTN_ERROR).xpect_true();
		view.contains_class_name(&classes::BTN_FILLED).xpect_false();
		query
			.iter_descendant_values(root)
			.any(|v| v.as_str().ok() == Some("Save"))
			.xpect_true();
	});
}

#[beet_core::test]
fn icon_button_adds_icon_class() {
	let mut world = world_ext::ui_world();
	let root = world
		.spawn_template(rsx! { <IconButton>"+"</IconButton> })
		.unwrap()
		.id();
	world.with_state::<ElementQuery, _>(|query| {
		let view = query.get(root).unwrap();
		view.tag().xpect_eq("button");
		view.contains_class_name(&classes::BTN_ICON).xpect_true();
	});
}

#[beet_core::test]
fn link_is_anchor_styled_as_button() {
	let mut world = world_ext::ui_world();
	let root = world
		.spawn_template(rsx! {
			<Link href="/" variant=ButtonVariant::Outlined>"Home"</Link>
		})
		.unwrap()
		.id();
	world.with_state::<ElementQuery, _>(|query| {
		let view = query.get(root).unwrap();
		view.tag().xpect_eq("a");
		view.attribute_string("href").xpect_eq("/");
		view.contains_class_name(&classes::BTN).xpect_true();
		view.contains_class_name(&classes::BTN_OUTLINED)
			.xpect_true();
	});
}
