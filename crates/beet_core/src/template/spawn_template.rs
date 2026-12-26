//! The instantiation entrypoints and the build walker.
//!
//! [`WorldTemplateExt::spawn_template`] and
//! [`EntityWorldMutTemplateExt::insert_template`]
//! are the only ways to instantiate a template. Each runs the synchronous build
//! walker over an [`EntityWorldMut`]: build the template into its entity, resolve
//! slots across the built subtree, then fire the lifecycle events
//! ([`SpawnTemplate`], then the [`Ready`] sweep once dependencies drain).
//!
//! Building carries no run semantics: whether anything in the built tree acts
//! on its [`Ready`] is the tree's own declaration (an on-ready component such
//! as `beet_net`'s `CallOnReady`), suppressed per subtree by a loader building
//! documents to render or inspect ([`Inert`]).
//!
//! Errors never escape as a panic: a failed build, slot resolution, or load
//! rides [`TemplateError`] on the root and the [`Ready`] sweep still fires
//! (the synchronous entrypoints also return the shared error).

use crate::prelude::*;
use bevy::ecs::template::Template;

/// Opts a build-subtree template type out of [`Unpin`], so it escapes Bevy's
/// blanket `Template for T: Clone + Unpin` impl and can supply its own
/// subtree-building [`Template`] impl while still deriving `Clone` (and
/// `Default`, where the loader's `from_reflect` needs it). Every `Clone` type
/// with a manual [`Template`] impl needs it, `Default` or not.
///
/// Uses Bevy's `SpecializeFromTemplate` specialization trick: the `Unpin` impl
/// is gated on a bound nothing satisfies, so the type is `!Unpin` for coherence
/// yet the compiler still accepts the impl. The `#[template]` macro emits the
/// same opt-out for every function component.
///
/// ```
/// # use beet_core::prelude::*;
/// # use bevy::ecs::template::{Template, TemplateContext};
/// #[derive(Default, Clone)]
/// struct ExampleTemplate;
/// subtree_template!(ExampleTemplate);
/// impl Template for ExampleTemplate {
///     type Output = ();
///     fn build_template(&self, _: &mut TemplateContext) -> Result<()> { OK }
///     fn clone_template(&self) -> Self { self.clone() }
/// }
/// ```
#[macro_export]
macro_rules! subtree_template {
	($ty:ty) => {
		impl ::core::marker::Unpin for $ty where
			for<'a> [()]:
				$crate::exports::bevy::ecs::template::SpecializeFromTemplate
		{
		}
	};
}

/// Instantiation entrypoint on [`World`].
#[extend::ext(name=WorldTemplateExt)]
pub impl World {
	/// Spawns a root entity and builds `template` into it.
	///
	/// Runs the build walker: build into the root, resolve slots, fire
	/// [`SpawnTemplate`] then the [`Ready`] sweep. On success returns the root,
	/// like [`World::spawn`]. On failure the error rides [`TemplateError`] on
	/// the root *and* is returned here, its inner a [`CloneError`] shared
	/// across both.
	fn spawn_template(
		&mut self,
		template: impl Template<Output = ()>,
	) -> Result<EntityWorldMut<'_>> {
		let root = self.spawn_empty().id();
		build_root(self, root, template)?;
		Ok(self.entity_mut(root))
	}
}

/// Instantiation entrypoint on [`EntityWorldMut`], building onto an existing
/// entity which becomes the root for lifecycle purposes.
#[extend::ext(name=EntityWorldMutTemplateExt)]
pub impl EntityWorldMut<'_> {
	/// Builds `template` into this entity, which becomes the template root.
	///
	/// Same lifecycle as [`WorldTemplateExt::spawn_template`], including the
	/// returned [`CloneError`] on failure.
	fn insert_template(
		&mut self,
		template: impl Template<Output = ()>,
	) -> Result<&mut Self> {
		let root = self.id();
		self.world_scope(|world| build_root(world, root, template))?;
		Ok(self)
	}
}

/// Deferred instantiation entrypoint on [`Commands`].
#[extend::ext(name=CommandsTemplateExt)]
pub impl Commands<'_, '_> {
	/// Queues a command that spawns a root and builds `template` into it,
	/// returning the [`EntityCommands`] for the root.
	///
	/// Naturally infallible: the build runs later, when the command flushes, so a
	/// failure rides [`TemplateError`] and [`Ready`] only (there is no
	/// return value to carry it). Reach for the async `spawn_template` when the
	/// failure must be awaited.
	fn spawn_template(
		&mut self,
		template: impl Template<Output = ()> + Send + 'static,
	) -> EntityCommands<'_> {
		let mut entity = self.spawn_empty();
		entity.queue(move |mut entity: EntityWorldMut| {
			let root = entity.id();
			entity.world_scope(move |world| {
				let _ = build_root(world, root, template);
			});
		});
		entity
	}
}

/// Deferred instantiation entrypoint on [`EntityCommands`].
#[extend::ext(name=EntityCommandsTemplateExt)]
pub impl EntityCommands<'_> {
	/// Queues a command building `template` into this entity, which becomes the
	/// template root. Naturally infallible, like
	/// [`CommandsTemplateExt::spawn_template`].
	fn insert_template(
		&mut self,
		template: impl Template<Output = ()> + Send + 'static,
	) -> &mut Self {
		self.queue(move |mut entity: EntityWorldMut| {
			let root = entity.id();
			entity.world_scope(move |world| {
				let _ = build_root(world, root, template);
			});
		});
		self
	}
}

/// The build walker, run synchronously on a freshly designated `root`.
///
/// 1. Build the template into the root, capturing any failure.
/// 2. Resolve slots across the built subtree, or defer the resolution to the
///    drain when a [`PendingKind::Structural`] dependency (an async include) is
///    still building content into it (skipped entirely on a build failure).
/// 3. Fire [`SpawnTemplate`] on the root (the post-build boundary).
/// 4. Drain the pending-dependency set, sweeping [`Ready`] when empty.
///
/// Steps 1 to 3 are one [`WorldBatch`], so what they spawn and reparent
/// settles once, before anything observing [`Ready`] reads it.
///
/// Structured so nested template nodes (the `DynamicTemplate` IR) and future
/// post-build passes attach at the slot/`SpawnTemplate` boundary without
/// rewriting this function.
fn build_root(
	world: &mut World,
	root: Entity,
	template: impl Template<Output = ()>,
) -> Result<(), CloneError> {
	// caller content routed to the root before the build (eg the layout
	// middleware's transcluded body, a `SlotChild` portal), to anchor onto the
	// built layout once it exists.
	let pre_slot_children = root_slot_children(world, root);
	let outcome = WorldBatch::scoped(world, |world| {
		build_and_resolve(world, root, &template, &pre_slot_children)
	});
	// step 4: fire Ready when nothing is pending.
	TemplatePending::drain_dependencies(&mut world.entity_mut(root));
	outcome
}

/// Steps 1 to 3 of [`build_root`]: build, resolve slots, fire
/// [`SpawnTemplate`].
fn build_and_resolve(
	world: &mut World,
	root: Entity,
	template: &impl Template<Output = ()>,
	pre_slot_children: &[Entity],
) -> Result<(), CloneError> {
	// step 1: build into the root with it exposed as the build root, so a
	// deferred dependency (asset, include, remote schema) parks its pending id
	// on it; failures are recorded rather than escaped.
	let build_result = TemplateBuildRoot::scoped(world, root, |world| {
		world.entity_mut(root).build_template(template)
	})
	// step 2: slot resolution, only when the build itself succeeded.
	.and_then(|()| {
		// apply queued dependency registrations (a routes-folder gate, a scene
		// gate) so the deferral decision sees every parked dependency.
		world.flush();
		let structural_pending = world
			.entity(root)
			.get::<TemplatePending>()
			.is_some_and(|pending| !pending.structural_empty());
		if structural_pending {
			// content is still arriving (an async include): park the pre-build
			// snapshot and resolve slots once the tree settles, at the drain.
			world
				.entity_mut(root)
				.get_mut::<TemplatePending>()
				.unwrap()
				.defer_slots(pre_slot_children.to_vec());
			Ok(())
		} else {
			// anchor the pre-build slot children onto the built layout's content
			// root, so the layout's `<slot>`s receive them regardless of how the
			// root template built (clobbering the root's `Children`, or nesting
			// the content under a tag-less wrapper when the document is
			// multi-root), then resolve.
			anchor_pre_slot_children(world, root, pre_slot_children)?;
			SlotTarget::resolve_all(world, root)
		}
	});
	// a failure rides `TemplateError` + `Ready` *and* is returned, all
	// sharing one `CloneError`.
	let outcome = match build_result {
		Ok(()) => Ok(()),
		Err(error) => {
			let error = CloneError::new(error);
			world
				.entity_mut(root)
				.insert(TemplateError::new(error.clone()));
			Err(error)
		}
	};

	// step 3: the built signal / post-build phase boundary.
	world
		.entity_mut(root)
		.trigger(|entity| SpawnTemplate { entity });
	outcome
}

/// Build `template` into `entity` within a walker's build, ie an expansion
/// nested in another (`rsx!`'s `<Shell>`, or a tuple's `into_snippet_bundle`),
/// routing the slot content its body left on `entity`, which becomes the
/// expansion's [`TemplateHost`].
///
/// A body whose root is itself a slotted expansion (`Chrome`'s
/// `<PageShell><main><slot/></main></PageShell>`) builds that expansion onto
/// `entity`, so its content and the caller's would share one composition
/// scope and race for the inner expansion's slots. Where that content declares
/// a default slot of its own, routing it as the template builds, the caller's
/// held apart, leaves that slot open for the caller's content, whenever it
/// lands. A body declaring none (`RouteHead`'s `<Head>..</Head>`) keeps the
/// one scope, so its caller's content fills the inner expansion's slots beside
/// the body's, as the layout path does ([`anchor_pre_slot_children`]).
///
/// ## Errors
/// Errors where the build or routing the body's content fails.
pub(crate) fn build_nested_template(
	entity: &mut EntityWorldMut,
	template: &impl Template<Output = ()>,
) -> Result {
	let id = entity.id();
	let caller = entity.world_scope(|world| root_slot_children(world, id));
	entity.insert(TemplateHost).build_template(template)?;
	entity.world_scope(|world| -> Result {
		if !carries_default_slot(world, id, &caller) {
			return OK;
		}
		// held apart while the body routes its own content, then given back
		for &child in &caller {
			world.entity_mut(child).remove::<ChildOf>();
		}
		SlotTarget::resolve_all(world, id)?;
		for &child in &caller {
			world.entity_mut(child).insert(ChildOf(id));
		}
		OK
	})
}

/// The root's direct [`SlotChild`] children present before the build, ie caller
/// content routed to the root by the spawner (the layout middleware's portal).
fn root_slot_children(world: &World, root: Entity) -> Vec<Entity> {
	world
		.entity(root)
		.get::<Children>()
		.into_iter()
		.flat_map(Children::iter)
		.filter(|child| world.entity(*child).contains::<SlotChild>())
		.collect()
}

/// Anchor the layout's pre-build [`SlotChild`] content (the transcluded portal)
/// onto the built layout's *content root*, so the layout's `<slot>`s receive it.
/// Crate-visible so the deferred path ([`TemplatePending::drain_dependencies`]) runs the
/// same anchoring once an async include settles.
///
/// The root template may build in two ways that strand pre-added slot children:
/// - a template-invocation root (`<PageShell/>`) whose body lowers to
///   `children!`/`Children::spawn` *sets* the root's [`Children`], detaching them
///   (Bevy drops the [`ChildOf`] rather than despawning);
/// - a multi-root document (eg a leading `<!-- comment -->` before `<PageShell>`)
///   builds the content under a tag-less wrapper below the root (one level per
///   multi-root layer, which can nest), so a child of the root sits in a
///   *different composition scope* than the content's `<slot>`s and never matches.
///
/// Both are fixed by re-homing each pre-added slot child onto the content root
/// resolved by [`content_root`] (the built [`Element`], however many tag-less
/// wrappers deep). This keeps the portal in the same scope as the layout's slot
/// targets, matching the additive single-root element-root case.
///
/// A root that is an expansion whose authored content carries the layout's
/// own default slot (a site's `<PageShell><main><slot/></main></PageShell>`)
/// routes that content first, so the slot sits in the tree the expansion built
/// and the content root reaches it. Joined to the expansion instead, the body
/// would fill its slot beside the content, outside the `<main>` meant for it.
///
/// ## Errors
/// Errors where routing the expansion's own content fails, as
/// [`SlotTarget::resolve_all`] does.
pub(crate) fn anchor_pre_slot_children(
	world: &mut World,
	root: Entity,
	pre_slot_children: &[Entity],
) -> Result {
	if let Some(scope) = authored_scope(world, root, pre_slot_children)
		&& carries_default_slot(world, scope, pre_slot_children)
	{
		// held apart while the expansion routes its own content, then anchored
		for &child in pre_slot_children {
			if let Ok(mut child) = world.get_entity_mut(child) {
				child.remove::<ChildOf>();
			}
		}
		SlotTarget::resolve_all(world, scope)?;
	}
	let content_root = content_root(world, root, pre_slot_children);
	for &child in pre_slot_children {
		// skip a child the build consumed (despawned) or already re-homed under the
		// content root; otherwise (detached, or stranded above the content) re-home it.
		let needs_anchor = world.get_entity(child).is_ok()
			&& world.entity(child).get::<ChildOf>().map(ChildOf::parent)
				!= Some(content_root);
		if needs_anchor {
			world.entity_mut(child).insert(ChildOf(content_root));
		}
	}
	Ok(())
}

/// Whether the content `scope` was authored with, beside `content`, carries
/// a default [`SlotTarget`] of its own, stopping at a nested scope, whose
/// slots are its own.
fn carries_default_slot(
	world: &World,
	scope: Entity,
	content: &[Entity],
) -> bool {
	fn carries(world: &World, entity: Entity) -> bool {
		let entity_ref = world.entity(entity);
		if entity_ref
			.get::<SlotTarget>()
			.is_some_and(|target| target.name.is_none())
		{
			return true;
		}
		let children = entity_ref
			.get::<Children>()
			.into_iter()
			.flat_map(Children::iter);
		// a child routed into this entity's own slots makes it a nested scope
		let nested = children
			.clone()
			.any(|child| world.entity(child).contains::<SlotChild>());
		!nested && children.into_iter().any(|child| carries(world, child))
	}
	world
		.entity(scope)
		.get::<Children>()
		.into_iter()
		.flat_map(Children::iter)
		.filter(|child| {
			!content.contains(child)
				&& world.entity(*child).contains::<SlotChild>()
		})
		.any(|child| carries(world, child))
}

/// The entity a layout's `<slot>`s live under: the root if it built an
/// [`Element`] or declares the slots itself, else the content [`Element`] nested
/// below it, else the root unchanged.
///
/// A multi-root document nests the content element under a tag-less wrapper, and
/// the nesting can be more than one level deep: a layout `<!-- comment --><Layout>`
/// whose `<Layout>` template *itself* returns `<!DOCTYPE html><html>` builds the
/// `<html>` two wrappers below the root. Anchoring the transcluded body on the
/// wrong level widens its composition scope so the default body matches a nested
/// widget's default `<slot>` (eg `RouteHead`'s, first in document order) instead
/// of the layout's own, so the descent must reach the real content element.
///
/// The descent stops at a level that declares slots of its own, since those ARE
/// the layout's: a chrome-only layout (`<FrontmatterHeader/><slot/>`) puts its
/// `<slot>` beside an element rather than inside one, and descending would anchor
/// the body inside that element, a sibling of the slot it belongs in.
///
/// An expansion already holding authored slot content is the scope the
/// content joins first, as one more child of the expansion (`<PageShell><Footer/>
/// </PageShell>` takes the body beside `<Footer/>`), so the two fill the
/// layout's default slot together rather than racing for it from two scopes.
///
/// The content anchored, `content`, is never its own content root: a root
/// rebuilt in place holds its authored slot content beside what it built.
fn content_root(world: &World, root: Entity, content: &[Entity]) -> Entity {
	if let Some(scope) = authored_scope(world, root, content) {
		return scope;
	}
	if world.entity(root).contains::<Element>()
		|| declares_slot_target(world, root)
	{
		return root;
	}
	descend_to_content_element(world, root, content).unwrap_or(root)
}

/// The nearest entity at or below `entity`, through tag-less wrapper nodes,
/// holding authored [`SlotChild`] content beside `content`: an expansion whose
/// own children fill the layout's slots.
fn authored_scope(
	world: &World,
	entity: Entity,
	content: &[Entity],
) -> Option<Entity> {
	let children: Vec<Entity> = world
		.entity(entity)
		.get::<Children>()
		.into_iter()
		.flat_map(Children::iter)
		.filter(|child| !content.contains(child))
		.collect();
	if children
		.iter()
		.any(|child| world.entity(*child).contains::<SlotChild>())
	{
		return Some(entity);
	}
	children
		.into_iter()
		.filter(|child| !world.entity(*child).contains::<Element>())
		.find_map(|child| authored_scope(world, child, content))
}

/// Whether `entity`'s own tag-less span declares a [`SlotTarget`], ie one is
/// reachable below it without passing through an [`Element`] (which would own
/// that slot instead).
fn declares_slot_target(world: &World, entity: Entity) -> bool {
	world
		.entity(entity)
		.get::<Children>()
		.into_iter()
		.flat_map(Children::iter)
		.any(|child| {
			let child_ref = world.entity(child);
			child_ref.contains::<SlotTarget>()
				|| (!child_ref.contains::<Element>()
					&& declares_slot_target(world, child))
		})
}

/// The first [`Element`] reachable below `entity` through tag-less wrapper nodes,
/// searching each level breadth-first (an element sibling wins over descending)
/// so the topmost content element (eg `<html>`) is found, never one of its
/// descendants. Non-element leaves (a comment/doctype sibling) and the
/// `content` being anchored are skipped.
fn descend_to_content_element(
	world: &World,
	entity: Entity,
	content: &[Entity],
) -> Option<Entity> {
	let children: Vec<Entity> = world
		.entity(entity)
		.get::<Children>()
		.into_iter()
		.flat_map(Children::iter)
		.filter(|child| !content.contains(child))
		.collect();
	children
		.iter()
		.copied()
		.find(|child| world.entity(*child).contains::<Element>())
		.or_else(|| {
			children.iter().find_map(|&child| {
				descend_to_content_element(world, child, content)
			})
		})
}

#[cfg(test)]
mod test {
	use super::*;
	use bevy::ecs::template::TemplateContext;

	/// A build-into-subtree template: spawns a labelled child under the root.
	#[derive(Clone)]
	struct Child(&'static str);
	subtree_template!(Child);

	impl Template for Child {
		type Output = ();
		fn build_template(&self, cx: &mut TemplateContext) -> Result<()> {
			let name = self.0;
			let root = cx.entity.id();
			// SAFETY: only used to spawn an unrelated child entity.
			let world = unsafe { cx.entity.world_mut() };
			world.spawn((Name::new(name), ChildOf(root)));
			OK
		}

		fn clone_template(&self) -> Self { self.clone() }
	}

	#[crate::test]
	fn builds_into_root() {
		let mut world = TemplatePlugin::world();
		let root = world.spawn_template(Child("kid")).unwrap().id();
		let kid = world.entity(root).get::<Children>().unwrap()[0];
		world
			.entity(kid)
			.get::<Name>()
			.unwrap()
			.as_str()
			.xpect_eq("kid");
	}

	/// A nested, slotted template: builds a `<header>`/`<body>` subtree carrying
	/// slot targets, and routes caller content into them. Exercises the full
	/// walker: build, slot resolution, and lifecycle in one pass.
	#[derive(Clone)]
	struct Card;
	subtree_template!(Card);

	impl Template for Card {
		type Output = ();
		fn build_template(&self, cx: &mut TemplateContext) -> Result<()> {
			let root = cx.entity.id();
			// SAFETY: building this template's own subtree under the root.
			let world = unsafe { cx.entity.world_mut() };
			// structure: root -> header[Slot "title" (fallback)] , body[Slot]
			let header = world.spawn((Name::new("header"), ChildOf(root))).id();
			world.spawn((
				SlotTarget::named("title"),
				children![Name::new("fallback-title")],
				ChildOf(header),
			));
			let body = world.spawn((Name::new("body"), ChildOf(root))).id();
			world.spawn((SlotTarget::new(), ChildOf(body)));
			// caller content routed as direct slot children of the root.
			world.spawn((
				Name::new("the-body"),
				SlotChild::new(),
				ChildOf(root),
			));
			world.spawn((
				Name::new("the-title"),
				SlotChild::named("title"),
				ChildOf(root),
			));
			OK
		}
		fn clone_template(&self) -> Self { self.clone() }
	}

	#[crate::test]
	fn nested_slotted_template_end_to_end() {
		let mut world = TemplatePlugin::world();
		let spawn_count = Store::new(0);
		let load_state = Store::new(None);
		let sc = spawn_count;
		world.add_observer(move |_: On<SpawnTemplate>| sc.set(sc.get() + 1));
		let ls = load_state;
		world.add_observer(
			move |ev: On<Ready>, errors: Query<(), With<TemplateError>>| {
				ls.set(Some(errors.contains(ev.entity)))
			},
		);

		let root = world.spawn_template(Card).unwrap().id();

		// helper: names of an entity's children in order.
		let child_names = |world: &World, entity: Entity| -> Vec<String> {
			world
				.entity(entity)
				.get::<Children>()
				.into_iter()
				.flat_map(|children| children.iter())
				.filter_map(|child| {
					world.entity(child).get::<Name>().map(|n| n.to_string())
				})
				.collect()
		};

		// tree: root -> [header, body].
		child_names(&world, root)
			.xpect_eq(vec!["header".to_string(), "body".to_string()]);
		let header = world.entity(root).get::<Children>().unwrap()[0];
		let body = world.entity(root).get::<Children>().unwrap()[1];

		// slots are transparent: the caller's title collapses into header at the
		// slot's position (fallback dropped), the caller's body into body, with no
		// intervening fragment entity.
		child_names(&world, header).xpect_eq(vec!["the-title".to_string()]);
		child_names(&world, body).xpect_eq(vec!["the-body".to_string()]);

		// lifecycle: SpawnTemplate once, Ready immediately with no error.
		spawn_count.get().xpect_eq(1);
		load_state.get().xpect_eq(Some(false));
	}

	#[crate::test]
	fn fires_spawn_then_load() {
		use crate::prelude::*;
		let mut world = TemplatePlugin::world();
		let spawn_count = Store::new(0);
		let load_state = Store::new(None);

		let sc = spawn_count.clone();
		world.add_observer(move |_: On<SpawnTemplate>| {
			sc.set(sc.get() + 1);
		});
		let ls = load_state.clone();
		world.add_observer(
			move |ev: On<Ready>, errors: Query<(), With<TemplateError>>| {
				ls.set(Some(errors.contains(ev.entity)));
			},
		);

		world.spawn_template(Child("kid")).unwrap();

		// SpawnTemplate fires exactly once on the root.
		spawn_count.get().xpect_eq(1);
		// Ready fires immediately, no error, no pending deps.
		load_state.get().xpect_eq(Some(false));
	}

	/// A template building `root -> child -> grandchild`.
	#[derive(Clone)]
	struct Chain;
	subtree_template!(Chain);
	impl Template for Chain {
		type Output = ();
		fn build_template(&self, cx: &mut TemplateContext) -> Result<()> {
			let root = cx.entity.id();
			cx.entity.world_scope(|world| {
				let child = world.spawn(ChildOf(root)).id();
				world.spawn(ChildOf(child));
			});
			OK
		}
		fn clone_template(&self) -> Self { self.clone() }
	}

	/// Records every entity a [`Ready`] sweep fires on, in order.
	fn record_ready(world: &mut World) -> Store<Vec<Entity>> {
		let fired = Store::new(Vec::<Entity>::new());
		let recorder = fired.clone();
		world.add_observer(move |ev: On<Ready>| {
			let mut all = recorder.get();
			all.push(ev.entity);
			recorder.set(all);
		});
		fired
	}

	/// The sweep reaches every entity of the loaded tree, deepest first and the
	/// root last, each exactly once: a child's load verb settles before the node
	/// that owns it.
	#[crate::test]
	fn ready_sweeps_the_subtree_bottom_up() {
		let mut world = TemplatePlugin::world();
		let fired = record_ready(&mut world);

		let root = world.spawn_template(Chain).unwrap().id();
		let child = world.entity(root).get::<Children>().unwrap()[0];
		let grandchild = world.entity(child).get::<Children>().unwrap()[0];

		fired.get().xpect_eq(vec![grandchild, child, root]);
	}

	/// A sweep is bounded by the tree that loaded: building into a child of a
	/// live tree never re-fires the entities above it.
	#[crate::test]
	fn ready_never_fires_above_the_loaded_root() {
		let mut world = TemplatePlugin::world();
		let outer = world.spawn_template(Chain).unwrap().id();
		let fired = record_ready(&mut world);

		// a second load, rooted on a fresh child of the live tree.
		let inner = world.spawn(ChildOf(outer)).id();
		world.entity_mut(inner).insert_template(Chain).unwrap();
		let inner_child = world.entity(inner).get::<Children>().unwrap()[0];
		let inner_grandchild =
			world.entity(inner_child).get::<Children>().unwrap()[0];

		fired
			.get()
			.xpect_eq(vec![inner_grandchild, inner_child, inner]);
	}

	/// A sweep held back by a dependency still covers the whole subtree when it
	/// finally drains: a scene gated on an asset load (the `<Scene3d>` shape)
	/// fires deepest-first, frames after the build returned.
	#[crate::test]
	fn a_deferred_sweep_covers_the_subtree() {
		let mut world = TemplatePlugin::world();
		let fired = record_ready(&mut world);

		let root = world.spawn_empty().id();
		let guard = TemplatePending::park(
			&mut world,
			root,
			PendingKind::Passive,
			"test asset",
		);
		world.entity_mut(root).insert_template(Chain).unwrap();
		// the dependency holds the sweep back.
		fired.get().xpect_empty();

		guard.resolve(&mut world);
		fired.get().len().xpect_eq(3);
	}

	#[crate::test]
	fn build_failure_rides_template_error() {
		#[derive(Clone)]
		struct Boom;
		subtree_template!(Boom);
		impl Template for Boom {
			type Output = ();
			fn build_template(&self, _: &mut TemplateContext) -> Result<()> {
				bevybail!("boom")
			}
			fn clone_template(&self) -> Self { Self }
		}

		let mut world = TemplatePlugin::world();
		let load_error = Store::new(None);
		let le = load_error.clone();
		world.add_observer(
			move |ev: On<Ready>, errors: Query<(), With<TemplateError>>| {
				le.set(Some(errors.contains(ev.entity)));
			},
		);

		let result = world.spawn_template(Boom);

		// the error rides the lifecycle and is also returned, never a panic.
		load_error.get().xpect_eq(Some(true));
		// (`EntityWorldMut` is not `Debug`, so take the error without `unwrap_err`)
		result.err().unwrap().to_string().xpect_contains("boom");
		// the root carries the same error via `TemplateError`.
		world
			.query::<&TemplateError>()
			.iter(&world)
			.count()
			.xpect_eq(1);
	}

	#[crate::test]
	fn pending_defers_load() {
		// a registered dependency defers Ready until it resolves.
		let mut world = TemplatePlugin::world();
		let load_fired = Store::new(false);
		let lf = load_fired;
		world.add_observer(move |_: On<Ready>| lf.set(true));

		// a template that registers one pending dependency on the root, parking
		// its id in a `Store` so the test can resolve it afterwards.
		#[derive(Clone)]
		struct Pending(Store<Option<PendingId>>);
		subtree_template!(Pending);
		impl Template for Pending {
			type Output = ();
			fn build_template(&self, cx: &mut TemplateContext) -> Result<()> {
				let id = cx
					.entity
					.entry::<TemplatePending>()
					.or_default()
					.get_mut()
					.register(PendingKind::Passive, "test passive");
				self.0.set(Some(id));
				OK
			}
			fn clone_template(&self) -> Self { self.clone() }
		}

		let id_slot = Store::new(None);
		let root = world.spawn_template(Pending(id_slot)).unwrap().id();

		// Ready is deferred while the dependency is outstanding.
		load_fired.get().xpect_false();

		// resolve it via the shared tail: now Ready fires.
		let id = id_slot.get().unwrap();
		TemplatePending::resolve_on(&mut world, root, id);
		load_fired.get().xpect_true();
	}

	/// A structural dependency defers slot resolution to the drain: content
	/// arriving asynchronously (the include shape) is slotted once the last
	/// structural dependency resolves, and [`Ready`] fires after it.
	#[crate::test]
	fn structural_pending_defers_slots() {
		let mut world = TemplatePlugin::world();
		let load_state = Store::new(None);
		let ls = load_state;
		world.add_observer(
			move |ev: On<Ready>, errors: Query<(), With<TemplateError>>| {
				ls.set(Some(errors.contains(ev.entity)))
			},
		);

		// a template that builds a slot target, registers a structural
		// dependency, and leaves its slot content for the "include" to add.
		#[derive(Clone)]
		struct DeferredContent(Store<Option<PendingId>>);
		subtree_template!(DeferredContent);
		impl Template for DeferredContent {
			type Output = ();
			fn build_template(&self, cx: &mut TemplateContext) -> Result<()> {
				let root = cx.entity.id();
				let id = cx
					.entity
					.entry::<TemplatePending>()
					.or_default()
					.get_mut()
					.register(PendingKind::Structural, "test include");
				self.0.set(Some(id));
				// SAFETY: building this template's own subtree under the root.
				let world = unsafe { cx.entity.world_mut() };
				let body = world.spawn((Name::new("body"), ChildOf(root))).id();
				world.spawn((SlotTarget::new(), ChildOf(body)));
				OK
			}
			fn clone_template(&self) -> Self { self.clone() }
		}

		let id_slot = Store::new(None);
		let root = world.spawn_template(DeferredContent(id_slot)).unwrap().id();

		// slots were deferred: the empty target survives, Ready deferred.
		world
			.query::<&SlotTarget>()
			.iter(&world)
			.count()
			.xpect_eq(1);
		load_state.get().xpect_none();

		// the "include" resolves: it adds slot content, then resolves the id.
		world.spawn((Name::new("content"), SlotChild::new(), ChildOf(root)));
		let id = id_slot.get().unwrap();
		TemplatePending::resolve_on(&mut world, root, id);

		// the deferred resolution ran over the settled tree: content slotted,
		// markers gone, Ready fired without error.
		world
			.query::<&SlotTarget>()
			.iter(&world)
			.count()
			.xpect_eq(0);
		world.query::<&SlotChild>().iter(&world).count().xpect_eq(0);
		load_state.get().xpect_eq(Some(false));
	}

	/// A guard dropped unresolved (a dead task) resolves through the sweep, so
	/// the root's [`Ready`] can never hang on a lost dependency.
	#[crate::test]
	fn dropped_guard_resolves_via_sweep() {
		let mut world = TemplatePlugin::world();
		let load_fired = Store::new(false);
		let lf = load_fired;
		world.add_observer(move |_: On<Ready>| lf.set(true));

		let root = world.spawn_empty().id();
		let guard = TemplatePending::park(
			&mut world,
			root,
			PendingKind::Passive,
			"test passive",
		);
		// simulate a task dying without resolving.
		drop(guard);
		load_fired.get().xpect_false();

		TemplatePending::sweep_dropped(&mut world);
		load_fired.get().xpect_true();
		// a second sweep is a no-op: the id already resolved, no re-fire.
		world.entity_mut(root).remove::<TemplatePending>();
	}

	#[crate::test]
	fn content_root_descends_nested_wrappers() {
		let mut world = World::new();
		// an element root is its own content root.
		let element = world.spawn(Element::new("html")).id();
		content_root(&world, element, &[]).xpect_eq(element);

		// a single-wrapper multi-root document (`<!-- c --><html>`): the element is a
		// direct child of the tag-less root.
		let root = world.spawn_empty().id();
		world.spawn((Comment::new(" c "), ChildOf(root)));
		let html = world.spawn((Element::new("html"), ChildOf(root))).id();
		content_root(&world, root, &[]).xpect_eq(html);

		// a doubly-nested multi-root document (`<!-- c --><Layout>` whose `<Layout>`
		// is itself `<!DOCTYPE html><html>`): the element sits two wrappers below the
		// root, so the descent must reach it rather than stop at the root.
		let outer = world.spawn_empty().id();
		world.spawn((Comment::new(" c "), ChildOf(outer)));
		let inner = world.spawn(ChildOf(outer)).id();
		world.spawn((Doctype::new("html"), ChildOf(inner)));
		let deep_html =
			world.spawn((Element::new("html"), ChildOf(inner))).id();
		content_root(&world, outer, &[]).xpect_eq(deep_html);

		// a wrapper with no element anywhere below falls back to the root itself.
		let empty = world.spawn_empty().id();
		world.spawn((Comment::new(" c "), ChildOf(empty)));
		content_root(&world, empty, &[]).xpect_eq(empty);
	}
}
