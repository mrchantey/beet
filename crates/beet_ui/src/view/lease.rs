//! The lease of a subject: the right to type into it, size it and end it,
//! held by one view at a time and only for its owner.
use super::view::set_state;
use crate::prelude::*;
#[cfg(feature = "action")]
use beet_action::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// Who is at a surface, as its server proved it: the [`Caller`] every control
/// on its page asks as. A surface with none has an anonymous caller at it.
///
/// Not reflected, so no document or script writes one.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component)]
pub struct SurfaceCaller(pub Caller);

/// On the view holding its subject's lease, taken and given up through
/// [`LeaseQuery`] alone. Despawning the view, its page or its surface gives
/// it up.
///
/// Not reflected, so no document or script writes one.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[relationship(relationship_target = LeaseHolder)]
pub struct LeaseHolderOf(Entity);

impl LeaseHolderOf {
	/// The subject whose lease it holds.
	pub fn subject(&self) -> Entity { self.0 }
}

/// The view holding the lease of this [`Subject`], absent while nobody does.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[relationship_target(relationship = LeaseHolderOf)]
pub struct LeaseHolder(Entity);

impl LeaseHolder {
	/// The view.
	pub fn view(&self) -> Entity { self.0 }
}

/// Takes and gives up the lease of the subject a view shows, the one place
/// its owner is checked.
#[derive(SystemParam)]
pub struct LeaseQuery<'w, 's> {
	views: Query<
		'w,
		's,
		(&'static SubjectRef, Option<&'static LeaseHolderOf>),
		With<View>,
	>,
	owners: Query<'w, 's, (&'static Subject, &'static SubjectOwner)>,
	surfaces: SurfaceQuery<'w, 's>,
	callers: Query<'w, 's, &'static SurfaceCaller>,
	commands: Commands<'w, 's>,
}

impl LeaseQuery<'_, '_> {
	/// Who is at the surface showing `view`, anonymous where nothing says.
	pub fn caller(&self, view: Entity) -> Caller {
		self.surfaces
			.surface_of(view)
			.and_then(|surface| self.callers.get(surface).ok())
			.map(|caller| caller.0.clone())
			.unwrap_or_default()
	}

	/// Whether `caller` may hold the lease of what `view` shows, for a
	/// control to say so before it is pressed. Taking it checks again.
	pub fn admits(&self, view: Entity, caller: &Caller) -> bool {
		self.owned_subject(view, caller).is_ok()
	}

	/// Moves the lease of what `view` shows to it, from whichever view held
	/// it.
	///
	/// # Errors
	/// Errors where `view` shows no subject, or `caller` is not its owner.
	pub fn take(&mut self, view: Entity, caller: &Caller) -> Result {
		let subject = self.owned_subject(view, caller)?;
		// inserted over itself a one-to-one relation removes itself
		if !self.holds(view, subject) {
			self.commands
				.entity(view)
				.try_insert(LeaseHolderOf(subject));
		}
		OK
	}

	/// Frees the lease of what `view` shows, where it holds it.
	///
	/// # Errors
	/// Errors where `view` shows no subject, or `caller` is not its owner.
	pub fn give_up(&mut self, view: Entity, caller: &Caller) -> Result {
		let subject = self.owned_subject(view, caller)?;
		if self.holds(view, subject) {
			self.commands.entity(view).try_remove::<LeaseHolderOf>();
		}
		OK
	}

	/// The view `action` acts on: itself where it is one, else its
	/// [`ActionOf`] target.
	#[cfg(feature = "action")]
	fn acted_on(&self, action: Entity, targets: &ActionOfQuery) -> Entity {
		match self.views.contains(action) {
			true => action,
			false => targets.entity(action),
		}
	}

	/// Whether `view` holds the lease of `subject`.
	fn holds(&self, view: Entity, subject: Entity) -> bool {
		self.views
			.get(view)
			.is_ok_and(|(_, lease)| lease == Some(&LeaseHolderOf(subject)))
	}

	/// The subject `view` shows, refused to any `caller` but its owner.
	fn owned_subject(&self, view: Entity, caller: &Caller) -> Result<Entity> {
		let (subject, _) = self.views.get(view).map_err(|_| {
			bevyhow!("{view} is no view of a subject that is here")
		})?;
		let (named, owner) = self.owners.get(subject.subject())?;
		if !owner.admits(caller) {
			bevybail!(
				"the lease of `{}` is its owner's, and {caller} is not",
				named.key
			);
		}
		subject.subject().xok()
	}
}

/// Takes the lease of the subject a view shows, as whoever is at its surface
/// ([`SurfaceCaller`]), refusing any caller but the subject's owner. The view
/// is the action's own entity where it is one, else what it acts on
/// ([`ActionOf`]), ie a button of the pane around it.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_action::prelude::*;
/// # use beet_ui::prelude::*;
/// # async_ext::block_on(async {
/// let mut world = (AsyncPlugin, ViewPlugin).into_world();
/// let key = Rkey::parse("clock").unwrap();
/// world.spawn((Subject::new(key.clone()), SubjectOwner(Caller::Package)));
/// let surface = world
/// 	.spawn((SurfaceCaller(Caller::Package), SurfaceRef::self_referential()))
/// 	.id();
/// let view = world.spawn((View::new(key), ChildOf(surface), TakeLease)).id();
/// world.entity_mut(view).call::<(), ()>(()).await.unwrap();
/// world.entity(view).contains::<LeaseHolderOf>().xpect_true();
/// # });
/// ```
#[cfg(feature = "action")]
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub fn TakeLease(
	cx: In<ActionContext>,
	targets: ActionOfQuery,
	mut leases: LeaseQuery,
) -> Result<()> {
	let view = leases.acted_on(cx.id(), &targets);
	let caller = leases.caller(view);
	leases.take(view, &caller)
}

/// Gives up the lease a view holds, refusing as [`TakeLease`] does.
#[cfg(feature = "action")]
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub fn GiveUpLease(
	cx: In<ActionContext>,
	targets: ActionOfQuery,
	mut leases: LeaseQuery,
) -> Result<()> {
	let view = leases.acted_on(cx.id(), &targets);
	let caller = leases.caller(view);
	leases.give_up(view, &caller)
}

/// Observer: the view taking a lease says so.
pub(super) fn show_lease(
	ev: On<Insert<LeaseHolderOf>>,
	mut commands: Commands,
) {
	set_state(&mut commands.entity(ev.entity), View::LEASED, true);
}

/// Observer: the view a lease left says so.
pub(super) fn show_no_lease(
	ev: On<Remove<LeaseHolderOf>>,
	mut commands: Commands,
) {
	set_state(&mut commands.entity(ev.entity), View::LEASED, false);
}

/// Observer: a view shown another subject, or none, holds no lease of the one
/// it showed.
pub(super) fn drop_lease_with_subject(
	ev: On<Discard<SubjectRef>>,
	leased: Query<(), With<LeaseHolderOf>>,
	mut commands: Commands,
) {
	if leased.contains(ev.entity) {
		commands.entity(ev.entity).try_remove::<LeaseHolderOf>();
	}
}

/// Observer: a view activated, ie pressed or on `Enter`, takes its subject's
/// lease for whoever is at its surface. Anyone but the owner goes on
/// watching.
pub(super) fn take_on_activate(
	ev: On<PointerUp>,
	views: Query<(), (With<SubjectRef>, Without<LeaseHolderOf>)>,
	mut leases: LeaseQuery,
) -> Result {
	let view = ev.event_target();
	if !views.contains(view) {
		return OK;
	}
	let caller = leases.caller(view);
	match leases.admits(view, &caller) {
		true => leases.take(view, &caller),
		false => OK,
	}
}
