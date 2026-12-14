//! A page published as a standard site document: the document rendered off
//! one live page, and the blobs it references uploaded off the same tree.
//!
//! The publish step works inside [`LivePage::scoped`]: it prepares each page
//! once with [`StandardSitePub::request`], so the tree is the route's own
//! content and its images are fetched onto it ([`InlineBlob`]) under the
//! publication's media ingest policy, renders the document
//! ([`StandardSiteDocument::render`]), uploads each blob the record references
//! from the tree ([`LivePage::upload_blob_refs`]), then writes the record,
//! all before the scope releases the tree. The render writes nothing to a
//! PDS, so a dry run renders exactly what a publish writes, and the upload
//! and the write land minutes apart in one run, well inside a PDS's grace for
//! an unreferenced blob (several hours recommended, one hour the floor).
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(all(feature = "scene", any(feature = "atproto", test)))]
use beet_scene::prelude::*;

impl StandardSitePub {
	/// The request a document of this publication renders the page at `path`
	/// with: the route's own content, nothing a layout contributed, its images
	/// resolved under the publication's standard site media ingest policy,
	/// named explicitly since a request naming none fetches nothing.
	pub fn request(&self, path: &FwdPath) -> Request {
		Request::get(path.with_leading_slash())
			.with_param("root", "content")
			.with_param("media-ingest", self.media_ingest.as_str())
	}
}

impl StandardSiteDocument {
	/// The most a document may weigh as the record block it is stored as, its
	/// canonical DAG-CBOR: a block is capped at a megabyte and a reader
	/// fetches a record whole.
	pub const BUDGET: usize = 1_000_000;

	/// The document the listed `page` publishes as within `publication`,
	/// written to the publication record at `site`, rendered off `live`, the
	/// page prepared with the publication's
	/// [`request`](StandardSitePub::request): what
	/// [`from_page`](Self::from_page) fills from its metadata, the plain text
	/// render as `textContent`, the page rendered as a member of the
	/// publication's `content` def ([`LivePage::render_lexicon`], an
	/// unregistered def failing with the registered ones), the cover image
	/// the media resolve step fetched as `coverImage`, and, for a page a
	/// package document serves, the [`SceneLink`] to the scene record it
	/// compiled into as `links`, the copy a publish puts in the public repo
	/// beside the document. The contributors and the announcement are the
	/// publish step's.
	///
	/// # Errors
	/// Errors naming the page when its `content` cannot be rendered or holds a
	/// value the data model cannot, and when the document weighs more than
	/// [`BUDGET`](Self::BUDGET): never a truncation.
	#[cfg(any(feature = "atproto", test))]
	pub(crate) async fn render(
		publication: &StandardSitePub,
		site: AtUri,
		page: &SyndicationPage,
		live: &LivePage,
	) -> Result<Self> {
		let path = &page.path;
		#[cfg(feature = "scene")]
		let did = site.did().clone();
		let mut document =
			Self::from_page(publication, site, path, &page.meta)?;
		if publication.text_content {
			document.text_content = live
				.render(&MediaType::Text)
				.await?
				.as_utf8()?
				.trim_end()
				.to_string()
				.xmap(Some);
		}
		if let Some(nsid) = &publication.content {
			document.content =
				Some(live.render_lexicon(nsid).await.map_err(|err| {
					bevyhow!("page '{path}' did not render as `{nsid}`: {err}")
				})?);
		}
		document.cover_image = live.cover().await.map(|cover| cover.blob_ref());
		#[cfg(feature = "scene")]
		{
			document.links = Self::scene_link(live, page.route, did)
				.await?
				.map(|link| link.to_union())
				.transpose()?;
		}
		document.assert_within_budget(path)?;
		document.xok()
	}

	/// The scene record the page at `route` compiled into, as its copy in
	/// `did`'s public repo, `None` for a page no package document serves.
	///
	/// # Errors
	/// Errors when the package record holds no scene for the document the
	/// page serves.
	#[cfg(all(feature = "scene", any(feature = "atproto", test)))]
	async fn scene_link(
		live: &LivePage,
		route: Entity,
		did: Did,
	) -> Result<Option<SceneLink>> {
		live.world()
			.with(move |world: &mut World| -> Result<Option<SceneLink>> {
				let Some(document) = world
					.get::<ScenePage>(route)
					.map(|page| page.document.clone())
				else {
					return Ok(None);
				};
				let linked =
					world.with_state::<LinkedPackageQuery, _>(|linked| {
						linked.get(route)
					})?;
				let scene =
					linked.package().scenes().0.get(&document).ok_or_else(
						|| {
							bevyhow!(
								"the package record holds no scene for \
								 `{document}`, which the page at route {route} \
								 serves"
							)
						},
					)?;
				SceneLink::published(&scene.record, did).xmap(Some).xok()
			})
			.await
	}

	/// The [`SceneLink`] the document's `links` holds, `None` when it holds
	/// none or another member.
	pub fn scene_link_member(&self) -> Option<SceneLink> {
		self.links.as_ref().and_then(SceneLink::from_union)
	}

	/// Refuse a document over [`BUDGET`](Self::BUDGET), naming the page at
	/// `path`, the record's size, its `content`'s and the budget.
	#[cfg(any(feature = "atproto", test))]
	fn assert_within_budget(&self, path: &FwdPath) -> Result {
		let block = |value: AtprotoValue| -> Result<usize> {
			MediaType::DagCbor.serialize(&value)?.len().xok()
		};
		let record = AtprotoValue::from_serde(self)
			.and_then(|record| record.into_record(&Self::COLLECTION))
			.and_then(block)
			.map_err(|err| {
				bevyhow!("page '{path}' is no standard site document: {err}")
			})?;
		if record <= Self::BUDGET {
			return OK;
		}
		let content = self
			.content
			.clone()
			.map(|content| AtprotoValue::try_from(Value::from(content)))
			.transpose()?
			.map(block)
			.transpose()?
			.unwrap_or_default();
		bevybail!(
			"page '{path}' publishes as a {record} byte document, its `content` \
			 {content} bytes of that, over the {} a record holds",
			Self::BUDGET
		)
	}
}

impl LivePage {
	/// Upload to `pds` every blob `record` references, each from the
	/// [`InlineBlob`] on this page's tree with its cid, answering them. A
	/// referenced cid no [`InlineBlob`] holds is an error naming it, since a
	/// record pointing at a blob its public repo never received is refused by the
	/// PDS, and uploading the same bytes again is a no-op.
	pub async fn upload_blob_refs(
		&self,
		pds: &Pds,
		record: &AtprotoValue,
	) -> Result<Vec<BlobRef>> {
		let held = self.inline_blobs().await;
		let mut uploaded = Vec::new();
		for blob_ref in record.blob_refs() {
			let blob = held
				.iter()
				.find(|blob| blob.cid == blob_ref.cid)
				.ok_or_else(|| {
					bevyhow!(
						"the record references blob {}, which no source on the \
						 page it was rendered off holds",
						blob_ref.cid
					)
				})?;
			uploaded.push(
				pds.upload_blob(
					blob.bytes.bytes().clone(),
					blob.bytes.media_type().clone(),
				)
				.await?,
			);
		}
		uploaded.xok()
	}
}

// the fixture publication's `content` is the default, a scene, which the
// scene lexicon renders
#[cfg(all(test, feature = "scene"))]
mod test {
	use super::super::test_fixtures::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;
	use beet_ui::prelude::*;

	/// The fixture post's frontmatter: a cover image, a title and a date.
	fn meta() -> DocMeta {
		DocMeta {
			image_url: Some(Url::parse("/media/cover.png").unwrap()),
			..post("Full Stack Bevy", "2025-07-11")
		}
	}

	/// The fixture post as the listed page at `path`, served by no package
	/// document.
	fn page(path: &FwdPath) -> SyndicationPage {
		SyndicationPage {
			path: path.clone(),
			meta: meta(),
			route: Entity::PLACEHOLDER,
		}
	}

	/// A router serving the fixture post at `blog/full-stack-bevy`, an image
	/// in its body and a cover in its frontmatter, the media in its public repo
	/// store.
	async fn site() -> (World, Entity) {
		let store = BlobStore::temp();
		for (path, bytes) in
			[("photo.png", png(4, 3)), ("cover.png", png(2, 1))]
		{
			store
				.insert(&FwdPath::new(path).unwrap(), bytes)
				.await
				.unwrap();
		}
		let mut world = syndication_world(Some("https://beetmania.beet.org"));
		let router = world
			.spawn((Router::with_defaults(), store, children![
				ServeBlobs {
					prefix: "media".into(),
					cache: default(),
					write: false,
				}
				.into_snippet_bundle(),
				render_action::fixed_func_route("blog/full-stack-bevy", || {
					(meta(), rsx! {
						<p>"A "<strong>"post"</strong>"."</p>
						<img src="/media/photo.png" alt="A photo"/>
					})
				}),
			]))
			.flush();
		(world, router)
	}

	/// Render the fixture post's document and, given a PDS, upload what it
	/// references and write it, all inside the one scope, answering the
	/// document and the blobs uploaded.
	async fn publish(
		world: &mut World,
		router: Entity,
		pds: Option<Pds>,
	) -> Result<(StandardSiteDocument, Vec<BlobRef>)> {
		publish_as(world, router, harvest(), pds).await
	}

	/// [`publish`] as `publication`.
	async fn publish_as(
		world: &mut World,
		router: Entity,
		publication: StandardSitePub,
		pds: Option<Pds>,
	) -> Result<(StandardSiteDocument, Vec<BlobRef>)> {
		world
			.run_async_then(async move |world| {
				let path = fwd_path!("blog/full-stack-bevy");
				LivePage::scoped(
					&world.entity(router),
					publication.request(&path),
					async |live| {
						let document = StandardSiteDocument::render(
							&publication,
							harvest_uri(),
							&page(&path),
							&live,
						)
						.await?;
						let Some(pds) = pds else {
							return (document, Vec::new()).xok();
						};
						let record = AtprotoValue::from_serde(&document)?
							.into_record(&StandardSiteDocument::COLLECTION)?;
						let uploaded =
							live.upload_blob_refs(&pds, &record).await?;
						pds.put(&Rkeyed::new(
							Rkey::from(Tid::from(Timestamp::from_millis(1))),
							document.clone(),
						))
						.await?;
						(document, uploaded).xok()
					},
				)
				.await
			})
			.await
	}

	/// The document carries the post as plain text, as a scene and its cover
	/// a blob, all rendered off one tree, and no `content` when its
	/// publication names no def.
	#[beet_core::test]
	async fn renders_the_body_forms() {
		let (mut world, router) = site().await;
		let (document, _) = publish(&mut world, router, None).await.unwrap();
		document.text_content.xpect_eq(Some("A post.".to_string()));
		document
			.cover_image
			.xpect_eq(Some(BlobRef::of(&png(2, 1), MediaType::Png)));
		document
			.content
			.unwrap()
			.r#type()
			.clone()
			.xpect_eq(SceneBody::DEF);
		publish_as(
			&mut world,
			router,
			StandardSitePub {
				content: None,
				..harvest()
			},
			None,
		)
		.await
		.unwrap()
		.0
		.content
		.xpect_none();
	}

	/// The fixture post's `content`, read as the scene body it is.
	async fn scene(world: &mut World, router: Entity) -> SceneBody {
		let content = publish(world, router, None).await.unwrap().0.content;
		SceneBody::from_value(Value::Map(content.unwrap().fields().clone()))
			.unwrap()
			.in_record_order()
	}

	/// By default a document's `content` is the post itself as a scene: the
	/// route's own content with nothing filtered, its metadata included, and
	/// the root the post, whatever the page hung it under.
	#[beet_core::test]
	async fn renders_the_scene_body() {
		let (mut world, router) = site().await;
		let body = scene(&mut world, router).await;
		let root = &body.entities[&EntityKey::from(0)];
		root.contains_typed::<ChildOf>().xpect_false();
		root.get_typed::<DocMeta>()
			.unwrap()
			.title
			.xpect_eq(Some("Full Stack Bevy".to_string()));
		let tags = body
			.entities
			.values()
			.filter_map(|entity| entity.get_typed::<Element>().ok())
			.map(|element| element.tag().to_string())
			.collect::<Vec<_>>();
		tags.xpect_eq(vec!["p", "strong", "img"]);
	}

	/// The publication's own request fetches each image onto the tree, and
	/// none of those bytes reach the scene: an `img` keeps the `src` the page
	/// has.
	#[beet_core::test]
	async fn the_scene_carries_urls_not_image_bytes() {
		let (mut world, router) = site().await;
		let body = scene(&mut world, router).await;
		let text = body.to_bytes(MediaType::Json).unwrap().to_string();
		text.xref()
			.xnot()
			.xpect_contains(DefId::of::<InlineBlob>().as_str());
		// a fetched png would be thousands of bytes of integers
		(text.len() < 2_000).xpect_true();
		body.entities
			.values()
			.filter(|entity| {
				entity
					.get_typed::<Attribute>()
					.is_ok_and(|attribute| attribute.to_string() == "src")
			})
			.map(|entity| entity.get_typed::<Value>().unwrap())
			.collect::<Vec<_>>()
			.xpect_eq(vec![Value::str("/media/photo.png")]);
	}

	/// A page a package document serves links the scene record it compiled
	/// into, as its copy in the publication's public repo, the rkey and cid
	/// the package record names, beside its `content` as it was. A page no
	/// document serves links nothing.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn links_the_scene_record_of_a_package_page() {
		let mut world = syndication_world(Some("https://beetmania.beet.org"));
		let router = test_package::load_files(&mut world, &[
			("main.bsx", "<Router><RoutesFolder/></Router>"),
			(
				"blog/full-stack-bevy.md",
				"+++\ntitle = \"Full Stack Bevy\"\ncreated = \"2025-07-11\"\n+++\n\nA **post**.",
			),
		])
		.await;
		let document = fwd_path!("blog/full-stack-bevy.md");
		let route = world
			.query::<(Entity, &ScenePage)>()
			.iter(&world)
			.find(|(_, page)| page.document == document)
			.unwrap()
			.0;
		let record = world
			.with_state::<LinkedPackageQuery, _>(|linked| linked.get(route))
			.unwrap()
			.package()
			.scenes()
			.0[&document]
			.record
			.clone();
		// compiled into the package's space, linked as its public copy
		(record.uri.scope() == &RepoScope::Public).xpect_false();

		let page = SyndicationPage {
			path: fwd_path!("blog/full-stack-bevy"),
			meta: post("Full Stack Bevy", "2025-07-11"),
			route,
		};
		let document = world
			.run_async_then(async move |world| {
				let publication = harvest();
				LivePage::scoped(
					&world.entity(router),
					publication.request(&page.path),
					async |live| {
						StandardSiteDocument::render(
							&publication,
							harvest_uri(),
							&page,
							&live,
						)
						.await
					},
				)
				.await
			})
			.await
			.unwrap();
		let link = document.scene_link_member().unwrap();
		link.clone().xpect_eq(SceneLink::published(
			&record,
			harvest_uri().did().clone(),
		));
		link.uri.scope().xpect_eq(RepoScope::Public);
		link.uri.collection().xpect_eq(SceneRecord::COLLECTION);
		link.uri.rkey().xpect_eq(record.uri.rkey().clone());
		document
			.content
			.unwrap()
			.r#type()
			.clone()
			.xpect_eq(SceneBody::DEF);

		// the fixture post is a function route, served by no document
		let (mut world, router) = site().await;
		publish(&mut world, router, None)
			.await
			.unwrap()
			.0
			.links
			.xpect_none();
	}

	/// The document stored as the DAG-CBOR block a record is and read back,
	/// its `content` parsed into a fresh world, renders the html the page's
	/// own content does, byte for byte: the reader's half of the format.
	#[beet_core::test]
	async fn the_scene_reads_back_from_a_record() {
		let (mut world, router) = site().await;
		let (document, html) = world
			.run_async_then(async move |world| {
				let (publication, path) =
					(harvest(), fwd_path!("blog/full-stack-bevy"));
				LivePage::scoped(
					&world.entity(router),
					publication.request(&path),
					async |live| {
						let html =
							live.render(&MediaType::Html).await?.to_string();
						let document = StandardSiteDocument::render(
							&publication,
							harvest_uri(),
							&page(&path),
							&live,
						)
						.await?;
						(document, html).xok()
					},
				)
				.await
			})
			.await
			.unwrap();
		html.xref().xpect_contains("<strong>post</strong>");

		let block = AtprotoValue::from_serde(&document)
			.unwrap()
			.into_record(&StandardSiteDocument::COLLECTION)
			.unwrap()
			.xmap(|record| MediaType::DagCbor.serialize(&record))
			.unwrap();
		let content = MediaType::DagCbor
			.deserialize::<AtprotoValue>(&block)
			.unwrap()
			.into_serde::<StandardSiteDocument>()
			.unwrap()
			.content
			.unwrap();

		let mut reader = syndication_world(None);
		let mut entity = reader.spawn_empty();
		LexiconParsers::parse(&mut entity, &content, None).unwrap();
		let entity = entity.id();
		DocRenderers::render(
			&mut reader,
			entity,
			&RequestParts::default().with_accept(MediaType::Html),
		)
		.unwrap()
		.to_string()
		.xpect_eq(html);
	}

	/// A document over the budget is refused naming the page, the record's
	/// size, its content's and the budget, never truncated.
	#[beet_core::test]
	async fn refuses_a_document_over_the_budget() {
		let mut world = syndication_world(Some("https://beetmania.beet.org"));
		let router = world
			.spawn((Router::with_defaults(), children![
				render_action::fixed_func_route("blog/full-stack-bevy", || {
					let body = "x".repeat(StandardSiteDocument::BUDGET);
					(
						post("Full Stack Bevy", "2025-07-11"),
						rsx! { <p>{body}</p> },
					)
				}),
			]))
			.flush();
		publish_as(
			&mut world,
			router,
			StandardSitePub {
				text_content: false,
				..harvest()
			},
			None,
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("page 'blog/full-stack-bevy'")
		.xpect_contains("byte document")
		.xpect_contains("its `content` 1000")
		.xpect_contains("over the 1000000 a record holds");
	}

	/// The fixture publication, its `content` Leaflet's.
	#[cfg(feature = "standard_site_extra")]
	fn leaflet_harvest() -> StandardSitePub {
		StandardSitePub {
			content: Some(LeafletContent::DEF),
			..harvest()
		}
	}

	/// With the `standard_site_extra` feature a publication naming
	/// `pub.leaflet.content` carries the post as Leaflet blocks, the image a
	/// blob.
	#[cfg(feature = "standard_site_extra")]
	#[beet_core::test]
	async fn renders_the_leaflet_body() {
		let (mut world, router) = site().await;
		let (document, _) =
			publish_as(&mut world, router, leaflet_harvest(), None)
				.await
				.unwrap();
		let content = document.content.unwrap();
		content.r#type().xpect_eq(LeafletContent::DEF);
		let content = content.into_serde::<LeafletContent>().unwrap();
		match &content.pages[0].blocks[..] {
			[
				BlockSlot {
					block: LeafletBlock::Text(text),
				},
				BlockSlot {
					block: LeafletBlock::Image(image),
				},
			] => {
				text.plaintext.as_str().xpect_eq("A post.");
				image
					.image
					.xpect_eq(BlobRef::of(&png(4, 3), MediaType::Png));
			}
			other => {
				panic!("expected a paragraph and an image, found {other:?}")
			}
		}
	}

	/// A `content` def with no renderer fails the publish step naming the
	/// registered ones, while the declaration naming it builds, as it must in
	/// a served binary, which registers no Leaflet renderer.
	#[beet_core::test]
	async fn resolves_the_content_format_when_publishing() {
		let (mut world, router) = site().await;
		let unknown = def_id!("com.example.unknown");
		let body = BsxParser::body(
			&world,
			r#"<StandardSitePub path="blog" name="Harvest" content="com.example.unknown"/>"#,
		)
		.unwrap();
		world.spawn(ChildOf(router)).insert_template(body).unwrap();
		world.flush();
		world
			.query::<&StandardSitePub>()
			.single(&world)
			.unwrap()
			.content
			.clone()
			.xpect_eq(Some(unknown.clone()));
		let error = publish_as(
			&mut world,
			router,
			StandardSitePub {
				content: Some(unknown),
				..harvest()
			},
			None,
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("page 'blog/full-stack-bevy'")
		.xpect_contains("no lexicon renderer for `com.example.unknown`")
		.xpect_contains("org.beet.scene#body");
		#[cfg(feature = "standard_site_extra")]
		error.xpect_contains("pub.leaflet.content");
		#[cfg(not(feature = "standard_site_extra"))]
		let _ = error;
	}

	/// Publish the fixture post as `publication` twice, checking it uploads
	/// the `referenced` blobs its record references off the tree before the
	/// record is written, and a second run uploads nothing new.
	async fn uploads(publication: StandardSitePub, referenced: usize) {
		let (mut world, router) = site().await;
		let emulator = EmulatorPds::temp();
		let pds = Pds::new(emulator.clone());
		let (_, uploaded) = publish_as(
			&mut world,
			router,
			publication.clone(),
			Some(pds.clone()),
		)
		.await
		.unwrap();
		uploaded.len().xpect_eq(referenced);
		let mut stored = emulator.store().list().await.unwrap();
		stored.sort();
		// the blobs and the record
		stored.len().xpect_eq(referenced + 1);
		publish_as(&mut world, router, publication, Some(pds))
			.await
			.unwrap();
		let mut again = emulator.store().list().await.unwrap();
		again.sort();
		again.xpect_eq(stored);
	}

	/// The cover uploads, the one blob a record references when its `content`
	/// is a scene, which names its images by url.
	#[beet_core::test]
	async fn uploads_the_referenced_blobs() { uploads(harvest(), 1).await; }

	/// The cover and the image a Leaflet body references upload.
	#[cfg(feature = "standard_site_extra")]
	#[beet_core::test]
	async fn uploads_the_leaflet_blobs() {
		uploads(leaflet_harvest(), 2).await;
	}

	/// A record referencing a blob no source on its page holds is refused
	/// before anything uploads.
	#[beet_core::test]
	async fn refuses_a_blob_the_page_does_not_hold() {
		let (mut world, router) = site().await;
		let error = world
			.run_async_then(async move |world| {
				LivePage::scoped(
					&world.entity(router),
					Request::get("/blog/full-stack-bevy"),
					async |live| {
						let stranger = BlobRef::of(b"stranger", MediaType::Png);
						let record = AtprotoValue::try_from(value!({
							"image": (Value::from_serde(&stranger).unwrap())
						}))
						.unwrap();
						live.upload_blob_refs(&Pds::temp(), &record).await
					},
				)
				.await
			})
			.await
			.unwrap_err();
		error.to_string().xpect_contains("no source on the page");
	}
}
