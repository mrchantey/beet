//! What `beet check` says of a page's thread.
use crate::prelude::*;
use beet_action::prelude::RunningSet;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::PersistentPage;

/// Say where to keep the threads the `page` shows that no folder keeps, where
/// the entry serves others: each is shown to whoever runs the package alone
/// ([`ThreadReaders`]), which its author may not know.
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
		let is_shown = core::iter::once(page)
			.chain(children.iter_descendants(page))
			.filter_map(|item| thread_refs.get(item).ok())
			.any(|thread_ref| written.contains(thread_ref.thread()));
		is_shown
			.then(|| {
				format!(
					"a thread here is kept by no folder, so it is shown to \
					 whoever runs this package alone. To show it to others, \
					 keep it in one that says who reads it, `<DocFolder \
					 path=\"threads\" store=$entity:threads \
					 partition=\"Child\" read=\"members\"/>` beside a \
					 `<SqliteStore bx:ref=\"threads\" path=\"threads.db\"/>`, \
					 and name it on the thread, \
					 `{{MountThreadStore{{path:\"threads\"}}}}`{apart}"
				)
			})
			.into_iter()
			.collect()
	})
}
