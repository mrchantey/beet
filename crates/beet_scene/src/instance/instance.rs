//! Activating an [`Instance`], and what an [`Activation`] records of it.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::component::ComponentId;
use bevy::ecs::reflect::AppTypeRegistry;
use bevy::ecs::system::SystemParam;
use bevy::ecs::template::Template;
use bevy::ecs::template::TemplateContext;

/// One instance of a document, on the entity it was built under.
///
/// Activating builds the document's scene as the instance's child, cloned
/// from its [`InstancePrefab`], its references and state its own, and
/// consumes the [`Instance`], a builder a save writes nothing of. The instance
/// keeps the props the clone's `$prop` bindings read ([`Props`]), a
/// [`RequestProps`] there first resolving the request the instance is built for
/// over them, completed against the document's [`DocumentSchema`]: an omitted
/// root taking its default, each absent field its own, the whole validated,
/// the schema landing beside it. An instance whose props the schema refuses
/// renders the refusal in its place. The children authored under the
/// instance are its slot children, moved into the clone's `<slot>`s once
/// everything it holds has arrived.
///
/// An instance binds to its scene by path through the [`LinkedPackage`] above it,
/// a dependency's document through its prefix, whose built scene then binds
/// its own references within the dependency ([`PackageScope`]) while the slot
/// children its author gave it keep binding within the author's package.
/// One whose scene is held activates where it is built, so templates in it
/// expand under whatever is building (a request's render); any other, a lazy
/// instance ([`LoadRoot`]) among them, loads its scene's set first and holds its
/// root's [`Ready`] until it has.
///
/// Recorded so a reload and the scene editor find what an instance built: the
/// document's path, the scene it shows by cid, and its key map, which answers
/// a key's entity ([`TemplateEntityMap::world`]) and an entity's key
/// ([`TemplateEntityMap::get_file_key`]), with what a reload needs to stand
/// the instance up again ([`Activation::reload`]).
#[derive(Debug, Component)]
pub struct Activation {
	/// The package the document is of, its [`LinkedPackage::key`].
	pub package: PackageKey,
	/// The document's path in its package.
	pub path: FwdPath,
	/// The cid of the scene body it shows.
	pub cid: Cid,
	/// What the instance asked for.
	pub instance: Instance,
	/// The root of what was built.
	pub root: Entity,
	/// The document's entities by key.
	pub keys: TemplateEntityMap,
	/// The instance of the document this one was authored in, `None` for an
	/// instance the document at the root of its tree authored.
	pub author: Option<Entity>,
	/// Each path of the props a default filled, so a reload refills it with
	/// the new document's.
	pub(crate) defaulted: Vec<FieldPath>,
	/// An entry's launch: the components its root carried before the entry
	/// built onto it, which a reload stands a fresh root up with.
	pub(crate) launch: Vec<ComponentId>,
	/// Whether this is the entry's, its site the root its launch spawned.
	pub(crate) entry: bool,
}

/// Finds the instance an entity is, or whose document it is the root of.
#[derive(SystemParam)]
pub struct ActivationQuery<'w, 's> {
	parents: Query<'w, 's, &'static ChildOf>,
	activations: Query<'w, 's, &'static Activation>,
}

impl ActivationQuery<'_, '_> {
	/// The instance `root` is the document root of, with what it recorded,
	/// `None` for any other entity.
	pub fn of_root(&self, root: Entity) -> Option<(Entity, &Activation)> {
		let site = self.parents.get(root).ok()?.parent();
		let activation = self.activations.get(site).ok()?;
		(activation.root == root).then_some((site, activation))
	}

	/// The instance `entity` is or is the document root of, with what it
	/// recorded, `None` for one written in place.
	pub fn of(&self, entity: Entity) -> Option<(Entity, &Activation)> {
		match self.activations.get(entity) {
			Ok(activation) => Some((entity, activation)),
			Err(_) => self.of_root(entity),
		}
	}
}

/// What a page activated per request keeps of its scene, on its root: the
/// document and its key map, so an entity it built has a place
/// ([`SceneTarget::place`]). Unlike an [`Activation`], nothing reloads it: it
/// goes with the root after the request's render, and a surface keeping the
/// page live keeps it.
#[derive(Debug, Component)]
pub struct TransientScene {
	/// The package the document is of, its [`LinkedPackage::key`].
	pub package: PackageKey,
	/// The document's path in its package.
	pub path: FwdPath,
	/// The cid of the scene body its package shows.
	pub cid: Cid,
	/// The document's entities by key.
	pub keys: TemplateEntityMap,
}

impl TransientScene {
	/// Holds the entities `keys` name as the scene of the document at `path`
	/// of `package`, saved as they stand, and spawns the page showing it: a
	/// scene made by code rather than loaded, ie one a timeline is sampled
	/// over in a test.
	///
	/// ## Errors
	/// Errors when the entities do not save as a scene, or the scene does
	/// not reflect against `world`'s registry.
	pub fn hold(
		world: &mut World,
		package: PackageKey,
		path: FwdPath,
		keys: impl IntoIterator<Item = (EntityKey, Entity)>,
	) -> Result<Entity> {
		let pairs = keys.into_iter().collect::<Vec<_>>();
		let entities =
			pairs.iter().map(|(_, entity)| *entity).collect::<Vec<_>>();
		// the scene keys the entities given alone, never one a relation
		// reaches beyond them
		let (body, _) = TemplateSaver::new()
			.with_entities(entities)
			.body_mapped(world, TemplateEntityMap::from_pairs(pairs.clone()))?;
		let keys = TemplateEntityMap::from_pairs(pairs);
		let cid = body.to_value()?.dag_cbor_cid()?;
		let prefab = InstancePrefab::new(
			world,
			package.clone(),
			path.clone(),
			cid.clone(),
			Arc::new(body),
		)?;
		world.init_resource::<PrefabCache>();
		world.resource_mut::<PrefabCache>().insert(prefab);
		world
			.spawn(Self {
				package,
				path,
				cid,
				keys,
			})
			.id()
			.xok()
	}
}

/// The instance whose document is being built, so an instance within it knows where
/// it was authored: a slot child sits under another document's instance and is none
/// of its own.
///
/// It also holds what a document nothing instantiates reads, its props
/// completed from no value, which its `$prop` bindings bind to.
#[derive(Clone, Resource)]
pub(crate) struct Activating {
	/// The instance of the document being built.
	pub site: Entity,
	/// The props a document built with no instance reads.
	pub unused: Option<Value>,
}

impl Activation {
	/// Whether this shows the document at `path` of the package keyed
	/// `package`.
	pub fn is_of(&self, package: &PackageKey, path: &FwdPath) -> bool {
		&self.package == package && &self.path == path
	}

	/// Build `prefab` under the instance `site`, consuming its [`Instance`].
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
		let passed = match (
			&instance.props,
			world.entity_mut(site).take::<Props>().map(|props| props.0),
		) {
			// nothing passed and nothing bound since
			(None, Some(Value::Null) | None) => None,
			(_, Some(value)) => Some(value),
			(Some(props), None) => Some(props.clone()),
		};
		let completed = Self::requested(world, site, prefab, passed.clone())
			.and_then(|requested| {
				Self::complete(
					world,
					prefab,
					instance.props.as_ref(),
					requested,
				)
			});
		if completed.is_ok() {
			Self::bind_request(
				world,
				site,
				prefab,
				instance.props.as_ref(),
				passed.clone(),
			)?;
		}
		let root = world.spawn(ChildOf(site)).id();
		let (value, defaulted) = match completed {
			Ok(completed) => completed,
			Err(message) => {
				// the instance renders its refusal in its place, keeping what it
				// passed, so a rebuild once its target takes it reads it again
				error!("{message}");
				world
					.entity_mut(site)
					.insert(Props(passed.unwrap_or_default()));
				world
					.entity_mut(root)
					.insert((Element::new("pre"), children![Value::str(
						message
					)]));
				world.entity_mut(site).insert(Activation {
					package: prefab.package().clone(),
					path: prefab.path().clone(),
					cid: prefab.cid().clone(),
					instance,
					root,
					keys: default(),
					author,
					defaulted: default(),
					launch: default(),
					entry: false,
				});
				return root.xok();
			}
		};
		let mut entity = world.entity_mut(site);
		entity.insert(Props(value));
		if let Some(schema) = prefab.schema() {
			entity.insert(schema.clone());
		}
		Self::build(world, site, root, instance, prefab, author, Recorded {
			defaulted,
			launch: default(),
			entry: false,
		})?;
		root.xok()
	}

	/// What an instance passes once the [`RequestProps`] on `site`, if any, has
	/// resolved the request the instance is built for over `passed`, against
	/// `prefab`'s schema resolved within its package.
	fn requested(
		world: &World,
		site: Entity,
		prefab: &InstancePrefab,
		passed: Option<Value>,
	) -> Result<Option<Value>, String> {
		let Some(props) = world.get::<RequestProps>(site) else {
			return passed.xok();
		};
		let Some(schema) = prefab.schema() else {
			return Err(format!(
				"{} declares no field, so `RequestProps` has nothing to read",
				prefab.path()
			));
		};
		let schemas = world.get_resource::<SchemaRegistry>().cloned();
		let schemas = schemas.unwrap_or_default();
		let types = world.resource::<AppTypeRegistry>().read();
		let resolver = SchemaResolver::new(&schemas, &types)
			.with_package(prefab.package());
		props
			.resolve(resolver, &schema.schema, passed)
			.map_err(|err| err.to_string())
	}

	/// Keeps what the [`RequestProps`] on `site`, if any, laid its request
	/// over, which an address of the same page is written from
	/// ([`RequestPropsBinding`]).
	fn bind_request(
		world: &mut World,
		site: Entity,
		prefab: &InstancePrefab,
		authored: Option<&Value>,
		passed: Option<Value>,
	) -> Result {
		let (Some(props), Some(schema)) =
			(world.get::<RequestProps>(site).cloned(), prefab.schema())
		else {
			return Ok(());
		};
		if props.request().is_none() {
			return Ok(());
		}
		// one whose required fields only a request gives is no complete value
		let base = Self::complete(world, prefab, authored, passed.clone())
			.map(|(base, _)| base)
			.unwrap_or_else(|_| passed.unwrap_or_else(Value::map));
		let schemas = world.resource::<SchemaRegistry>().clone();
		let types = world.resource::<AppTypeRegistry>().clone();
		let binding = props.binding(
			SchemaResolver::new(&schemas, &types.read())
				.with_package(prefab.package()),
			&schema.schema,
			base,
		)?;
		if let Some(binding) = binding {
			world.entity_mut(site).insert(binding);
		}
		Ok(())
	}

	/// The props `passed` to an instance completed against `prefab`'s
	/// [`DocumentSchema`], resolved within its package: the value its body
	/// reads and each path a default filled, or
	/// the refusal in the author's words. Each part the instance `authored` as
	/// null is present whatever it holds, since a binding seeds null until it
	/// resolves and the compile refused any other null a field does not take.
	fn complete(
		world: &mut World,
		prefab: &InstancePrefab,
		authored: Option<&Value>,
		passed: Option<Value>,
	) -> Result<(Value, Vec<FieldPath>), String> {
		if let Some(refused) = prefab.refused() {
			return Err(refused.to_string());
		}
		let Some(schema) = prefab.schema() else {
			return match passed {
				Some(value) if !value.is_null() => Err(format!(
					"{} declares no field, so it takes no props",
					prefab.path()
				)),
				// filled as an omitted root is, so a reload omits it again
				_ => (Value::map(), vec![FieldPath::default()]).xok(),
			};
		};
		let mut bound = Vec::new();
		if let Some(authored) = authored {
			Self::nulls(authored, &mut FieldPath::default(), &mut bound);
		}
		let schemas = world.get_resource_or_init::<SchemaRegistry>().clone();
		let types = world.resource::<AppTypeRegistry>().clone();
		let types = types.read();
		let resolver = SchemaResolver::new(&schemas, &types)
			.with_package(prefab.package());
		async_ext::try_block_on(schema.check_instance(
			resolver,
			prefab.path(),
			passed,
			&bound,
		))
		.map_err(|err| err.to_string())?
		.map(|completion| (completion.value, completion.filled))
	}

	/// Each path of `value` holding null, collected into `nulls`.
	fn nulls(value: &Value, path: &mut FieldPath, nulls: &mut Vec<FieldPath>) {
		match value {
			Value::Null => nulls.push(path.clone()),
			Value::Map(map) => {
				for (key, child) in map.iter() {
					path.push(FieldSegment::key(key.clone()));
					Self::nulls(child, path, nulls);
					path.pop();
				}
			}
			_ => {}
		}
	}

	/// The props a document `prefab` nothing instantiates reads, every field
	/// its default, a required one included, else its kind's zero.
	fn unused_props(
		world: &mut World,
		prefab: &InstancePrefab,
	) -> Option<Value> {
		let schema = prefab.schema()?;
		let schemas = world.get_resource_or_init::<SchemaRegistry>().clone();
		let types = world.resource::<AppTypeRegistry>().clone();
		let types = types.read();
		schema
			.complete_unused(SchemaResolver::new(&schemas, &types))
			.xsome()
	}

	/// Activate the entry `prefab` on `root`, the entity its launch spawned
	/// for it: the entry's own root components land on `root` itself rather
	/// than on a child, so the root a launch hands back is the entry's, and,
	/// an instance of no other document, it takes no props and no slots.
	///
	/// An entry whose one root is itself an [`Instance`] builds onto a child
	/// of `root` instead, so the entry's activation and the instance's are
	/// two, each on an entity of its own, and what the instance builds is
	/// placed by the instance's key in the entry, as a nested one is.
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
		let target = match prefab
			.body()
			.entities
			.get(&EntityKey::ROOT)
			.is_some_and(|body| body.key_of::<Instance>().is_some())
		{
			true => world.spawn(ChildOf(root)).id(),
			false => root,
		};
		Self::build(world, root, target, instance, prefab, None, Recorded {
			launch,
			entry: true,
			..default()
		})
	}

	/// Build `prefab` onto `root` as a transient use, a page answering one
	/// request: its root components land on `root`, the request's detached
	/// root, and no [`Activation`] is recorded, since the clone is despawned
	/// with `root` after its render and a reload never finds it, so a reload
	/// mid request finishes on the scene it began with. Its key map is kept
	/// ([`TransientScene`]), so what it built has a place.
	///
	/// ## Errors
	/// Errors when the document does not build.
	pub fn activate_transient(
		world: &mut World,
		root: Entity,
		prefab: &InstancePrefab,
	) -> Result {
		Self::scope(world, root, root, prefab);
		let keys = Self::build_scoped(world, root, root, prefab, true)?;
		world.entity_mut(root).insert(TransientScene {
			package: prefab.package().clone(),
			path: prefab.path().clone(),
			cid: prefab.cid().clone(),
			keys,
		});
		OK
	}

	/// Record the activation on `site` and build `prefab` onto `root`, the
	/// clone's own instances authored at `site`.
	fn build(
		world: &mut World,
		site: Entity,
		root: Entity,
		instance: Instance,
		prefab: &InstancePrefab,
		author: Option<Entity>,
		recorded: Recorded,
	) -> Result {
		Self::scope(world, site, root, prefab);
		// recorded before it builds, so an instance within answers its author
		world.entity_mut(site).insert(Activation {
			package: prefab.package().clone(),
			path: prefab.path().clone(),
			cid: prefab.cid().clone(),
			instance,
			root,
			keys: default(),
			author,
			defaulted: recorded.defaulted,
			launch: recorded.launch,
			entry: recorded.entry,
		});
		let unused = site == root || recorded.entry;
		let keys = Self::build_scoped(world, site, root, prefab, unused)?;
		if let Some(mut activation) = world.get_mut::<Activation>(site) {
			activation.keys = keys;
		}
		Ok(())
	}

	/// Where `prefab` is a dependency's scene rather than one of the package
	/// linked above `site`, scope what it builds on `root` to the dependency,
	/// so its references bind and its paths resolve there and its processes
	/// run there ([`SourceDirectory`]). What its slots take is scoped back to
	/// its author ([`scope_slotted`]).
	fn scope(
		world: &mut World,
		site: Entity,
		root: Entity,
		prefab: &InstancePrefab,
	) {
		let Ok(above) = world
			.with_state::<LinkedPackageQuery, _>(|packages| packages.get(site))
		else {
			return;
		};
		if &above.key() == prefab.package() {
			return;
		}
		let Some(owner) = above.dependency(prefab.package()).cloned() else {
			return;
		};
		let files = world
			.with_state::<PackageFilesQuery, _>(|files| files.get(site))
			.ok();
		let mut root = world.entity_mut(root);
		if let Some(files) = &files {
			root.insert(owner.files_within(files));
		}
		if let Some(directory) = owner.source_directory() {
			root.insert(directory);
		}
		root.insert(PackageScope(owner));
	}

	/// Build `prefab` onto `root` with `site` the author of every instance within,
	/// answering its key map. `unused` says no instance passes it props, an
	/// entry or a page, so it completes from none.
	fn build_scoped(
		world: &mut World,
		site: Entity,
		root: Entity,
		prefab: &InstancePrefab,
		unused: bool,
	) -> Result<TemplateEntityMap> {
		// pruned to this binary as it links
		let template = prefab.reflect(world)?;
		let unused = match unused {
			true => Self::unused_props(world, prefab),
			false => None,
		};
		let outer = world.remove_resource::<Activating>();
		world.insert_resource(Activating { site, unused });
		let keys = template.build_keyed(&mut world.entity_mut(root));
		match outer {
			Some(outer) => world.insert_resource(outer),
			None => {
				world.remove_resource::<Activating>();
			}
		}
		keys.map_err(|err| {
			// what a page answers its requester keeps its type, which the
			// response takes its status from
			match HttpError::find(&err) {
				Some(_) => err,
				None => bevyhow!("in `{}`: {err}", prefab.path()),
			}
		})
	}

	/// Refuse a document authored within an instance of itself, which would never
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
			if activation.is_of(prefab.package(), prefab.path()) {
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
	defaulted: Vec<FieldPath>,
	launch: Vec<ComponentId>,
	/// Whether it is the entry's.
	entry: bool,
}

/// A document activated as a build of its own: an instance whose clone is the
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
	/// An instance of `prefab`, its clone the child of the entity built into.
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
	// an instance is never its own author: a document whose root is an
	// instance builds it onto the site it is activated at, ie a page's root
	let author = authors
		.map(|author| author.site)
		.filter(|author| *author != site);
	commands.queue(move |world: &mut World| {
		// its spreads land first, ie the `RequestProps` its props resolve by
		EntityBuild::when_whole(world, site, move |world| {
			activate_site(world, site, author)
		});
	});
}

/// Scope what a dependency's document took into a slot back to the package
/// its author wrote it in: its references, paths and processes. Read as the
/// slot takes it, since an instance whose scene is held activates before its
/// slot children land.
pub(crate) fn scope_slotted(ev: On<Insert<Slotted>>, mut commands: Commands) {
	let child = ev.entity;
	commands.queue(move |world: &mut World| {
		let Some(site) =
			world.get::<Slotted>(child).map(|slotted| slotted.scope)
		else {
			return;
		};
		let is_dependency = world
			.get::<Activation>(site)
			.is_some_and(|site| world.get::<PackageScope>(site.root).is_some());
		if !is_dependency {
			return;
		}
		let (package, files, directory) = world.with_state::<(
			LinkedPackageQuery,
			PackageFilesQuery,
			SourceDirectoryQuery,
		), _>(
			|(packages, files, directories)| {
				(
					packages.get(site).ok(),
					files.get(site).ok(),
					directories.get(site),
				)
			},
		);
		let Ok(mut child) = world.get_entity_mut(child) else {
			return;
		};
		// the first slot to take it knew its author, a relay's only passes it
		if let Some(package) = package {
			child.insert_if_new(PackageScope(package));
		}
		if let Some(files) = files {
			child.insert_if_new(files);
		}
		// a store of the child's own is nearer already
		if let Some(directory) = directory
			&& !child.contains::<BlobStore>()
		{
			child.insert_if_new(SourceDirectory(directory));
		}
	});
}

/// Activate the instance at `site`, authored at `author`, unless a prefab
/// holds it or it is gone.
fn activate_site(world: &mut World, site: Entity, author: Option<Entity>) {
	let Some(instance) = world
		.get_entity(site)
		.ok()
		.and_then(|entity| entity.get::<Instance>().cloned())
	else {
		return;
	};
	if is_held(world, site) {
		return;
	}
	// one a scene keys outside its build, ie one a run spawned, is authored
	// by that scene
	let author = author.or_else(|| {
		SceneTarget::keyed_at(world, site)
			.map(|(scene, _)| scene)
			.filter(|scene| *scene != site)
	});
	let document = instance.document;
	let label = format!("<Instance document=\"{document}\">");
	let linked = match world
		.with_state::<LinkedPackageQuery, _>(|packages| packages.get(site))
	{
		Ok(linked) => linked,
		Err(err) => {
			return fail(world, site, bevyhow!("{label}: {err}"));
		}
	};
	match linked.held(world, &document) {
		// a build reports its own failure; the document's is the tree's
		Ok(Some(prefab)) => {
			if let Err(err) = Activation::activate(world, site, &prefab, author)
			{
				fail(world, site, err);
			}
		}
		Ok(None) => {
			let guard = TemplatePending::park_content(world, site, label);
			let scope = BuildScope::capture(world);
			world.entity_mut(site).run_async_local(
				async move |entity: AsyncEntity| {
					activate_when_loaded(
						entity, linked, document, author, guard, scope,
					)
					.await
				},
			);
		}
		Err(err) => fail(world, site, bevyhow!("{label}: {err}")),
	}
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

/// Load the set of the scene an instance names and activate it inside the `scope`
/// its build parked in, ie the request a page's clone was built for, then
/// resolve `guard`.
async fn activate_when_loaded(
	entity: AsyncEntity,
	linked: LinkedPackage,
	document: DocPath,
	author: Option<Entity>,
	guard: PendingGuard,
	scope: BuildScope,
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
				// what it nests parks on the root the instance itself waits for
				scope.enter(world, |world| {
					TemplateBuildRoot::scoped(world, root, |world| {
						Activation::activate(world, site, &prefab, author)
					})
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

/// Record an instance that could not activate on the build root above it, which is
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

#[cfg(all(test, feature = "compile", feature = "bsx"))]
pub(crate) mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A world activating instances.
	fn world() -> World {
		(AsyncPlugin, RecordPlugin, SceneStorePlugin).into_world()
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

	/// A path dependency's document runs its processes in the dependency's
	/// checkout, and what the entry slots into it in the entry's, whose
	/// author wrote it.
	#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn each_author_runs_in_its_own_directory() {
		let dir = TempDir::new_ws().unwrap();
		for (path, text) in [
			(
				"todos/main.bsx",
				r#"<Package name="todos" version="0.1.0"><Dependency path="../widgets"/></Package>
<main><b>entry</b><Instance document="widgets/Card.bsx"><i>slotted</i></Instance></main>"#,
			),
			(
				"widgets/main.bsx",
				r#"<Package name="widgets" version="0.1.0"><Export path="Card.bsx"/></Package>"#,
			),
			(
				"widgets/Card.bsx",
				"<section><h2>card</h2><slot/></section>",
			),
		] {
			fs_ext::write(dir.join(path), text).unwrap();
		}
		let source = BlobStore::new(FsStore::new(dir.join("todos")));
		let mut world = world();
		let root = world.spawn(source.clone()).id();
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
			.await
			.unwrap();
		settle(&mut world).await;
		let elements = world
			.query_once::<(Entity, &Element)>()
			.into_iter()
			.map(|(entity, element)| (element.tag().to_string(), entity))
			.collect::<Vec<_>>();
		let mut directory = |tag: &str| {
			let entity =
				elements.iter().find(|(name, _)| name == tag).unwrap().1;
			world
				.with_state::<SourceDirectoryQuery, _>(|directories| {
					directories.get(entity)
				})
				.unwrap()
				.local_path(&FwdPath::default())
				.unwrap()
				.to_string()
				.trim_end_matches('/')
				.to_string()
		};
		directory("b").xpect_ends_with("/todos");
		directory("h2").xpect_ends_with("/widgets");
		directory("i").xpect_ends_with("/todos");
		// the slotted content's references bind in its author's package too
		let mut package = |tag: &str| {
			let entity =
				elements.iter().find(|(name, _)| name == tag).unwrap().1;
			world
				.with_state::<LinkedPackageQuery, _>(|packages| {
					packages.get(entity)
				})
				.unwrap()
				.key()
		};
		let entry = package("b");
		package("i").xpect_eq(entry.clone());
		(package("h2") == entry).xpect_false();
	}

	/// REGRESSION: a dependency's document served as a page looked for the
	/// documents it names in the package serving it.
	#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_page_of_a_dependency_names_its_own_documents() {
		let dir = TempDir::new_ws().unwrap();
		for (path, text) in [
			(
				"todos/main.bsx",
				r#"<Package name="todos" version="0.1.0"><Dependency path="../widgets"/></Package>"#,
			),
			(
				"widgets/main.bsx",
				r#"<Package name="widgets" version="0.1.0"><Export path="Card.bsx"/></Package>"#,
			),
			("widgets/Card.bsx", r#"<Instance document="Title.bsx"/>"#),
			("widgets/Title.bsx", "<h2>card</h2>"),
		] {
			fs_ext::write(dir.join(path), text).unwrap();
		}
		let source = BlobStore::new(FsStore::new(dir.join("todos")));
		let mut world = world();
		let page = world.spawn(source.clone()).id();
		world
			.run_async_local_then(async move |world| {
				let linked = LinkedPackage::compile(
					&world,
					&source,
					&fwd_path!("main.bsx"),
					BlobCache::new(BlobStore::temp()),
				)
				.await?;
				let card = linked
					.prefab(
						&world,
						&DocPath::from(fwd_path!("widgets/Card.bsx")),
					)
					.await?;
				world
					.with(move |world: &mut World| -> Result {
						world.entity_mut(page).insert(linked).insert_template(
							InstanceTemplate::transient(card),
						)?;
						OK
					})
					.await
			})
			.await
			.unwrap();
		settle(&mut world).await;
		world
			.query_once::<&Element>()
			.into_iter()
			.any(|element| element.tag() == "h2")
			.xpect_true();
	}

	const CARD: &str = "<!-- a card --><StringField name=\"title\" nullable default=null/><section><h2>{$prop:title}</h2><slot/><footer><slot name=\"foot\">none</slot></footer></section>";

	#[beet_core::test]
	async fn props_and_slots() {
		let mut world = world();
		let root = spawn(&mut world, &[
			("widgets/Card.bsx", CARD),
			(
				"main.bsx",
				r#"<main>
				<Instance document="widgets/Card.bsx" props={title:"One"}><p>body</p><b slot="foot">foot</b></Instance>
				<Instance document="widgets/Card" props={title:"Two"}/>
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

	/// A bound prop follows its source, and one the instance does not pass reads the
	/// default its document declares.
	#[beet_core::test]
	async fn bound_and_defaulted_props() {
		let mut world = world();
		let root = spawn(&mut world, &[
			(
				"Card.bsx",
				r#"<StringField name="title"/><StringField name="kind" default="plain"/><h2>{$prop:title}</h2><i>{$prop:kind}</i>"#,
			),
			(
				"main.bsx",
				r#"<main {Record{value: {name: "Ada"}}}><Instance document="./Card.bsx" props={title:$record:name}/></main>"#,
			),
		])
		.await;
		settle(&mut world).await;
		outline(&world, root).xpect_eq("<main><h2>Ada</h2><i>plain</i></main>");
		world
			.get_mut::<Record>(root)
			.unwrap()
			.value
			.as_map_mut()
			.unwrap()
			.insert("name", "Grace");
		world.update_local();
		world.update_local();
		outline(&world, root)
			.xpect_eq("<main><h2>Grace</h2><i>plain</i></main>");
	}

	/// An instance within a document resolves from that document, its props its own,
	/// bound ones from the instance it is within; a prop is of the document that
	/// wrote it, in content slotted into another as anywhere else.
	#[beet_core::test]
	async fn nested_instances() {
		let mut world = world();
		let root = spawn(&mut world, &[
			("widgets/Card.bsx", CARD),
			(
				"widgets/Pair.bsx",
				r#"<StringField name="left"/><StringField name="title"/><div><Instance document="./Card" props={title:$prop:left}><em>{$prop:title}</em><Instance document="./Card" props={title:$prop:title}><i>{$prop:left}</i></Instance></Instance><slot/></div>"#,
			),
			(
				"main.bsx",
				r#"<main><Instance document="widgets/Pair" props={left:"L", title:"T"}><p>tail</p></Instance></main>"#,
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

	/// A scene is held once by its content, each instance its own; a changed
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

	/// A default is minted per instance, never once for the document.
	#[beet_core::test]
	async fn each_instance_has_its_own_defaults() {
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

	/// A component a test instance carries, read through `$entity:Instance/`.
	#[derive(Debug, Default, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Ribbon {
		label: Option<String>,
	}

	/// `$entity:Instance/` reads the instance of the document that wrote it,
	/// in content slotted into another as anywhere else, and a bound field
	/// (`<Show when=..>`) follows it one way.
	#[beet_core::test]
	async fn reads_its_instance() {
		let mut world = world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Ribbon>();
		let root = spawn(&mut world, &[
			(
				"Card.bsx",
				r#"<section><h2>{$entity:Instance/Ribbon.label}</h2><Show when=$entity:Instance/Ribbon.label><template><b>badged</b></template><template slot="fallback"><i>plain</i></template></Show><slot/></section>"#,
			),
			(
				"Outer.bsx",
				r#"<Instance document="./Card" {Ribbon{label:"inner"}}><em>{$entity:Instance/Ribbon.label}</em></Instance>"#,
			),
			(
				"main.bsx",
				r#"<main><Instance document="./Outer" {Ribbon{label:"outer"}}/><Instance document="./Card"/></main>"#,
			),
		])
		.await;
		settle(&mut world).await;
		// each branch's prefab is held in its `<template>`, the shown clone after
		let templates = "<template><b>badged</b></template><template><i>plain</i></template>";
		outline(&world, root).xpect_eq(format!(
			"<main><section><h2>inner</h2>{templates}<b>badged</b><em>outer</em></section>\
			 <section><h2>null</h2>{templates}<i>plain</i></section></main>"
		));
	}

	/// An instance under a `bx:cfg` this binary does not meet is tombstoned as its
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

	/// A tag naming a type registered but no scene's to hold is held as one
	/// nothing registered is (regression: `bevy/reflect_auto_register`
	/// registers a template whose plugin is absent, and its compile failed).
	#[beet_core::test]
	async fn compiles_a_tag_of_an_unstored_type() {
		#[derive(Reflect)]
		struct UninstalledTag;
		let mut world = world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<UninstalledTag>();
		let root = spawn(&mut world, &[(
			"main.bsx",
			"<main><UninstalledTag/><p/></main>",
		)])
		.await;
		outline(&world, root).xpect_eq("<main><p></p></main>");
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
				r#"<ul {Record{value: {items: [1, 2]}}} bx:for="items"><Instance document="./Item"/></ul>"#,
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
				r#"<ul {Record{value: {items: [1, 2]}}} bx:for="items"><Instance document="./Card" props={title:"card"}><b>row</b></Instance></ul>"#,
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
				r#"<StringField name="name"/><ul {Record{value: {items: [{name:"a"}, {name:"b"}]}}} bx:for="items"><li>{$prop:name}{$record:name}<Instance document="./Card" props={title:$record:name}>{$prop:name}</Instance></li></ul>"#,
			),
			(
				"Props.bsx",
				r#"<ListField name="items"><AnyField/></ListField><ol {Record{value: {name:"doc"}}} {ReactiveChildren{items:$prop:items}}><template><li>{$prop:name}{$record:name}</li></template></ol>"#,
			),
			(
				"main.bsx",
				r#"<main><Instance document="./List" props={name:"prop"}/><Instance document="./Props" props={items:[{name:"c"}]}/></main>"#,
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

	const BADGE: &str = r#"<StringField default="new" description="The badge's text"/>
<span>{$prop}</span>"#;
	const TAGS: &str = r#"<ListField description="The tags, in order">
	<StringField/>
</ListField>
<ul bx:for="$prop"><li>{$prop}</li></ul>"#;

	/// A scalar root reads whole, its default where an instance passes nothing, and
	/// a list root's rows each read their item.
	#[beet_core::test]
	async fn scalar_and_list_bodies() {
		let mut world = world();
		let root = spawn(&mut world, &[
			("widgets/Badge.bsx", BADGE),
			("widgets/Tags.bsx", TAGS),
			(
				"main.bsx",
				r#"<main>
				<Instance document="widgets/Badge.bsx" props="beta"/>
				<Instance document="widgets/Badge.bsx"/>
				<Instance document="widgets/Tags.bsx" props=["rust", "bevy"]/>
			</main>"#,
			),
		])
		.await;
		settle(&mut world).await;
		// the row prefab is held in its `<template>`, which renders nothing
		outline(&world, root)
			.xpect_contains("<main><span>beta</span><span>new</span><ul>")
			.xpect_contains(
				"</template><li>rust</li><li>bevy</li></ul></main>",
			);
	}

	/// A whole-props binding follows its document, the rows rebuilt when the
	/// list it binds changes.
	#[beet_core::test]
	async fn a_whole_binding_follows_its_document() {
		let mut world = world();
		let root = spawn(&mut world, &[
			("widgets/Tags.bsx", TAGS),
			(
				"main.bsx",
				r#"<main {Record{value: {tags: ["a"]}}}><Instance document="widgets/Tags.bsx" props=$record:tags/></main>"#,
			),
		])
		.await;
		settle(&mut world).await;
		outline(&world, root)
			.xpect_contains("</template><li>a</li></ul></main>");
		world.get_mut::<Record>(root).unwrap().value =
			value!({ "tags": ["a", "b"] });
		world.update_local();
		world.update_local();
		outline(&world, root)
			.xpect_contains("</template><li>a</li><li>b</li></ul></main>");
	}

	/// A partial object, an omitted root and a nested group each complete
	/// from the defaults, and an explicit null is told from omission.
	#[beet_core::test]
	async fn props_complete_from_their_defaults() {
		let mut world = world();
		let root = spawn(&mut world, &[
			(
				"widgets/Card.bsx",
				r#"<StringField name="title" default="untitled"/>
<U32Field name="count" default=3/>
<GroupField name="stem"><F64Field name="height" default=0.5/></GroupField>
<StringField name="note" nullable default="none"/>
<p>{$prop:title} {$prop:count} {$prop:stem.height} {$prop:note}</p>"#,
			),
			(
				"main.bsx",
				r#"<main>
				<Instance document="widgets/Card.bsx" props={title:"x"}/>
				<Instance document="widgets/Card.bsx"/>
				<Instance document="widgets/Card.bsx" props={note:null, stem:{}}/>
			</main>"#,
			),
		])
		.await;
		settle(&mut world).await;
		outline(&world, root).xpect_eq(
			"<main><p>x 3 0.5 none</p><p>untitled 3 0.5 none</p><p>untitled 3 0.5 null</p></main>",
		);
	}

	/// A seed naming a schema-only document as its schema validates
	/// against that document's fields, though nothing instantiates it: its
	/// scene's set loads, landing its schema in the by-location index.
	#[beet_core::test]
	async fn a_state_document_takes_a_schema_only_documents_fields() {
		let mut world = world();
		let root = spawn(&mut world, &[
			(
				"dynamic_view/TodoItem.bsx",
				r#"<StringField name="label"/><BoolField name="done"/>"#,
			),
			("main.bsx", "<main/>"),
		])
		.await;
		let todos = ValueSchema::List(ListSchema {
			item: Box::new(ValueSchema::document(fwd_path!(
				"dynamic_view/TodoItem.bsx"
			))),
			..default()
		});
		world.spawn((ChildOf(root), DocumentSchema::new(todos.clone())));
		settle(&mut world).await;
		settle(&mut world).await;
		let schemas = world.resource::<SchemaRegistry>().clone();
		let resolver = SchemaResolver::default().with_schemas(&schemas);
		todos
			.validate_in(
				resolver,
				&mut value!([{ "label": "buy milk", "done": false }]),
			)
			.await
			.is_empty()
			.xpect_true();
		// a row lacking a field reads its default, one of the wrong kind is
		// refused
		todos
			.validate_in(resolver, &mut value!([{ "label": "buy milk" }]))
			.await
			.is_empty()
			.xpect_true();
		todos
			.validate_in(
				resolver,
				&mut value!([{ "label": "buy milk", "done": "yes" }]),
			)
			.await
			.is_empty()
			.xpect_false();
	}

	/// A document nothing instantiates reads its own props' defaults, what it
	/// slots into another document included.
	#[beet_core::test]
	async fn an_unused_document_reads_its_defaults() {
		let mut world = world();
		let root = spawn(&mut world, &[
			("Card.bsx", CARD),
			(
				"main.bsx",
				r#"<main><StringField name="who" default="Ada"/><h1>{$prop:who}</h1><Instance document="./Card" props={title:$prop:who}><em>{$prop:who}</em></Instance></main>"#,
			),
		])
		.await;
		settle(&mut world).await;
		outline(&world, root).xpect_contains(
			"<h1>Ada</h1><section><h2>Ada</h2><em>Ada</em><footer>",
		);
	}

	/// A document nothing instantiates holds its props' defaults where a
	/// reader resolving them by path finds them, ie a drawing in the page,
	/// though no binding reads them.
	#[beet_core::test]
	async fn an_unused_documents_props_resolve_by_path() {
		let mut world = world();
		let root = spawn(&mut world, &[(
			"main.bsx",
			r#"<main><U8Field name="sides" default=5/><p>drawn</p></main>"#,
		)])
		.await;
		settle(&mut world).await;
		let paragraph = world
			.query_once::<(Entity, &Element)>()
			.into_iter()
			.find(|(_, element)| element.tag() == "p")
			.unwrap()
			.0;
		let holder = world.with_state::<RecordResolver, _>(|resolver| {
			resolver.entity(paragraph, &RecordPath::Props)
		});
		world
			.get::<Props>(holder)
			.map(|props| props.0.clone())
			.xpect_eq(Some(value!({ "sides": 5 })));
		let _ = root;
	}

	/// A snapshot holds what an activation built and nothing of the reference,
	/// its bindings still reading the instance they were built at.
	#[beet_core::test]
	async fn a_snapshot_holds_what_it_built() {
		let mut world = world();
		let root = spawn(&mut world, &[
			("Card.bsx", CARD),
			(
				"Pair.bsx",
				r#"<StringField name="name"/><Instance document="./Card" props={title:"card"}><em>{$prop:name}</em></Instance>"#,
			),
			(
				"main.bsx",
				r#"<main><Instance document="./Pair" props={name:"Ada"}/></main>"#,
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
			.xpect_contains(DefId::of::<Props>().as_str())
			.xpect_contains("\"h2\"")
			.xnot()
			.xpect_contains(DefId::of::<Instance>().as_str());

		let mut world = self::world();
		let body = DocParsers::of(&world).body(&saved).unwrap();
		let template = DynamicTemplate::reflect(&world, &body).unwrap();
		let root = world.spawn_template(template).unwrap().id();
		settle(&mut world).await;
		outline(&world, root).xpect_eq(expected);
		// the binding, not only the value it last read
		for mut props in world.query::<&mut Props>().iter_mut(&mut world) {
			let props = props.0.as_map_mut().unwrap();
			if props.contains("name") {
				props.insert("name", "Grace");
			}
		}
		world.update_local();
		outline(&world, root).xpect_contains("<em>Grace</em>");
	}

	/// An instance with nothing linked above it fails its root naming why.
	#[beet_core::test]
	async fn an_unlinked_instance_fails() {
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
