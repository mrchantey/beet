//! [`PagePolicy`]: the hosts one page may fetch from.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(feature = "std")]
use beet_scene::prelude::*;

/// The hosts one page of a site that bounds its pages ([`AllowedHostsPolicy`])
/// may fetch from.
///
/// A page made of documents, the one it serves and each layout wrapping it,
/// reaches the hosts those need, folded at compile into the package record's
/// [`PageHosts`] and held there to the site's own [`AllowedHosts`]. Any other
/// page, ie one a rust handler or template builds, one loading a url only known
/// as it renders, one showing other pages of the site in panes and one of a
/// package compiled without them, may need any host the site declares, so it
/// reaches them all.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PagePolicy(AllowedHosts);

impl PagePolicy {
	/// What the page `route` answers with reaches, `None` where no policy
	/// bounds it or its site declares no host.
	///
	/// ## Errors
	/// Errors when the package record's hosts do not read.
	pub fn of(world: &mut World, route: Entity) -> Result<Option<Self>> {
		let site = world.with_state::<(
			AncestorQuery<(), With<AllowedHostsPolicy>>,
			AllowedHostsQuery,
		), _>(|(policies, hosts)| {
			let site = policies.get_entity(route).ok()?;
			hosts.reached_by(site)
		});
		let Some(site) = site else {
			return None.xok();
		};
		#[cfg(feature = "std")]
		if let Some(needed) = Self::needed(world, route)? {
			let hosts = needed.needs.into_iter().map(|need| need.host);
			return Some(Self(AllowedHosts::new(hosts))).xok();
		}
		Some(Self(site)).xok()
	}

	/// What every document the page of `route` is made of needs, `None` where
	/// the page is not known by its documents alone.
	#[cfg(feature = "std")]
	fn needed(
		world: &mut World,
		route: Entity,
	) -> Result<Option<DocumentHosts>> {
		// each document beside the entity whose package it is named in
		let entity = world.entity(route);
		let mut documents = if let Some(page) = entity.get::<ScenePage>() {
			vec![(route, DocPath::from(page.document.clone()))]
		} else if let Some(page) = entity.get::<FolderPage>() {
			page.documents
				.iter()
				.map(|document| (route, DocPath::from(document.clone())))
				.collect()
		} else {
			return None.xok();
		};
		let layouts =
			world.with_state::<AncestorQuery<&Layout>, _>(|layouts| {
				layouts
					.get_entities(route)
					.into_iter()
					.filter_map(|declarer| {
						layouts
							.query()
							.get(declarer)
							.ok()
							.map(|layout| (declarer, layout.0.clone()))
					})
					.collect::<Vec<_>>()
			});
		for (declarer, source) in layouts {
			match source {
				TemplateSource::Document(document) => {
					documents.push((declarer, document));
				}
				TemplateSource::Template(_) => return None.xok(),
			}
		}

		let mut needed = DocumentHosts::default();
		for (declarer, document) in documents {
			let linked =
				world.with_state::<LinkedPackageQuery, _>(|linked| {
					linked.get(declarer)
				})?;
			let (owner, local) = linked.locate(&document)?;
			let (path, _) = owner.package().scene(&local)?;
			let Some(hosts) = owner.package().body().try_get::<PageHosts>()?
			else {
				return None.xok();
			};
			needed.extend(hosts.get(&path).cloned().unwrap_or_default());
		}
		(!needed.is_open).then_some(needed).xok()
	}

	/// Whether a page of `other` may be shown under this one's policy, every
	/// host it reaches being reached already.
	pub fn covers(&self, other: &Self) -> bool {
		other.0.hosts().iter().all(|rule| self.0.covers(rule))
	}

	/// The `Content-Security-Policy` admitting the page's origin and these
	/// hosts over `https:`, a port other than `443` written out.
	pub(crate) fn policy(&self) -> String {
		let sources = self
			.0
			.hosts()
			.iter()
			.map(|rule| {
				let host = rule.host().url_host();
				match rule.port() {
					443 => format!(" https://{host}"),
					port => format!(" https://{host}:{port}"),
				}
			})
			.collect::<String>();
		format!(
			"default-src 'self'{sources} 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval' data: blob:"
		)
	}
}

/// What the page a browser tab loaded reaches, on its [`DomHost`]: the tab
/// keeps that page's policy until it loads another, so a page navigated to in
/// world shows under it. `None` where no policy bounds the tab.
#[cfg(feature = "std")]
#[derive(Debug, Clone, Component)]
pub(crate) struct LoadedPolicy(Option<PagePolicy>);

#[cfg(feature = "std")]
impl LoadedPolicy {
	/// Whether the page at `path` of `router` may be shown in the tab of
	/// `host` without loading it, the first page asked of being the one the tab
	/// loaded.
	///
	/// ## Errors
	/// Errors as [`PagePolicy::of`] does.
	pub fn admits(
		world: &mut World,
		host: Entity,
		router: Entity,
		path: &[SmolStr],
	) -> Result<bool> {
		let route = RouteTree::of(world, router)
			.ok()
			.and_then(|tree| tree.find(path))
			.map(|node| node.entity)
			.unwrap_or(router);
		let reach = PagePolicy::of(world, route)?;
		let Some(Self(loaded)) = world.get::<Self>(host) else {
			world.entity_mut(host).insert(Self(reach));
			return true.xok();
		};
		match (loaded, reach) {
			(Some(loaded), Some(reach)) => loaded.covers(&reach),
			(Some(_), None) => false,
			(None, _) => true,
		}
		.xok()
	}
}

#[cfg(all(test, feature = "compile", feature = "dag_cbor"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	const SITE: &str = r#"<Router {AllowedHostsPolicy}>
	<Instance document="hosts.bsx"/>
	<ServerIslands/>
	<RoutesFolder src="routes"/>
	<Route path="blog" {Layout(Document("Article.bsx"))}><RoutesFolder src="blog"/></Route>
</Router>"#;

	/// A site allowing `a.example` and `b.example`: a page showing a card that
	/// loads from the first, one showing nothing, one of a bound picture, and a
	/// post whose layout loads from the second in a template.
	const FILES: &[(&str, &str)] = &[
		("main.bsx", SITE),
		(
			"hosts.bsx",
			r#"<AllowedHosts hosts=["a.example", "b.example"]/>"#,
		),
		("Card.bsx", r#"<img src="https://a.example/card.png"/>"#),
		(
			"Article.bsx",
			r#"<main><slot/><ul><template><li><img src="https://b.example/row.png"/></li></template></ul></main>"#,
		),
		(
			"Picture.bsx",
			r#"<StringField name="src" default="/a.png"/><img src=$prop:src/>"#,
		),
		(
			"routes/card.bsx",
			r#"<main><Instance document="Card.bsx"/><img src="/own.png"/></main>"#,
		),
		(
			"routes/island.bsx",
			r#"<ServerIsland name="card"><Instance document="Card.bsx"/></ServerIsland>"#,
		),
		(
			"routes/plain.bsx",
			r#"<main><p>plain</p><img src="/own.png"/></main>"#,
		),
		("routes/bound.bsx", r#"<Instance document="Picture.bsx"/>"#),
		("blog/post.bsx", "<p>a post</p>"),
		#[cfg(feature = "workspace")]
		("routes/desk.bsx", "<main><div {PanePage}/></main>"),
	];

	async fn policy(
		world: &mut World,
		root: Entity,
		path: &str,
	) -> Option<String> {
		let response = world
			.entity_mut(root)
			.exchange(
				Request::get(path)
					.with_header::<header::Accept>(vec![MediaType::Html]),
			)
			.await;
		if response.status() != StatusCode::OK {
			panic!("{path}: {}", response.text().await.unwrap());
		}
		response
			.headers
			.get::<header::ContentSecurityPolicy>()
			.map(|value| {
				value
					.unwrap()
					.split_whitespace()
					.filter(|source| source.starts_with("https:"))
					.collect::<Vec<_>>()
					.join(" ")
			})
	}

	/// Each page is allowed what it shows alone, through what it instances, its
	/// layout and its layout's rows, and every host of the site where a url is
	/// only known as it renders or it shows the site's other pages.
	#[beet_core::test]
	async fn a_page_reaches_what_it_shows() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, FILES).await;
		let linked = world
			.with_state::<LinkedPackageQuery, _>(|linked| linked.get(root))
			.unwrap();
		assert_compiled(&linked);
		for (path, expected) in [
			("card", "https://a.example"),
			("island", "https://a.example"),
			("plain", ""),
			("bound", "https://a.example https://b.example"),
			("blog/post", "https://b.example"),
			#[cfg(feature = "workspace")]
			("desk", "https://a.example https://b.example"),
		] {
			policy(&mut world, root, path)
				.await
				.xpect_eq(Some(expected.to_string()));
		}
	}

	/// Every document of `linked` compiled, a failed one standing in as a page
	/// that needs no host.
	fn assert_compiled(linked: &LinkedPackage) {
		linked
			.package()
			.body()
			.try_get::<CompileWarnings>()
			.unwrap()
			.unwrap_or_default()
			.0
			.into_iter()
			.filter(|warning| {
				matches!(warning, CompileWarning::FailedDocument { .. })
			})
			.map(|warning| warning.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(Vec::<String>::new());
	}

	/// The compile of `FILES` with `file` replaced or added.
	async fn compiled(file: (&str, &str)) -> Result {
		let mut files = FILES
			.iter()
			.filter(|(path, _)| *path != file.0)
			.copied()
			.collect::<Vec<_>>();
		files.push(file);
		let store = test_package::store(&files).await;
		(AsyncPlugin, RouterPlugin)
			.into_world()
			.run_async_local_then(async move |world| {
				let linked =
					LinkedPackage::compile_documents(&world, &store).await?;
				assert_compiled(&linked);
				OK
			})
			.await
	}

	/// A served page or layout needing a host the site's list lacks refuses the
	/// compile naming the host and what needs it; a document the site never
	/// serves does not.
	#[beet_core::test]
	async fn refuses_a_host_the_site_lacks() {
		compiled(("hosts.bsx", r#"<AllowedHosts hosts=["a.example"]/>"#))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`b.example`, needed by <img src> in Article.bsx");
		compiled(("notes.bsx", r#"<img src="https://c.example/a.png"/>"#))
			.await
			.unwrap();
	}

	/// A page of a served folder is held to the site's hosts, by its own url.
	#[beet_core::test]
	async fn refuses_a_folders_page() {
		compiled((
			"routes/post.bsx",
			r#"<img src="https://c.example/a.png"/>"#,
		))
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("`c.example`, needed by <img src> in routes/post.bsx");
	}

	/// A widget's own hosts count where a page shows it.
	#[beet_core::test]
	async fn refuses_a_widgets_host() {
		compiled(("routes/post.bsx", "<StandardSiteComments/>"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"`cdn.bsky.app`, needed by <StandardSiteComments> in routes/post.bsx",
			);
	}

	/// What an island swaps in later counts for the page holding it.
	#[beet_core::test]
	async fn refuses_an_islands_host() {
		compiled((
			"routes/post.bsx",
			r#"<ServerIsland name="comments"><StandardSiteComments/></ServerIsland>"#,
		))
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains(
			"`cdn.bsky.app`, needed by <StandardSiteComments> in routes/post.bsx",
		);
	}

	/// A tab keeps the policy of the page it loaded, so a page reaching further
	/// is loaded and never shown in place.
	#[beet_core::test]
	async fn a_tab_loads_a_page_reaching_further() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		test_package::load_files(&mut world, FILES).await;
		let router = world
			.query_filtered::<Entity, With<Router>>()
			.single(&world)
			.unwrap();
		let narrow = world.spawn_empty().id();
		let wide = world.spawn_empty().id();
		let mut admits = |host: Entity, path: &str| {
			let path = path.split('/').map(SmolStr::from).collect::<Vec<_>>();
			LoadedPolicy::admits(&mut world, host, router, &path).unwrap()
		};
		admits(narrow, "plain").xpect_true();
		admits(narrow, "card").xpect_false();
		admits(wide, "bound").xpect_true();
		admits(wide, "card").xpect_true();
		admits(wide, "blog/post").xpect_true();
	}

	/// `text` kept as the user's edit of the document at `path`, the package of
	/// `root` compiled again over it.
	async fn edit(world: &mut World, root: Entity, path: &str, text: &str) {
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let parsers = DocParsers::of(world);
		let body = parsers.body(&MediaBytes::new_bsx(text)).unwrap();
		let path = FwdPath::new(path).unwrap();
		world
			.run_async_local_then(async move |world| {
				linked.write_patches(&parsers, &path, &body).await?;
				LinkedPackage::reload(&world, root, false).await?;
				LinkedPackage::reload(&world, root, true).await
			})
			.await
			.unwrap();
	}

	/// An edit moves its page's hosts as a compile would, so a tab repaints in
	/// place while its policy covers them and loads the page once it does not.
	#[beet_core::test]
	async fn an_edit_moves_a_pages_hosts() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, FILES).await;
		let router = world
			.query_filtered::<Entity, With<Router>>()
			.single(&world)
			.unwrap();
		let tab = world.spawn_empty().id();
		let admits = |world: &mut World| {
			LoadedPolicy::admits(world, tab, router, &["plain".into()]).unwrap()
		};
		admits(&mut world).xpect_true();
		edit(
			&mut world,
			root,
			"routes/plain.bsx",
			r#"<main><p>edited</p><img src="/own.png"/></main>"#,
		)
		.await;
		admits(&mut world).xpect_true();
		edit(
			&mut world,
			root,
			"routes/plain.bsx",
			r#"<main><p>edited</p><img src="https://a.example/new.png"/></main>"#,
		)
		.await;
		policy(&mut world, root, "plain")
			.await
			.xpect_eq(Some("https://a.example".to_string()));
		admits(&mut world).xpect_false();
	}

	/// An edit needing a host the site lacks is kept and said, its page allowed
	/// what its source needs alone: the package still compiles, and the edits
	/// beside it still count.
	#[beet_core::test]
	async fn an_edit_never_widens_a_site() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, FILES).await;
		edit(
			&mut world,
			root,
			"routes/card.bsx",
			r#"<main><Instance document="Card.bsx"/><img src="https://c.example/new.png"/></main>"#,
		)
		.await;
		edit(
			&mut world,
			root,
			"routes/plain.bsx",
			r#"<main><p>plain</p><img src="https://b.example/new.png"/></main>"#,
		)
		.await;
		for (path, expected) in [
			("card", "https://a.example"),
			("plain", "https://b.example"),
		] {
			policy(&mut world, root, path)
				.await
				.xpect_eq(Some(expected.to_string()));
		}
		let refused = world
			.get::<LinkedPackage>(root)
			.unwrap()
			.package()
			.body()
			.try_get::<CompileWarnings>()
			.unwrap()
			.unwrap_or_default()
			.0
			.into_iter()
			.filter_map(|warning| match warning {
				CompileWarning::UnhoistedPatches { document, reason } => {
					Some((document, reason))
				}
				_ => None,
			})
			.collect::<Vec<_>>();
		refused.len().xpect_eq(1);
		refused[0].0.as_str().xpect_eq("routes/card.bsx");
		refused[0].1.as_str().xpect_contains(
			"`c.example`, needed by <img src> in routes/card.bsx",
		);
	}

	/// A link to a page the tab's policy covers changes page in place, and one
	/// reaching further asks the browser to load it, which no native host has.
	// native alone: on wasm a host drives its tab's history, which deno lacks,
	// and `tests/beetmania_browser.rs` follows the same links in a real one
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn a_link_changes_page_in_place_unless_it_reaches_further() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		test_package::load_files(&mut world, FILES).await;
		let router = world
			.query_filtered::<Entity, With<Router>>()
			.single(&world)
			.unwrap();
		let host = world
			.spawn((DomHost::bundle(), Navigator::in_world(router, "card")))
			.id();
		for (path, is_in_place) in
			[("card", true), ("plain", true), ("blog/post", false)]
		{
			let followed = world
				.run_async_local_then(async move |world| {
					Navigator::navigate_to(
						world.entity(host),
						Url::coerce(path),
					)
					.await
				})
				.await;
			match is_in_place {
				true => followed.unwrap(),
				false => {
					followed
						.unwrap_err()
						.to_string()
						.xpect_contains("no tab to load");
				}
			}
		}
	}
}
