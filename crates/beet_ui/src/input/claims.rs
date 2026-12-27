//! [`Claims`], the computed bindings of the intents an element claims,
//! resolved from the cascade when it changes, never searched per event.
use crate::prelude::*;
use beet_core::prelude::*;

/// The intents an element claims, each bound to its surface's controls,
/// computed from the cascade as a computed style is: by a declaration
/// matching it (`<Rule>`, `bx:token:activate=..`, a board's `:focus` rule),
/// and on a page root by the `:root` defaults, ie `focus-next`.
#[derive(Debug, Default, Clone, PartialEq, Deref, Component)]
pub struct Claims(Vec<Claim>);

/// One control an element's intent is bound to.
#[derive(Debug, Clone, PartialEq)]
pub struct Claim {
	/// The intent claimed.
	pub intent: TokenKey,
	/// The control meaning it.
	pub control: Entity,
	/// The controls held for it to count.
	pub held: Vec<Entity>,
	/// How the control's value is read.
	pub shape: AxisShape,
	/// Where the declaration ranks in the cascade.
	pub rank: CascadeRank,
}

/// Keeps what this element claims from a subject typed into beneath it, as a
/// view keeps what it claims itself, so a key means the same wherever its
/// user is within, ie a pane's keys in a terminal it shows.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct KeepsClaims;

/// The elements claiming a [`Control`], the reverse index of their
/// [`Claims`] its routing reads.
#[derive(Debug, Default, Clone, PartialEq, Deref, Component)]
pub struct Claimants(pub(super) Vec<Entity>);

/// The [`PreUpdate`] set resolving [`Claims`] on every target, so what a
/// frame's input routes through is the world as the frame found it, its
/// focus included.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct ResolveClaimsSet;

/// The controls of each surface by name, spawning one a claim first names.
struct ControlTable<'a, 'w, 's> {
	commands: &'a mut Commands<'w, 's>,
	controls: HashMap<(Entity, ControlName), Entity>,
}

impl ControlTable<'_, '_, '_> {
	/// The control `name` of `surface`, spawned when none is.
	fn get(&mut self, surface: Entity, name: &ControlName) -> Entity {
		*self
			.controls
			.entry((surface, name.clone()))
			.or_insert_with(|| {
				self.commands
					.spawn((Control::new(name.clone()), ControlOf(surface)))
					.id()
			})
	}
}

/// Resolves the [`Claims`] of every element the cascade moved or whose page
/// moved surface, and every page root when its rules or defaults moved, then the
/// [`Claimants`] of each control from them. Skipped whole where no intent is
/// installed.
pub(super) fn resolve_claims(
	mut commands: Commands,
	intents: Option<Res<Intents>>,
	rules: RuleSetQuery,
	mut changes: CascadeChanges,
	tree: RenderTreeQuery,
	surfaces: SurfaceQuery,
	elements: Query<(), With<Element>>,
	pages: Query<Entity, With<SurfaceRef>>,
	moved_pages: Query<Entity, Changed<SurfaceRef>>,
	// a surface shipping other rules, or whose user has others, moves its page
	// root's claims, which is no element the cascade seeds
	reviewed: Query<
		&SurfaceRefs,
		Or<(Changed<SurfaceRules>, Changed<UserDefaults>)>,
	>,
	mut claims: Query<(Entity, &mut Claims)>,
	mut unclaimed: RemovedComponents<Claims>,
	controls: Query<(Entity, &Control, &ControlOf)>,
	mut claimants: Query<&mut Claimants>,
) {
	let Some(intents) =
		intents.filter(|intents| intents.iter().next().is_some())
	else {
		return;
	};
	let changed = changes.read();
	// the entities to resolve: every node of each moved tree, a page shown on
	// another surface one, its controls being that surface's, and every page
	// root where a rule moved
	let mut pending = changed
		.roots
		.iter()
		.chain(changed.restyled.iter())
		.copied()
		.chain(moved_pages.iter())
		.chain(reviewed.iter().map(SurfaceRefs::page))
		.flat_map(|root| tree.iter_descendants_inclusive(root))
		.collect::<Vec<_>>();
	if changed.rules_moved {
		pending.extend(pages.iter());
	}
	let mut table = ControlTable {
		controls: controls
			.iter()
			.map(|(entity, control, surface)| {
				((surface.0, control.name().clone()), entity)
			})
			.collect(),
		commands: &mut commands,
	};

	// resolve each entity's claims, keeping those that moved
	let mut memo = CascadeMemo::default();
	let mut resolved = HashMap::<Entity, Claims>::default();
	for entity in pending {
		if resolved.contains_key(&entity) {
			continue;
		}
		let is_page = pages.contains(entity);
		if !is_page && !elements.contains(entity) {
			continue;
		}
		let mut next = Vec::new();
		if let Some(surface) = surfaces.surface_of(entity) {
			let is_element = elements.contains(entity);
			for token in intents.iter() {
				let Some((rank, binding)) = claimed(
					&rules, entity, token, is_element, is_page, &mut memo,
				) else {
					continue;
				};
				for bound in binding.iter() {
					let control = table.get(surface, bound.control());
					let held = bound
						.held()
						.iter()
						.map(|name| table.get(surface, name))
						.collect();
					next.push(Claim {
						intent: token.key().clone(),
						control,
						held,
						shape: *bound.shape(),
						rank,
					});
				}
			}
		}
		resolved.insert(entity, Claims(next));
	}

	// write the claims that moved, an element claiming nothing carrying none,
	// tolerating one despawned before the commands apply, ie a replaced page
	let mut moved = unclaimed.read().count() > 0;
	for (entity, next) in resolved.iter() {
		match claims.get_mut(*entity) {
			Ok(_) if next.is_empty() => {
				table.commands.entity(*entity).try_remove::<Claims>();
				moved = true;
			}
			Ok((_, mut current)) => {
				moved |= current.set_if_neq(next.clone());
			}
			Err(_) if next.is_empty() => {}
			Err(_) => {
				table.commands.entity(*entity).try_insert(next.clone());
				moved = true;
			}
		}
	}
	if !moved {
		return;
	}

	// the reverse index, from every claim now held
	let mut index = HashMap::<Entity, Vec<Entity>>::default();
	let held = claims
		.iter()
		.filter(|(entity, _)| !resolved.contains_key(entity))
		.map(|(entity, list)| (entity, list.clone()))
		.collect::<Vec<_>>()
		.into_iter()
		.chain(resolved);
	for (entity, list) in held {
		for claim in list.iter() {
			let claiming = index.entry(claim.control).or_default();
			if !claiming.contains(&entity) {
				claiming.push(entity);
			}
		}
	}
	for control in table.controls.values().copied() {
		let next = Claimants(index.remove(&control).unwrap_or_default());
		match claimants.get_mut(control) {
			Ok(mut current) => {
				current.set_if_neq(next);
			}
			Err(_) => {
				table.commands.entity(control).insert(next);
			}
		}
	}
}

/// The binding `entity` claims `token` with and its rank: the cascade's
/// winning declaration for an element, and for a page root that else the
/// `:root` defaults', an alias followed to the binding it names.
fn claimed(
	rules: &RuleSetQuery,
	entity: Entity,
	token: &Token,
	is_element: bool,
	is_page: bool,
	memo: &mut CascadeMemo,
) -> Option<(CascadeRank, Binding)> {
	let declared = is_element
		.then(|| rules.cascade_ranked(entity, token, memo))
		.flatten()
		.map(|(rank, value)| (rank, value.clone()));
	let (rank, value) = match declared {
		Some(declared) => declared,
		None if is_page => rules
			.declaration(entity, token, memo)
			.map(|(_, value)| (CascadeRank::ROOT, value))?,
		None => return None,
	};
	let value = match value {
		TokenValue::Value(value) => value.value().clone(),
		TokenValue::Token(alias) => {
			rules.resolve_untyped(entity, &alias, memo)?
		}
	};
	// like an invalid css declaration, a value that is no binding claims
	// nothing
	(rank, value.into_serde::<Binding>().ok()?).xsome()
}
