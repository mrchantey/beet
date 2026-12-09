//! [`Activation::reload`] and [`PersistOnReload`]: an instance stood up again on its
//! document's changed scene.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::ecs::template::Template;
use bevy::ecs::template::TemplateContext;

/// Carries a state document across its instance's reload: on the entity holding a
/// [`Document`], its value is collected by the entity's key before the clone
/// is despawned and set on the entity of the same key after the new one is
/// built, winning over a binding's `=init`. A key the new scene lacks drops
/// its value.
///
/// A state document a file backs needs no mark, since it reloads from its
/// file. A `bx:ref` names the entity it sits on, so it is the anchor that
/// keeps a key when the markup around it moves.
///
/// ```html
/// <div {(Document({draft: ""}), PersistOnReload)}>..</div>
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct PersistOnReload;

impl Activation {
	/// Stand the instance at `site` up again from `prefab`, the changed scene of
	/// the document it shows: what it built is despawned and `prefab` built
	/// under the same instance through the template lifecycle, so its slots
	/// take the authored content again and its [`Ready`] fires again, the
	/// state marked [`PersistOnReload`] carried across by key.
	///
	/// A reload replaces the instance's subtree and nothing else: anything the
	/// scene did outside it, a resource written, an entity spawned elsewhere,
	/// a task still running, stays until the process restarts, the clean
	/// slate. A builder staying inside its subtree is a contract for authors
	/// that nothing checks.
	///
	/// The entry reloads as any other, its root's components the launch's:
	/// a fresh root is stood up with those and the old one despawned, so its
	/// servers close and rebind. Answers where the instance now stands, the fresh
	/// root for an entry and `site` for any other.
	///
	/// ## Errors
	/// Errors when `site` records no activation, and when the new scene does
	/// not build.
	pub fn reload(
		world: &mut World,
		site: Entity,
		prefab: Arc<InstancePrefab>,
	) -> Result<Entity> {
		let Some(activation) = world.entity_mut(site).take::<Activation>()
		else {
			bevybail!("{site} records no activation to reload");
		};
		let persisted = Self::persisted(world, &activation);
		let site = match activation.root == site {
			true => Self::reload_entry(world, site, activation, prefab)?,
			false => Self::reload_use(world, site, activation, prefab)?,
		};
		Self::restore(world, site, persisted);
		site.xok()
	}

	/// Whether this activation shows `cid` already, so a change naming it
	/// asks nothing of it: how an instance the scene editor changed in place sits
	/// out the reload its own write signals.
	pub fn shows(&self, cid: &Cid) -> bool { &self.cid == cid }

	/// The value of every state document marked [`PersistOnReload`] the instance
	/// built, by its entity's key.
	fn persisted(
		world: &mut World,
		activation: &Activation,
	) -> Vec<(EntityKey, Value)> {
		world
			.entity_mut(activation.root)
			.iter_descendants_inclusive()
			.into_iter()
			.filter(|entity| {
				world.entity(*entity).contains::<PersistOnReload>()
			})
			.filter_map(|entity| {
				let document = world.get::<Document>(entity)?.0.clone();
				match activation.keys.get_file_key(entity) {
					Some(key) => (key.clone(), document).xsome(),
					None => {
						debug!(
							"`{}`: a persisted document {entity} its scene \
							 did not build is not carried",
							activation.path
						);
						None
					}
				}
			})
			.collect()
	}

	/// Set each persisted value on the entity of its key in the instance now at
	/// `site`.
	fn restore(
		world: &mut World,
		site: Entity,
		persisted: Vec<(EntityKey, Value)>,
	) {
		let Some(activation) = world.get::<Activation>(site) else {
			return;
		};
		let found = persisted
			.into_iter()
			.map(|(key, value)| (activation.keys.world(&key), key, value))
			.collect::<Vec<_>>();
		let path = activation.path.clone();
		for (entity, key, value) in found {
			match entity.and_then(|entity| world.get_entity_mut(entity).ok()) {
				Some(mut entity) => {
					entity.insert(Document(value));
				}
				None => debug!(
					"`{path}` no longer has `{key}`, so its persisted state \
					 is dropped"
				),
			}
		}
	}

	/// Despawn what an instance built and build `prefab` under the same instance,
	/// the content its slots took from the instance's author ([`Slotted`]) set
	/// aside first and given to the new slots.
	fn reload_use(
		world: &mut World,
		site: Entity,
		activation: Activation,
		prefab: Arc<InstancePrefab>,
	) -> Result<Entity> {
		let slots = world
			.entity_mut(activation.root)
			.iter_descendants_inclusive()
			.into_iter()
			.filter_map(|entity| {
				world
					.get::<Slotted>(entity)
					.filter(|slotted| slotted.scope == site)
					.map(|slotted| (entity, slotted.slot.clone()))
			})
			.collect::<Vec<_>>();
		for (child, _) in &slots {
			world.entity_mut(*child).remove::<(ChildOf, Slotted)>();
		}
		if let Ok(root) = world.get_entity_mut(activation.root) {
			root.despawn();
		}
		// a default the old scene filled is the new one's to fill
		if let Some(mut document) = world.get_mut::<Document>(site) {
			for path in &activation.defaulted {
				match path.split_last() {
					// an omitted root is omitted again
					None => document.0 = Value::Null,
					Some((FieldSegment::ObjectKey(key), parent)) => {
						if let Some(Value::Map(map)) =
							document.0.get_path_mut(parent)
						{
							map.remove(key);
						}
					}
					Some(_) => {}
				}
			}
		}
		world.entity_mut(site).insert_template(ReloadTemplate {
			prefab,
			instance: activation.instance,
			author: activation.author,
			slots,
		})?;
		site.xok()
	}

	/// Stand a fresh root up with the launch's components, moved off the old
	/// one so a component a world holds one of (a package store) is never on
	/// both, despawn the old one, and build the entry onto the fresh root.
	fn reload_entry(
		world: &mut World,
		root: Entity,
		activation: Activation,
		prefab: Arc<InstancePrefab>,
	) -> Result<Entity> {
		let fresh = world.spawn_empty().id();
		let launch = activation.launch;
		world
			.entity_mut(root)
			.clone_with_opt_in(fresh, move |builder| {
				builder.allow_by_ids(launch).move_components(true);
			});
		world.entity_mut(root).despawn();
		world
			.entity_mut(fresh)
			.insert_template(InstanceTemplate::entry(prefab))?;
		fresh.xok()
	}
}

/// An instance built again from its changed scene, its [`Instance`] as the
/// activation recorded it, then its slot content given back under the instance
/// site, where the build's slot resolution routes it as the first build did.
#[derive(Clone)]
struct ReloadTemplate {
	prefab: Arc<InstancePrefab>,
	instance: Instance,
	author: Option<Entity>,
	slots: Vec<(Entity, SlotChild)>,
}

subtree_template!(ReloadTemplate);

impl Template for ReloadTemplate {
	type Output = ();

	fn build_template(&self, cx: &mut TemplateContext) -> Result<()> {
		let site = cx.entity.id();
		cx.entity.world_scope(|world| {
			Activation::activate_with(
				world,
				site,
				&self.prefab,
				self.author,
				self.instance.clone(),
			)?;
			for (child, slot) in &self.slots {
				if let Ok(mut child) = world.get_entity_mut(*child) {
					child.insert((ChildOf(site), slot.clone()));
				}
			}
			Ok(())
		})
	}

	fn clone_template(&self) -> Self { self.clone() }
}
