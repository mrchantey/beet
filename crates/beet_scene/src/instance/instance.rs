//! Activating an [`Instance`], and what an [`Activation`] records of it.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::ecs::component::ComponentId;
use bevy::ecs::template::Template;
use bevy::ecs::template::TemplateContext;

/// One use of a document, on the use site it was built under.
///
/// Activating builds the document's scene as the use site's child, cloned
/// from its [`InstancePrefab`], its references and state its own, and
/// consumes the [`Instance`], a builder a save writes nothing of. The use site
/// stays the props document the clone's `@prop:` bindings read, a prop the use
/// did not pass taking the default its document declares. The children
/// authored under the instance are its slot children, moved into the clone's
/// `<slot>`s once everything it holds has arrived.
///
/// A use binds to its scene by path through the [`LinkedPackage`] above it.
/// One whose scene is held activates where it is built, so templates in it
/// expand under whatever is building (a request's render); any other, a lazy
/// use ([`LoadRoot`]) among them, loads its scene's set first and holds its
/// root's [`Ready`] until it has.
///
/// Recorded so a reload and the scene editor find what a use built: the
/// document's path, the scene it shows by cid, and its key map, which answers
/// a key's entity ([`TemplateEntityMap::world`]) and an entity's key
/// ([`TemplateEntityMap::get_file_key`]), with what a reload needs to stand
/// the use up again ([`Activation::reload`]).
#[derive(Debug, Component)]
pub struct Activation {
	/// The document's path in its package.
	pub path: FwdPath,
	/// The cid of the scene body it shows.
	pub cid: Cid,
	/// What the use site asked for.
	pub instance: Instance,
	/// The root of what was built.
	pub root: Entity,
	/// The document's entities by key.
	pub keys: TemplateEntityMap,
	/// The use site of the document this one was authored in, `None` for a
	/// use the document at the root of its tree authored.
	pub author: Option<Entity>,
	/// The props the use passed none of, filled from the document's defaults,
	/// so a reload reads the new document's.
	pub(crate) defaulted: Vec<SmolStr>,
	/// An entry's launch: the components its root carried before the entry
	/// built onto it, which a reload stands a fresh root up with.
	pub(crate) launch: Vec<ComponentId>,
}

/// The use site whose document is being built, so a use within it knows where
/// it was authored: a slot child sits under another document's use and is none
/// of its own.
#[derive(Clone, Copy, Resource)]
pub(crate) struct Activating(Entity);

impl Activation {
	/// Build `prefab` under the use site `site`, consuming its [`Instance`].
	///
	/// ## Errors
	/// Errors when `site` is used by the document it instantiates, however
	/// indirectly, or when the document does not build.
	pub fn activate(
		world: &mut World,
		site: Entity,
		prefab: &InstancePrefab,
		author: Option<Entity>,
	) -> Result<Entity> {
		let instance = world
			.entity_mut(site)
			.take::<Instance>()
			.unwrap_or_else(|| Instance::new(prefab.path()));
		Self::activate_with(world, site, prefab, author, instance)
	}

	/// [`activate`](Self::activate) with the [`Instance`] already taken, as a
	/// reload holds it.
	pub(crate) fn activate_with(
		world: &mut World,
		site: Entity,
		prefab: &InstancePrefab,
		author: Option<Entity>,
		instance: Instance,
	) -> Result<Entity> {
		Self::refuse_cycle(world, prefab, author)?;
		// a prop the use does not pass reads the document's default
		let mut document = world
			.entity_mut(site)
			.take::<Document>()
			.unwrap_or_else(|| Document::new(Value::map()));
		let mut defaulted = Vec::new();
		if let Ok(props) = document.0.as_map_mut() {
			for prop in prefab.props() {
				if let (false, Some(default)) =
					(props.contains(&prop.name), &prop.default)
				{
					props.insert(prop.name.clone(), default.clone());
					defaulted.push(prop.name.clone());
				}
			}
		}
		world.entity_mut(site).insert((document, PropsDocument));
		let root = world.spawn(ChildOf(site)).id();
		Self::build(world, site, root, instance, prefab, author, Recorded {
			defaulted,
			launch: default(),
		})?;
		root.xok()
	}

	/// Activate the entry `prefab` on `root`, the entity its launch spawned
	/// for it: the entry's own root components land on `root` itself rather
	/// than on a child, so the root a launch hands back is the entry's, and,
	/// a use of no other document, it takes no props and no slots.
	///
	/// ## Errors
	/// Errors when the document does not build.
	pub fn activate_entry(
		world: &mut World,
		root: Entity,
		prefab: &InstancePrefab,
	) -> Result {
		let instance = Instance::new(prefab.path());
		let launch = world.entity(root).archetype().components().to_vec();
		Self::build(world, root, root, instance, prefab, None, Recorded {
			launch,
			..default()
		})
	}

	/// Build `prefab` onto `root` as a transient use, a page answering one
	/// request on a render only surface: its root components land on `root`,
	/// the request's detached root, and nothing is recorded, since the clone is
	/// despawned with `root` after its render and a reload never finds it, so a
	/// reload mid request finishes on the scene it began with.
	///
	/// ## Errors
	/// Errors when the document does not build.
	pub fn activate_transient(
		world: &mut World,
		root: Entity,
		prefab: &InstancePrefab,
	) -> Result {
		Self::build_scoped(world, root, root, prefab).map(|_| ())
	}

	/// Record the activation on `site` and build `prefab` onto `root`, the
	/// clone's own uses authored at `site`.
	fn build(
		world: &mut World,
		site: Entity,
		root: Entity,
		instance: Instance,
		prefab: &InstancePrefab,
		author: Option<Entity>,
		recorded: Recorded,
	) -> Result {
		// recorded before it builds, so a use within answers its author
		world.entity_mut(site).insert(Activation {
			path: prefab.path().clone(),
			cid: prefab.cid().clone(),
			instance,
			root,
			keys: default(),
			author,
			defaulted: recorded.defaulted,
			launch: recorded.launch,
		});
		let keys = Self::build_scoped(world, site, root, prefab)?;
		if let Some(mut activation) = world.get_mut::<Activation>(site) {
			activation.keys = keys;
		}
		Ok(())
	}

	/// Build `prefab` onto `root` with `site` the author of every use within,
	/// answering its key map.
	fn build_scoped(
		world: &mut World,
		site: Entity,
		root: Entity,
		prefab: &InstancePrefab,
	) -> Result<TemplateEntityMap> {
		// pruned to this binary as it links
		let template = prefab.reflect(world)?;
		let outer = world.remove_resource::<Activating>();
		world.insert_resource(Activating(site));
		let keys = template.build_keyed(&mut world.entity_mut(root));
		match outer {
			Some(outer) => world.insert_resource(outer),
			None => {
				world.remove_resource::<Activating>();
			}
		}
		keys.map_err(|err| bevyhow!("in `{}`: {err}", prefab.path()))
	}

	/// Refuse a document authored within a use of itself, which would never
	/// finish building: recursion over data is a list's.
	fn refuse_cycle(
		world: &World,
		prefab: &InstancePrefab,
		author: Option<Entity>,
	) -> Result {
		let mut next = author;
		while let Some(site) = next {
			let Some(activation) = world.get::<Activation>(site) else {
				break;
			};
			if activation.path == *prefab.path() {
				bevybail!("`{}` instantiates itself", prefab.path());
			}
			next = activation.author;
		}
		Ok(())
	}
}

/// What an [`Activation`] records for its reload beside what it built.
#[derive(Default)]
struct Recorded {
	defaulted: Vec<SmolStr>,
	launch: Vec<ComponentId>,
}

/// A document activated as a build of its own: a use whose clone is the
/// child of the entity built into (`world.spawn_template(InstanceTemplate::new(prefab))`,
/// a layout around a page), an entry, whose root components land on that
/// entity itself ([`entry`](Self::entry)), or a page answering one request
/// ([`transient`](Self::transient)).
#[derive(Clone)]
pub struct InstanceTemplate {
	prefab: Arc<InstancePrefab>,
	kind: InstanceKind,
}

/// How an [`InstanceTemplate`] activates its prefab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstanceKind {
	/// [`Activation::activate`]
	Use,
	/// [`Activation::activate_entry`]
	Entry,
	/// [`Activation::activate_transient`]
	Transient,
}

impl InstanceTemplate {
	/// A use of `prefab`, its clone the child of the entity built into.
	pub fn new(prefab: Arc<InstancePrefab>) -> Self {
		Self {
			prefab,
			kind: InstanceKind::Use,
		}
	}

	/// The entry `prefab`, activated on the root its launch spawned
	/// ([`Activation::activate_entry`]).
	pub fn entry(prefab: Arc<InstancePrefab>) -> Self {
		Self {
			prefab,
			kind: InstanceKind::Entry,
		}
	}

	/// The page `prefab` answering one request, activated on the request's
	/// detached root and recorded nowhere
	/// ([`Activation::activate_transient`]).
	pub fn transient(prefab: Arc<InstancePrefab>) -> Self {
		Self {
			prefab,
			kind: InstanceKind::Transient,
		}
	}
}

impl Template for InstanceTemplate {
	type Output = ();

	fn build_template(&self, cx: &mut TemplateContext) -> Result<()> {
		let site = cx.entity.id();
		cx.entity.world_scope(|world| match self.kind {
			InstanceKind::Use => {
				Activation::activate(world, site, &self.prefab, None)
					.map(|_| ())
			}
			InstanceKind::Entry => {
				Activation::activate_entry(world, site, &self.prefab)
			}
			InstanceKind::Transient => {
				Activation::activate_transient(world, site, &self.prefab)
			}
		})
	}

	fn clone_template(&self) -> Self { self.clone() }
}

subtree_template!(InstanceTemplate);

/// Activate an [`Instance`] as it lands, unless a prefab holds it. One whose
/// scene is held activates at once, under whatever is building; any other
/// parks content on the build root and activates when its set has loaded.
pub(crate) fn activate_on_insert(
	ev: On<Insert<Instance>>,
	authors: Option<Res<Activating>>,
	mut commands: Commands,
) {
	let site = ev.entity;
	let author = authors.map(|author| author.0);
	commands.queue(move |world: &mut World| -> Result {
		let Some(instance) = world
			.get_entity(site)
			.ok()
			.and_then(|entity| entity.get::<Instance>().cloned())
		else {
			return Ok(());
		};
		if is_held(world, site) {
			return Ok(());
		}
		let document = instance.document;
		let label = format!("<Instance document=\"{document}\">");
		let linked = match world
			.with_state::<LinkedPackageQuery, _>(|packages| packages.get(site))
		{
			Ok(linked) => linked,
			Err(err) => {
				fail(world, site, bevyhow!("{label}: {err}"));
				return Ok(());
			}
		};
		match linked.held(world, &document) {
			// a build reports its own failure; the document's is the tree's
			Ok(Some(prefab)) => {
				if let Err(err) =
					Activation::activate(world, site, &prefab, author)
				{
					fail(world, site, err);
				}
			}
			Ok(None) => {
				let guard = TemplatePending::park_content(world, site, label);
				world.entity_mut(site).run_async_local(
					async move |entity: AsyncEntity| {
						activate_when_loaded(
							entity, linked, document, author, guard,
						)
						.await
					},
				);
			}
			Err(err) => fail(world, site, bevyhow!("{label}: {err}")),
		}
		Ok(())
	});
}

/// Whether `entity` is content of a prefab, which clones it rather than
/// building it.
fn is_held(world: &World, entity: Entity) -> bool {
	let mut next = Some(entity);
	while let Some(entity) = next {
		if world.get::<Prefab>(entity).is_some() {
			return true;
		}
		next = world.get::<ChildOf>(entity).map(ChildOf::parent);
	}
	false
}

/// Load the set of the scene a use names and activate it, then resolve
/// `guard`.
async fn activate_when_loaded(
	entity: AsyncEntity,
	linked: LinkedPackage,
	document: DocPath,
	author: Option<Entity>,
	guard: PendingGuard,
) {
	let site = entity.id();
	let root = guard.root();
	let loaded = linked.prefab(&entity.world(), &document).await;
	entity
		.world()
		.with(move |world: &mut World| {
			// torn down while its scene was fetched
			if world.get_entity(site).is_err() {
				return guard.resolve(world);
			}
			let activated = loaded.and_then(|prefab| {
				// what it nests parks on the root the use itself waits for
				TemplateBuildRoot::scoped(world, root, |world| {
					Activation::activate(world, site, &prefab, author)
				})
			});
			if let Err(err) = activated {
				fail(
					world,
					root,
					bevyhow!("<Instance document=\"{document}\">: {err}"),
				);
			}
			guard.resolve(world);
		})
		.await;
}

/// Record a use that could not activate on the build root above it, which is
/// where a load reads what failed it.
fn fail(world: &mut World, entity: Entity, err: BevyError) {
	error!("{err}");
	let root = TemplateBuildRoot::resolve(world, entity);
	if let Ok(mut root) = world.get_entity_mut(root)
		&& !root.contains::<TemplateError>()
	{
		root.insert(TemplateError::new(CloneError::new(err)));
	}
}

#[cfg(test)]
pub(crate) mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A world activating instances.
	fn world() -> World {
		(AsyncPlugin, DocumentPlugin, SceneStorePlugin).into_world()
	}

	/// Compile `documents`, `main.bsx` among them, and build the entry onto a
	/// fresh root, settled.
	async fn try_spawn(
		world: &mut World,
		documents: &[(&str, &str)],
	) -> Result<Entity> {
		let source = BlobStore::temp();
		for (path, text) in documents {
			source
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let root = world.spawn_empty().id();
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::compile(
					&world,
					&source,
					&fwd_path!("main.bsx"),
					BlobCache::new(BlobStore::temp()),
				)
				.await?
				.build_entry(&world, root)
				.await
			})
			.await?;
		settle(world).await;
		root.xok()
	}

	async fn spawn(world: &mut World, documents: &[(&str, &str)]) -> Entity {
		try_spawn(world, documents).await.unwrap()
	}

	async fn settle(world: &mut World) {
		AsyncRunner::settle_async_tasks(world).await;
		world.update_local();
	}

	/// The tree under `entity` as tags and text, a wrapper transparent.
	pub(crate) fn outline(world: &World, entity: Entity) -> String {
		let children = || {
			world
				.get::<Children>(entity)
				.into_iter()
				.flat_map(|children| children.iter())
				.map(|child| outline(world, child))
				.collect::<String>()
		};
		match (world.get::<Element>(entity), world.get::<Value>(entity)) {
			(Some(element), _) => {
				format!("<{0}>{1}</{0}>", element.tag(), children())
			}
			(None, Some(value)) if world.get::<Children>(entity).is_none() => {
				value.to_string()
			}
			_ => children(),
		}
	}

	const CARD: &str = "<!-- a card --><section><h2>{@prop:title}</h2><slot/><footer><slot name=\"foot\">none</slot></footer></section>";

	#[beet_core::test]
	async fn props_and_slots() {
		let mut world = world();
		let root = spawn(&mut world, &[
			("widgets/Card.bsx", CARD),
			(
				"main.bsx",
				r#"<main>
				<Instance document="widgets/Card.bsx" props={{title:"One"}}><p>body</p><b slot="foot">foot</b></Instance>
				<Instance document="widgets/Card" props={{title:"Two"}}/>
			</main>"#,
			),
		])
		.await;
		outline(&world, root).xpect_eq(
			"<main><section><h2>One</h2><p>body</p><footer><b>foot</b></footer></section>\
			 <section><h2>Two</h2><footer>none</footer></section></main>",
		);
		// the builder is consumed, and what it built recorded with the scene
		// it shows, its keys answering both ways
		let site = world.get::<Children>(root).unwrap()[0];
		world.entity(site).contains::<Instance>().xpect_false();
		let activation = world.get::<Activation>(site).unwrap();
		activation.path.as_str().xpect_eq("widgets/Card.bsx");
		let linked = world.get::<LinkedPackage>(root).unwrap();
		linked
			.package()
			.scene(&DocPath::parse("widgets/Card.bsx").unwrap())
			.unwrap()
			.1
			.xpect_eq(activation.cid.clone());
		let built = activation.keys.world(&EntityKey::ROOT).unwrap();
		built.xpect_eq(activation.root);
		activation
			.keys
			.get_file_key(built)
			.unwrap()
			.clone()
			.xpect_eq(EntityKey::ROOT);
		// the entry is an activation of its own, on its root
		world
			.get::<Activation>(root)
			.unwrap()
			.path
			.as_str()
			.xpect_eq("main.bsx");
	}

	/// A bound prop follows its source, and one the use does not pass reads the
	/// default its document declares.
	#[beet_core::test]
	async fn bound_and_defaulted_props() {
		let mut world = world();
		let root = spawn(&mut world, &[
			(
				"Card.bsx",
				r#"<Prop name="title"/><Prop name="kind" kind="string" default="plain"/><h2>{@prop:title}</h2><i>{@prop:kind}</i>"#,
			),
			(
				"main.bsx",
				r#"<main {Document({name: "Ada"})}><Instance document="./Card.bsx" props={{title:@doc:name}}/></main>"#,
			),
		])
		.await;
		settle(&mut world).await;
		outline(&world, root).xpect_eq("<main><h2>Ada</h2><i>plain</i></main>");
		world
			.get_mut::<Document>(root)
			.unwrap()
			.0
			.as_map_mut()
			.unwrap()
			.insert("name", "Grace");
		world.update_local();
		world.update_local();
		outline(&world, root)
			.xpect_eq("<main><h2>Grace</h2><i>plain</i></main>");
	}

	/// A use within a document resolves from that document, its props its own,
	/// bound ones from the use it is within; a prop is of the document that
	/// wrote it, in content slotted into another as anywhere else.
	#[beet_core::test]
	async fn nested_instances() {
		let mut world = world();
		let root = spawn(&mut world, &[
			("widgets/Card.bsx", CARD),
			(
				"widgets/Pair.bsx",
				r#"<div><Instance document="./Card" props={{title:@prop:left}}><em>{@prop:title}</em><Instance document="./Card" props={{title:@prop:title}}><i>{@prop:left}</i></Instance></Instance><slot/></div>"#,
			),
			(
				"main.bsx",
				r#"<main><Instance document="widgets/Pair" props={{left:"L", title:"T"}}><p>tail</p></Instance></main>"#,
			),
		])
		.await;
		settle(&mut world).await;
		outline(&world, root).xpect_eq(
			"<main><div><section><h2>L</h2><em>T</em><section><h2>T</h2><i>L</i><footer>none</footer></section><footer>none</footer></section><p>tail</p></div></main>",
		);
	}

	/// A document used in its own slot is no cycle; one used in itself is,
	/// refused by the compile naming the way round, so it never links.
	#[beet_core::test]
	async fn a_cycle_is_refused() {
		let mut world = world();
		let root = spawn(&mut world, &[
			("Card.bsx", CARD),
			(
				"main.bsx",
				r#"<main><Instance document="./Card"><Instance document="./Card"/></Instance></main>"#,
			),
		])
		.await;
		world.get::<TemplateError>(root).xpect_none();
		try_spawn(&mut world, &[
			("A.bsx", r#"<a><Instance document="./B"/></a>"#),
			("B.bsx", r#"<b><Instance document="./A"/></b>"#),
			("main.bsx", r#"<main><Instance document="./A"/></main>"#),
		])
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("`A.bsx`")
		.xpect_contains("`B.bsx`");
	}

	/// A document that is missing, or that its name does not tell from
	/// another, never compiles.
	#[beet_core::test]
	async fn names_one_document() {
		for (document, message) in [
			("./Missing", "Missing"),
			("./Card", "naming `Card.bsx` and `Card.md`"),
		] {
			try_spawn(&mut world(), &[
				("Card.bsx", "<a/>"),
				("Card.md", "# a"),
				(
					"main.bsx",
					&format!(
						r#"<main><Instance document="{document}"/></main>"#
					),
				),
			])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(message);
		}
	}

	/// A scene is held once by its content, each use its own; a changed
	/// document is another scene, and its next use shows it.
	#[beet_core::test]
	async fn holds_each_scene_once() {
		let mut world = world();
		let markup = r#"<main><Instance document="./Card"/><Instance document="./Card"/></main>"#;
		spawn(&mut world, &[("Card.bsx", "<i/>"), ("main.bsx", markup)]).await;
		let held = world.resource::<PrefabCache>().len();
		let root =
			spawn(&mut world, &[("Card.bsx", "<i/>"), ("main.bsx", markup)])
				.await;
		world.resource::<PrefabCache>().len().xpect_eq(held);
		outline(&world, root).xpect_eq("<main><i></i><i></i></main>");
		let root =
			spawn(&mut world, &[("Card.bsx", "<b/>"), ("main.bsx", markup)])
				.await;
		outline(&world, root).xpect_eq("<main><b></b><b></b></main>");
		world.resource::<PrefabCache>().len().xpect_eq(held + 1);
	}

	/// A component whose default is minted, as a thread's id is.
	#[derive(Component, Reflect)]
	#[reflect(Component, Default)]
	struct Minted {
		id: u32,
	}

	impl Default for Minted {
		fn default() -> Self {
			static NEXT: core::sync::atomic::AtomicU32 =
				core::sync::atomic::AtomicU32::new(0);
			Self {
				id: NEXT.fetch_add(1, core::sync::atomic::Ordering::Relaxed),
			}
		}
	}

	/// A default is minted per use, never once for the document.
	#[beet_core::test]
	async fn each_use_has_its_own_defaults() {
		let mut world = world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Minted>();
		spawn(&mut world, &[
			("Item.bsx", "<li {Minted}/>"),
			(
				"main.bsx",
				r#"<ul><Instance document="./Item"/><Instance document="./Item"/></ul>"#,
			),
		])
		.await;
		let ids = world.query_once::<&Minted>();
		ids.len().xpect_eq(2);
		ids[0].id.xpect_not_eq(ids[1].id);
	}

	/// A use under a `bx:cfg` this binary does not meet is tombstoned as its
	/// scene links, and never activated; the same package in a binary that
	/// meets it activates it.
	#[beet_core::test]
	async fn a_cfg_branch_links_per_binary() {
		let documents = [
			("gated.bsx", "<i/>"),
			(
				"main.bsx",
				r#"<main><div bx:cfg="feature:infra"><Instance document="./gated"/></div></main>"#,
			),
		];
		let mut world = world();
		let root = spawn(&mut world, &documents).await;
		world.get::<TemplateError>(root).xpect_none();
		let tombstone = world.get::<Children>(root).unwrap()[0];
		world
			.entity(tombstone)
			.contains::<CfgExcluded>()
			.xpect_true();
		world.query_once::<&Activation>().len().xpect_eq(1);

		let mut world = self::world();
		world.spawn(
			CrateRegistration::new(
				"beet-cli",
				Version::parse("0.0.1").unwrap(),
			)
			.with_feature("infra")
			.with_skip_prefix(),
		);
		let root = spawn(&mut world, &documents).await;
		outline(&world, root).xpect_eq("<main><div><i></i></div></main>");
	}

	/// An instance in a list's item is the item's to clone, and activates in
	/// each row.
	#[beet_core::test]
	async fn activates_per_row() {
		let mut world = world();
		let root = spawn(&mut world, &[
			("Item.bsx", "<li/>"),
			(
				"main.bsx",
				r#"<ul {Document({items: [1, 2]})} bx:for="items"><Instance document="./Item"/></ul>"#,
			),
		])
		.await;
		settle(&mut world).await;
		settle(&mut world).await;
		outline(&world, root).matches("<li>").count().xpect_eq(2);
	}

	/// A row's slot children fill the document its instance uses.
	#[beet_core::test]
	async fn a_row_fills_slots() {
		let mut world = world();
		let root = spawn(&mut world, &[
			("Card.bsx", CARD),
			(
				"main.bsx",
				r#"<ul {Document({items: [1, 2]})} bx:for="items"><Instance document="./Card" props={{title:"card"}}><b>row</b></Instance></ul>"#,
			),
		])
		.await;
		settle(&mut world).await;
		settle(&mut world).await;
		outline(&world, root)
			.matches("<h2>card</h2><b>row</b><footer>")
			.count()
			.xpect_eq(2);
	}

	/// A row's scope is its list's document alone: a binding in the row to the
	/// props reads the prop, and one to the list's document its item.
	#[beet_core::test]
	async fn a_row_scope_leaves_props_alone() {
		let mut world = world();
		let root = spawn(&mut world, &[
			("Card.bsx", CARD),
			(
				"List.bsx",
				r#"<ul {Document({items: [{name:"a"}, {name:"b"}]})} bx:for="items"><li>{@prop:name}{@doc:name}<Instance document="./Card" props={{title:@doc:name}}>{@prop:name}</Instance></li></ul>"#,
			),
			(
				"Props.bsx",
				r#"<ol {Document({name:"doc"})} {(ReactiveChildren, @prop:items)}><template><li>{@prop:name}{@doc:name}</li></template></ol>"#,
			),
			(
				"main.bsx",
				r#"<main><Instance document="./List" props={{name:"prop"}}/><Instance document="./Props" props={{items:[{name:"c"}]}}/></main>"#,
			),
		])
		.await;
		settle(&mut world).await;
		settle(&mut world).await;
		let row = |name: &str| {
			format!(
				"<li>prop{name}<section><h2>{name}</h2>prop<footer>none</footer></section></li>"
			)
		};
		outline(&world, root)
			.xpect_contains(&format!("{}{}</ul><ol>", row("a"), row("b")))
			.xpect_contains("<li>cdoc</li>");
	}

	/// A document no use instantiates reads its own props' defaults, what it
	/// slots into another document included, and never that document's props.
	#[beet_core::test]
	async fn an_unused_document_reads_its_defaults() {
		let mut world = world();
		let root = spawn(&mut world, &[
			("Card.bsx", CARD),
			(
				"main.bsx",
				r#"<main><Prop name="who" default="Ada"/><h1>{@prop:who}</h1><Instance document="./Card" props={{title:@prop:who}}><em>{@prop:who}</em><i>{@prop:title}</i></Instance></main>"#,
			),
		])
		.await;
		settle(&mut world).await;
		outline(&world, root).xpect_contains(
			"<h1>Ada</h1><section><h2>Ada</h2><em>Ada</em><i>null</i><footer>",
		);
	}

	/// A snapshot holds what an activation built and nothing of the reference,
	/// its bindings still reading the use they were built at.
	#[beet_core::test]
	async fn a_snapshot_holds_what_it_built() {
		let mut world = world();
		let root = spawn(&mut world, &[
			("Card.bsx", CARD),
			(
				"Pair.bsx",
				r#"<Instance document="./Card" props={{title:"card"}}><em>{@prop:name}</em></Instance>"#,
			),
			(
				"main.bsx",
				r#"<main><Instance document="./Pair" props={{name:"Ada"}}/></main>"#,
			),
		])
		.await;
		settle(&mut world).await;
		let expected = "<main><section><h2>card</h2><em>Ada</em><footer>none</footer></section></main>";
		outline(&world, root).xpect_eq(expected);
		let saved = TemplateSaver::new()
			.with_entity_tree(&world, root)
			.save(&world, MediaType::Json)
			.unwrap();
		saved
			.as_utf8()
			.unwrap()
			.xref()
			.xpect_contains("PropsDocument")
			.xpect_contains("\"h2\"")
			.xnot()
			.xpect_contains("instance::Instance");

		let mut world = self::world();
		let body = DocParsers::of(&world).body(&saved).unwrap();
		let template = DynamicTemplate::reflect(&world, &body).unwrap();
		let root = world.spawn_template(template).unwrap().id();
		settle(&mut world).await;
		outline(&world, root).xpect_eq(expected);
		// the binding, not only the value it last read
		for mut document in world
			.query_filtered::<&mut Document, With<PropsDocument>>()
			.iter_mut(&mut world)
		{
			let props = document.0.as_map_mut().unwrap();
			if props.contains("name") {
				props.insert("name", "Grace");
			}
		}
		world.update_local();
		outline(&world, root).xpect_contains("<em>Grace</em>");
	}

	/// A use with nothing linked above it fails its root naming why.
	#[beet_core::test]
	async fn an_unlinked_use_fails() {
		let mut world = world();
		let body = BsxParser::body(
			&world,
			r#"<main><Instance document="./Card"/></main>"#,
		)
		.unwrap();
		let template = DynamicTemplate::reflect(&world, &body).unwrap();
		let root = world.spawn_template(template).unwrap().id();
		settle(&mut world).await;
		world
			.get::<TemplateError>(root)
			.unwrap()
			.error
			.to_string()
			.xpect_contains("no package linked");
	}
}
