//! How a view keeps up with its subject: finding it by its key, saying when it
//! went, and offering it the size of the view holding its lease.
use super::*;
use crate::prelude::*;
use crate::render::*;
use crate::style::Display;
use crate::style::LayoutStyle;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::math::IVec2;
use bevy::math::UVec2;

/// Finds the subject each view shows, a [`PrivateSubject`] only for its owner.
#[derive(SystemParam)]
pub(super) struct ShownSubjects<'w, 's> {
	views: Query<'w, 's, (Entity, &'static View, Option<&'static SubjectRef>)>,
	subjects: Query<
		'w,
		's,
		(
			Entity,
			&'static Subject,
			&'static SubjectOwner,
			Has<PrivateSubject>,
		),
	>,
	leases: LeaseQuery<'w, 's>,
	commands: Commands<'w, 's>,
}

impl ShownSubjects<'_, '_> {
	/// The subject `key` names, where whoever is at the surface of `view` may
	/// watch it.
	fn named(&self, view: Entity, key: &Rkey) -> Option<Entity> {
		self.subjects
			.iter()
			.find(|(_, subject, ..)| subject.key == *key)
			.filter(|(_, _, owner, is_private)| {
				!is_private || owner.admits(&self.leases.caller(view))
			})
			.map(|(entity, ..)| entity)
	}

	/// Shows in each view `select` picks the subject it names, forgetting any
	/// other it showed.
	fn show(&mut self, select: impl Fn(Entity, &View) -> bool) {
		for (entity, view, shown) in self
			.views
			.iter()
			.filter(|(entity, view, _)| select(*entity, view))
		{
			let subject = view
				.subject
				.as_ref()
				.and_then(|key| self.named(entity, key));
			// inserted over itself it would take the lease with it
			if subject == shown.map(SubjectRef::subject) {
				continue;
			}
			let mut view = self.commands.entity(entity);
			ElementStateMap::queue_set(
				&mut view,
				View::NO_SUBJECT,
				subject.is_none(),
			);
			match subject {
				Some(subject) => view.try_insert(SubjectRef(subject)),
				None => view.try_remove::<SubjectRef>(),
			};
		}
	}
}

/// Observer: a view finds the subject its key names, forgetting the one it
/// showed.
pub(super) fn find_subject(ev: On<Insert<View>>, mut subjects: ShownSubjects) {
	let is_missing = !subjects
		.views
		.get(ev.entity)
		.is_ok_and(|(_, _, shown)| shown.is_some());
	let mut view = subjects.commands.entity(ev.entity);
	ElementStateMap::queue_set(&mut view, View::ANY, true);
	ElementStateMap::queue_set(&mut view, View::NO_SUBJECT, is_missing);
	subjects.show(|entity, _| entity == ev.entity);
}

/// Observer: a subject is shown by every view already naming it.
///
/// # Errors
/// Errors where another subject has its key, which its runtime reused.
pub(super) fn find_views(
	ev: On<Insert<Subject>>,
	mut subjects: ShownSubjects,
) -> Result {
	let (_, subject, ..) = subjects.subjects.get(ev.entity)?;
	if subjects
		.subjects
		.iter()
		.any(|(entity, other, ..)| entity != ev.entity && other == subject)
	{
		bevybail!(
			"the key `{}` names two subjects, and a runtime gives each its own",
			subject.key
		);
	}
	let key = subject.key.clone();
	subjects.show(|_, view| view.subject.as_ref() == Some(&key));
	OK
}

/// System: a view shows a [`PrivateSubject`] while its owner is at the view's
/// surface, which a page is only once it is there.
pub(super) fn show_private_subjects(
	private: Populated<&Subject, With<PrivateSubject>>,
	mut subjects: ShownSubjects,
) {
	let keys = private
		.iter()
		.map(|subject| subject.key.clone())
		.collect::<HashSet<_>>();
	subjects.show(|_, view| {
		view.subject.as_ref().is_some_and(|key| keys.contains(key))
	});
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
			world.trigger(RequestFocus { entity: next });
		}
	});
}

/// ECS system: offer each subject the size the box of the view holding its
/// lease has room for, where it holds content to be sized by.
pub(super) fn offer_sizes(
	holders: Populated<(Entity, &LeaseHolderOf)>,
	mut offered: Query<Option<&mut OfferedSize>>,
	charcell: CharcellQuery,
	surfaces: SurfaceContexts,
	surface_of: SurfaceQuery,
	mut commands: Commands,
) {
	for (view, lease) in holders.iter() {
		let Some(surface) = surface_of
			.surface_of(view)
			.and_then(|root| surfaces.get(root))
		else {
			continue;
		};
		let Ok(node) = charcell.unresolved_node(view) else {
			continue;
		};
		let Some(content) = node.view_content() else {
			continue;
		};
		let flow = flow_rect(&node, &charcell, surface);
		let size = ContentUnit::new(content, &node, surface)
			.to_subject(flow.size().max(IVec2::ZERO).as_uvec2());
		// a view with no room, ie one hidden, leaves its subject as it was
		if size.cmpeq(UVec2::ZERO).any() {
			continue;
		}
		match offered.get_mut(lease.subject()) {
			Ok(Some(mut held)) => {
				held.set_if_neq(OfferedSize(size));
			}
			_ => {
				commands
					.entity(lease.subject())
					.try_insert(OfferedSize(size));
			}
		}
	}
}
