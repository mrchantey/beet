//! [`RuntimeKey`]: the declaration a package's runtimes prove themselves to
//! each other by.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// A package's runtime key, the glossary's word: what its own runtimes (a
/// box, its Worker, the deployer publishing to them) prove a request came
/// from one of them with, so a mount the package keeps to itself refuses
/// what none of them signed. Declared once under the package's `<Stack>`,
/// outside every `bx:cfg`, and resolved by every consumer of the package
/// ([`resolve`](Self::resolve)) as its package tables are:
///
/// ```html
/// <RuntimeKey/>
/// ```
///
/// Its [`RuntimeKeyring`] lands on the declaration by where the runtime
/// runs: locally the launch's environment record [`env`](Self::env), else a
/// ring minted into the process environment, so a local launch needs no
/// setup; under remote access the stack's secret store by
/// [`label`](Self::label), which `beet_infra` lands; in a Worker its secret
/// binding named [`env`](Self::env), through `WorkerSecretStore`; in a
/// browser none, since a page's runtime is a visitor's. The rules are `beet_core`'s
/// `secrets` module docs, "Runtime keys".
#[derive(Debug, Clone, PartialEq, Eq, Get, SetWith, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = RuntimeKey::on_insert)]
pub struct RuntimeKey {
	/// The key's label in its stack's secret store.
	#[set_with(into)]
	label: SmolStr,
	/// The launch's environment record, or a Worker's secret binding,
	/// holding the ring.
	#[set_with(into)]
	env: SmolStr,
}

impl Default for RuntimeKey {
	fn default() -> Self {
		Self {
			label: Self::LABEL.into(),
			env: Self::ENV.into(),
		}
	}
}

impl RuntimeKey {
	/// The default [`label`](Self::label).
	pub const LABEL: &'static str = "runtime-key";
	/// The default [`env`](Self::env).
	pub const ENV: &'static str = "BEET_RUNTIME_KEY";

	/// The keyring `entity` signs and verifies with: the declaration its
	/// [`RuntimeKeyRef`] names, else the one its package declares, waiting
	/// out a declaration whose keyring is still landing.
	///
	/// ## Errors
	/// Errors as [`RuntimeKeyQuery::get`] refuses, once the wait is over.
	pub async fn resolve(entity: &AsyncEntity) -> Result<RuntimeKeyring> {
		let mut backoff = Backoff::default().with_max_attempts(5).stream();
		while backoff.next().await.is_some() {
			if let Some(keyring) = entity
				.with_state::<RuntimeKeyQuery, _>(|entity, query| {
					query.find(entity)
				})
				.await??
			{
				return Ok(keyring);
			}
		}
		entity
			.with_state::<RuntimeKeyQuery, _>(|entity, query| query.get(entity))
			.await?
	}

	/// The keyring this declaration lands where the process runs, `None`
	/// where another crate lands it (a stack's store, under remote access).
	fn landing(&self) -> Option<RuntimeKeyring> {
		cfg_if! {
			if #[cfg(all(target_arch = "wasm32", feature = "cloudflare"))] {
				RuntimeKeyring::stored(
					self.label.clone(),
					StoredSecret::new(
						SecretStore::new(WorkerSecretStore),
						SecretRef::new(self.env.clone()),
					),
				)
				.xsome()
			} else {
				#[cfg(target_arch = "wasm32")]
				if js_runtime::environment().is_visitor() {
					return RuntimeKeyring::refusing(
						self.label.clone(),
						"a page's runtime is a visitor's, never the package's",
					)
					.xsome();
				}
				match BootstrapConfig::get().service_access {
					ServiceAccess::Local => {
						RuntimeKeyring::local(self.label.clone(), &self.env).xsome()
					}
					ServiceAccess::Remote => None,
				}
			}
		}
	}

	/// Land the keyring where the process runs.
	fn on_insert(mut world: DeferredWorld, cx: HookContext) {
		if let Some(keyring) = world
			.entity(cx.entity)
			.get::<Self>()
			.and_then(Self::landing)
		{
			world.commands().entity(cx.entity).try_insert(keyring);
		}
	}
}

/// The [`RuntimeKey`] a consumer signs or verifies with, when it is not its
/// package's one: the source half of the [`RuntimeKeyConsumers`]
/// relationship, on the consumer, authored `{RuntimeKeyRef($entity:key)}` beside a
/// `<RuntimeKey bx:ref="key" label=".."/>`. A narrower trust is a second
/// declaration named this way.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Component)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = RuntimeKeyConsumers)]
pub struct RuntimeKeyRef(#[entities] pub Entity);

/// Every consumer naming a declaration: the target half of the
/// [`RuntimeKeyRef`] relationship.
#[derive(Debug, Default, Reflect, Component)]
#[reflect(Component)]
#[relationship_target(relationship = RuntimeKeyRef)]
pub struct RuntimeKeyConsumers(Vec<Entity>);

/// Resolves the [`RuntimeKeyring`] an entity signs and verifies with: the
/// declaration its [`RuntimeKeyRef`] names, else the one [`RuntimeKey`] of
/// the runtime's own package it belongs to ([`OwnPackageQuery`]).
#[derive(SystemParam)]
pub struct RuntimeKeyQuery<'w, 's> {
	package: OwnPackageQuery<'w, 's>,
	refs: Query<'w, 's, &'static RuntimeKeyRef>,
	keys: Query<
		'w,
		's,
		(Entity, &'static RuntimeKey, Option<&'static RuntimeKeyring>),
	>,
}

impl RuntimeKeyQuery<'_, '_> {
	/// The keyring of `asker`, `None` while its declaration's keyring has
	/// yet to land.
	///
	/// ## Errors
	/// Errors when the relation names no declaration, or when `asker`
	/// belongs to no package of the runtime's, or to one declaring no key or
	/// several.
	pub fn find(&self, asker: Entity) -> Result<Option<RuntimeKeyring>> {
		if let Ok(named) = self.refs.get(asker) {
			return match self.keys.get(named.0) {
				Ok((_, _, keyring)) => keyring.cloned().xok(),
				Err(_) => bevybail!(
					"{asker}'s `RuntimeKeyRef` names {}, which declares no \
					 `<RuntimeKey/>`",
					named.0
				),
			};
		}
		let root = self.package.root(asker)?;
		let declared = self
			.keys
			.iter()
			.filter(|(entity, ..)| self.package.is_in(*entity, root))
			.collect::<Vec<_>>();
		match declared.as_slice() {
			[(_, _, keyring)] => keyring.cloned().xok(),
			[] => bevybail!(
				"{asker} needs its package's runtime key and its package \
				 declares none: declare `<RuntimeKey/>` under the package's \
				 `<Stack>`"
			),
			many => bevybail!(
				"{asker}'s package declares {} runtime keys ({}): name one by \
				 relation, `{{RuntimeKeyRef($entity:key)}}`",
				many.len(),
				many.iter()
					.map(|(entity, key, _)| format!(
						"`{}` at {entity}",
						key.label
					))
					.collect::<Vec<_>>()
					.join(", ")
			),
		}
	}

	/// The keyring of `asker`.
	///
	/// ## Errors
	/// Errors as [`find`](Self::find) does, and when the declaration's
	/// keyring never landed, as under remote access without the stack's
	/// store.
	pub fn get(&self, asker: Entity) -> Result<RuntimeKeyring> {
		if let Some(keyring) = self.find(asker)? {
			return keyring.xok();
		}
		bevybail!(
			"the runtime key {asker} needs never landed: a launch under remote \
			 access reads it from its stack's secret store, which the stack \
			 lands when it declares `<RuntimeKey/>` and deploys it with \
			 `<EnsureRuntimeKey/>`"
		)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A world whose driver package is rooted at the answered entity.
	fn driver(world: &mut World) -> Entity {
		world.spawn(PackageStore::root(BlobStore::temp())).id()
	}

	fn resolve(world: &mut World, asker: Entity) -> Result<RuntimeKeyring> {
		world.with_state::<RuntimeKeyQuery, _>(|query| query.get(asker))
	}

	/// A consumer finds its package's one declaration, under a sibling
	/// subtree, and a local launch lands its keyring there.
	#[beet_core::test]
	fn resolves_the_package_key() {
		let mut world = StorePlugin.into_world();
		let root = driver(&mut world);
		let stack = world.spawn(ChildOf(root)).id();
		world.spawn((ChildOf(stack), RuntimeKey::default()));
		let router = world.spawn(ChildOf(root)).id();
		let mount = world.spawn(ChildOf(router)).id();
		world.flush();
		resolve(&mut world, mount)
			.unwrap()
			.label()
			.xpect_eq(RuntimeKey::LABEL);
	}

	/// None declared names the declaration to add, two name both, and a
	/// relation picks one.
	#[beet_core::test]
	fn refusals_name_the_fix() {
		let mut world = StorePlugin.into_world();
		let root = driver(&mut world);
		let asker = world.spawn(ChildOf(root)).id();
		resolve(&mut world, asker)
			.unwrap_err()
			.to_string()
			.xpect_contains("declare `<RuntimeKey/>`");
		world.spawn((ChildOf(root), RuntimeKey::default()));
		let named = world
			.spawn((ChildOf(root), RuntimeKey::default().with_label("narrow")))
			.id();
		world.flush();
		resolve(&mut world, asker)
			.unwrap_err()
			.to_string()
			.xpect_contains("`runtime-key`")
			.xpect_contains("`narrow`")
			.xpect_contains("RuntimeKeyRef");
		world.entity_mut(asker).insert(RuntimeKeyRef(named));
		resolve(&mut world, asker)
			.unwrap()
			.label()
			.xpect_eq("narrow");
	}

	/// A package loaded beside the runtime's never lends it a key.
	#[beet_core::test]
	fn refuses_another_package() {
		let mut world = StorePlugin.into_world();
		driver(&mut world);
		let foreign = world.spawn(PackageFiles::new(BlobStore::temp())).id();
		world.spawn((ChildOf(foreign), RuntimeKey::default()));
		let asker = world.spawn(ChildOf(foreign)).id();
		world.flush();
		resolve(&mut world, asker)
			.unwrap_err()
			.to_string()
			.xpect_contains("not the one this runtime runs");
	}
}
