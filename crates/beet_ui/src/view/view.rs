//! [`View`], the element showing a subject, and the relation finding it.
use crate::prelude::*;
use crate::style::Display;
use crate::style::LayoutStyle;
use beet_core::prelude::*;

/// An element showing the [`Subject`] its key names, required by the tag of
/// each kind of subject, see the [module docs](super).
///
/// Focusable, a replaced box while its subject is here and a box of its own
/// children while it is gone.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(immutable)]
#[require(
	Element = Element::new("div"),
	Focusable,
	NoTextEntry,
)]
#[cfg_attr(feature = "keyboard", require(HeldInput))]
pub struct View {
	/// The [`Subject::key`] of what it shows, `None` where its author has
	/// yet to say, which shows as a subject that is gone.
	pub subject: Option<Rkey>,
}

impl View {
	/// The attributes a kind's tag gives its element beside `class` and `id`,
	/// its [`ElementAttributes::ATTRIBUTES`]: what a view is called where its
	/// subject cannot be shown.
	pub const ATTRIBUTES: &'static [&'static str] =
		&["class", "id", "aria-label", "title"];
	/// The state every view carries, for a rule of what its document keeps
	/// from every subject.
	pub const ANY: ElementState =
		ElementState::Custom(SmolStr::new_static("view"));
	/// The state of a view with no subject to show: it is gone, or not here yet.
	pub const NO_SUBJECT: ElementState =
		ElementState::Custom(SmolStr::new_static("no-subject"));
	/// The state of the view holding its subject's lease.
	pub const HOLDS_LEASE: ElementState =
		ElementState::Custom(SmolStr::new_static("holds-lease"));

	/// A view of the subject named `subject`.
	pub fn new(subject: Rkey) -> Self {
		Self {
			subject: Some(subject),
		}
	}
}

/// The [`Subject`] a view shows, found by its [`View::subject`] and there
/// only while the subject is.
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = SubjectRefs)]
pub struct SubjectRef(#[entities] Entity);

impl SubjectRef {
	/// The subject shown.
	pub fn subject(&self) -> Entity { self.0 }
}

/// How much there is to scroll to beside what a [`View`] shows, on one that
/// keeps its own place in its subject's history, in rows.
///
/// The wheel over a view with room its way is the view's, told to it as a
/// `ViewPointer`, and the page's everywhere else.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ViewHistory {
	/// The rows before its first.
	pub above: u32,
	/// The rows after its last.
	pub below: u32,
}

/// On a [`View`] whose last press became a drag its kind acted on, ie text
/// selected, so letting go is no click on it and takes no lease. Its kind
/// inserts it as the drag begins, and it goes once the button is up.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ViewDrag;

/// Every view showing a [`Subject`], on whatever surface. None is despawned
/// with it.
#[derive(Debug, Default, Clone, Deref, Component, Reflect)]
#[reflect(Component)]
#[relationship_target(relationship = SubjectRef)]
pub struct SubjectRefs(Vec<Entity>);

/// Observer: a view finds the subject its key names, forgetting the one it
/// showed. A private one is [shown apart](show_private_subjects).
pub(super) fn find_subject(
	ev: On<Insert<View>>,
	views: Query<&View>,
	shown: Query<&SubjectRef>,
	subjects: Query<(Entity, &Subject), Without<PrivateSubject>>,
	mut commands: Commands,
) -> Result {
	let key = &views.get(ev.entity)?.subject;
	let subject = subjects
		.iter()
		.find(|(_, subject)| Some(&subject.key) == key.as_ref())
		.map(|(entity, _)| entity);
	let mut view = commands.entity(ev.entity);
	ElementStateMap::queue_set(&mut view, View::ANY, true);
	ElementStateMap::queue_set(&mut view, View::NO_SUBJECT, subject.is_none());
	match subject {
		// inserted over itself it would take the lease with it
		Some(subject)
			if shown.get(ev.entity).ok() == Some(&SubjectRef(subject)) => {}
		Some(subject) => {
			view.try_insert(SubjectRef(subject));
		}
		None => {
			view.try_remove::<SubjectRef>();
		}
	}
	OK
}

/// Observer: a subject is shown by every view already naming it.
///
/// # Errors
/// Errors where another subject has its key, which its runtime reused.
pub(super) fn find_views(
	ev: On<Insert<Subject>>,
	subjects: Query<(Entity, &Subject)>,
	private: Query<(), With<PrivateSubject>>,
	views: Query<(Entity, &View, Option<&SubjectRef>)>,
	mut commands: Commands,
) -> Result {
	let (_, subject) = subjects.get(ev.entity)?;
	if subjects
		.iter()
		.any(|(entity, other)| entity != ev.entity && other == subject)
	{
		bevybail!(
			"the key `{}` names two subjects, and a runtime gives each its own",
			subject.key
		);
	}
	if private.contains(ev.entity) {
		return OK;
	}
	for (view, ..) in views.iter().filter(|(_, view, shown)| {
		view.subject.as_ref() == Some(&subject.key)
			&& *shown != Some(&SubjectRef(ev.entity))
	}) {
		let mut view = commands.entity(view);
		ElementStateMap::queue_set(&mut view, View::NO_SUBJECT, false);
		view.try_insert(SubjectRef(ev.entity));
	}
	OK
}

/// System: each view naming a [`PrivateSubject`] shows it while its owner is
/// at the view's surface, which a page is only once it is there.
pub(super) fn show_private_subjects(
	private: Populated<(Entity, &Subject, &SubjectOwner), With<PrivateSubject>>,
	views: Query<(Entity, &View, Option<&SubjectRef>)>,
	leases: LeaseQuery,
	mut commands: Commands,
) {
	for (view, named, shown) in views.iter() {
		let Some((subject, _, owner)) =
			private.iter().find(|(_, subject, _)| {
				Some(&subject.key) == named.subject.as_ref()
			})
		else {
			continue;
		};
		let is_admitted = owner.admits(&leases.caller(view));
		if is_admitted == (shown == Some(&SubjectRef(subject))) {
			continue;
		}
		let mut view = commands.entity(view);
		ElementStateMap::queue_set(&mut view, View::NO_SUBJECT, !is_admitted);
		match is_admitted {
			true => view.try_insert(SubjectRef(subject)),
			false => view.try_remove::<SubjectRef>(),
		};
	}
}

/// Observer: a view whose subject went says so, in the frame it went.
pub(super) fn lose_subject(ev: On<Remove<SubjectRef>>, mut commands: Commands) {
	ElementStateMap::queue_set(
		&mut commands.entity(ev.entity),
		View::NO_SUBJECT,
		true,
	);
}

/// Observer: the focus of a view whose subject went moves to another of its
/// surface whose subject is here, one holding its lease first, so a program
/// exiting leaves its user at what is still running. One removed from layout,
/// ie in a tab not shown, takes none of it, and with no other it stays.
///
/// A view despawned, or shown another subject meanwhile, moves nothing.
pub(super) fn pass_focus(
	ev: On<Remove<SubjectRef>>,
	focused: Query<(), With<Focus>>,
	mut commands: Commands,
) {
	if !focused.contains(ev.entity) {
		return;
	}
	let view = ev.entity;
	commands.queue(move |world: &mut World| {
		let next = world.with_state::<(
			Query<(), (With<Focus>, Without<SubjectRef>)>,
			Query<(Entity, Has<LeaseHolderOf>), With<SubjectRef>>,
			Query<&LayoutStyle>,
			RenderTreeQuery,
			SurfaceQuery,
		), _>(|(left, live, layouts, tree, surfaces)| {
			let surface = left
				.contains(view)
				.then(|| surfaces.surface_of(view))
				.flatten()?;
			live.iter()
				.filter(|(entity, _)| surfaces.matches(*entity, surface))
				.filter(|(entity, _)| {
					!tree.iter_ancestors_inclusive(*entity).any(|entity| {
						layouts
							.get(entity)
							.is_ok_and(|layout| layout.display == Display::None)
					})
				})
				.min_by_key(|(entity, holds)| (!holds, *entity))
				.map(|(entity, _)| entity)
		});
		if let Some(next) = next {
			world.entity_mut(next).insert(Focus);
		}
	});
}
