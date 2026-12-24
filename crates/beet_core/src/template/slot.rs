//! Marker-based slot resolution, run synchronously inside the build walk.
//!
//! A `<slot>` placeholder lowers to a [`SlotTarget`] marker; content routed to
//! a slot lowers to a [`SlotChild`] marker. [`SlotTarget::resolve_all`] matches children
//! to targets positionally over an already-built subtree, identically for the
//! `rsx!` macro, the BSX parser, and serde, because all three produce the same
//! markers in the same tree.
//!
//! Resolution is one mechanism with these behaviors (the acceptance contract):
//!
//! - A named [`SlotChild`] is inserted into the first matching [`SlotTarget`].
//! - Only direct-descendant children of a composition scope are collected, so a
//!   parent never steals a slot belonging to a nested template.
//! - Unnamed children go to the default slot.
//! - A filled [`SlotTarget`] is transparent: its content takes its exact position
//!   among its parent's children and the placeholder entity is despawned.
//! - Fallback children are used when no content is supplied, removed otherwise.
//! - Unconsumed children are a [`TemplateError`], naming the missing slot and
//!   listing available targets, except a named element whose scope offers no
//!   slots at all: it keeps `slot="name"` as HTML's attribute, as a browser
//!   leaves the light content of a host with no shadow root.
//! - Transfers compose through levels: a [`SlotTarget`] that is also
//!   a [`SlotChild`] re-opens as a target once filled, persisting (rather than
//!   collapsing) so deeper content flows.
//! - Resolution recurses into nested templates.

use crate::prelude::*;

/// The default slot name, used when a [`SlotTarget`] or [`SlotChild`] is unnamed.
pub(crate) const DEFAULT_SLOT: &str = "default";

/// A `<slot>` placeholder in a built subtree.
///
/// Carries an optional slot name (the default slot when unnamed). Its children
/// are fallback content, used only when no [`SlotChild`] is routed to it.
/// A document's own are hoisted into the [`Slots`] of its scene record.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(
	feature = "serde",
	derive(serde::Serialize, serde::Deserialize),
	reflect(SceneMeta)
)]
pub struct SlotTarget {
	/// The slot name, or `None` for the default slot.
	pub name: Option<SmolStr>,
}

impl SlotTarget {
	/// A target for the default (unnamed) slot.
	pub fn new() -> Self { Self::default() }

	/// A target for a named slot.
	pub fn named(name: impl Into<SmolStr>) -> Self {
		Self {
			name: Some(name.into()),
		}
	}

	/// The slot name this target matches, defaulting to [`DEFAULT_SLOT`].
	pub fn slot_name(&self) -> &str {
		self.name.as_deref().unwrap_or(DEFAULT_SLOT)
	}
}

/// Caller content routed to a named (or default) slot.
///
/// Carries the target slot name, defaulting to the default slot when unnamed.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SlotChild {
	/// The target slot name, or `None` for the default slot.
	pub name: Option<SmolStr>,
}

impl SlotChild {
	/// Content routed to the default (unnamed) slot.
	pub fn new() -> Self { Self::default() }

	/// Content routed to a named slot.
	pub fn named(name: impl Into<SmolStr>) -> Self {
		Self {
			name: Some(name.into()),
		}
	}

	/// The slot name this content targets, defaulting to [`DEFAULT_SLOT`].
	pub fn slot_name(&self) -> &str {
		self.name.as_deref().unwrap_or(DEFAULT_SLOT)
	}
}

/// An entity a template built its body into, ie `<Header/>`: the host of a
/// shadow root, so the slots its body leaves open are its own and an enclosing
/// scope never fills one, whether or not the host was given content. Runtime
/// bookkeeping, never saved.
#[derive(Debug, Default, Clone, Copy, PartialEq, Component)]
pub struct TemplateHost;

/// Content a slot took: the composition scope it was authored in and the slot
/// it named, which its [`SlotChild`] said before the splice consumed it. A
/// scope rebuilding what it holds, an instance reloaded on its changed document,
/// gives each back to the new slots. Runtime bookkeeping, never saved.
#[derive(Debug, Clone, PartialEq, Component)]
pub struct Slotted {
	/// The scope the content was authored in.
	pub scope: Entity,
	/// The slot it named.
	pub slot: SlotChild,
}

impl SlotTarget {
	/// Resolves every [`SlotChild`] under `root` into its matching [`SlotTarget`].
	///
	/// Synchronous over the world: collects each composition scope's direct
	/// [`SlotChild`]s and the [`SlotTarget`]s reachable in its subtree, then matches
	/// them positionally. A filled [`SlotTarget`] collapses, its content taking the
	/// placeholder's position; an unfilled target keeps its fallback. An unmatched
	/// [`SlotChild`] returns an error naming the missing slot and the available
	/// targets.
	///
	/// Resolution iterates to a fixpoint: a pass splices each scope's matched
	/// content, which exposes deeper targets (a relay buried under another scope's
	/// content becomes reachable once that content is spliced in), so multi-level
	/// forwarding resolves one hop per pass until no wiring remains. Only then is
	/// leftover content an error.
	///
	/// Returns `Err` so the walker can ride a failure onto [`TemplateError`].
	pub fn resolve_all(world: &mut World, root: Entity) -> Result {
		loop {
			let plan = world.run_system_cached_with(plan_slots, root)?;
			// nothing matched this pass: the resolution is stable, so leftover content
			// is genuinely unconsumed, unless its scope offered no slots at all
			if plan.wirings.is_empty() {
				pass_through(world, &plan.passthrough);
				return report_unmatched(plan);
			}
			apply_wirings(world, plan.wirings);
		}
	}
}

/// Splices each wiring's content into its target.
///
/// A wiring whose target went with a fallback an earlier wiring of the same
/// pass dropped is moot: the target sat in a slot's fallback, so its content
/// was that fallback's too (a shell's default `<Header>` filling its own
/// `nav` while the caller replaces the whole header). Scopes plan in no fixed
/// order, so either may splice first.
fn apply_wirings(world: &mut World, wirings: Vec<SlotWiring>) {
	for SlotWiring {
		scope,
		target,
		content,
		is_relay,
	} in wirings
	{
		if world.get_entity(target).is_err() {
			continue;
		}
		let content = content
			.into_iter()
			.filter(|content| world.get_entity(*content).is_ok())
			.collect();
		splice_into_target(world, scope, target, content, is_relay);
	}
}

/// Returns each named `slot` whose scope offered no slots at all to HTML: the
/// marker is dropped and the element carries `slot="name"` as the attribute it
/// was written as, as a browser leaves light content of a host with no shadow
/// root. Within a scope that has slots, an unmatched name stays an error, so a
/// typo is still caught.
fn pass_through(world: &mut World, passthrough: &[(Entity, SmolStr)]) {
	for (content, name) in passthrough {
		world.entity_mut(*content).remove::<SlotChild>();
		world.spawn((
			AttributeOf::new(*content),
			Attribute::new("slot"),
			Value::Str(name.clone()),
		));
	}
}

/// Surfaces the first unconsumed slot as an error, naming it and the available
/// targets in its scope.
fn report_unmatched(plan: SlotPlan) -> Result {
	if let Some(unmatched) = plan.unmatched.first() {
		bevybail!(
			"unconsumed slot content for slot {:?}; available targets: {:?}",
			unmatched.name,
			unmatched.available
		);
	}
	OK
}

/// One slot wiring: a target and the ordered content routed into it.
struct SlotWiring {
	/// The composition scope the content was authored in.
	scope: Entity,
	target: Entity,
	content: Vec<Entity>,
	/// Whether `target` is a forwarding relay (a [`SlotTarget`] that is also a
	/// [`SlotChild`]). Captured at plan time, when every marker is still intact,
	/// so the relay stays correctly classified even if an earlier wiring in the
	/// same pass strips its [`SlotChild`] by splicing it in as content.
	is_relay: bool,
}

/// The materialized slot resolution: wirings to apply plus any unmatched
/// content that should surface as an error.
#[derive(Default)]
struct SlotPlan {
	wirings: Vec<SlotWiring>,
	/// Named elements whose scope offered no slots, returned to HTML as their
	/// `slot` attribute ([`pass_through`]).
	passthrough: Vec<(Entity, SmolStr)>,
	/// Unconsumed `(slot_name, available_targets)` per composition scope.
	unmatched: Vec<UnmatchedSlot>,
}

struct UnmatchedSlot {
	name: SmolStr,
	available: Vec<SmolStr>,
}

/// Computes the wiring plan, one positional match per composition scope.
///
/// A composition scope is a distinct `ChildOf` parent of [`SlotChild`] content.
/// Each is matched independently so sibling templates never pool their slots.
fn plan_slots(
	root: In<Entity>,
	children: Query<&Children>,
	parents: Query<&ChildOf>,
	slot_children: Query<&SlotChild>,
	slot_targets: Query<&SlotTarget>,
	slotted: Query<&'static Slotted>,
	hosts: Query<(), With<TemplateHost>>,
	elements: Query<(), With<Element>>,
	instances: Query<(), With<Instance>>,
) -> SlotPlan {
	// composition scopes: the distinct parents of routed `SlotChild` content, an
	// instance whose document has not been built keeping its content until it has.
	let scopes: HashSet<Entity> = children
		.iter_descendants_inclusive(*root)
		.filter(|entity| slot_children.contains(*entity))
		.filter_map(|entity| parents.get(entity).ok().map(ChildOf::parent))
		.collect();
	let boundaries = Boundaries {
		// a scope a pass already filled is still one: its body's unfilled
		// slots stay its own
		former: children
			.iter_descendants_inclusive(*root)
			.filter_map(|entity| slotted.get(entity).ok())
			.map(|slotted| slotted.scope)
			.collect(),
		scopes,
		slotted: &slotted,
		hosts: &hosts,
	};

	let mut plan = SlotPlan::default();
	for scope in boundaries
		.scopes
		.iter()
		.copied()
		.filter(|scope| !instances.contains(*scope))
	{
		plan_scope(
			scope,
			&boundaries,
			&children,
			&slot_children,
			&slot_targets,
			&elements,
			&mut plan,
		);
	}
	plan
}

/// The edges slot resolution never sees across: where one composition
/// scope's slots end and a nested one's begin.
struct Boundaries<'a, 'w, 's> {
	/// Every composition scope with content still to route.
	scopes: HashSet<Entity>,
	/// Every composition scope some content was already routed out of.
	former: HashSet<Entity>,
	/// Where routed content came from, telling a nested scope's own body from
	/// what an enclosing one passed through it.
	slotted: &'a Query<'w, 's, &'static Slotted>,
	/// Every template's host, a boundary before any content reaches it.
	hosts: &'a Query<'w, 's, (), With<TemplateHost>>,
}

/// Matches one composition scope's direct content to its subtree's targets.
fn plan_scope(
	scope: Entity,
	boundaries: &Boundaries,
	children: &Query<&Children>,
	slot_children: &Query<&SlotChild>,
	slot_targets: &Query<&SlotTarget>,
	elements: &Query<(), With<Element>>,
	plan: &mut SlotPlan,
) {
	// sources: this scope's own direct content, in document order.
	let mut sources: Vec<(SmolStr, Entity)> = children
		.get(scope)
		.into_iter()
		.flat_map(Children::iter)
		.filter_map(|child| {
			slot_children
				.get(child)
				.ok()
				.map(|content| (content.slot_name().into(), child))
		})
		.collect();

	// targets: this scope's structural slots, descending its subtree but never
	// crossing into routed content or a nested scope.
	let mut targets = collect_targets(
		scope,
		boundaries,
		children,
		slot_children,
		slot_targets,
	);

	// fixpoint: a filled transfer target re-opens, so deeper content flows.
	let mut next = 0;
	let mut filled = HashSet::<Entity>::default();
	let mut opened = HashSet::<Entity>::default();
	loop {
		while next < targets.len() {
			let (target_name, target) = targets[next].clone();
			next += 1;

			let mut matched = Vec::new();
			sources.retain(|(name, content)| {
				// a relay must not consume itself: its `SlotChild` side and its
				// re-opened `SlotTarget` side share one entity and slot name.
				if *name == target_name && *content != target {
					matched.push(*content);
					false
				} else {
					true
				}
			});
			if matched.is_empty() {
				continue;
			}
			filled.insert(target);
			// a matched transfer (a `SlotChild` that is itself a `SlotTarget`)
			// re-opens as a target named by its own slot, forwarding deeper
			// content.
			for content in matched.iter().copied() {
				if let Ok(child_target) = slot_targets.get(content) {
					targets.push((child_target.slot_name().into(), content));
				}
			}
			// a relay target (also a `SlotChild`) must survive splicing to
			// forward its new content onward; a structural target collapses
			// transparently.
			let is_relay = slot_children.contains(target);
			plan.wirings.push(SlotWiring {
				scope,
				target,
				content: matched,
				is_relay,
			});
		}
		// an unfilled target keeps its fallback, so a slot nested in that
		// fallback is this scope's to fill, the shadow DOM rule: a shell's
		// default header still takes the caller's `nav` links. A filled one
		// drops its fallback, and the slots inside it with it.
		let fallback_targets = targets
			.iter()
			.map(|(_, target)| *target)
			.filter(|target| !filled.contains(target) && opened.insert(*target))
			.flat_map(|target| {
				collect_targets(
					target,
					boundaries,
					children,
					slot_children,
					slot_targets,
				)
			})
			.collect::<Vec<_>>();
		if fallback_targets.is_empty() {
			break;
		}
		targets.extend(fallback_targets);
	}

	// any content left over is an error, except a forwarding relay (a `SlotChild`
	// that is itself a `SlotTarget`): its target resolves in a deeper scope, so an
	// unmatched relay is a pass-through, not unconsumed content. A named element
	// in a scope offering no slots at all is HTML's `slot` attribute, not beet's.
	for (name, content) in sources {
		if slot_targets.contains(content) {
			continue;
		}
		let named = slot_children
			.get(content)
			.is_ok_and(|slot| slot.name.is_some());
		if targets.is_empty() && named && elements.contains(content) {
			plan.passthrough.push((content, name));
			continue;
		}
		plan.unmatched.push(UnmatchedSlot {
			name,
			available: targets.iter().map(|(name, _)| name.clone()).collect(),
		});
	}
}

/// Collects the [`SlotTarget`]s reachable from `scope`, stopping at routed
/// content and nested composition scopes so a parent never sees a nested
/// template's targets.
///
/// A nested scope a pass already filled, and any [`TemplateHost`], is still a
/// boundary: its body's unfilled slots stay its own, so a layout's default
/// content never lands in a slot its `Header` or `Head` left open. What the
/// enclosing scopes gave it (a relay, `<slot name="nav" slot="nav"/>` passed to
/// a widget) is theirs again, so the walk hides each boundary's body until it
/// reaches content routed out of it, or content the walking scope routed into
/// it, ie a layout's `head` relay placed in its document's `<Head>`.
fn collect_targets(
	scope: Entity,
	boundaries: &Boundaries,
	children: &Query<&Children>,
	slot_children: &Query<&SlotChild>,
	slot_targets: &Query<&SlotTarget>,
) -> Vec<(SmolStr, Entity)> {
	let mut targets = Vec::new();
	// each entity with the boundaries whose bodies hide it, innermost last
	let mut stack = vec![(scope, Vec::<Entity>::new())];
	while let Some((entity, mut hidden)) = stack.pop() {
		if let Ok(slotted) = boundaries.slotted.get(entity) {
			if slotted.scope == scope {
				// content this scope routed is its own, whichever body holds it
				hidden.clear();
			} else if hidden.last() == Some(&slotted.scope) {
				// content routed out of the innermost boundary is its user's
				hidden.pop();
			}
		}
		if entity != scope
			&& hidden.is_empty()
			&& let Ok(target) = slot_targets.get(entity)
		{
			// a target (including a forwarding relay that is also a `SlotChild`) is
			// visible to this scope so the parent can fill it; its children are
			// fallback or deeper content, not further targets for this scope.
			targets.push((target.slot_name().into(), entity));
			continue;
		}
		// do not descend into plain routed content or a nested scope's own subtree.
		if entity != scope
			&& (slot_children.contains(entity)
				|| boundaries.scopes.contains(&entity))
		{
			continue;
		}
		if entity != scope
			&& (boundaries.former.contains(&entity)
				|| boundaries.hosts.contains(entity))
		{
			hidden.push(entity);
		}
		if let Ok(child_list) = children.get(entity) {
			stack.extend(
				child_list.iter().rev().map(|child| (child, hidden.clone())),
			);
		}
	}
	targets
}

/// Splices `content` into `target`'s position, transparently by default.
///
/// The fallback children are dropped and each content entity trades its
/// [`SlotChild`] marker for a [`Slotted`] naming `scope`. For a structural target (`is_relay` false) the content
/// takes the target's exact slot among its parent's children and the target
/// entity is despawned, so a `<slot>` leaves no wrapper. A relay target
/// (`is_relay` true, a [`SlotTarget`] that is also a [`SlotChild`]) instead keeps
/// its identity and adopts the content as children, losing only its
/// [`SlotTarget`] marker, so its [`SlotChild`] side forwards the content into a
/// deeper scope on a later pass.
fn splice_into_target(
	world: &mut World,
	scope: Entity,
	target: Entity,
	content: Vec<Entity>,
	is_relay: bool,
) {
	// drop the fallback children: they only render when no content is supplied.
	let fallback: Vec<Entity> = world
		.entity(target)
		.get::<Children>()
		.into_iter()
		.flat_map(|children| children.iter())
		.collect();
	for child in fallback {
		world.entity_mut(child).despawn();
	}
	// strip each content entity's routing marker, it is being consumed here,
	// recording where it came from
	for child in content.iter().copied() {
		let mut child = world.entity_mut(child);
		if let Some(slot) = child.take::<SlotChild>() {
			child.insert(Slotted { scope, slot });
		}
	}

	// a relay keeps its identity so it forwards onward, adopting the content as
	// children and shedding only its `SlotTarget` marker.
	if is_relay {
		world.entity_mut(target).add_children(&content);
		world.entity_mut(target).remove::<SlotTarget>();
		return;
	}

	// transparent splice: drop the content into the target's exact position in
	// its parent, then despawn the now-empty target so no wrapper survives.
	let parent = world.entity(target).get::<ChildOf>().map(ChildOf::parent);
	match parent {
		Some(parent) => {
			let index = world
				.entity(parent)
				.get::<Children>()
				.and_then(|children| {
					children.iter().position(|child| child == target)
				})
				.unwrap_or(0);
			world.entity_mut(parent).insert_children(index, &content);
			world.entity_mut(target).despawn();
		}
		// a root-level slot has no parent to splice into: keep the content under
		// the now-markerless target rather than orphaning it.
		None => {
			world.entity_mut(target).add_children(&content);
			world.entity_mut(target).remove::<SlotTarget>();
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Spawns a `<div>`-like marker entity carrying `Name` for assertion.
	fn node(world: &mut World, name: &str) -> Entity {
		world.spawn(Name::new(name.to_string())).id()
	}

	/// Names of an entity's children, in order.
	fn child_names(world: &World, entity: Entity) -> Vec<String> {
		world
			.entity(entity)
			.get::<Children>()
			.into_iter()
			.flat_map(|children| children.iter())
			.filter_map(|child| {
				world.entity(child).get::<Name>().map(|n| n.to_string())
			})
			.collect()
	}

	#[crate::test]
	fn named_and_default() {
		let mut world = World::new();
		// scope with a default target and a named "header" target.
		let scope = node(&mut world, "scope");
		let default_target =
			world.spawn((SlotTarget::new(), ChildOf(scope))).id();
		let header_target = world
			.spawn((SlotTarget::named("header"), ChildOf(scope)))
			.id();
		// caller content: default body + named header.
		let body = world
			.spawn((Name::new("body"), SlotChild::new(), ChildOf(scope)))
			.id();
		let title = world
			.spawn((
				Name::new("title"),
				SlotChild::named("header"),
				ChildOf(scope),
			))
			.id();

		SlotTarget::resolve_all(&mut world, scope).unwrap();

		// each filled slot collapses: its content lands in the scope at the slot's
		// old position, the placeholder target despawned.
		child_names(&world, scope)
			.xpect_eq(vec!["body".to_string(), "title".to_string()]);
		world.get_entity(default_target).is_err().xpect_true();
		world.get_entity(header_target).is_err().xpect_true();
		// routing markers stripped from the placed content.
		world.entity(body).contains::<SlotChild>().xpect_false();
		world.entity(title).contains::<SlotChild>().xpect_false();
	}

	#[crate::test]
	fn fallback_when_unfilled() {
		let mut world = World::new();
		let scope = node(&mut world, "scope");
		let target = world
			.spawn((SlotTarget::named("header"), ChildOf(scope)))
			.id();
		world.spawn((Name::new("fallback"), ChildOf(target)));
		// a different slot is filled so the scope is a valid composition scope.
		let default_target =
			world.spawn((SlotTarget::new(), ChildOf(scope))).id();
		world.spawn((Name::new("body"), SlotChild::new(), ChildOf(scope)));

		SlotTarget::resolve_all(&mut world, scope).unwrap();

		// the unfilled header target survives with its fallback intact.
		world.get_entity(target).is_ok().xpect_true();
		child_names(&world, target).xpect_eq(vec!["fallback".to_string()]);
		// the filled default target collapses, its body landing in the scope.
		world.get_entity(default_target).is_err().xpect_true();
		child_names(&world, scope).xpect_eq(vec!["body".to_string()]);
	}

	/// A template host given no content keeps its body's default slot to
	/// itself: the scope's content passes it for the scope's own slot after it.
	#[crate::test]
	fn a_bare_host_hides_its_slots() {
		let mut world = World::new();
		let scope = node(&mut world, "scope");
		let host = world.spawn((TemplateHost, ChildOf(scope))).id();
		let host_slot = world.spawn((SlotTarget::new(), ChildOf(host))).id();
		let main = world.spawn((Name::new("main"), ChildOf(scope))).id();
		world.spawn((SlotTarget::new(), ChildOf(main)));
		world.spawn((Name::new("body"), SlotChild::new(), ChildOf(scope)));

		SlotTarget::resolve_all(&mut world, scope).unwrap();

		world.get_entity(host_slot).is_ok().xpect_true();
		child_names(&world, main).xpect_eq(vec!["body".to_string()]);
	}

	/// A slot the scope itself routed into a host's body, a layout's `head`
	/// relay in its document's `<Head>`, stays the scope's own target.
	#[crate::test]
	fn a_routed_relay_in_a_host_stays_open() {
		let mut world = World::new();
		let scope = node(&mut world, "scope");
		let host = world.spawn((TemplateHost, ChildOf(scope))).id();
		world.spawn((
			SlotTarget::named("head"),
			Slotted {
				scope,
				slot: SlotChild::named("head"),
			},
			ChildOf(host),
		));
		world.spawn((
			Name::new("meta"),
			SlotChild::named("head"),
			ChildOf(scope),
		));

		SlotTarget::resolve_all(&mut world, scope).unwrap();

		child_names(&world, host).xpect_eq(vec!["meta".to_string()]);
	}

	/// A shell's `header` slot whose fallback holds a `nav` slot, a site
	/// chrome's shape.
	fn shell(world: &mut World) -> (Entity, Entity) {
		let scope = node(world, "scope");
		let header = world
			.spawn((SlotTarget::named("header"), ChildOf(scope)))
			.id();
		let bar = world.spawn((Name::new("bar"), ChildOf(header))).id();
		world.spawn((SlotTarget::named("nav"), ChildOf(bar)));
		(scope, bar)
	}

	/// While the outer slot is unfilled its fallback stays, so a slot nested in
	/// that fallback takes the caller's content.
	#[crate::test]
	fn fills_a_slot_nested_in_an_unfilled_fallback() {
		let mut world = World::new();
		let (scope, bar) = shell(&mut world);
		world.spawn((
			Name::new("blog"),
			SlotChild::named("nav"),
			ChildOf(scope),
		));

		SlotTarget::resolve_all(&mut world, scope).unwrap();

		child_names(&world, bar).xpect_eq(vec!["blog".to_string()]);
	}

	/// Filling the outer slot drops its fallback, and the slots inside it: the
	/// nested slot's content is unconsumed rather than silently dropped.
	#[crate::test]
	fn a_filled_slot_offers_no_fallback_slots() {
		let mut world = World::new();
		let (scope, _) = shell(&mut world);
		world.spawn((
			Name::new("custom"),
			SlotChild::named("header"),
			ChildOf(scope),
		));
		world.spawn((
			Name::new("blog"),
			SlotChild::named("nav"),
			ChildOf(scope),
		));

		SlotTarget::resolve_all(&mut world, scope)
			.unwrap_err()
			.to_string()
			.xpect_contains("\"nav\"");
	}

	#[crate::test]
	fn multi_child_order_preserved() {
		let mut world = World::new();
		let scope = node(&mut world, "scope");
		let target = world.spawn((SlotTarget::new(), ChildOf(scope))).id();
		for name in ["one", "two", "three"] {
			world.spawn((Name::new(name), SlotChild::new(), ChildOf(scope)));
		}

		SlotTarget::resolve_all(&mut world, scope).unwrap();

		// the collapsed target leaves its three children in order in the scope.
		world.get_entity(target).is_err().xpect_true();
		child_names(&world, scope).xpect_eq(vec![
			"one".to_string(),
			"two".to_string(),
			"three".to_string(),
		]);
	}

	#[crate::test]
	fn unconsumed_child_errors() {
		let mut world = World::new();
		let scope = node(&mut world, "scope");
		// only a default target, but content targets "header".
		world.spawn((SlotTarget::new(), ChildOf(scope)));
		world.spawn((
			Name::new("title"),
			SlotChild::named("header"),
			ChildOf(scope),
		));

		let err = SlotTarget::resolve_all(&mut world, scope).unwrap_err();
		err.to_string().xpect_contains("header");
		err.to_string().xpect_contains("default");
	}

	/// A named element whose scope offers no slots at all is HTML's `slot`,
	/// left on it as the attribute it was written as.
	#[crate::test]
	fn a_scope_with_no_slots_keeps_the_attribute() {
		let mut world = World::new();
		let scope = node(&mut world, "scope");
		let span = world
			.spawn((
				Element::new("span"),
				SlotChild::named("header"),
				ChildOf(scope),
			))
			.id();
		SlotTarget::resolve_all(&mut world, scope).unwrap();
		world.entity(span).contains::<SlotChild>().xpect_false();
		let attribute = world.entity(span).get::<Attributes>().unwrap()[0];
		world
			.get::<Attribute>(attribute)
			.unwrap()
			.clone()
			.xpect_eq(Attribute::new("slot"));
		world
			.get::<Value>(attribute)
			.cloned()
			.unwrap()
			.xpect_eq(Value::Str("header".into()));
	}

	#[crate::test]
	fn no_slot_stealing_between_siblings() {
		let mut world = World::new();
		let root = node(&mut world, "root");
		// two sibling scopes, each a default target with its own content.
		let scope_a = world.spawn((Name::new("a"), ChildOf(root))).id();
		let target_a = world.spawn((SlotTarget::new(), ChildOf(scope_a))).id();
		world.spawn((
			Name::new("contentA"),
			SlotChild::new(),
			ChildOf(scope_a),
		));
		let scope_b = world.spawn((Name::new("b"), ChildOf(root))).id();
		let target_b = world.spawn((SlotTarget::new(), ChildOf(scope_b))).id();
		world.spawn((
			Name::new("contentB"),
			SlotChild::new(),
			ChildOf(scope_b),
		));

		SlotTarget::resolve_all(&mut world, root).unwrap();

		// each scope keeps only its own content, collapsed into the scope.
		world.get_entity(target_a).is_err().xpect_true();
		world.get_entity(target_b).is_err().xpect_true();
		child_names(&world, scope_a).xpect_eq(vec!["contentA".to_string()]);
		child_names(&world, scope_b).xpect_eq(vec!["contentB".to_string()]);
	}

	#[crate::test]
	fn slot_child_of_root_lands_as_direct_children() {
		// the `<Route path="x"><Foo/></Route>` shape: a `<slot>` as a direct child
		// of a root must place the caller content as direct children of that root,
		// so a child-sequenced consumer reads them without an intervening fragment.
		let mut world = World::new();
		let root = node(&mut world, "root");
		let target = world.spawn((SlotTarget::new(), ChildOf(root))).id();
		let content: Vec<Entity> = ["foo", "bar", "baz"]
			.into_iter()
			.map(|name| {
				world
					.spawn((Name::new(name), SlotChild::new(), ChildOf(root)))
					.id()
			})
			.collect();

		SlotTarget::resolve_all(&mut world, root).unwrap();

		// the slot collapsed: its content are now direct children of the root, in
		// order, with no intermediate entity.
		world.get_entity(target).is_err().xpect_true();
		child_names(&world, root).xpect_eq(vec![
			"foo".to_string(),
			"bar".to_string(),
			"baz".to_string(),
		]);
		for entity in content {
			world
				.entity(entity)
				.get::<ChildOf>()
				.unwrap()
				.parent()
				.xpect_eq(root);
		}
	}

	#[crate::test]
	fn transfer_forwards_through_level() {
		let mut world = World::new();
		// Astro-style re-projection: a relay routed into a structural "outer" slot
		// re-opens as an "inner" target, forwarding the caller's "inner" content a
		// level deeper. The structural slot collapses transparently, but the relay
		// must persist so its re-opened side can adopt the forwarded content.
		let scope = node(&mut world, "scope");
		// the structural slot the relay is routed into; collapses on fill.
		let structural = world
			.spawn((SlotTarget::named("outer"), ChildOf(scope)))
			.id();
		// the relay: routed as "outer" content, re-opening as an "inner" target.
		let relay = world
			.spawn((
				Name::new("relay"),
				SlotChild::named("outer"),
				SlotTarget::named("inner"),
				ChildOf(scope),
			))
			.id();
		// the caller's "inner" content, forwarded through the relay.
		let title = world
			.spawn((
				Name::new("title"),
				SlotChild::named("inner"),
				ChildOf(scope),
			))
			.id();

		SlotTarget::resolve_all(&mut world, scope).unwrap();

		// the structural slot collapsed, the relay taking its place in the scope.
		world.get_entity(structural).is_err().xpect_true();
		child_names(&world, scope).xpect_eq(vec!["relay".to_string()]);
		// the relay persisted and adopted the forwarded title as its child.
		world.entity(relay).contains::<SlotTarget>().xpect_false();
		world.entity(relay).contains::<SlotChild>().xpect_false();
		world
			.entity(title)
			.get::<ChildOf>()
			.unwrap()
			.parent()
			.xpect_eq(relay);
		child_names(&world, relay).xpect_eq(vec!["title".to_string()]);
	}

	#[crate::test]
	fn relay_does_not_consume_itself() {
		// a relay whose `SlotChild` and `SlotTarget` sides share a slot name must
		// forward sibling content rather than swallowing it into its own target.
		// here the relay is the first "head" target, so it could match its own
		// `SlotChild` side were the self-consume guard absent.
		let mut world = World::new();
		let scope = node(&mut world, "scope");
		// the relay: routed as "head" content, and itself a re-opening "head" target.
		let relay = world
			.spawn((
				Name::new("relay"),
				SlotChild::named("head"),
				SlotTarget::named("head"),
				ChildOf(scope),
			))
			.id();
		// caller content for "head", which the relay must adopt rather than eat
		// its own name.
		let meta = world
			.spawn((
				Name::new("meta"),
				SlotChild::named("head"),
				ChildOf(scope),
			))
			.id();
		// the structural slot the relay is finally routed into; collapses on fill.
		let structural = world
			.spawn((SlotTarget::named("head"), ChildOf(scope)))
			.id();

		SlotTarget::resolve_all(&mut world, scope).unwrap();

		// the relay adopted meta (it did not consume itself) and took the
		// collapsed structural slot's place in the scope.
		world.get_entity(structural).is_err().xpect_true();
		child_names(&world, scope).xpect_eq(vec!["relay".to_string()]);
		child_names(&world, relay).xpect_eq(vec!["meta".to_string()]);
		world
			.entity(meta)
			.get::<ChildOf>()
			.unwrap()
			.parent()
			.xpect_eq(relay);
	}

	/// A nested expansion whose content a pass already routed keeps its
	/// body's open slots: the enclosing scope's default content skips the
	/// widget's own unfilled default slot, first in document order, for the
	/// scope's own, while a relay the scope passed through the widget stays
	/// its to fill.
	#[crate::test]
	fn a_filled_scope_keeps_its_open_slots() {
		let mut world = World::new();
		let scope = node(&mut world, "scope");
		// the widget, its content already routed into its body
		let widget = node(&mut world, "widget");
		world.entity_mut(widget).insert(ChildOf(scope));
		let open = world.spawn((SlotTarget::new(), ChildOf(widget))).id();
		let relay = world
			.spawn((
				SlotTarget::named("nav"),
				Slotted {
					scope: widget,
					slot: SlotChild::named("nav"),
				},
				ChildOf(widget),
			))
			.id();
		let own = world.spawn((SlotTarget::new(), ChildOf(scope))).id();
		// the scope's content: a default body and a nav item
		world.spawn((Name::new("body"), SlotChild::new(), ChildOf(scope)));
		world.spawn((
			Name::new("nav item"),
			SlotChild::named("nav"),
			ChildOf(scope),
		));

		SlotTarget::resolve_all(&mut world, scope).unwrap();

		child_names(&world, scope)
			.xpect_eq(vec!["widget".to_string(), "body".to_string()]);
		world.get_entity(own).is_err().xpect_true();
		world.entity(open).contains::<SlotTarget>().xpect_true();
		child_names(&world, widget).xpect_eq(vec!["nav item".to_string()]);
		world.get_entity(relay).is_err().xpect_true();
	}

	/// A wiring into a slot inside another slot's fallback is moot once a
	/// wiring of the same pass fills that slot and drops the fallback, its
	/// content going with it: a caller's header replacing a shell's default
	/// one, which fills its own `nav`.
	#[crate::test]
	fn a_wiring_into_a_dropped_fallback_is_moot() {
		let mut world = World::new();
		let scope = node(&mut world, "scope");
		let header = world
			.spawn((SlotTarget::named("header"), ChildOf(scope)))
			.id();
		let fallback = node(&mut world, "default header");
		world.entity_mut(fallback).insert(ChildOf(header));
		let nav = world
			.spawn((SlotTarget::named("nav"), ChildOf(fallback)))
			.id();
		let nav_item =
			world.spawn((Name::new("nav item"), ChildOf(fallback))).id();
		let custom = world
			.spawn((Name::new("custom header"), ChildOf(scope)))
			.id();

		// the order a pass may plan them in, the fallback's last
		apply_wirings(&mut world, vec![
			SlotWiring {
				scope,
				target: header,
				content: vec![custom],
				is_relay: false,
			},
			SlotWiring {
				scope: fallback,
				target: nav,
				content: vec![nav_item],
				is_relay: false,
			},
		]);

		child_names(&world, scope).xpect_eq(vec!["custom header".to_string()]);
		world.get_entity(fallback).is_err().xpect_true();
	}
}
