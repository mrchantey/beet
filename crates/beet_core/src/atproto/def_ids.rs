//! [`DefIds`]: every stored type's def id and back, computed from its type
//! path by the rule `beet_core_shared`'s `def_name_ext` holds.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use bevy::platform::sync::RwLock;
use bevy::reflect::TypeRegistration;
use bevy::reflect::TypeRegistry;
use core::any::TypeId;

/// Every stored type's [`DefId`], the only identity anything stored or sent
/// carries, and the type each names.
///
/// A stored type is one a scene can hold, a registered component, resource
/// or template, or one deriving [`LexiconDef`]. Its def id is its
/// [`LexiconDef::DEF`] where it derives one, else computed from its
/// [`TypePath`]: its crate's lexicon, `#`, and its ident lower camel cased
/// with each type argument's name after it, the module path dropped, so a
/// type moving module renames nothing stored, and a name past 63 characters
/// shortened to its start and a digest (`def_name_ext::def_name`). A crate declaring an authority
/// in its manifest (`[package.metadata.beet] lexicon`) is named under it
/// once its [`CrateRegistration`] is in the world.
///
/// Two types naming one def id are a malformed registry, so the index
/// refuses to build, naming both. It builds when first read and again
/// whenever the registry has grown since, by a type or by a type's data (a
/// [`ReflectTemplate`] landing on a type registered without one makes it a
/// stored type), a clone sharing the build.
///
/// A package's own types have no rust type, a [`DynamicComponent`] naming each
/// by its def id and schema, so the index holds those beside it
/// ([`declared`](Self::declared)).
///
/// [`CorePlugin`] inserts it as a resource, and every [`CrateRegistration`]
/// spawned into the world enters its authority, so code with a world reads
/// that one rather than building its own.
///
/// ```
/// # use beet_core::prelude::*;
/// let mut app = App::new();
/// app.register_type::<Provenance>();
/// let registry = app.world().resource::<AppTypeRegistry>().read();
/// let def_ids = DefIds::default();
/// def_ids
/// 	.of(&registry, core::any::TypeId::of::<Provenance>())
/// 	.unwrap()
/// 	.xpect_eq(Provenance::DEF);
/// ```
#[derive(Default, Clone, Resource)]
pub struct DefIds {
	/// The lexicon each crate declares, by crate name.
	authorities: HashMap<SmolStr, SmolStr>,
	/// The schema of each type declared by data, by def id.
	declared: BTreeMap<DefId, ValueSchema>,
	index: Arc<RwLock<DefIdIndex>>,
}

/// The index as last built, and the registry it was built over.
#[derive(Default, Clone)]
struct DefIdIndex {
	/// How many types were registered.
	types: usize,
	/// Every registered type and every type data registered, counted.
	registered: usize,
	by_type: HashMap<TypeId, DefId>,
	by_def: HashMap<DefId, TypeId>,
}

impl DefIds {
	/// The index naming the types of `crate_name` under `lexicon`, as its
	/// manifest declares.
	pub fn with_authority(
		mut self,
		crate_name: impl Into<SmolStr>,
		lexicon: impl Into<SmolStr>,
	) -> Self {
		self.authorities.insert(crate_name.into(), lexicon.into());
		self
	}

	/// Name the types of `crate_name` under `lexicon` from now on, the index
	/// rebuilt on its next read, a clone taken before keeping its own.
	pub fn insert_authority(
		&mut self,
		crate_name: impl Into<SmolStr>,
		lexicon: impl Into<SmolStr>,
	) -> &mut Self {
		self.authorities.insert(crate_name.into(), lexicon.into());
		self.index = default();
		self
	}

	/// Declare `def` a type `schema` describes, with no rust type of its own,
	/// replacing what it was declared as.
	pub fn declare(&mut self, def: DefId, schema: ValueSchema) -> &mut Self {
		self.declared.insert(def, schema);
		self
	}

	/// This index with `declared` its only declared types, ie a package's own
	/// where the world has declared another's.
	pub fn with_declared(
		mut self,
		declared: impl IntoIterator<Item = (DefId, ValueSchema)>,
	) -> Self {
		self.declared = declared.into_iter().collect();
		self
	}

	/// Every type declared by its schema alone.
	pub fn declared(&self) -> &BTreeMap<DefId, ValueSchema> { &self.declared }

	/// The declared type `name` names: its def id, or its def's name spelled
	/// as a type, `Approach` for `com.example.crm#approach`. `None` where no
	/// declared type is named so, or several are.
	pub fn declared_named(&self, name: &str) -> Option<(&DefId, &ValueSchema)> {
		if let Ok(def) = DefId::parse(name) {
			return self.declared.get_key_value(&def);
		}
		let mut named = self
			.declared
			.iter()
			.filter(|(def, _)| def.type_name() == name);
		named.next().filter(|_| named.next().is_none())
	}

	/// Enter the authority a [`CrateRegistration`] declares into the world's
	/// [`DefIds`], so its types are named under it once it is spawned: the
	/// registration's insert hook.
	pub(crate) fn on_registration(mut world: DeferredWorld, cx: HookContext) {
		let Some((crate_name, lexicon)) = world
			.get::<CrateRegistration>(cx.entity)
			.and_then(|registration| {
				registration.lexicon().map(|lexicon| {
					(
						SmolStr::new(registration.crate_name()),
						SmolStr::new(lexicon),
					)
				})
			})
		else {
			return;
		};
		if let Some(mut def_ids) = world.get_resource_mut::<DefIds>() {
			def_ids.insert_authority(crate_name, lexicon);
		}
	}

	/// The index of `world`, its authorities read from every
	/// [`CrateRegistration`] declaring one.
	pub fn of_world(world: &mut World) -> Self {
		let mut def_ids = Self::default();
		let mut query = world.query::<&CrateRegistration>();
		for registration in query.iter(world) {
			if let Some(lexicon) = registration.lexicon() {
				def_ids =
					def_ids.with_authority(registration.crate_name(), lexicon);
			}
		}
		def_ids
	}

	/// The def id of the registered type `type_id`.
	///
	/// # Errors
	/// Errors when the type is not stored or names no def id, and when the
	/// registry is malformed, two types naming one def id.
	pub fn of(
		&self,
		registry: &TypeRegistry,
		type_id: TypeId,
	) -> Result<DefId> {
		self.lookup(registry, |index| index.by_type.get(&type_id).cloned())?
			.ok_or_else(|| {
				let name = registry
					.get(type_id)
					.map(|registration| registration.type_info().type_path())
					.unwrap_or("an unregistered type");
				bevyhow!("`{name}` is no stored type, so it names no def id")
			})
	}

	/// The def id of the registered type `type_id`, `None` when it is no
	/// stored type, ie a reflected value a scene never holds as a component.
	///
	/// # Errors
	/// Errors when the registry is malformed, two types naming one def id.
	pub fn try_of(
		&self,
		registry: &TypeRegistry,
		type_id: TypeId,
	) -> Result<Option<DefId>> {
		self.lookup(registry, |index| index.by_type.get(&type_id).cloned())
	}

	/// The registration of the type `def` names, `None` when no stored type
	/// names it.
	///
	/// # Errors
	/// Errors when the registry is malformed, two types naming one def id.
	pub fn registration<'a>(
		&self,
		registry: &'a TypeRegistry,
		def: &DefId,
	) -> Result<Option<&'a TypeRegistration>> {
		self.lookup(registry, |index| index.by_def.get(def).copied())?
			.and_then(|type_id| registry.get(type_id))
			.xok()
	}

	/// The registration of any registered type `def` names, stored or not, ie
	/// a field's type a schema names, found by one walk of `registry`, a
	/// stored type winning over one that is not.
	///
	/// # Errors
	/// Errors when several stored types, or several types none of them
	/// stored, compute to `def`.
	pub fn find<'a>(
		&self,
		registry: &'a TypeRegistry,
		def: &DefId,
	) -> Result<Option<&'a TypeRegistration>> {
		// a type no def id names is never the one asked for
		let found = registry
			.iter()
			.filter(|registration| {
				self.def_of(registration).ok().flatten().as_ref() == Some(def)
			})
			.collect::<Vec<_>>();
		let stored = found
			.iter()
			.copied()
			.filter(|registration| Self::is_stored(registration))
			.collect::<Vec<_>>();
		match (stored.as_slice(), found.as_slice()) {
			([one], _) | ([], [one]) => Some(*one).xok(),
			([], []) => None.xok(),
			([first, second, ..], _) | ([], [first, second, ..]) => bevybail!(
				"`{}` and `{}` both name the def id `{def}`",
				first.type_info().type_path(),
				second.type_info().type_path()
			),
		}
	}

	/// The registration a scene body's `key` names: a def id through the
	/// index, else a name as authored, which a binary lacking the type held
	/// ([`Unregistered`]), by its short type path. `None` when nothing
	/// registered is named.
	///
	/// # Errors
	/// Errors when the registry is malformed, two types naming one def id.
	pub fn resolve_key<'a>(
		&self,
		registry: &'a TypeRegistry,
		key: &str,
	) -> Result<Option<&'a TypeRegistration>> {
		// a compile resolves each key of each document, nearly all of them
		// stored types' as the index holds them, so with nothing to parse
		if let Some(type_id) =
			self.indexed(registry, |index| index.by_def.get(key).copied())
		{
			return registry.get(type_id).xok();
		}
		match DefId::parse(key) {
			Ok(def) => self.registration(registry, &def),
			Err(_) => {
				reflect_ext::carried_registration_by_name(registry, key).xok()
			}
		}
	}

	/// The key `registration` is written under in a scene body, its def id.
	///
	/// # Errors
	/// As [`of`](Self::of).
	pub fn key(
		&self,
		registry: &TypeRegistry,
		registration: &TypeRegistration,
	) -> Result<SmolStr> {
		self.of(registry, registration.type_id())?
			.as_str()
			.xmap(SmolStr::new)
			.xok()
	}

	/// Every stored type's def id, sorted.
	///
	/// # Errors
	/// Errors when the registry is malformed, two types naming one def id.
	pub fn all(&self, registry: &TypeRegistry) -> Result<Vec<DefId>> {
		let mut defs = self.read(registry, |index| {
			index.by_def.keys().cloned().collect::<Vec<_>>()
		})?;
		defs.sort();
		defs.xok()
	}

	/// What `func` finds in the index, built over `registry` first if a type
	/// was registered since.
	///
	/// A type gaining the data that makes it stored only adds an answer, so
	/// what is found stands, and only finding nothing asks whether any did
	/// ([`read`](Self::read)). That walks the whole registry, where a compile
	/// looks up each component of every document.
	fn lookup<O>(
		&self,
		registry: &TypeRegistry,
		func: impl Fn(&DefIdIndex) -> Option<O>,
	) -> Result<Option<O>> {
		match self.indexed(registry, &func) {
			Some(found) => Some(found).xok(),
			None => self.read(registry, func),
		}
	}

	/// What `func` finds in the index as it was last built, `None` where a
	/// type was registered since.
	fn indexed<O>(
		&self,
		registry: &TypeRegistry,
		func: impl Fn(&DefIdIndex) -> Option<O>,
	) -> Option<O> {
		let index = self.index.read().unwrap_or_else(|err| err.into_inner());
		(index.types == Self::types(registry))
			.then(|| func(&index))
			.flatten()
	}

	/// Read the index, built over `registry` first if it has grown since.
	fn read<O>(
		&self,
		registry: &TypeRegistry,
		func: impl FnOnce(&DefIdIndex) -> O,
	) -> Result<O> {
		let registered = Self::size(registry);
		{
			let index =
				self.index.read().unwrap_or_else(|err| err.into_inner());
			if index.registered == registered {
				return func(&index).xok();
			}
		}
		let built = self.build(registry, registered)?;
		let out = func(&built);
		*self.index.write().unwrap_or_else(|err| err.into_inner()) = built;
		out.xok()
	}

	/// The index over every stored type of `registry`, refusing two naming
	/// one def id.
	fn build(
		&self,
		registry: &TypeRegistry,
		registered: usize,
	) -> Result<DefIdIndex> {
		let mut index = DefIdIndex {
			types: Self::types(registry),
			registered,
			..default()
		};
		for registration in registry
			.iter()
			.filter(|registration| Self::is_stored(registration))
		{
			let Some(def) = self.def_of(registration)? else {
				continue;
			};
			let type_id = registration.type_id();
			if let Some(other) = index.by_def.insert(def.clone(), type_id) {
				let name = |type_id: TypeId| {
					registry
						.get(type_id)
						.map(|registration| {
							registration.type_info().type_path()
						})
						.unwrap_or_default()
				};
				bevybail!(
					"`{}` and `{}` both name the def id `{def}`, a malformed \
					 registry: rename one, or name it with \
					 `#[lexicon_def(def = \"..\")]`",
					name(other),
					name(type_id)
				);
			}
			index.by_type.insert(type_id, def);
		}
		index.xok()
	}

	/// How many types `registry` holds, read off its map rather than counted.
	fn types(registry: &TypeRegistry) -> usize { registry.iter().size_hint().0 }

	/// How much `registry` holds, every type and every type data, so a type
	/// gaining the data that makes it stored grows it.
	fn size(registry: &TypeRegistry) -> usize {
		registry
			.iter()
			.map(|registration| 1 + registration.len())
			.sum()
	}

	/// Whether a scene can hold the type, so it is named by def id: a
	/// type registered without component, resource, template or lexicon
	/// data (ie auto-registered as plain reflect) is not.
	fn is_stored(registration: &TypeRegistration) -> bool {
		registration.data::<ReflectComponent>().is_some()
			|| registration.data::<ReflectResource>().is_some()
			|| registration.data::<ReflectTemplate>().is_some()
			|| registration.data::<ReflectLexiconDef>().is_some()
	}

	/// The def id of `registration`: its [`LexiconDef::DEF`] where it
	/// derives one, else computed, `None` for a type whose path names no
	/// crate and is no primitive (an array, a tuple).
	///
	/// # Errors
	/// Errors when the computed text is no def id.
	pub fn def_of(
		&self,
		registration: &TypeRegistration,
	) -> Result<Option<DefId>> {
		if let Some(def) = registration.data::<ReflectLexiconDef>() {
			return Some(def.def().clone()).xok();
		}
		let table = registration.type_info().type_path_table();
		let authority = table
			.crate_name()
			.and_then(|crate_name| self.authorities.get(crate_name))
			.map(SmolStr::as_str);
		DefId::computed(table, authority)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use core::any::TypeId;

	#[derive(Component, Reflect)]
	#[reflect(Component)]
	struct GroupSteerer;

	#[derive(Component, Reflect)]
	#[reflect(Component)]
	struct Align<M: 'static + Send + Sync + TypePath> {
		#[reflect(ignore)]
		marker: core::marker::PhantomData<M>,
	}

	mod elsewhere {
		use crate::prelude::*;

		#[derive(Component, Reflect)]
		#[reflect(Component)]
		pub struct GroupSteerer;
	}

	fn registry(
		func: impl FnOnce(&mut TypeRegistry),
	) -> bevy::reflect::TypeRegistry {
		let mut registry = TypeRegistry::default();
		func(&mut registry);
		registry
	}

	use bevy::reflect::TypeRegistry;

	#[crate::test]
	fn names_by_crate_and_ident() {
		let registry = registry(|registry| {
			registry.register::<GroupSteerer>();
		});
		DefIds::default()
			.of(&registry, TypeId::of::<GroupSteerer>())
			.unwrap()
			.as_str()
			.xpect_eq("org.beet.core#groupSteerer");
	}

	#[crate::test]
	fn names_generic_arguments() {
		let registry = registry(|registry| {
			registry.register::<Align<GroupSteerer>>();
		});
		DefIds::default()
			.of(&registry, TypeId::of::<Align<GroupSteerer>>())
			.unwrap()
			.as_str()
			.xpect_eq("org.beet.core#alignGroupSteerer");
	}

	#[crate::test]
	fn names_a_primitive_as_cores() {
		DefId::of::<u64>()
			.as_str()
			.xpect_eq("org.beet.vnd.core#u64");
		DefId::of::<()>()
			.as_str()
			.xpect_eq("org.beet.vnd.core#unit");
	}

	#[crate::test]
	fn prefers_a_declared_authority() {
		let registry = registry(|registry| {
			registry.register::<GroupSteerer>();
		});
		DefIds::default()
			.with_authority("beet_core", "com.example.plugin")
			.of(&registry, TypeId::of::<GroupSteerer>())
			.unwrap()
			.as_str()
			.xpect_eq("com.example.plugin#groupSteerer");
	}

	/// A registration spawned into a world enters its authority into the
	/// world's index, renaming a type it has already named.
	#[crate::test]
	fn a_registration_declares_its_authority() {
		let mut world = CorePlugin::world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<GroupSteerer>();
		let def_of = |world: &World| {
			world
				.resource::<DefIds>()
				.of(
					&world.resource::<AppTypeRegistry>().read(),
					TypeId::of::<GroupSteerer>(),
				)
				.unwrap()
		};
		def_of(&world)
			.as_str()
			.xpect_eq("org.beet.core#groupSteerer");
		world.spawn(
			CrateRegistration::new(
				"beet_core",
				Version::parse("0.0.1").unwrap(),
			)
			.with_lexicon(Some("com.example.plugin")),
		);
		def_of(&world)
			.as_str()
			.xpect_eq("com.example.plugin#groupSteerer");
	}

	/// A type registered after the index was read is found, and one named as
	/// another refused, though what is asked for was there before.
	#[crate::test]
	fn a_later_type_is_read() {
		let mut registry = registry(|registry| {
			registry.register::<GroupSteerer>();
		});
		let def_ids = DefIds::default();
		let of = |registry: &TypeRegistry| {
			def_ids.of(registry, TypeId::of::<GroupSteerer>())
		};
		of(&registry).unwrap();
		registry.register::<Align<GroupSteerer>>();
		def_ids
			.of(&registry, TypeId::of::<Align<GroupSteerer>>())
			.unwrap();
		of(&registry).unwrap();
		registry.register::<elsewhere::GroupSteerer>();
		of(&registry).unwrap_err();
	}

	#[crate::test]
	fn refuses_two_types_on_one_name() {
		let registry = registry(|registry| {
			registry.register::<GroupSteerer>();
			registry.register::<elsewhere::GroupSteerer>();
		});
		DefIds::default()
			.of(&registry, TypeId::of::<GroupSteerer>())
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"both name the def id `org.beet.core#groupSteerer`",
			);
	}

	/// Every type this crate's plugins register is named by a def id of its
	/// own.
	#[crate::test]
	fn names_every_stored_type_apart() {
		test_ext::def_ids_apart((
			CorePlugin,
			AsyncPlugin,
			TemplatePlugin,
			RecordPlugin,
			CrateCheckPlugin,
		))
		.unwrap();
	}

	/// A type becoming stored after the index was built, its type data
	/// landing on a registration that had none, is named on the next read
	/// (regression: a template's `ReflectTemplate` registered late was no
	/// stored type).
	#[crate::test]
	fn names_a_type_stored_late() {
		#[derive(Component, Reflect)]
		struct Late;
		let mut registry = registry(|registry| {
			registry.register::<Late>();
		});
		let def_ids = DefIds::default();
		def_ids.of(&registry, TypeId::of::<Late>()).unwrap_err();
		registry.register_type_data::<Late, ReflectComponent>();
		def_ids
			.of(&registry, TypeId::of::<Late>())
			.unwrap()
			.xpect_eq(def_id!("org.beet.core#late"));
	}

	#[crate::test]
	fn reads_back_by_def() {
		let registry = registry(|registry| {
			registry.register::<GroupSteerer>();
		});
		DefIds::default()
			.registration(&registry, &def_id!("org.beet.core#groupSteerer"))
			.unwrap()
			.unwrap()
			.type_id()
			.xpect_eq(TypeId::of::<GroupSteerer>());
	}

	/// A key is read as the index holds it and as a person may spell it.
	#[crate::test]
	fn resolves_a_key_as_written() {
		#[derive(Component, Reflect, LexiconDef)]
		#[reflect(Component, LexiconDef)]
		#[lexicon_def(def = "org.beetmania.farm")]
		struct Farm;
		let registry = registry(|registry| {
			registry.register::<Farm>();
			registry.register::<GroupSteerer>();
		});
		let def_ids = DefIds::default();
		for (key, type_id) in [
			("org.beetmania.farm", TypeId::of::<Farm>()),
			("org.beetmania.farm#main", TypeId::of::<Farm>()),
			("Farm", TypeId::of::<Farm>()),
			("org.beet.core#groupSteerer", TypeId::of::<GroupSteerer>()),
		] {
			def_ids
				.resolve_key(&registry, key)
				.unwrap()
				.unwrap()
				.type_id()
				.xpect_eq(type_id);
		}
		def_ids
			.resolve_key(&registry, "org.beetmania.barn")
			.unwrap()
			.is_none()
			.xpect_true();
	}

	/// A declared type is named by its def id or as a type, and by nothing
	/// where two are named alike.
	#[crate::test]
	fn names_a_declared_type() {
		let harvest = def_id!("org.beetmania.farm#harvest");
		let mut def_ids = DefIds::default();
		def_ids.declare(harvest.clone(), ValueSchema::default());
		let named = |def_ids: &DefIds, name: &str| {
			def_ids.declared_named(name).map(|(def, _)| def.clone())
		};
		named(&def_ids, "Harvest").xpect_eq(Some(harvest.clone()));
		named(&def_ids, harvest.as_str()).xpect_eq(Some(harvest.clone()));
		named(&def_ids, "harvest").xpect_none();
		def_ids.declare(
			def_id!("org.beetmania.barn#harvest"),
			ValueSchema::default(),
		);
		named(&def_ids, "Harvest").xpect_none();
		named(&def_ids, harvest.as_str()).xpect_eq(Some(harvest));
	}
}
