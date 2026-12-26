//! How a view keeps up with its subject: finding it by its key, saying when it
//! went, and offering it the size of the view holding its lease.
use super::*;
use crate::prelude::*;
use crate::render::*;
use crate::style::Display;
use crate::style::LayoutStyle;
use beet_core::prelude::*;
use bevy::math::IVec2;
use bevy::math::UVec2;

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
/// The lease of the one it moves to is freed, since what its user is still
/// typing was meant for the program that went, never for that one.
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
			world
				.entity_mut(next)
				.remove::<LeaseHolderOf>()
				.insert(Focus);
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
