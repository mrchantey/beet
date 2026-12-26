//! [`View`], the element showing a subject, and the relation finding it.
use crate::prelude::*;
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
	pub const STATE: ElementState =
		ElementState::Custom(SmolStr::new_static("view"));
	/// The state of a view whose subject is gone, or was never here.
	pub const GONE: ElementState =
		ElementState::Custom(SmolStr::new_static("subject-gone"));
	/// The state of the view holding its subject's lease.
	pub const LEASED: ElementState =
		ElementState::Custom(SmolStr::new_static("leased"));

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

/// Every view showing a [`Subject`], on whatever surface. None is despawned
/// with it.
#[derive(Debug, Default, Clone, Deref, Component, Reflect)]
#[reflect(Component)]
#[relationship_target(relationship = SubjectRef)]
pub struct SubjectRefs(Vec<Entity>);

/// Observer: a view finds the subject its key names, forgetting the one it
/// showed.
pub(super) fn find_subject(
	ev: On<Insert<View>>,
	views: Query<&View>,
	subjects: Query<(Entity, &Subject)>,
	mut commands: Commands,
) -> Result {
	let key = &views.get(ev.entity)?.subject;
	let subject = subjects
		.iter()
		.find(|(_, subject)| Some(&subject.key) == key.as_ref())
		.map(|(entity, _)| entity);
	let mut view = commands.entity(ev.entity);
	set_state(&mut view, View::STATE, true);
	set_state(&mut view, View::GONE, subject.is_none());
	match subject {
		Some(subject) => view.try_insert(SubjectRef(subject)),
		None => view.try_remove::<SubjectRef>(),
	};
	OK
}

/// Observer: a subject is shown by every view already naming it.
///
/// # Errors
/// Errors where another subject has its key, which its runtime reused.
pub(super) fn find_views(
	ev: On<Insert<Subject>>,
	subjects: Query<(Entity, &Subject)>,
	views: Query<(Entity, &View)>,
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
	for (view, _) in views
		.iter()
		.filter(|(_, view)| view.subject.as_ref() == Some(&subject.key))
	{
		let mut view = commands.entity(view);
		set_state(&mut view, View::GONE, false);
		view.try_insert(SubjectRef(ev.entity));
	}
	OK
}

/// Observer: a view whose subject went says so, in the frame it went.
pub(super) fn lose_subject(ev: On<Remove<SubjectRef>>, mut commands: Commands) {
	set_state(&mut commands.entity(ev.entity), View::GONE, true);
}

/// Sets whether the element carries `state`, silently where it is despawned.
pub(super) fn set_state(
	entity: &mut EntityCommands,
	state: ElementState,
	carried: bool,
) {
	entity.queue_silenced(move |mut entity: EntityWorldMut| {
		let current = entity
			.get::<ElementStateMap>()
			.is_some_and(|states| states.contains(&state));
		if current == carried {
			return;
		}
		if !entity.contains::<ElementStateMap>() {
			entity.insert(ElementStateMap::new());
		}
		if let Some(mut states) = entity.get_mut::<ElementStateMap>() {
			match carried {
				true => states.insert(state),
				false => states.remove(&state),
			};
		}
	});
}
