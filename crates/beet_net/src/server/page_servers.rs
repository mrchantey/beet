#[cfg(feature = "std")]
use crate::prelude::*;
#[cfg(feature = "std")]
use beet_action::prelude::*;
use beet_core::prelude::*;

/// Whether this process shows its package's pages for as long as it runs: a
/// server that [declares](PageServers::declare) it is up, ie an http server, a
/// terminal or a window. A command that answers and ends shows none, nor does a
/// listener for something else, ie a proxy or a sign-in's redirect.
#[cfg(feature = "std")]
#[derive(SystemParam)]
pub struct ServesPages<'w, 's> {
	servers: Query<
		'w,
		's,
		(&'static RunningSet<Request, Response>, &'static PageServers),
	>,
}

#[cfg(feature = "std")]
impl ServesPages<'_, '_> {
	/// Whether any server showing pages is up.
	pub fn is_serving(&self) -> bool {
		self.servers.iter().any(|(servers, page_servers)| {
			servers
				.running()
				.any(|label| page_servers.0.contains(label))
		})
	}
}

/// The labels of an entity's servers that show pages, each
/// [declared](Self::declare) by the server itself. Bare metal keeps none: its
/// one process shares a package with no other.
#[derive(Debug, Default, Clone, Component)]
pub struct PageServers(#[cfg(feature = "std")] Vec<SmolStr>);

impl PageServers {
	/// Declares the server `label` of `entity` one that shows pages, called
	/// beside its [`RunningSet::add`].
	pub fn declare(entity: &mut EntityCommands, label: impl Into<SmolStr>) {
		cfg_if! {
			if #[cfg(feature = "std")] {
				let label = label.into();
				entity
					.entry::<Self>()
					.or_default()
					.and_modify(move |mut servers| servers.0.push(label));
			} else {
				let _ = (entity, label);
			}
		}
	}
}
