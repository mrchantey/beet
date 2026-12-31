//! The standard site index: where each record of each publication went, the
//! derived file the served site reads instead of the public repos.
//!
//! # What it serves
//!
//! A [`StandardSite`] reads its index from the store it resolves by ancestry
//! once it is declared, the build's `Ready` waiting on the read, and lands it
//! on its own entity. From then on, for each publication the index holds:
//!
//! - its well-known route, `/.well-known/site.standard.publication/<path>`
//!   (the bare well-known for a publication of the whole site), answers the
//!   publication's uri as `text/plain`, so a reader can verify the site
//!   claims the record;
//! - `RouteHead` links the publication from every page it claims, the
//!   nearest publication at or above the page, and a page the index knows to
//!   its document, the `<link>`s a reader verifies a document by.
//!
//! No index, no well-known route and no links: a publication not yet
//! published claims nothing. A stale one still serves, with a warning naming
//! `publish`; one that does not read serves nothing, the error reported
//! rather than fatal.
//!
//! # Its provenance
//!
//! The index is a copy of the public repos, rebuilt by listing them, so its
//! [`Provenance`] names no sources and no `ttl`. Naming each record as a
//! source would cost a network read per document on every freshness check,
//! `beet check` and every boot included, and fail offline; a `ttl` would call
//! an unchanged index stale by the clock. The comparison against the public
//! repos is the probe's, run on purpose.
//!
//! # Who writes it
//!
//! `publish` alone ([`Derivation::written_by`]): `<Derive/>` never
//! regenerates it, so a deploy serves the index exactly as committed. A
//! regeneration inside the assembled copy would diverge from git, the index
//! being the one place the rkeys are reviewed, and would make every deploy
//! depend on the public repos answering a listing.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Where each record of a site's publications lives: each publication by the
/// route path of the folder declaring it, and each of its standard site
/// documents by its `path`, each with the cid it was written at, a document
/// with the announcement its comments hang off.
///
/// The body of the derived file a [`StandardSite`] declares at its `index`,
/// beside the file's [`Provenance`], and the component the declaration
/// carries once the file is read. It is rebuilt only by listing the public
/// repos ([`from_repos`](Self::from_repos)).
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Serialize, Deserialize)]
pub struct StandardSiteIndex {
	/// Each publication the site has published, ordered by path.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub publications: Vec<StandardSiteIndexPublication>,
}

/// One publication in a [`StandardSiteIndex`].
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct StandardSiteIndexPublication {
	/// The route path of the folder declaring the publication, ie `blog`,
	/// empty for a publication of the whole site.
	#[serde(default)]
	pub path: FwdPath,
	/// The publication record.
	pub publication: StrongRef,
	/// Each document of the publication, ordered by path.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub documents: Vec<StandardSiteIndexDocument>,
	/// Each announced folder index of the publication, ordered by path.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub folders: Vec<StandardSiteIndexFolder>,
}

/// One announced folder index in a [`StandardSiteIndexPublication`], which
/// has no standard site document, so the index remembers its announcement
/// alone, found again by the url its card embeds.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct StandardSiteIndexFolder {
	/// The index's path within its publication, as a document's, ie
	/// `/presentations`, `/` for the publication's own.
	pub path: SmolStr,
	/// The Bluesky post announcing the folder.
	pub bsky_post: StrongRef,
}

impl StandardSiteIndexFolder {
	/// The announcement of each folder index at `paths` in the publication
	/// at `url` among `posts`, the post whose card embeds its page, ordered
	/// by path; an index never announced is left out.
	pub fn announced(
		posts: &[RecordEntry<FeedPost>],
		url: &Uri,
		paths: &[SmolStr],
	) -> Vec<Self> {
		let mut folders = paths
			.iter()
			.filter_map(|path| {
				let canonical = format!("{url}{path}");
				posts
					.iter()
					.find(|entry| {
						entry
							.value
							.external()
							.is_some_and(|card| card.external.uri == canonical)
					})
					.map(|entry| Self {
						path: path.clone(),
						bsky_post: entry.strong_ref(),
					})
			})
			.collect::<Vec<_>>();
		folders.sort_by(|left, right| left.path.cmp(&right.path));
		folders
	}
}

/// One standard site document in a [`StandardSiteIndexPublication`].
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct StandardSiteIndexDocument {
	/// The document's natural key within its publication, its `path`, ie
	/// `/blog/full-stack-bevy`.
	pub path: SmolStr,
	/// The document record.
	pub uri: AtUri,
	/// The document's cid at the version written.
	pub cid: Cid,
	/// The Bluesky post announcing the document, once announced.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub bsky_post: Option<StrongRef>,
	/// The route path of every page the document was published at before,
	/// ie `blog/full-stack` for a page renamed behind a `<Redirect>`: a url a
	/// reader, or an announcement as the AppView first indexed it, may still
	/// hold, which must route or redirect (`beet check`).
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub former_routes: Vec<SmolStr>,
}

impl StandardSiteIndex {
	/// The index of `publications` as their public repos hold them, each
	/// with the public repo of its account: each publication found by its
	/// natural key, its url on the site `package` names, every document
	/// naming it with a `path`, its former routes carried over from
	/// `previous`, and the announcement of each of the site's folder
	/// `indexes`, by route path, that the publication claims. A publication
	/// its repo does not hold yet is left out, since nothing of it is
	/// published.
	///
	/// # Errors
	/// Errors when a homepage is unset, or a record of a collection does not
	/// read as its lexicon.
	pub async fn from_repos(
		publications: &[(FolderPublication, Pds)],
		indexes: &[FwdPath],
		package: &RuntimeConfig,
		previous: &StandardSiteIndex,
	) -> Result<Self> {
		let mut index = Self::default();
		for (publication, pds) in publications {
			let url = publication.url(package)?;
			// each index whose nearest publication this is
			let folders = indexes
				.iter()
				.filter(|route| {
					publications
						.iter()
						.filter(|(other, _)| {
							route.strip_prefix(&other.path).is_some()
						})
						.max_by_key(|(other, _)| other.path.as_str().len())
						.is_some_and(|(other, _)| {
							other.path == publication.path
						})
				})
				.filter_map(|route| publication.document_path(route))
				.collect::<Vec<_>>();
			let posts = pds.list::<FeedPost>().await?;
			match StandardSiteRecords::read(pds, &url).await?.index(
				publication.path.clone(),
				previous,
				StandardSiteIndexFolder::announced(&posts, &url, &folders),
			)? {
				Some(entry) => index.publications.push(entry),
				None => debug!(
					"{} holds no publication at `{url}` yet: `{}` writes it",
					pds.describe(),
					StandardSite::WRITTEN_BY
				),
			}
		}
		index
			.publications
			.sort_by(|left, right| left.path.cmp(&right.path));
		index.xok()
	}

	/// The routes the document `uri` was published at before `route`, its
	/// current one: those this index remembers it at, the one it holds it at
	/// now included where that differs, oldest first.
	///
	/// # Errors
	/// Errors for a document `path` no route path can hold.
	pub fn former_routes(
		&self,
		uri: &AtUri,
		route: &str,
	) -> Result<Vec<SmolStr>> {
		let mut former = Vec::new();
		for publication in &self.publications {
			for document in
				publication.documents.iter().filter(|doc| &doc.uri == uri)
			{
				former.extend(document.former_routes.iter().cloned());
				former.push(SmolStr::from(
					StandardSite::page_route(
						&publication.path,
						&document.path,
					)?
					.as_str(),
				));
			}
		}
		let mut seen = HashSet::new();
		former
			.into_iter()
			.filter(|former| former != route && seen.insert(former.clone()))
			.collect::<Vec<_>>()
			.xok()
	}

	/// Every route a document of this index was ever published at, current
	/// and former, each with the document, ie for `beet check` to require
	/// that each still routes or redirects.
	pub fn published_routes(&self) -> Result<Vec<(SmolStr, &AtUri)>> {
		let mut routes = Vec::new();
		for publication in &self.publications {
			for document in &publication.documents {
				routes.push((
					SmolStr::from(
						StandardSite::page_route(
							&publication.path,
							&document.path,
						)?
						.as_str(),
					),
					&document.uri,
				));
				routes.extend(
					document
						.former_routes
						.iter()
						.map(|route| (route.clone(), &document.uri)),
				);
			}
		}
		routes.xok()
	}

	/// The publication claiming the page at route `page`: the one whose folder
	/// is the page's nearest at or above it.
	pub fn publication(
		&self,
		page: &FwdPath,
	) -> Option<&StandardSiteIndexPublication> {
		self.publications
			.iter()
			.filter(|publication| publication.document_path(page).is_some())
			.max_by_key(|publication| publication.path.as_str().len())
	}

	/// The publication declared by the folder at route `path`.
	pub fn at(&self, path: &FwdPath) -> Option<&StandardSiteIndexPublication> {
		self.publications
			.iter()
			.find(|publication| &publication.path == path)
	}

	/// The document the index remembers for the page at route `page`, in the
	/// publication claiming it.
	pub fn document(
		&self,
		page: &FwdPath,
	) -> Option<&StandardSiteIndexDocument> {
		let publication = self.publication(page)?;
		publication.document(&publication.document_path(page)?)
	}

	/// Read the index `site` declares from the store it resolves by
	/// ancestry and land it, or nothing when absent, warning when stale.
	pub(super) async fn load(site: &AsyncEntity) -> Result {
		let (store, derivation) = site
			.with_state::<(AncestorQuery<&BlobStore>, Query<&Derivation>), _>(
				|entity, (stores, derivations)| -> Result<_> {
					(
						stores.get(entity)?.clone(),
						derivations.get(entity)?.clone(),
					)
						.xok()
				},
			)
			.await??;
		let index = match derivation.read(&store).await? {
			Some(body) => body.get_typed::<Self>()?.xmap(Some),
			None => {
				debug!(
					"no standard site index at `{}`: nothing published yet",
					derivation.path
				);
				None
			}
		};
		if index.is_some() {
			let freshness =
				Derivation::fresh(site.world(), site.id(), &store).await?;
			if !freshness.is_fresh() {
				warn!(
					"standard site index `{}` is stale: {freshness}, `{}` \
					 refreshes it",
					derivation.path,
					StandardSite::WRITTEN_BY
				);
			}
		}
		let entity = site.id();
		site.world()
			.with(move |world: &mut World| Self::land(world, entity, index))
			.await
	}

	/// Land `index` on `site`, replacing any earlier one and its well-known
	/// routes, and serve a well-known route per publication while there is
	/// one.
	fn land(world: &mut World, site: Entity, index: Option<Self>) -> Result {
		let retired = world
			.with_state::<(Query<&Children>, Query<(), With<WellKnownRoute>>), _>(
				|(children, routes)| {
					children
						.iter_descendants(site)
						.filter(|child| routes.contains(*child))
						.collect::<Vec<_>>()
				},
			);
		for route in retired {
			world.entity_mut(route).despawn();
		}
		let Some(index) = index else {
			world.entity_mut(site).remove::<Self>();
			return Ok(());
		};
		for publication in &index.publications {
			let uri = SmolStr::new(publication.publication.uri.to_string());
			world.spawn((
				ChildOf(site),
				WellKnownRoute,
				route::exchange(
					StandardSite::well_known_path(&publication.path).as_str(),
					Action::<Request, Response>::new_async(
						async move |_: ActionContext<Request>| -> Result<Response> {
							Response::ok_body(uri.to_string(), MediaType::Text)
								.xok()
						},
					),
				),
				HttpMethod::Get,
			));
		}
		world.entity_mut(site).insert(index);
		world.flush();
		Ok(())
	}
}

impl StandardSiteIndexPublication {
	/// The `path` a document of the page at route `page` carries in this
	/// publication, see [`StandardSite::document_path`].
	pub fn document_path(&self, page: &FwdPath) -> Option<SmolStr> {
		StandardSite::document_path(&self.path, page)
	}

	/// The document at `path`, the document's own `path`, ie
	/// `/full-stack-bevy`.
	pub fn document(&self, path: &str) -> Option<&StandardSiteIndexDocument> {
		self.documents.iter().find(|document| document.path == path)
	}
}

/// A publication's records as its public repo holds them, read by listing both
/// collections: the memory the publish steps converge against and the index
/// is rebuilt from. Every record carries its natural key, so the listing finds
/// a record whatever an index lost, a run interrupted before the index was
/// written included.
#[derive(Debug, Default, Clone)]
pub struct StandardSiteRecords {
	/// The publication, found by its natural key, its `url`; `None` before
	/// the first publish.
	pub publication: Option<RecordEntry<StandardSitePublication>>,
	/// Every document naming the publication, in rkey order.
	pub documents: Vec<RecordEntry<StandardSiteDocument>>,
}

impl StandardSiteRecords {
	/// The records of the publication at `url` in `pds`. Where several
	/// publications share the url the earliest wins, and the converge reports
	/// the rest as orphans.
	///
	/// # Errors
	/// Errors when a record of either collection does not read as its
	/// lexicon.
	pub async fn read(pds: &Pds, url: &Uri) -> Result<Self> {
		let Some(publication) = pds
			.list::<StandardSitePublication>()
			.await?
			.into_iter()
			.find(|entry| &entry.value.url == url)
		else {
			return Self::default().xok();
		};
		let documents = pds
			.list::<StandardSiteDocument>()
			.await?
			.into_iter()
			.filter(|entry| {
				entry.value.site.at_uri().as_ref() == Some(&publication.uri)
			})
			.collect();
		Self {
			publication: Some(publication),
			documents,
		}
		.xok()
	}

	/// The document whose `path` is `path`, ie `/full-stack-bevy`.
	pub fn document(
		&self,
		path: &str,
	) -> Option<&RecordEntry<StandardSiteDocument>> {
		self.documents
			.iter()
			.find(|entry| entry.value.path.as_deref() == Some(path))
	}

	/// The index of these records as the publication of the folder at route
	/// `path`, `None` without a publication: every document with a `path`,
	/// ordered by it, each remembering the routes `previous` knew it at, and
	/// the announced `folders`.
	///
	/// # Errors
	/// Errors for a document `path` no route path can hold.
	pub fn index(
		&self,
		path: FwdPath,
		previous: &StandardSiteIndex,
		folders: Vec<StandardSiteIndexFolder>,
	) -> Result<Option<StandardSiteIndexPublication>> {
		let Some(publication) = self.publication.as_ref() else {
			return Ok(None);
		};
		let mut documents = Vec::new();
		for entry in &self.documents {
			let Some(document_path) = entry.value.path.clone() else {
				continue;
			};
			let route = SmolStr::from(
				StandardSite::page_route(&path, &document_path)?.as_str(),
			);
			documents.push(StandardSiteIndexDocument {
				former_routes: previous.former_routes(&entry.uri, &route)?,
				path: document_path,
				uri: entry.uri.clone(),
				cid: entry.cid.clone(),
				bsky_post: entry.value.bsky_post_ref.clone(),
			});
		}
		documents.sort_by(|left, right| left.path.cmp(&right.path));
		StandardSiteIndexPublication {
			path,
			publication: publication.strong_ref(),
			documents,
			folders,
		}
		.xmap(Some)
		.xok()
	}
}

/// Marks a well-known route a [`StandardSite`] serves while it has an index,
/// so a reload replaces it.
#[derive(Component)]
struct WellKnownRoute;

#[cfg(test)]
mod test {
	use super::super::test_fixtures::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;

	/// The fixture site wearing a layout whose head is `RouteHead`, its store
	/// holding `index` when given, `<StandardSite/>` declared at its root and
	/// its index loaded.
	#[cfg(feature = "compile")]
	async fn served(index: Option<StandardSiteIndex>) -> (World, Entity) {
		let store = BlobStore::temp();
		if let Some(index) = index {
			write_index(&store, &index).await;
		}
		let mut world = syndication_world(Some("https://beetmania.beet.org"));
		store
			.insert(
				&fwd_path!("HeadLayout.bsx"),
				"<html><RouteHead/><body><slot/></body></html>",
			)
			.await
			.unwrap();
		let linked = test_package::link(&mut world, &store).await;
		let root = spawn_syndication_router_with(
			&mut world,
			(store, linked, Layout::document(fwd_path!("HeadLayout.bsx"))),
			rsx! { <StandardSite/> },
		);
		TemplatePending::settle_owned(&mut world).await;
		(world, root)
	}

	/// `path`'s response, its status and its body.
	async fn get(
		world: &mut World,
		root: Entity,
		path: &str,
	) -> (StatusCode, String) {
		let response =
			world.entity_mut(root).exchange(Request::get(path)).await;
		let status = response.status();
		(status, response.text().await.unwrap())
	}

	const WELL_KNOWN: &str = ".well-known/site.standard.publication";
	const PUBLICATION_LINK: &str = r#"rel="site.standard.publication""#;
	const DOCUMENT_LINK: &str = r#"rel="site.standard.document""#;

	/// The index serves the well-known body, the publication's link on every
	/// page beneath it and the document's on a page it knows.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn serves_the_well_known_and_the_links() {
		let index = harvest_index();
		let (mut world, root) = served(Some(index.clone())).await;
		let (status, body) =
			get(&mut world, root, &format!("{WELL_KNOWN}/blog")).await;
		status.xpect_eq(StatusCode::OK);
		body.xpect_eq(harvest_uri().to_string());
		let publication =
			format!(r#"{PUBLICATION_LINK} href="{}""#, harvest_uri());
		let document = format!(
			r#"{DOCUMENT_LINK} href="{}""#,
			index.publications[0].documents[0].uri
		);
		get(&mut world, root, "blog/full-stack-bevy")
			.await
			.1
			.xpect_contains(&publication)
			.xpect_contains(&document);
		get(&mut world, root, "blog/ecs-router")
			.await
			.1
			.xpect_contains(&publication)
			.xnot()
			.xpect_contains(DOCUMENT_LINK);
		get(&mut world, root, "")
			.await
			.1
			.xnot()
			.xpect_contains(PUBLICATION_LINK);
	}

	/// The fixture index with a publication of the whole site beside the
	/// blog's, holding the root page's document.
	fn nested_index() -> StandardSiteIndex {
		let mut index = harvest_index();
		let cid = index.publications[0].publication.cid.clone();
		index.publications.insert(0, StandardSiteIndexPublication {
			path: default(),
			publication: StrongRef::new(
				AtUri::parse(
					"at://did:plc:7bxw2ljdoqcny4rio7oiqsru/site.standard.publication/3mw72aaeuj22a",
				)
				.unwrap(),
				cid.clone(),
			),
			documents: vec![StandardSiteIndexDocument {
				path: "/".into(),
				uri: AtUri::parse(
					"at://did:plc:7bxw2ljdoqcny4rio7oiqsru/site.standard.document/3mw72aaeuj22b",
				)
				.unwrap(),
				cid,
				bsky_post: None,
				former_routes: Vec::new(),
			}],
			folders: Vec::new(),
		});
		index
	}

	/// A page belongs to the publication of its nearest folder that is one, so
	/// the blog's posts are the blog's and the rest the site's.
	#[beet_core::test]
	fn the_nearest_publication_claims_a_page() {
		let index = nested_index();
		let claimant = |page: &str| {
			index
				.publication(&FwdPath::new(page).unwrap())
				.map(|publication| publication.path.to_string())
		};
		claimant("blog/full-stack-bevy").xpect_eq(Some("blog".to_string()));
		claimant("blog").xpect_eq(Some("blog".to_string()));
		claimant("blogger").xpect_eq(Some(String::new()));
		claimant("").xpect_eq(Some(String::new()));
		index
			.document(&fwd_path!("blog/full-stack-bevy"))
			.unwrap()
			.path
			.xpect_eq("/full-stack-bevy");
		index.document(&default()).unwrap().path.xpect_eq("/");
		harvest_index().publication(&default()).xpect_none();
	}

	/// Each publication serves its own well-known route, the site's the bare
	/// one, and each page links the publication claiming it.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn nested_publications_serve_their_well_known() {
		let index = nested_index();
		let (mut world, root) = served(Some(index.clone())).await;
		let site = index.publications[0].publication.uri.to_string();
		get(&mut world, root, WELL_KNOWN)
			.await
			.xpect_eq((StatusCode::OK, site.clone()));
		get(&mut world, root, &format!("{WELL_KNOWN}/blog"))
			.await
			.xpect_eq((StatusCode::OK, harvest_uri().to_string()));
		get(&mut world, root, "")
			.await
			.1
			.xpect_contains(&format!(r#"{PUBLICATION_LINK} href="{site}""#))
			.xpect_contains(&format!(
				r#"{DOCUMENT_LINK} href="{}""#,
				index.publications[0].documents[0].uri
			));
		get(&mut world, root, "blog/ecs-router")
			.await
			.1
			.xpect_contains(&format!(
				r#"{PUBLICATION_LINK} href="{}""#,
				harvest_uri()
			))
			.xnot()
			.xpect_contains(&site);
	}

	/// Without an index the site claims nothing: no well-known route and no
	/// links.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn claims_nothing_without_an_index() {
		let (mut world, root) = served(None).await;
		get(&mut world, root, &format!("{WELL_KNOWN}/blog"))
			.await
			.0
			.xpect_eq(StatusCode::NOT_FOUND);
		get(&mut world, root, "blog/full-stack-bevy")
			.await
			.1
			.xnot()
			.xpect_contains(PUBLICATION_LINK)
			.xnot()
			.xpect_contains(DOCUMENT_LINK);
	}

	/// The site the fixture publication's url is joined to.
	fn package() -> RuntimeConfig {
		RuntimeConfig {
			homepage: Some(Url::coerce("https://beetmania.beet.org")),
			..default()
		}
	}

	/// The public repo holding the fixture publication, a document of it, a
	/// document of another publication and a loose document, at the address
	/// each was written.
	async fn public_repo() -> Pds {
		let pds = Pds::temp();
		let publication = StandardSitePublication::from_declaration(
			&harvest(),
			&package(),
			&ThemeTones::default(),
			None,
		)
		.unwrap();
		let rkey =
			|millis: i64| Rkey::from(Tid::from(Timestamp::from_millis(millis)));
		let site = pds
			.put(&Rkeyed::new(rkey(1), publication))
			.await
			.unwrap()
			.uri;
		let elsewhere = AtUri::parse(
			"at://did:plc:7bxw2ljdoqcny4rio7oiqsru/site.standard.publication/3mw72aaeuj22z",
		)
		.unwrap();
		let document = |site: &AtUri, title: &str, path: &str| {
			StandardSiteDocument::from_page(
				&harvest(),
				site.clone(),
				&FwdPath::new(format!("blog/{path}")).unwrap(),
				&post(title, "2025-07-11"),
			)
			.unwrap()
		};
		for (millis, record) in [
			(2, document(&site, "Full Stack Bevy", "full-stack-bevy")),
			(3, document(&site, "ECS Router", "ecs-router")),
			(4, document(&elsewhere, "Elsewhere", "elsewhere")),
			(5, StandardSiteDocument {
				path: None,
				..document(&site, "Loose", "loose")
			}),
		] {
			pds.put(&Rkeyed::new(rkey(millis), record)).await.unwrap();
		}
		pds
	}

	/// A rebuild lists each publication its repo holds and its documents
	/// with a path, ordered by path, and nothing of another publication; a
	/// publication not yet published is left out.
	#[beet_core::test]
	async fn rebuilds_from_the_repos() {
		let pds = public_repo().await;
		let unpublished = FolderPublication {
			path: fwd_path!("docs"),
			..harvest()
		};
		let index = StandardSiteIndex::from_repos(
			&[(unpublished, pds.clone()), (harvest(), pds)],
			&[],
			&package(),
			&default(),
		)
		.await
		.unwrap();
		index.publications.len().xpect_eq(1);
		let blog = &index.publications[0];
		blog.path.xpect_eq(fwd_path!("blog"));
		blog.publication
			.uri
			.collection()
			.xpect_eq(StandardSitePublication::COLLECTION);
		blog.documents
			.iter()
			.map(|document| document.path.as_str())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["/ecs-router", "/full-stack-bevy"]);
	}

	/// The declaration is its index's producer: ensuring it lists the account
	/// each publication names and writes the index with its provenance.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn derives_its_index() {
		let pds = public_repo().await;
		let (mut world, _) = served(None).await;
		world
			.spawn((
				AtprotoAccount::default(),
				AtprotoIdentity::new(
					ALMANAC_ACCOUNT,
					Did::parse("did:plc:7bxw2ljdoqcny4rio7oiqsru").unwrap(),
				),
			))
			.flush();
		// the attach lands a network PDS first, which the fixture's replaces
		let account = world
			.query_filtered::<Entity, With<AtprotoAccount>>()
			.single(&world)
			.unwrap();
		world.entity_mut(account).insert(pds.clone());
		let site = world
			.query_filtered::<Entity, With<StandardSite>>()
			.single(&world)
			.unwrap();
		let store = world
			.with_state::<AncestorQuery<&BlobStore>, _>(|stores| {
				stores.get(site).cloned()
			})
			.unwrap();
		let ensured = store.clone();
		world
			.run_async_then(async move |world| {
				Derivation::ensure(&world, site, &ensured).await
			})
			.await
			.unwrap()
			.xpect_eq(Freshness::Missing);
		StandardSite::default()
			.derivation()
			.read(&store)
			.await
			.unwrap()
			.unwrap()
			.get_typed::<StandardSiteIndex>()
			.unwrap()
			.xpect_eq(
				StandardSiteIndex::from_repos(
					&[(harvest(), pds)],
					&[],
					&package(),
					&default(),
				)
				.await
				.unwrap(),
			);
	}
}
