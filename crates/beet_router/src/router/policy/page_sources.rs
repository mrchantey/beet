//! [`PageSources`]: what one page may load of other sites, their hosts and the
//! script files of theirs it runs.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(feature = "std")]
use beet_scene::prelude::*;
use bevy::ecs::system::SystemParam;

/// What one page may load of other sites: the hosts it fetches from, where its
/// router bounds them ([`AllowedHostsPolicy`]), and the script files of theirs it
/// names, bounded or not. The default bounds nothing and names none.
///
/// A page made of documents, the one it serves and each layout wrapping it,
/// reaches the hosts those need, folded at compile into the package record's
/// [`PageHosts`], of those the site's own [`AllowedHosts`] allow. Any other
/// page, ie one a rust handler or template builds, one loading a url only known
/// as it renders, one showing other pages of the site in panes and one of a
/// site compiled without them, may need any host the site declares, so it
/// reaches them all. A script file is each its documents name by its address,
/// where the router's [`AllowedHosts`] hold its site ([`DocumentHosts::scripts`]), or each the package's
/// do for a page not known by its documents.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PageSources {
	/// The hosts it fetches from, `None` where nothing bounds them.
	hosts: Option<AllowedHosts>,
	/// The address of each script file of another site, as a policy names it.
	scripts: Vec<SmolStr>,
}

/// Reads the [`PageSources`] of the page a route answers with.
#[derive(SystemParam)]
pub struct PageSourcesQuery<'w, 's> {
	policies: AncestorQuery<'w, 's, (), With<AllowedHostsPolicy>>,
	routers: AncestorQuery<'w, 's, (), With<Router>>,
	hosts: AllowedHostsQuery<'w, 's>,
	#[cfg(feature = "std")]
	pages: Query<
		'w,
		's,
		(Option<&'static ScenePage>, Option<&'static FolderPage>),
	>,
	#[cfg(feature = "std")]
	layouts: AncestorQuery<'w, 's, &'static Layout>,
	#[cfg(feature = "std")]
	linked: LinkedPackageQuery<'w, 's>,
}

impl PageSourcesQuery<'_, '_> {
	/// What the page `route` answers with loads of the sites its router declares.
	///
	/// ## Errors
	/// Errors when the package record's hosts do not read.
	pub fn get(&self, route: Entity) -> Result<PageSources> {
		// the entity bounding it, else the outermost router declaring a host
		let bound = self.policies.get_entity(route).ok();
		let declared = bound.map_or_else(
			|| self.routers.get_entities(route),
			|bound| vec![bound],
		);
		let Some((site, limit)) = declared
			.into_iter()
			.rev()
			.find_map(|site| Some((site, self.hosts.reached_by(site)?)))
		else {
			return PageSources::default().xok();
		};
		cfg_if! {
			if #[cfg(feature = "std")] {
				let needed = self.needed(site, route)?;
				let scripts = needed
					.scripts
					.iter()
					.filter(|script| limit.covers(&script.host))
					.map(|script| script.src.clone())
					.collect();
				let hosts = bound.map(|_| match needed.is_open {
					true => limit,
					false => needed
						.needs
						.into_iter()
						.map(|need| need.host)
						.filter(|host| limit.covers(host))
						.xmap(AllowedHosts::new),
				});
				PageSources { hosts, scripts }.xok()
			} else {
				let _ = site;
				PageSources {
					hosts: bound.map(|_| limit),
					scripts: default(),
				}
				.xok()
			}
		}
	}

	/// What every document the page of `route`, of the site at `site`, is made
	/// of needs, and what every document of the package does, any host among
	/// it, where the page is not known by its documents alone.
	#[cfg(feature = "std")]
	fn needed(&self, site: Entity, route: Entity) -> Result<DocumentHosts> {
		let linked = self.linked.get(site);
		let of_package = || -> Result<DocumentHosts> {
			let mut needed = DocumentHosts::default();
			// a site no package holds names no document
			let documents = linked
				.as_ref()
				.ok()
				.map(|linked| linked.package().body().try_get::<PageHosts>())
				.transpose()?
				.flatten()
				.unwrap_or_default();
			for hosts in documents.0.into_values() {
				needed.extend(hosts);
			}
			needed.is_open = true;
			needed.xok()
		};
		// each document beside the entity whose package it is named in
		let mut documents = match self.pages.get(route) {
			Ok((Some(page), _)) => {
				vec![(route, DocPath::from(page.document.clone()))]
			}
			Ok((None, Some(page))) => page
				.documents
				.iter()
				.map(|document| (route, DocPath::from(document.clone())))
				.collect(),
			_ => return of_package(),
		};
		for declarer in self.layouts.get_entities(route) {
			match &self.layouts.query().get(declarer)?.0 {
				TemplateSource::Document(document) => {
					documents.push((declarer, document.clone()));
				}
				TemplateSource::Template(_) => return of_package(),
			}
		}

		// a dependency's record without them needs none, the site's own was
		// compiled without them
		if !self
			.linked
			.get(site)?
			.package()
			.body()
			.contains(&PageHosts::DEF)
		{
			return of_package();
		}
		let mut needed = DocumentHosts::default();
		for (declarer, document) in documents {
			let (path, hosts) = self
				.linked
				.get(declarer)?
				.package_meta_of::<PageHosts>(&document)?;
			needed.extend(
				hosts
					.and_then(|mut hosts| hosts.0.remove(&path))
					.unwrap_or_default(),
			);
		}
		needed.xok()
	}
}

impl PageSources {
	/// The hosts a page's launch says it was served with
	/// ([`BootstrapConfig::page_sources`]).
	///
	/// ## Errors
	/// Errors on a malformed host.
	#[cfg(feature = "std")]
	pub(crate) fn from_launch(hosts: &str) -> Result<Self> {
		let hosts = match hosts.is_empty() {
			true => AllowedHosts::default(),
			false => AllowedHosts::parse_list(hosts)?,
		};
		Self {
			hosts: Some(hosts),
			scripts: default(),
		}
		.xok()
	}

	/// What a page's launch says of its hosts, read back by
	/// [`from_launch`](Self::from_launch), `None` where nothing bounds them.
	#[cfg(feature = "std")]
	pub(crate) fn to_launch(&self) -> Option<SmolStr> {
		self.hosts.as_ref().map(|hosts| hosts.host_list().into())
	}

	/// Whether a page of `other` may be shown under this one's policy, every
	/// host it reaches being reached already. Its script files are no part of it,
	/// since a tab showing a page in place runs none.
	pub fn covers(&self, other: &Self) -> bool {
		match (&self.hosts, &other.hosts) {
			(None, _) => true,
			(Some(_), None) => false,
			(Some(hosts), Some(other)) => {
				hosts.beyond(other).hosts().is_empty()
			}
		}
	}

	/// The hosts `other` reaches past this one's, comma separated, `None` where
	/// either is not bounded.
	#[cfg(feature = "std")]
	fn beyond(&self, other: &Self) -> Option<String> {
		self.hosts
			.as_ref()
			.zip(other.hosts.as_ref())
			.map(|(hosts, other)| hosts.beyond(other).host_list())
	}

	/// The directive bounding what is no script to the page's origin and these
	/// hosts over `https:`, leaving style as it is, `None` where nothing bounds
	/// them.
	pub(crate) fn hosts_directive(&self) -> Option<String> {
		let sources = self
			.hosts
			.as_ref()?
			.hosts()
			.iter()
			.map(|host| format!(" {}", host.origin()))
			.collect::<String>();
		format!("default-src 'self'{sources} 'unsafe-inline' data: blob:; ")
			.xsome()
	}

	/// The address of each script file of another site it runs.
	pub(crate) fn script_files(&self) -> &[SmolStr] { &self.scripts }
}

/// The policy a browser tab shows its pages under, on its [`DomHost`]: the one
/// the page it loaded was served with, kept until it loads another, so a page
/// navigated to in world shows under it.
#[cfg(feature = "std")]
#[derive(Debug, Default, Clone, Component)]
pub(crate) struct LoadedPolicy {
	/// What the page's launch says it was served under, `None` where it says
	/// nothing.
	served: Option<PageSources>,
	/// The page the tab loaded, `None` until it shows one.
	page: Option<LoadedPage>,
}

/// The page a tab loaded, and what it reached as the tab first showed it.
#[cfg(feature = "std")]
#[derive(Debug, Clone)]
struct LoadedPage {
	path: Vec<SmolStr>,
	sources: PageSources,
}

#[cfg(feature = "std")]
impl LoadedPolicy {
	/// The policy of a tab whose page `launch` boots in.
	///
	/// ## Errors
	/// Errors where the launch names a malformed host.
	pub fn of_launch(launch: &BootstrapConfig) -> Result<Self> {
		Self {
			served: launch
				.page_sources
				.as_deref()
				.map(PageSources::from_launch)
				.transpose()?,
			page: None,
		}
		.xok()
	}

	/// Whether the page at `path` of `router` may be shown in the tab of
	/// `host` without loading it, the first page asked of being the one the tab
	/// loaded.
	///
	/// A launch saying no policy leaves the tab what the loaded page reaches.
	/// Where the tab's own package has its page reach further than it was
	/// served with, ie an edit no server holds, loading it again would answer
	/// the same: it shows with the rest blocked, and only reaching further
	/// still loads it.
	///
	/// ## Errors
	/// Errors as [`PageSourcesQuery::get`] does.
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
		let sources = world
			.with_state::<PageSourcesQuery, _>(|query| query.get(route))?;
		let mut loaded = world.get::<Self>(host).cloned().unwrap_or_default();
		let Some(page) = &loaded.page else {
			if let Some(served) = &loaded.served
				&& let Some(beyond) = served.beyond(&sources)
				&& !beyond.is_empty()
			{
				warn!(
					"this page needs hosts it was not served with, and the \
					 browser blocks them until its server holds the edit that \
					 does: {beyond}"
				);
			}
			loaded.page = Some(LoadedPage {
				path: path.to_vec(),
				sources,
			});
			world.entity_mut(host).insert(loaded);
			return true.xok();
		};
		let is_served = loaded
			.served
			.as_ref()
			.unwrap_or(&page.sources)
			.covers(&sources);
		(is_served || (page.path == path && page.sources.covers(&sources)))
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
		(
			"blog/post.bsx",
			r#"<main><p>a post</p><img src="/own.png"/></main>"#,
		),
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
			panic!(
				"{path}: {} {}",
				response.status(),
				response.text().await.unwrap()
			);
		}
		response
			.headers
			.get::<header::ContentSecurityPolicy>()
			.map(|value| {
				value
					.unwrap()
					.split_whitespace()
					.filter(|source| source.starts_with("https:"))
					.map(|source| source.trim_end_matches(';'))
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
		compile(&files).await
	}

	/// The compile of `files`.
	async fn compile(files: &[(&str, &str)]) -> Result {
		let store = test_package::store(files).await;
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

	/// A page's frontmatter names what its opening and its card show, so a site
	/// is told of a video's player and its thumbnail as of any picture.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn refuses_a_host_only_the_frontmatter_names() {
		let page = (
			"routes/talk.md",
			"+++\nvideo_url = \"https://youtu.be/7koepBSRoUI\"\n+++\n# Talk\n",
		);
		let err = compiled(page).await.unwrap_err().to_string();
		err.as_str()
			.xpect_contains("`www.youtube.com`, needed by <DocMeta> in")
			.xpect_contains("`i.ytimg.com`");
	}

	/// A script file of another site runs where a document names it, by its
	/// address alone, every page's hosts being no place a script may come from.
	#[beet_core::test]
	async fn a_page_runs_the_script_files_it_names() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let files = [FILES, &[(
			"routes/scripted.bsx",
			r#"<script src="https://a.example/lib.js?v=1"/>"#,
		)]]
		.concat();
		let root = test_package::load_files(&mut world, &files).await;
		for (path, expected) in
			[("scripted", " https://a.example/lib.js"), ("card", "")]
		{
			world
				.entity_mut(root)
				.exchange(
					Request::get(path)
						.with_header::<header::Accept>(vec![MediaType::Html]),
				)
				.await
				.headers
				.first_raw("content-security-policy")
				.unwrap()
				.xpect_contains(&format!(
					"; script-src 'self' 'wasm-unsafe-eval'{expected}; object-src"
				));
		}
	}

	/// A script file of a site the package never declares refuses the compile,
	/// whether its site bounds its pages or bounds nothing.
	#[beet_core::test]
	async fn refuses_a_script_file_of_an_undeclared_site() {
		let page = (
			"routes/scripted.bsx",
			r#"<script src="//c.example/lib.js"/>"#,
		);
		compiled(page)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"`c.example`, needed by <script src> in routes/scripted.bsx",
			);
		compile(&[
			(
				"main.bsx",
				r#"<Router><RoutesFolder src="routes"/></Router>"#,
			),
			page,
		])
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains(
			"`https://c.example/lib.js`, <script src> in routes/scripted.bsx",
		)
		.xpect_contains("AllowedHosts");
	}

	/// A site declaring another's runs the script file its page names, whether or
	/// not it bounds what else its pages load.
	#[beet_core::test]
	async fn a_declared_site_need_bound_nothing_else() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, &[
			(
				"main.bsx",
				r#"<Router {AllowedHosts{hosts:["a.example"]}}><RoutesFolder src="routes"/></Router>"#,
			),
			(
				"routes/scripted.bsx",
				r#"<main><script src="https://a.example/lib.js"/><img src="https://c.example/a.png"/></main>"#,
			),
			("routes/plain.bsx", "<p>plain</p>"),
		])
		.await;
		for (path, expected) in
			[("scripted", " https://a.example/lib.js"), ("plain", "")]
		{
			PagePolicy::of_page(&mut world, root, path)
				.await
				.unwrap()
				.xpect_eq(format!("script-src 'self' 'wasm-unsafe-eval'{expected}; object-src 'none'; base-uri 'self'"));
		}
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

	/// A widget rendering a player from elsewhere says so, its tag being all its
	/// page writes.
	#[beet_core::test]
	async fn refuses_a_videos_host() {
		compiled((
			"routes/post.bsx",
			r#"<YouTubeEmbed url="https://youtu.be/7koepBSRoUI"/>"#,
		))
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains(
			"`www.youtube.com`, needed by <YouTubeEmbed> in routes/post.bsx",
		);
	}

	/// A stylesheet is fetched and a canonical address is not.
	#[beet_core::test]
	async fn refuses_a_stylesheets_host() {
		let link = |rel: &str| {
			format!(r#"<link rel="{rel}" href="https://c.example/a"/>"#)
		};
		compiled(("routes/post.bsx", &link("canonical")))
			.await
			.unwrap();
		compiled(("routes/post.bsx", &link("stylesheet")))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"`c.example`, needed by <link href> in routes/post.bsx",
			);
	}

	/// A site keeping its hosts and its layout in a dependency's documents, the
	/// `hosts` there the site's limit.
	fn with_dependency(
		hosts: &'static str,
	) -> Vec<(&'static str, &'static str)> {
		vec![
			(
				"main.bsx",
				r#"<Package name="site" version="0.1.0"><Dependency path="kit"/></Package>
<Router {(AllowedHostsPolicy, Layout(Document("kit/Shell.bsx")))}>
	<Instance document="kit/hosts.bsx"/>
	<Route path="about" {ScenePage{document:"kit/About"}}/>
	<RoutesFolder src="routes"/>
</Router>"#,
			),
			(
				"kit/main.bsx",
				r#"<Package name="widgets" version="0.1.0"><Export path="hosts.bsx"/><Export path="Shell.bsx"/><Export path="About.bsx"/><Export path="Card.bsx"/></Package>"#,
			),
			("kit/hosts.bsx", hosts),
			("kit/Shell.bsx", "<main><slot/></main>"),
			(
				"kit/About.bsx",
				r#"<img src="https://b.example/about.png"/>"#,
			),
			("kit/Card.bsx", r#"<img src="https://a.example/card.png"/>"#),
			("routes/card.bsx", r#"<Instance document="kit/Card.bsx"/>"#),
			("routes/plain.bsx", "<p>plain</p>"),
		]
	}

	/// A dependency's document is a page's like the site's own: its hosts are
	/// the page's, one needing none leaves the page its own, and the hosts it
	/// declares are the site's limit.
	#[beet_core::test]
	async fn a_dependencys_documents_count() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		test_package::load_files(
			&mut world,
			&with_dependency(
				r#"<AllowedHosts hosts=["a.example", "b.example"]/>"#,
			),
		)
		.await;
		// beneath the entity its `<Package>` tag spawns
		let root = world
			.query_filtered::<Entity, With<Router>>()
			.single(&world)
			.unwrap();
		for (path, expected) in [
			("plain", ""),
			("card", "https://a.example"),
			("about", "https://b.example"),
		] {
			policy(&mut world, root, path)
				.await
				.xpect_eq(Some(expected.to_string()));
		}
	}

	/// A dependency adds a host to a site no more than its own documents do,
	/// whether a page renders its document or is it.
	#[beet_core::test]
	async fn refuses_a_dependencys_host() {
		compile(&with_dependency(r#"<AllowedHosts hosts=["c.example"]/>"#))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"`a.example`, needed by <img src> in Card.bsx of the package `kit/Card.bsx` comes from",
			)
			.xpect_contains(
				"`b.example`, needed by <img src> in About.bsx of the package `kit/About` comes from",
			);
	}

	/// A page no compile saw is never answered with a host its site lacks, nor
	/// runs a script file from one.
	#[beet_core::test]
	async fn a_page_is_held_to_its_site_as_it_is_answered() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let files = [FILES, &[(
			"notes.bsx",
			r#"<img src="https://c.example/a.png"/><img src="https://a.example/a.png"/><script src="https://c.example/a.js"/><script src="https://a.example/a.js"/>"#,
		)]]
		.concat();
		let root = test_package::load_files(&mut world, &files).await;
		let router = world
			.query_filtered::<Entity, With<Router>>()
			.single(&world)
			.unwrap();
		world.spawn((
			ChildOf(router),
			route::new("notes", ScenePage::new(fwd_path!("notes.bsx"))),
			HttpMethod::Get,
		));
		policy(&mut world, root, "notes").await.xpect_eq(Some(
			"https://a.example https://a.example/a.js".to_string(),
		));
	}

	/// A page or layout whose document is not found refuses the compile rather
	/// than pass as one needing no host.
	#[beet_core::test]
	async fn refuses_a_document_it_cannot_find() {
		let files = |document: &str| {
			with_dependency(
				r#"<AllowedHosts hosts=["a.example", "b.example"]/>"#,
			)
			.into_iter()
			.map(|(path, text)| (path, text.replace("kit/About", document)))
			.collect::<Vec<_>>()
		};
		for document in ["missing.bsx", "kit/Missing.bsx"] {
			let files = files(document);
			let files = files
				.iter()
				.map(|(path, text)| (*path, text.as_str()))
				.collect::<Vec<_>>();
			compile(&files)
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains(&format!("hosts are unknown: `{document}`"));
		}
	}

	/// Another package's page and layout are held to the site's own list, each
	/// alone enough to refuse the compile.
	#[beet_core::test]
	async fn refuses_another_packages_page_and_layout() {
		for (router, file) in [
			(
				r#"<Router {AllowedHostsPolicy}><Instance document="hosts.bsx"/><Route path="about" {ScenePage{document:"kit/About.bsx"}}/></Router>"#,
				"About.bsx",
			),
			(
				r#"<Router {(AllowedHostsPolicy, Layout(Document("kit/Shell.bsx")))}><Instance document="hosts.bsx"/><RoutesFolder src="routes"/></Router>"#,
				"Shell.bsx",
			),
		] {
			let main = format!(
				r#"<Package name="site" version="0.1.0"><Dependency path="kit"/></Package>{router}"#
			);
			let files: &[(&str, &str)] = &[
				("main.bsx", &main),
				("hosts.bsx", r#"<AllowedHosts hosts=["a.example"]/>"#),
				("routes/plain.bsx", "<p>plain</p>"),
				(
					"kit/main.bsx",
					r#"<Package name="widgets" version="0.1.0"><Export path="About.bsx"/><Export path="Shell.bsx"/></Package>"#,
				),
				(
					"kit/About.bsx",
					r#"<main><img src="https://c.example/a.png"/></main>"#,
				),
				(
					"kit/Shell.bsx",
					r#"<main><img src="https://c.example/a.png"/><slot/></main>"#,
				),
			];
			let store = test_package::store(files).await;
			(AsyncPlugin, RouterPlugin)
				.into_world()
				.run_async_local_then(async move |world| {
					let linked =
						LinkedPackage::compile_documents(&world, &store)
							.await?;
					assert_compiled(&linked);
					OK
				})
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains(&format!(
					"`c.example`, needed by <img src> in {file}"
				));
		}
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

	/// A tab holds to the policy its page was served with, whatever its own
	/// package says that page needs: another page needing the same is the
	/// browser's to load, and the page itself is not loaded again for what its
	/// server would answer the same.
	#[beet_core::test]
	async fn a_tab_keeps_the_policy_it_was_served_with() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		test_package::load_files(&mut world, FILES).await;
		let router = world
			.query_filtered::<Entity, With<Router>>()
			.single(&world)
			.unwrap();
		let mut tab = |page_sources: Option<&str>| {
			let launch = BootstrapConfig {
				page_sources: page_sources.map(SmolStr::from),
				..default()
			};
			world.spawn(LoadedPolicy::of_launch(&launch).unwrap()).id()
		};
		let (narrow, wide, unsaid) =
			(tab(Some("")), tab(Some("a.example,b.example")), tab(None));
		let mut admits = |host: Entity, path: &str| {
			let path = path.split('/').map(SmolStr::from).collect::<Vec<_>>();
			LoadedPolicy::admits(&mut world, host, router, &path).unwrap()
		};
		// the card's page, served by a server whose card needs no host
		admits(narrow, "card").xpect_true();
		admits(narrow, "card").xpect_true();
		admits(narrow, "plain").xpect_true();
		admits(narrow, "island").xpect_false();
		// served wider than its own page needs
		admits(wide, "plain").xpect_true();
		admits(wide, "card").xpect_true();
		admits(unsaid, "card").xpect_true();
		admits(unsaid, "island").xpect_true();
		admits(unsaid, "blog/post").xpect_false();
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
		test_package::edit(
			&mut world,
			root,
			"routes/plain.bsx",
			r#"<main><p>edited</p><img src="/own.png"/></main>"#,
		)
		.await;
		admits(&mut world).xpect_true();
		test_package::edit(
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
		test_package::edit(
			&mut world,
			root,
			"routes/card.bsx",
			r#"<main><Instance document="Card.bsx"/><img src="https://c.example/new.png"/></main>"#,
		)
		.await;
		test_package::edit(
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

	/// An edit is refused for what it needs alone: one needing a host another
	/// edit adds is taken with it, whatever a third is refused for.
	#[beet_core::test]
	async fn an_edit_may_need_anothers() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, FILES).await;
		for (path, text) in [
			(
				"hosts.bsx",
				r#"<AllowedHosts hosts=["a.example", "b.example", "c.example"]/>"#,
			),
			(
				"blog/post.bsx",
				r#"<main><p>a post</p><img src="https://c.example/new.png"/></main>"#,
			),
			(
				"routes/plain.bsx",
				r#"<main><p>plain</p><img src="https://d.example/new.png"/></main>"#,
			),
		] {
			test_package::edit(&mut world, root, path, text).await;
		}
		for (path, expected) in [
			("blog/post", "https://c.example https://b.example"),
			("plain", ""),
		] {
			policy(&mut world, root, path)
				.await
				.xpect_eq(Some(expected.to_string()));
		}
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
