//! [`Control`], a physical control as an entity holding its live value, and
//! the routing of its edges to the claim that wins them.
use crate::prelude::*;
use beet_core::prelude::*;

/// A physical control, one entity each, ie a key, a button or a touch point,
/// on the surface its [`ControlOf`] names, its live value written by its
/// driver through [`ControlInput`].
///
/// Spawned when a claim on its surface first names it, so a keyboard's keys
/// are entities only where a document binds them.
#[derive(Debug, Clone, PartialEq, Eq, Get, Component, Reflect)]
#[reflect(Component)]
#[require(ControlState, ControlCapture)]
pub struct Control {
	/// The control's name on its board, ie `Enter`, `ButtonA`.
	name: ControlName,
}

impl Control {
	/// The control named `name`.
	pub fn new(name: impl Into<ControlName>) -> Self {
		Self { name: name.into() }
	}
}

/// A [`Control`]'s live value: a button's `1` pressed and `0` released, an
/// axis' position.
#[derive(Debug, Default, Clone, Copy, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ControlState {
	/// The raw value its driver wrote.
	pub value: f32,
}

/// The surface a [`Control`] belongs to, a keyboard's its window, the
/// source half of [`Controls`].
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = Controls)]
pub struct ControlOf(#[entities] pub Entity);

/// Every [`Control`] of a surface, despawned with it.
#[derive(Debug, Default, Clone, Deref, Component, Reflect)]
#[reflect(Component)]
#[relationship_target(relationship = ControlOf, linked_spawn)]
pub struct Controls(Vec<Entity>);

/// The claim a [`Control`]'s press went to, so its release follows it there
/// however the claims move between.
#[derive(Debug, Default, Clone, Component)]
pub struct ControlCapture(Option<Capture>);

/// A press a [`ControlCapture`] holds.
#[derive(Debug, Clone)]
struct Capture {
	entity: Entity,
	intent: TokenKey,
	shape: AxisShape,
}

/// A driver's write of a [`Control`]'s raw value, routed in the order its
/// driver wrote them, so a press and its release in one frame are two edges.
#[derive(Debug, Clone, EntityEvent)]
pub struct ControlInput {
	/// The control.
	#[event_target]
	pub entity: Entity,
	/// Its raw value, ie `1.` pressed.
	pub value: f32,
}

impl ControlInput {
	/// A write of `value` to `control`.
	pub fn new(control: Entity, value: f32) -> Self {
		Self {
			entity: control,
			value,
		}
	}
}

/// Finds a surface's [`Control`] by its name, for a driver to write
/// ([`ControlInput`]).
#[derive(SystemParam)]
pub struct NamedControls<'w, 's> {
	surfaces: Query<'w, 's, &'static Controls>,
	controls: Query<'w, 's, &'static Control>,
}

impl NamedControls<'_, '_> {
	/// The control of `surface` named `name`, `None` where no claim names it,
	/// so nothing hears its press.
	pub fn get(&self, surface: Entity, name: &str) -> Option<Entity> {
		self.surfaces.get(surface).ok()?.iter().find(|control| {
			self.controls
				.get(*control)
				.is_ok_and(|control| control.name().as_str() == name)
		})
	}
}

/// The controls and the claims on them: which control a name is, and which
/// claim an edge goes to.
#[derive(SystemParam)]
pub(crate) struct ControlRouter<'w, 's> {
	controls: Query<
		'w,
		's,
		(
			&'static mut ControlState,
			&'static mut ControlCapture,
			Option<&'static Claimants>,
			&'static ControlOf,
		),
	>,
	#[cfg(any(
		feature = "keyboard",
		all(target_arch = "wasm32", feature = "style", feature = "serde")
	))]
	names: NamedControls<'w, 's>,
	claims: Query<'w, 's, &'static Claims>,
	#[cfg(all(feature = "views", feature = "keyboard"))]
	keepers: Query<'w, 's, (), With<KeepsClaims>>,
	focused: Query<'w, 's, Entity, With<Focus>>,
	surfaces: SurfaceQuery<'w, 's>,
	pages: Query<'w, 's, &'static SurfaceRefs>,
	tree: RenderTreeQuery<'w, 's>,
	elements: ElementQuery<'w, 's>,
}

impl ControlRouter<'_, '_> {
	/// The control of `surface` named `name`, `None` where no claim names it.
	#[cfg(any(
		feature = "keyboard",
		all(target_arch = "wasm32", feature = "style", feature = "serde")
	))]
	pub fn named(&self, surface: Entity, name: &str) -> Option<Entity> {
		self.names.get(surface, name)
	}

	/// The live value of `control`.
	#[cfg(feature = "keyboard")]
	pub fn value(&self, control: Entity) -> f32 {
		self.controls
			.get(control)
			.map(|(state, ..)| state.value)
			.unwrap_or_default()
	}

	/// Writes the value of `control` without routing its edge, so a claim
	/// holding it beside another control sees it held.
	#[cfg(all(feature = "views", feature = "keyboard"))]
	pub fn set_value(&mut self, control: Entity, value: f32) {
		if let Ok((mut state, ..)) = self.controls.get_mut(control) {
			state.set_if_neq(ControlState { value });
		}
	}

	/// Whether a press of `control`, over its `previous` value, goes to a
	/// claim its document keeps from the subject of `view`: one declared on it,
	/// or on an ancestor that [`KeepsClaims`]. A page root's defaults are
	/// declared on no element, and activating a view means nothing to one
	/// holding the lease, so neither is.
	#[cfg(all(feature = "views", feature = "keyboard"))]
	pub fn is_kept(
		&self,
		view: Entity,
		control: Entity,
		previous: f32,
	) -> bool {
		let Some(winner) =
			self.winner(control, previous, 1.).filter(|winner| {
				winner.entity == view
					|| self.keepers.contains(winner.entity)
						&& self
							.tree
							.iter_ancestors_inclusive(view)
							.any(|ancestor| ancestor == winner.entity)
			})
		else {
			return false;
		};
		winner.intent != TokenKey::of::<Activate>()
			&& self.claims.get(winner.entity).is_ok_and(|claims| {
				claims.iter().any(|claim| {
					claim.control == control
						&& claim.intent == winner.intent
						&& claim.rank != CascadeRank::ROOT
				})
			})
	}

	/// The claim a move of `control` from `previous` to `value` presses, of
	/// those whose held controls are down: the one holding most, then the
	/// text control being typed in, then the strongest origin, then the
	/// nearest the focus, then the most specific.
	fn winner(
		&self,
		control: Entity,
		previous: f32,
		value: f32,
	) -> Option<Capture> {
		let (_, _, claimants, surface) = self.controls.get(control).ok()?;
		let surface = surface.0;

		// the focus path nearness is measured along, nearest first
		let focus_path = match self
			.focused
			.iter()
			.find(|entity| self.surfaces.matches(*entity, surface))
		{
			Some(focus) => self.tree.iter_ancestors_inclusive(focus).collect(),
			None => self
				.pages
				.get(surface)
				.map(|refs| vec![refs.page()])
				.unwrap_or_default(),
		};
		let typed_in = focus_path.first().copied().filter(|entity| {
			self.elements
				.get(*entity)
				.is_ok_and(|view| super::is_text_control(&view))
		});
		let nearness = |entity: Entity| {
			focus_path
				.iter()
				.position(|step| *step == entity)
				.unwrap_or(usize::MAX)
		};

		// every claim this edge presses, with its held controls down
		let is_down = |held: &Entity| {
			self.controls.get(*held).is_ok_and(|(state, ..)| {
				state.value >= AxisShape::default().threshold
			})
		};
		claimants?
			.0
			.iter()
			.filter_map(|entity| {
				self.claims.get(*entity).ok().map(|list| (*entity, list))
			})
			.flat_map(|(entity, list)| {
				list.iter()
					.filter(|claim| claim.control == control)
					.map(move |claim| (entity, claim))
			})
			.filter(|(_, claim)| {
				claim.shape.is_pressed(value)
					&& !claim.shape.is_pressed(previous)
					&& claim.held.iter().all(is_down)
			})
			.min_by_key(|(entity, claim)| {
				(
					core::cmp::Reverse(claim.held.len()),
					Some(*entity) != typed_in,
					core::cmp::Reverse(claim.rank.origin),
					nearness(*entity),
					core::cmp::Reverse(claim.rank.specificity),
				)
			})
			.map(|(entity, claim)| Capture {
				entity,
				intent: claim.intent.clone(),
				shape: claim.shape,
			})
	}
}

/// Observer: writes a [`ControlInput`] into its [`ControlState`] and routes
/// its edge, a press to the winning claim, captured, and a release to the
/// captured one.
///
/// Of the claims a press satisfies, with every control each holds pressed,
/// the winner is the one holding the most controls, so `Shift+Tab` beats
/// `Tab` while Shift is down, then a focused text control's own, as `Enter` in
/// one is never another's, then the one of the highest
/// [`RuleOrigin`], then the nearest the surface's focus, along its visual
/// ancestry (the page root where nothing is focused), then the most
/// specific.
pub(super) fn route_control_input(
	ev: On<ControlInput>,
	mut router: ControlRouter,
	mut commands: Commands,
) -> Result {
	let control = ev.entity;
	let value = ev.value;
	let previous = {
		let (mut state, mut capture, ..) = router.controls.get_mut(control)?;
		let previous = state.value;
		state.set_if_neq(ControlState { value });
		// a captured press is released by its own shape, at its own claimant
		if let Some(held) = &capture.0 {
			if !held.shape.is_pressed(value) {
				commands.trigger(IntentEdge {
					entity: held.entity,
					intent: held.intent.clone(),
					control,
					pressed: false,
				});
				capture.0 = None;
			}
			return Ok(());
		}
		previous
	};
	let Some(winner) = router.winner(control, previous, value) else {
		return Ok(());
	};
	commands.trigger(IntentEdge {
		entity: winner.entity,
		intent: winner.intent.clone(),
		control,
		pressed: true,
	});
	router.controls.get_mut(control)?.1.0 = Some(winner);
	Ok(())
}
