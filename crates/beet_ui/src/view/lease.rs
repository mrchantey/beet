//! The lease of a subject: the right to type into it, size it and end it,
//! held by one view at a time and only for its owner.
use crate::prelude::*;
#[cfg(feature = "action")]
use beet_action::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::math::UVec2;

/// Who is at a surface, as its server proved it: the [`Caller`] every control
/// on its page asks as. A surface with none has an anonymous caller at it.
///
/// Not reflected, so no document or script writes one.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component)]
pub struct SurfaceCaller(pub Caller);

/// On the view holding its subject's lease, taken and given up through
/// [`LeaseQuery`] alone. It stands only while the subject's owner is at the
/// view's surface: another caller there, a page shown on another surface and
/// a surface that closed each free it before any input is read.
///
/// Not reflected, so no document or script writes one.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[relationship(relationship_target = LeaseHolder)]
pub struct LeaseHolderOf(Entity);

impl LeaseHolderOf {
	/// The subject whose lease it holds.
	pub fn subject(&self) -> Entity { self.0 }
}

/// The view holding the lease of this [`Subject`], absent while none here does
/// ([`LeaseElsewhere`]).
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[relationship_target(relationship = LeaseHolderOf)]
pub struct LeaseHolder(Entity);

impl LeaseHolder {
	/// The view.
	pub fn view(&self) -> Entity { self.0 }
}

/// On a [`Subject`] whose lease a view of another runtime holds, so that none
/// here takes it for finding it free. A view here told to take it does, as from
/// any other.
///
/// Not reflected, so no document or script writes one.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
pub struct LeaseElsewhere;

/// On a [`View`] standing for those another runtime shows its subject in: the
/// size the one sizing it there has room for, `None` while none there does.
///
/// Not reflected, so no document or script writes one.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
pub struct RemoteViewRoom(pub Option<UVec2>);

/// Which view sizes each subject ([`OfferedSize`]): the one holding its lease,
/// else the only one showing it, whose owner needs to type nothing for it to
/// follow its box. Of several with no lease among them none does, so that
/// whoever types first decides.
#[derive(SystemParam)]
pub struct SizingViews<'w, 's> {
	subjects: Query<
		'w,
		's,
		(Entity, &'static SubjectRefs, Option<&'static LeaseHolder>),
	>,
	rooms: Query<'w, 's, &'static RemoteViewRoom>,
	leases: LeaseQuery<'w, 's>,
}

impl SizingViews<'_, '_> {
	/// Each view sizing a subject, and that subject.
	pub fn iter(&self) -> impl Iterator<Item = (Entity, Entity)> {
		self.subjects.iter().filter_map(|(subject, views, holder)| {
			(self.sizing(views, holder)?, subject).xsome()
		})
	}

	/// The view sizing `subject`.
	pub fn of(&self, subject: Entity) -> Option<Entity> {
		let (_, views, holder) = self.subjects.get(subject).ok()?;
		self.sizing(views, holder)
	}

	fn sizing(
		&self,
		views: &SubjectRefs,
		holder: Option<&LeaseHolder>,
	) -> Option<Entity> {
		if let Some(holder) = holder {
			return holder.view().xsome();
		}
		// one standing for a runtime that shows its subject nowhere is no view
		let mut shown = views
			.iter()
			.filter(|view| self.rooms.get(*view) != Ok(&RemoteViewRoom(None)));
		let view = shown.next()?;
		(shown.next().is_none() && self.leases.stands(view)).then_some(view)
	}
}

/// Takes, gives up and acts on the lease of the subject a view shows, the one
/// place its owner is checked.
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
	/// Who is at the surface showing `entity`, a view or a control, anonymous
	/// where nothing says.
	pub fn caller(&self, entity: Entity) -> Caller {
		self.surfaces
			.surface_of(entity)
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
	/// Errors where `view` shows no subject, `caller` is not its owner, or its
	/// owner is not at the surface showing `view`.
	pub fn take(&mut self, view: Entity, caller: &Caller) -> Result {
		let subject = self.owned_subject(view, caller)?;
		self.owned_subject(view, &self.caller(view))?;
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

	/// Asks the subject `view` shows to end ([`EndSubject`]), as the lease it
	/// holds gives it the right to.
	///
	/// # Errors
	/// Errors where `view` shows no subject or does not hold its lease, or
	/// `caller` is not its owner.
	pub fn end(&mut self, view: Entity, caller: &Caller) -> Result {
		let subject = self.owned_subject(view, caller)?;
		if !self.holds(view, subject) {
			bevybail!("{view} holds no lease of its subject, so cannot end it");
		}
		self.end_subject(subject, caller)
	}

	/// Asks `subject` to end ([`EndSubject`]), whether or not any view shows
	/// it, ie for a route its owner calls.
	///
	/// # Errors
	/// Errors where `subject` is none, or `caller` is not its owner.
	pub fn end_subject(&mut self, subject: Entity, caller: &Caller) -> Result {
		self.refuse_others(subject, caller)?;
		self.commands
			.entity(subject)
			.try_trigger_target(|subject| EndSubject { subject });
		OK
	}

	/// Whether the lease `view` holds still stands, its subject's owner at its
	/// surface.
	fn stands(&self, view: Entity) -> bool {
		self.admits(view, &self.caller(view))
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
		let subject = subject.subject();
		self.refuse_others(subject, caller)?;
		subject.xok()
	}

	/// Errors unless `caller` is the owner of `subject`.
	fn refuse_others(&self, subject: Entity, caller: &Caller) -> Result {
		let (named, owner) = self.owners.get(subject)?;
		if !owner.admits(caller) {
			bevybail!("`{}` is its owner's, and {caller} is not", named.key);
		}
		OK
	}
}

/// Takes the lease of the subject a view shows, as whoever is at the surface
/// showing this action ([`SurfaceCaller`]), refusing any caller but the
/// subject's owner and one on no surface at all. The view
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
	let caller = leases.caller(cx.id());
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
	let caller = leases.caller(cx.id());
	leases.give_up(view, &caller)
}

/// Ends the subject of a view holding its lease, refusing as [`TakeLease`]
/// does.
#[cfg(feature = "action")]
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub fn EndShownSubject(
	cx: In<ActionContext>,
	targets: ActionOfQuery,
	mut leases: LeaseQuery,
) -> Result<()> {
	let view = leases.acted_on(cx.id(), &targets);
	let caller = leases.caller(cx.id());
	leases.end(view, &caller)
}

/// System: frees each lease that no longer stands, ahead of whatever acts on
/// one.
pub(super) fn free_fallen_leases(
	holders: Populated<Entity, With<LeaseHolderOf>>,
	leases: LeaseQuery,
	mut commands: Commands,
) {
	for view in holders.iter().filter(|view| !leases.stands(*view)) {
		commands.entity(view).try_remove::<LeaseHolderOf>();
	}
}

/// Observer: the view taking a lease says so.
pub(super) fn show_lease(
	ev: On<Insert<LeaseHolderOf>>,
	mut commands: Commands,
) {
	ElementStateMap::queue_set(
		&mut commands.entity(ev.entity),
		View::HOLDS_LEASE,
		true,
	);
}

/// Observer: the view a lease left says so.
pub(super) fn show_no_lease(
	ev: On<Remove<LeaseHolderOf>>,
	mut commands: Commands,
) {
	ElementStateMap::queue_set(
		&mut commands.entity(ev.entity),
		View::HOLDS_LEASE,
		false,
	);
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
/// watching, and so does one who dragged across it ([`ViewDrag`]).
pub(super) fn take_on_activate(
	ev: On<PointerUp>,
	views: Query<
		(),
		(With<SubjectRef>, Without<LeaseHolderOf>, Without<ViewDrag>),
	>,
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
