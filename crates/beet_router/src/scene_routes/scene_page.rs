//! A package document served as a page: [`ScenePage`] activates the
//! document's scene per request from its cached prefab, its root carrying the
//! components the document declares there, so a widget reading the render
//! root finds the page's metadata. [`FolderPage`] serves several documents
//! as one page, each in a section of its own. An agent's document is its
//! definition, shown as written and never built, since building it sets the
//! agent to work.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;
use beet_ui::style::WhiteSpace;
use beet_ui::style::properties::WhiteSpaceProp;
use std::sync::Arc;

/// Serves the document at `document` of the package linked above the route,
/// its scene activated onto a fresh root per request as a transient use
/// ([`InstanceTemplate::transient`]): fetched once with its load set, held as
/// a prefab and never parsed again, and despawned with the root after its
/// render. What a [`RoutesFolder`] spawns per row.
///
/// The package is the one a runtime loads first, ie `beet --entry` over an
/// entry, or a thin `main` composing `LaunchPlugin`. A hand-built runtime that
/// has loaded no package cannot serve a `ScenePage`, and serves a page from a
/// handler returning `impl Bundle` with `render_action::fixed_func_route`
/// instead.
///
/// ```bsx
/// <Route path="guide" {ScenePage{document:"guide.md"}}/>
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component, Default, ServesDocuments)]
pub async fn ScenePage(
	/// The document, a path in the package.
	#[field]
	document: FwdPath,
	cx: ActionContext<Request>,
) -> Result<PageRequest> {
	let caller = cx.caller.clone();
	ScenePage::serve(&caller, cx.take(), vec![document]).await
}

/// Serves the documents at `documents` of the package linked above the route
/// as one page, each activated into a `<section>` of its own in the order
/// given, as [`ScenePage`] activates one: what a [`RoutesFolder`] spawns per
/// folder it [gathers](RoutesFolder::gathered), ie a review's turns, its
/// concept diff and its patch read top to bottom.
///
/// ```bsx
/// <Route path="review" {FolderPage{documents:["review/1-stop.md","review/2-reply.md"]}}/>
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component, Default, ServesDocuments)]
pub async fn FolderPage(
	/// The documents, paths in the package, in the order they read.
	#[field]
	documents: Vec<FwdPath>,
	cx: ActionContext<Request>,
) -> Result<PageRequest> {
	let caller = cx.caller.clone();
	ScenePage::serve(&caller, cx.take(), documents).await
}

impl ServesDocuments for ScenePage {
	fn served(&self) -> ServedDocuments {
		ServedDocuments::documents([self.document.clone().into()])
	}
}

impl ServesDocuments for FolderPage {
	fn served(&self) -> ServedDocuments {
		ServedDocuments::documents(
			self.documents.iter().cloned().map(DocPath::from),
		)
	}
}

impl FolderPage {
	/// Serve `documents` as one page, in the order given.
	pub fn new(documents: impl IntoIterator<Item = FwdPath>) -> Self {
		Self {
			documents: documents.into_iter().collect(),
		}
	}
}

impl ScenePage {
	/// Serve the package document at `document`.
	pub fn new(document: impl Into<FwdPath>) -> Self {
		Self {
			document: document.into(),
		}
	}

	/// Whether the document is its folder's index ([`FolderMeta::is_index`]),
	/// a listing rather than an article whatever its `created`.
	pub fn is_folder_index(&self) -> bool {
		FolderMeta::is_index(&self.document)
	}

	/// Activate `documents` onto a fresh render root for `request` to
	/// `caller`, the route serving them, carrying the request's extensions and
	/// body ([`RequestContext::extensions`], [`RequestContext::body`]), and
	/// [`Undrawn`] where the request is. One
	/// document is activated onto the root itself, so it carries the
	/// document's own components, several into a `<section>` each. Where the
	/// package last failed to reload ([`ReloadFailure`]), or a document the
	/// page is drawn from to compile ([`LinkedPackage::outdated`]), one of
	/// `documents`, a [`Layout`] around them or what either holds, the page
	/// says so before its content, which is the last that did, or an agent's
	/// definition as it is written.
	pub(crate) async fn serve(
		caller: &AsyncEntity,
		request: Request,
		documents: Vec<FwdPath>,
	) -> Result<PageRequest> {
		let route = caller.id();
		let parts = request.parts().clone();
		let extensions = request.extensions.clone();
		let body = RequestContext::read_body(request).await?;
		let (linked, layouts) = caller
			.with_state::<(LinkedPackageQuery, AncestorQuery<&Layout>), _>(
				|entity, (linked, layouts)| -> Result<_> {
					let around = layouts
						.get_entities(entity)
						.into_iter()
						.filter_map(|declarer| {
							let TemplateSource::Document(document) =
								&layouts.query().get(declarer).ok()?.0
							else {
								return None;
							};
							Some((linked.get(declarer).ok()?, document.clone()))
						})
						.collect::<Vec<_>>();
					(linked.get(entity)?, around).xok()
				},
			)
			.await??;
		// what its last good version stands in for, which a document with none
		// says in its own place
		let mut broken = Vec::<(FwdPath, SmolStr, bool)>::new();
		// each page's load set is held before it builds, so its instances
		// build with it, under the request's context
		let mut bodies = Vec::with_capacity(documents.len());
		// what says nothing of itself is headed by its file's name
		let headings = documents
			.iter()
			.map(|document| {
				document
					.file_name()
					.filter(|_| super::routes_folder::is_attachment(document))
					.map(SmolStr::from)
			})
			.collect::<Vec<_>>();
		for document in documents {
			let outdated = linked
				.outdated(&document.clone().into())
				.unwrap_or_default();
			let body = PageBody::load(
				&caller.world(),
				&linked,
				document.clone().into(),
			)
			.await?;
			broken.extend(outdated.into_iter().map(|(failed, reason)| {
				let as_written = failed == document && body.is_as_written();
				(failed, reason, as_written)
			}));
			bodies.push(body);
		}
		// a layout that does not load fails the page as it wraps it
		broken.extend(
			layouts
				.into_iter()
				.flat_map(|(linked, document)| {
					linked.outdated(&document).unwrap_or_default()
				})
				.map(|(failed, reason)| (failed, reason, false)),
		);
		let mut told = HashSet::<FwdPath>::default();
		broken.retain(|(failed, ..)| told.insert(failed.clone()));
		// activated onto a fresh entity per request, never the route node
		// itself. The route node is persistent and shared: it serves http
		// alongside many live TUI surfaces (one per SSH session), and the live
		// path keeps each rendered tree alive, so building into the node would
		// make every surface transclude the one shared content.
		caller
			.world()
			.with(move |world: &mut World| -> Result<PageRequest> {
				// a scope of its route, so the page reads its store, package
				// and theme
				let content = world.spawn(ScopeOf(route)).id();
				if let Some(undrawn) = extensions.get::<Undrawn>() {
					world.entity_mut(content).insert(*undrawn);
				}
				let cx =
					RequestContext::of_route(world, parts, content, route)?
						.with_extensions(extensions)
						.with_body(body);
				// the page is a request scoped render like the layout around
				// it, so its own build gets the same context: that is what lets
				// a route aware widget (`<FolderIndex/>`) live in the CONTENT
				// rather than only in a layout, where it would have no request
				// to read.
				let built = RequestContextStack::scoped(world, cx, |world| {
					match <[_; 1]>::try_from(bodies) {
						Ok([body]) => {
							body.build(&mut world.entity_mut(content))?;
						}
						Err(bodies) => {
							for (body, heading) in
								bodies.into_iter().zip(headings)
							{
								if let Some(heading) = heading {
									world.spawn((
										ChildOf(content),
										rsx! { <h2>{heading}</h2> },
									));
								}
								body.build(&mut world.spawn((
									ChildOf(content),
									Element::new("section"),
								)))?;
							}
						}
					}
					let failure = world
						.with_state::<AncestorQuery<&ReloadFailure>, _>(
							|failures| failures.get(route).ok().cloned(),
						);
					for (reason, as_written) in failure
						.map(|failure| (failure.reason, false))
						.into_iter()
						.chain(broken.into_iter().map(
							|(_, reason, as_written)| (reason, as_written),
						)) {
						let notice = world
							.spawn_template(rsx! {
								<OutdatedNotice reason=reason as_written=as_written/>
							})?
							.id();
						world.entity_mut(content).insert_children(0, &[notice]);
					}
					// the instances its build queued land inside the scope, so a
					// `RequestProps` among them captures this request
					world.flush();
					Ok(())
				});
				if let Err(err) = built {
					world.entity_mut(content).despawn();
					return Err(err);
				}
				// a link to a document's file opens its page
				world.with_state::<DocumentLinks, _>(|mut links| {
					links.rewrite(content, route)
				});
				// the tree is extended once, whatever its format, ie styled
				let _ = world.try_run_schedule(PostParseTree);
				PageRoot::insert(&mut world.entity_mut(content), vec![content]);
				Ok(PageRequest(content))
			})
			.await
	}
}

/// What a page shows of a document.
enum PageBody {
	/// Its scene, built.
	Scene(Arc<InstancePrefab>),
	/// The definition of an agent as its document is written, beside the
	/// frontmatter it declares.
	Definition {
		meta: FrontmatterMirror,
		text: String,
		language: SmolStr,
	},
}

impl PageBody {
	/// What a page shows of `document`, a document of `linked`.
	async fn load(
		world: &AsyncWorld,
		linked: &LinkedPackage,
		document: DocPath,
	) -> Result<Self> {
		let (owner, located) = linked.locate(&document)?;
		let path = located.fwd_path()?;
		let agent = owner
			.document_meta::<Actor>(&located)?
			.is_some_and(|actor| actor.kind == ActorKind::Agent);
		let scene = owner.package().files().scene(&path).filter(|_| agent);
		let Some(scene) = scene else {
			return linked
				.prefab(world, &document)
				.await?
				.xmap(Self::Scene)
				.xok();
		};
		let types = world.resource::<AppTypeRegistry>().await;
		let meta =
			FrontmatterMirror::new(path.clone(), &scene.meta, &types.read())?;
		let bytes = owner.store().get(&path).await?;
		Self::Definition {
			meta,
			text: String::from_utf8(bytes.to_vec())?,
			language: path.extension().unwrap_or_default().into(),
		}
		.xok()
	}

	/// Whether it shows its document as last written, though what the package
	/// runs is an earlier version, a scene keeping no source.
	fn is_as_written(&self) -> bool { matches!(self, Self::Definition { .. }) }

	/// Build the body onto `entity`.
	fn build(self, entity: &mut EntityWorldMut) -> Result {
		match self {
			Self::Scene(prefab) => {
				entity.insert_template(InstanceTemplate::transient(prefab))?;
			}
			Self::Definition {
				meta,
				text,
				language,
			} => {
				let types = entity.resource::<AppTypeRegistry>().clone();
				meta.insert_into(entity, &types.read())?;
				let class = format!("language-{language}");
				entity.insert_template(
					rsx! { <pre {wrapped()}><code class=class>{text}</code></pre> },
				)?;
			}
		}
		Ok(())
	}
}

/// What wraps a block of prose shown as it is written, whose lines are as long
/// as its author made them.
fn wrapped() -> impl Bundle {
	inline_class![(WhiteSpaceProp, WhiteSpace::PreWrap)]
}

/// Says that a page's document failed to compile, or its package to reload,
/// for `reason`, so the version before it stands.
#[template]
pub fn OutdatedNotice(
	#[prop] reason: SmolStr,
	/// Whether the page shows what was last written, as an agent's definition
	/// does, rather than the version that stands.
	#[prop(default)]
	as_written: bool,
) -> impl Bundle {
	let notice = match as_written {
		true => {
			"What is written below does not load, so the version before it still runs."
		}
		false => {
			"This page is out of date: what was last written does not load."
		}
	};
	rsx! {
		<aside role="alert" {Classes::new([classes::CARD_FILLED])}>
			<p {Classes::new([classes::ERROR_TEXT])}>{notice}</p>
			<pre {wrapped()}><code>{reason}</code></pre>
		</aside>
	}
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	/// A page of a package that failed to reload says so and why, over its
	/// last good content.
	#[beet_core::test]
	async fn a_page_says_its_package_failed_to_reload() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, &[
			("page.md", "# as written"),
			(
				"main.bsx",
				r#"<Router><Route path="page" {ScenePage{document:"page.md"}}/></Router>"#,
			),
		])
		.await;
		let page = async |world: &mut World| {
			world
				.entity_mut(root)
				.exchange(
					Request::get("page")
						.with_header::<header::Accept>(vec![MediaType::Html]),
				)
				.await
				.unwrap_str()
				.await
		};
		page(&mut world)
			.await
			.xpect_contains("as written")
			.xnot()
			.xpect_contains("out of date");
		world.entity_mut(root).insert(ReloadFailure {
			reason: "a record is too large".into(),
		});
		page(&mut world)
			.await
			.xpect_contains("as written")
			.xpect_contains("out of date")
			.xpect_contains("a record is too large");
	}

	/// A page says that its layout, or a card the layout holds, no longer
	/// compiles, the version that did drawn around it, and a layout that never
	/// did shows why around the page.
	#[beet_core::test]
	async fn a_page_says_its_layout_does_not_compile() {
		let store = test_package::store(&[
			("page.md", "# as written"),
			("Card.bsx", "<i>card</i>"),
			(
				"Layout.bsx",
				r#"<main><Instance document="Card.bsx"/><slot/></main>"#,
			),
			(
				"main.bsx",
				r#"<Router {Layout(Document("Layout.bsx"))}><Route path="page" {ScenePage{document:"page.md"}}/></Router>"#,
			),
		])
		.await;
		let page = async || {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			let root = test_package::load(&mut world, &store).await;
			world
				.entity_mut(root)
				.exchange(
					Request::get("page")
						.with_header::<header::Accept>(vec![MediaType::Html]),
				)
				.await
				.unwrap_str()
				.await
		};
		page()
			.await
			.xpect_contains("<i>card</i>")
			.xpect_contains("as written")
			.xnot()
			.xpect_contains("out of date");
		let write = async |path: &str, text: &str| {
			store
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap()
		};
		write("Card.bsx", "<i>card").await;
		page()
			.await
			.xpect_contains("<i>card</i>")
			.xpect_contains("as written")
			.xpect_contains("out of date")
			.xpect_contains("Card.bsx:1:1")
			.xnot()
			.xpect_contains(".rs:");
		write("Card.bsx", "<i>card</i>").await;
		write("Layout.bsx", "<main><slot/>").await;
		page()
			.await
			.xpect_contains("as written")
			.xpect_contains("Layout.bsx:1:1");
	}

	/// A page whose layout never compiled shows why, and its own content.
	#[beet_core::test]
	async fn a_layout_that_never_compiled_says_why() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, &[
			("page.md", "# as written"),
			("Layout.bsx", "<main><slot/>"),
			(
				"main.bsx",
				r#"<Router {Layout(Document("Layout.bsx"))}><Route path="page" {ScenePage{document:"page.md"}}/></Router>"#,
			),
		])
		.await;
		world
			.entity_mut(root)
			.exchange(
				Request::get("page")
					.with_header::<header::Accept>(vec![MediaType::Html]),
			)
			.await
			.unwrap_str()
			.await
			.xpect_contains("as written")
			.xpect_contains("Layout.bsx:1:1");
	}

	/// A page whose document no longer compiles shows the version that did,
	/// saying why it is out of date.
	#[beet_core::test]
	async fn a_broken_page_shows_its_last_good_version() {
		let store = test_package::store(&[
			("page.md", "# as written"),
			(
				"main.bsx",
				r#"<Router><Route path="page" {ScenePage{document:"page.md"}}/></Router>"#,
			),
		])
		.await;
		let page = async || {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			let root = test_package::load(&mut world, &store).await;
			world
				.entity_mut(root)
				.exchange(
					Request::get("page")
						.with_header::<header::Accept>(vec![MediaType::Html]),
				)
				.await
				.unwrap_str()
				.await
		};
		page()
			.await
			.xpect_contains("as written")
			.xnot()
			.xpect_contains("out of date");
		store
			.insert(
				&fwd_path!("page.md"),
				"+++\ncreated = \"someday\"\n+++\n\n# rewritten".to_string(),
			)
			.await
			.unwrap();
		page()
			.await
			.xpect_contains("as written")
			.xpect_contains("out of date")
			.xpect_contains("someday")
			.xnot()
			.xpect_contains("rewritten");
	}

	/// An agent's page whose definition no longer compiles shows it as written,
	/// saying the version before it is what runs.
	#[beet_core::test]
	async fn a_broken_agents_page_says_what_runs() {
		let agent = |title: &str, body: &str| {
			format!("+++\n{title}\n[Actor]\nkind = \"agent\"\n+++\n\n{body}")
		};
		let store = test_package::store(&[
			(
				"hand.md",
				&agent("title = \"Field Hand\"", "Survey the field."),
			),
			(
				"main.bsx",
				r#"<Router><Route path="hand" {ScenePage{document:"hand.md"}}/></Router>"#,
			),
		])
		.await;
		let page = async || {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			let root = test_package::load(&mut world, &store).await;
			world
				.entity_mut(root)
				.exchange(
					Request::get("hand")
						.with_header::<header::Accept>(vec![MediaType::Html]),
				)
				.await
				.unwrap_str()
				.await
		};
		page().await.xpect_contains("Survey the field.");
		store
			.insert(
				&fwd_path!("hand.md"),
				agent("created = \"someday\"", "Burn the field."),
			)
			.await
			.unwrap();
		page()
			.await
			.xpect_contains("Burn the field.")
			.xpect_contains("the version before it still runs")
			.xpect_contains("someday")
			.xnot()
			.xpect_contains("out of date");
	}

	/// REGRESSION: a document marking its route a [`PageRoute`] was held to
	/// have named nothing, so no menu offered the page.
	#[beet_core::test]
	async fn a_document_marks_its_page() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, &[
			("page.md", "# as written"),
			(
				"main.bsx",
				r#"<Router>
	<Route path="marked" {(ScenePage{document:"page.md"}, PageRoute)}/>
	<Route path="unmarked" {ScenePage{document:"page.md"}}/>
</Router>"#,
			),
		])
		.await;
		let tree = world.get::<RouteTree>(root).unwrap();
		tree.find(&["marked"]).unwrap().is_page_route.xpect_true();
		tree.find(&["unmarked"])
			.unwrap()
			.is_page_route
			.xpect_false();
	}

	/// A page there is nothing at, ie one a route captures the name of.
	#[template]
	fn NothingHere() -> Result<()> {
		Err::<(), _>(HttpError::new(StatusCode::NOT_FOUND, "nothing here"))?;
		Ok(())
	}

	/// REGRESSION: a page's widget answering with a status had it wrapped in
	/// the name of its document, so its requester was told 500.
	#[beet_core::test]
	async fn a_widget_answers_with_a_status() {
		let mut world = (AsyncPlugin, RouterPlugin, |app: &mut App| {
			app.install_types::<NothingHere>();
		})
			.into_world();
		let root = test_package::load_files(&mut world, &[
			("page.bsx", "<NothingHere/>"),
			(
				"main.bsx",
				r#"<Router><Route path="page" {ScenePage{document:"page.bsx"}}/></Router>"#,
			),
		])
		.await;
		world
			.entity_mut(root)
			.exchange(Request::get("page"))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
	}

	/// A page whose root is an instance, of a document holding an instance
	/// of its own, renders: the instance built onto the page's root authors
	/// what it nests without authoring itself.
	#[beet_core::test]
	async fn a_page_rooted_in_an_instance_renders() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, &[
			(
				"Card.bsx",
				"<StringField name=\"title\"/><h2>{$prop:title}</h2>",
			),
			(
				"Layout.bsx",
				r#"<main><Instance document="./Card" props={title:"Hi"}/></main>"#,
			),
			("page.bsx", r#"<Instance document="./Layout"/>"#),
			(
				"main.bsx",
				r#"<Router><Route path="page" {ScenePage{document:"page.bsx"}}/></Router>"#,
			),
		])
		.await;
		world
			.entity_mut(root)
			.exchange(
				Request::get("page")
					.with_header::<header::Accept>(vec![MediaType::Html]),
			)
			.await
			.unwrap_str()
			.await
			.xpect_contains("<main><h2>Hi</h2></main>");
	}
}
