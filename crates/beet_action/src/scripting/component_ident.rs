//! Resolving a component identifier, as written in a scene or a script, to a
//! live component.
use beet_core::prelude::*;
use bevy::ecs::component::ComponentId;
use bevy::reflect::TypeRegistry;
use core::any::TypeId;

/// A component identifier resolved against a [`World`].
///
/// One identifier space covers both kinds of component, each named by its
/// [`DefId`]: a registered rust type by the def id [`DefIds`] gives it (and,
/// as authoring sugar, its short type path), a runtime-minted one by the def
/// id its [`DynamicComponent`] declaration gave it. Everything downstream,
/// the reads, the writes and the config checks, addresses components through
/// this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentIdent {
	/// The identifier as it appears on the wire, the component's def id.
	pub name: DefId,
	/// A registered component's short type path, which a [`ScriptConfig`]
	/// also matches, `None` for a dynamic component.
	pub short: Option<SmolStr>,
	/// The live component.
	pub id: ComponentId,
	/// The reflected type, absent for a dynamic component, which has none.
	pub type_id: Option<TypeId>,
}

impl ComponentIdent {
	/// Resolve `ident`, a def id or a short type path, against the world's
	/// dynamic vocabulary, then its type registry.
	///
	/// A registered component is registered with the world on demand, so an
	/// identifier resolves whether or not any entity carries it yet.
	///
	/// # Errors
	/// Errors naming the identifier, and any near misses, when nothing matches.
	pub fn resolve(world: &mut World, ident: &str) -> Result<Self> {
		if let Some(id) = DynamicComponents::get(world, ident) {
			return Self {
				name: DefId::parse(ident)?,
				short: None,
				id,
				type_id: None,
			}
			.xok();
		}
		// the registry lock is released before the world is borrowed mutably to
		// register the component, so the two never overlap.
		let registry = world.resource::<AppTypeRegistry>().clone();
		let def_ids = world.get_resource_or_init::<DefIds>().clone();
		let resolved = {
			let registry = registry.read();
			let registration = match DefId::parse(ident) {
				Ok(def) => def_ids.registration(&registry, &def)?,
				Err(_) => {
					reflect_ext::carried_registration_by_name(&registry, ident)
				}
			};
			match registration {
				Some(registration) => Some((
					def_ids.of(&registry, registration.type_id())?,
					SmolStr::from(
						registration.type_info().type_path_table().short_path(),
					),
					registration.type_id(),
					registration
						.data::<ReflectComponent>()
						.cloned()
						.ok_or_else(|| {
							bevyhow!(
								"`{ident}` is a registered type but not a component: \
it is missing `#[reflect(Component)]`"
							)
						})?,
				)),
				None => None,
			}
		};
		let Some((name, short, type_id, reflect_component)) = resolved else {
			return Err(Self::unknown(&registry.read(), &def_ids, ident));
		};
		Self {
			name,
			short: Some(short),
			id: reflect_component.register_component(world),
			type_id: Some(type_id),
		}
		.xok()
	}

	/// Every name this identifier answers to, its def id then its short type
	/// path, so a [`ScriptConfig`] tests the component and never its
	/// spelling.
	pub fn names(&self) -> impl Clone + Iterator<Item = &str> {
		[Some(self.name.as_str()), self.short.as_deref()]
			.into_iter()
			.flatten()
	}

	/// The [`Record`] identifier, which the `get_field`/`set_field` helpers'
	/// reach is checked against: reading or writing a record's field is
	/// reading or writing the record that holds it, so a config narrowing
	/// components narrows the helpers with it.
	#[cfg(feature = "serde")]
	pub fn record(world: &mut World) -> Result<Self> {
		let short = <Record as bevy::reflect::TypePath>::short_type_path();
		Self::resolve(world, short)
	}

	/// Whether this identifier names a runtime-minted component rather than a
	/// registered rust type.
	pub fn is_dynamic(&self) -> bool { self.type_id.is_none() }

	/// The error for an identifier nothing matched, naming the near misses.
	fn unknown(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		ident: &str,
	) -> BevyError {
		let lower = ident.to_lowercase();
		let near = def_ids
			.all(registry)
			.unwrap_or_default()
			.into_iter()
			.filter(|def| {
				let name = def.name().to_lowercase();
				def.as_str().to_lowercase().contains(&lower)
					|| lower.contains(&name)
			})
			.take(4)
			.map(|def| def.as_str().to_string())
			.collect::<Vec<_>>();
		match near.is_empty() {
			true => bevyhow!(
				"unknown component `{ident}`. Registered components are named by \
def id; a runtime component must be declared first, ie \
`<DynamicComponent name=\"com.example.game#health\"/>`"
			),
			false => bevyhow!(
				"unknown component `{ident}`. Did you mean one of {near:?}?"
			),
		}
	}
}

#[cfg(all(test, feature = "scripting"))]
mod test {
	use crate::prelude::*;
	use crate::scripting::dynamic::test_ext::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	fn resolves_a_short_path() {
		let mut world = test_world();
		ComponentIdent::resolve(&mut world, "Name")
			.unwrap()
			.name
			.xpect_eq(def_id!("org.beet.vnd.bevyecs#name"));
	}

	#[beet_core::test]
	fn resolves_a_def_id() {
		let mut world = test_world();
		ComponentIdent::resolve(&mut world, "org.beet.vnd.bevyecs#name")
			.unwrap()
			.is_dynamic()
			.xpect_false();
	}

	#[beet_core::test]
	fn resolves_a_dynamic_component() {
		let mut world = test_world();
		DynamicComponents::register(
			&mut world,
			"com.example.guestbook#flagged",
			ValueSchema::Any,
		)
		.unwrap();
		ComponentIdent::resolve(&mut world, "com.example.guestbook#flagged")
			.unwrap()
			.is_dynamic()
			.xpect_true();
	}

	#[beet_core::test]
	fn an_unknown_identifier_names_itself() {
		let mut world = test_world();
		ComponentIdent::resolve(&mut world, "Nonesuch")
			.unwrap_err()
			.to_string()
			.xpect_contains("unknown component `Nonesuch`");
	}

	#[beet_core::test]
	fn a_near_miss_is_suggested() {
		let mut world = test_world();
		ComponentIdent::resolve(&mut world, "Nam")
			.unwrap_err()
			.to_string()
			.xpect_contains("Did you mean");
	}
}
