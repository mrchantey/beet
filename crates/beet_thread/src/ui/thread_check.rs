//! What `beet check` says of a page's thread.
use crate::prelude::*;
use beet_action::prelude::RunningSet;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::PersistentPage;

/// Say where to keep each thread the `page` shows that no folder keeps, where
/// the entry serves others than this machine's terminal: it is shown there
/// alone ([`ThreadReaders`]), which its author may not know.
///
/// Installed as a [`PageCheck`](beet_router::prelude::PageCheck).
pub(super) fn check_page_threads(
	world: &mut World,
	page: Entity,
) -> Vec<String> {
	/// What a start calls the servers somebody elsewhere reads a page over.
	const SERVED: [&str; 2] = ["http", "ssh"];
	world.with_state::<(
		Query<&RunningSet<Request, Response>>,
		Query<&Children>,
		Query<&ThreadRef>,
		Query<
			(),
			(
				With<Thread>,
				Without<ThreadStore>,
				Without<MountThreadStore>,
				Without<PageWindow>,
				Without<RemoteThread>,
			),
		>,
		Query<(), With<PersistentPage>>,
	), _>(|(servers, children, thread_refs, written, fixed)| {
		let is_served = servers.iter().any(|set| {
			set.labels().any(|label| SERVED.contains(&label.as_str()))
		});
		if !is_served {
			return Vec::new();
		}
		// one tree for everybody shows what anyone may read, whoever asks
		let apart = match fixed.contains(page) {
			true => {
				", and make the page a `{PrefabPage}`, its content in a \
				 `<template>`, so that each reader is shown their own"
			}
			false => "",
		};
		core::iter::once(page)
			.chain(children.iter_descendants(page))
			.filter_map(|item| thread_refs.get(item).ok())
			.map(ThreadRef::thread)
			.filter(|window| written.contains(*window))
			.collect::<HashSet<_>>()
			.into_iter()
			.map(|_| {
				format!(
					"the thread here is kept by no folder, so this machine's \
				 terminal alone shows it. To show it to others, keep it in one \
				 that says who reads it, `<DocFolder path=\"threads\" \
				 partition=\"Child\" read=\"members\"/>` beside its store, and \
				 name it on the thread, \
				 `{{MountThreadStore{{path:\"threads\"}}}}`{apart}"
				)
			})
			.collect()
	})
}
