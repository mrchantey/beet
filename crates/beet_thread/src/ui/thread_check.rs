//! What `beet check` says of a page's thread.
use crate::prelude::*;
use beet_action::prelude::RunningSet;
use beet_core::prelude::*;
use beet_net::prelude::*;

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
	), _>(|(servers, children, thread_refs, written)| {
		let is_served = servers.iter().any(|set| {
			set.labels().any(|label| SERVED.contains(&label.as_str()))
		});
		if !is_served {
			return Vec::new();
		}
		core::iter::once(page)
			.chain(children.iter_descendants(page))
			.filter_map(|item| thread_refs.get(item).ok())
			.map(ThreadRef::thread)
			.filter(|window| written.contains(*window))
			.collect::<HashSet<_>>()
			.into_iter()
			.map(|_| {
				"the thread here is kept by no folder, so this machine's \
				 terminal alone shows it. To show it to others, keep it in one \
				 that says who reads it, `<DocFolder path=\"threads\" \
				 partition=\"Child\" read=\"members\"/>` beside its store, and \
				 name it on the thread, `{MountThreadStore{path:\"threads\"}}`"
					.to_string()
			})
			.collect()
	})
}
