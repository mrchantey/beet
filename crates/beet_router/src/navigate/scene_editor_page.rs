//! [`SceneEditorPage`]: the scene editor's route, whose url is what it opens.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;

/// The route a [`SceneEditor`] is served on, its target the url's: a
/// [`FixedPage`] taking the scene's `document` and the selected `entity` as
/// request params, so a reload, Back and a shared link reopen the same target
/// on every surface, and a url naming no document opens the picker alone.
///
/// Opening the editor is navigating here: an [`EditButton`], the point and
/// edit gesture and the [`DocumentPicker`] raise [`OpenSceneEditor`], and
/// every in-world [`Navigator`] goes to this route's url for its target. The
/// target's scene is loaded before its editors open it, so the page is
/// answered with it open, and a page load of a shared link is served whole.
///
/// In a browser the editor is its runtime's, every row and control of it, so
/// its page boots one at once ([`BootPolicy::Immediate`]) whatever its router
/// places, unless the route places its own.
///
/// ```bsx
/// <Route path="edit" {SceneEditorPage}><SceneEditor/></Route>
/// ```
/// opened as `/edit?document=routes/guide.md&entity=0/ul.0/li.1`.
#[action(exchange)]
#[derive(Debug, Component, Reflect)]
#[reflect(Component, Default)]
#[require(BootPolicy = BootPolicy::Immediate)]
#[component(on_add = hook_ext::entity_hook(FixedPage::insert_page_root))]
pub async fn SceneEditorPage(
	/// The document whose scene the editor opens, none showing the picker
	/// alone.
	#[param]
	document: Option<FwdPath>,
	/// The entity selected in it, by its key in the scene.
	#[param]
	entity: Option<EntityKey>,
	cx: ActionContext<Request>,
) -> Result<PageRequest> {
	let route = cx.id();
	let target = document.map(|document| SceneTarget { document, entity });
	let world = cx.world();
	if let Some(target) = &target {
		let linked = world
			.with(move |world: &mut World| {
				world.with_state::<LinkedPackageQuery, _>(|packages| {
					packages.get(route)
				})
			})
			.await?;
		linked
			.prefab(&world, &DocPath::from(target.document.clone()))
			.await?;
	}
	world
		.with(move |world: &mut World| {
			SceneEditorPage::open(world, route, target)
		})
		.await?;
	PageRequest(route).xok()
}

impl SceneEditorPage {
	/// Every editor on the `route`'s page.
	fn editors(world: &mut World, route: Entity) -> Vec<Entity> {
		world
			.with_state::<(Query<Entity, With<SceneEditorRoot>>, Query<&ChildOf>), _>(
				|(editors, parents)| {
					editors
						.iter()
						.filter(|editor| {
							parents
								.iter_ancestors(*editor)
								.any(|ancestor| ancestor == route)
						})
						.collect::<Vec<_>>()
				},
			)
	}

	/// Open each editor on the `route`'s page on `target`, closing it where
	/// `None`; an editor already showing `target` is left as it is, so a
	/// reload of the url keeps its scene open.
	fn open(
		world: &mut World,
		route: Entity,
		target: Option<SceneTarget>,
	) -> Result {
		for editor in Self::editors(world, route) {
			let current = world.get::<SceneTarget>(editor);
			match &target {
				Some(target) if current != Some(target) => {
					world.entity_mut(editor).insert(target.clone());
					// its set loaded, so it opens now rather than a frame on
					SceneEditorRoot::open(world, editor)?;
				}
				Some(_) => {}
				None if current.is_some() => {
					world.entity_mut(editor).remove::<SceneTarget>();
				}
				None => {}
			}
		}
		// what it opened generates its widgets before the page is answered
		SceneEditorSync::run(world);
		Ok(())
	}

	/// The url opening the editor on `target` from the router at `root`,
	/// `None` where no route in its tree serves one.
	fn url(
		world: &mut World,
		root: Entity,
		target: &SceneTarget,
	) -> Option<Url> {
		let tree = RouteTree::of(world, root).ok()?;
		let path = tree
			.flatten_nodes()
			.into_iter()
			.find(|node| {
				world.entity(node.entity).contains::<SceneEditorPage>()
			})?
			.path
			.annotated_path()
			.with_leading_slash();
		let url =
			Url::from(path).with_param("document", target.document.to_string());
		match &target.entity {
			Some(entity) => url.with_param("entity", entity.to_string()),
			None => url,
		}
		.xsome()
	}
}

/// Observer: an editor asked open ([`OpenSceneEditor`]) is navigated to,
/// every in-world [`Navigator`], a terminal's or a tab's runtime, going to
/// the url of the editor route its router serves.
pub(crate) fn navigate_to_scene_editor(
	ev: On<OpenSceneEditor>,
	mut commands: Commands,
) {
	let target = ev.event().0.clone();
	commands.queue(move |world: &mut World| {
		for navigator in Navigator::all_in_world(world) {
			let Some(&NavigatorTransport::InWorld { router }) =
				world.get::<Navigator>(navigator).map(Navigator::transport)
			else {
				continue;
			};
			let Some(url) = SceneEditorPage::url(world, router, &target) else {
				continue;
			};
			world.run_async_local(async move |world: AsyncWorld| {
				Navigator::navigate_to(world.entity(navigator), url).await
			});
		}
	});
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use super::*;
	use crate::launch::test_package;

	/// The entry: the page on `/` and the editor on `/edit`.
	const MAIN: &str = r#"<Router>
	<Route path="/" {FixedPage}><Instance document="./page"/></Route>
	<Route path="edit" {SceneEditorPage}><SceneEditor/></Route>
</Router>"#;

	/// The entry loaded over a page, answering the world and its router. A
	/// compile and a full editor, so a case driving it takes a longer timeout:
	/// the wasm runner interleaves every case on one thread.
	async fn load() -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, &[
			("page.bsx", "<main><h1>Garden</h1></main>"),
			("main.bsx", MAIN),
		])
		.await;
		settle(&mut world).await;
		(world, root)
	}

	/// Run frames and tasks until the editor settles.
	async fn settle(world: &mut World) {
		for _ in 0..4 {
			AsyncRunner::settle_async_tasks(world).await;
			world.update_local();
		}
	}

	/// The editor's root.
	fn editor(world: &mut World) -> Entity {
		world
			.query_filtered::<Entity, With<SceneEditorRoot>>()
			.single(world)
			.unwrap()
	}

	/// Request `path` of the router at `root`, then settle.
	async fn get(world: &mut World, root: Entity, path: &str) {
		world
			.entity_mut(root)
			.exchange(Request::get(path))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		settle(world).await;
	}

	/// The editor opens what its url names, its scene and the entity
	/// selected in it, a reload of the url keeping it open, and a url naming
	/// no document closes it on the picker alone.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn opens_what_its_url_names() {
		let (mut world, root) = load().await;
		let target = SceneTarget {
			document: fwd_path!("page.bsx"),
			entity: Some(EntityKey::parse("0/h1.0").unwrap()),
		};
		get(&mut world, root, "/edit?document=page.bsx&entity=0/h1.0").await;
		let editor = editor(&mut world);
		world
			.get::<SceneTarget>(editor)
			.unwrap()
			.xpect_eq(target.clone());
		let host = world.get::<RecordRef>(editor).unwrap().record();
		world
			.get::<SceneSelection>(host)
			.unwrap()
			.0
			.xpect_eq(target.entity.clone());

		get(&mut world, root, "/edit?document=page.bsx&entity=0/h1.0").await;
		world
			.get::<RecordRef>(editor)
			.unwrap()
			.record()
			.xpect_eq(host);

		get(&mut world, root, "/edit").await;
		world.get::<SceneTarget>(editor).xpect_none();
		world.get_entity(host).is_err().xpect_true();
		world
			.get::<SceneDocument>(
				world.get::<RecordRef>(editor).unwrap().record(),
			)
			.xpect_none();
	}

	/// A check over the routes scans the editor's page as it stands rather
	/// than requesting it, so the editor stays open: a bare request would
	/// name no document and close it on every surface sharing the page.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_check_leaves_the_editor_open() {
		let (mut world, root) = load().await;
		get(&mut world, root, "/edit?document=page.bsx").await;
		let editor = editor(&mut world);
		let host = world.get::<RecordRef>(editor).unwrap().record();
		world
			.run_async_then(async move |world| {
				CheckReport::check_routes(&world, root).await
			})
			.await
			.unwrap();
		settle(&mut world).await;
		world
			.get::<SceneTarget>(editor)
			.unwrap()
			.document
			.xpect_eq(fwd_path!("page.bsx"));
		world
			.get::<RecordRef>(editor)
			.unwrap()
			.record()
			.xpect_eq(host);
	}

	/// Asking for the editor navigates each in-world navigator to its url,
	/// which opens it.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn asking_navigates_to_its_url() {
		let (mut world, root) = load().await;
		let navigator = world.spawn(Navigator::in_world(root, "/")).id();
		settle(&mut world).await;
		world.trigger(OpenSceneEditor(SceneTarget {
			document: fwd_path!("page.bsx"),
			entity: Some(EntityKey::parse("0/h1.0").unwrap()),
		}));
		settle(&mut world).await;
		world
			.get::<Navigator>(navigator)
			.unwrap()
			.current_url()
			.to_string()
			.xpect_eq("/edit?document=page.bsx&entity=0/h1.0");
		let editor = editor(&mut world);
		world
			.get::<SceneTarget>(editor)
			.unwrap()
			.document
			.xpect_eq(fwd_path!("page.bsx"));
	}
}
