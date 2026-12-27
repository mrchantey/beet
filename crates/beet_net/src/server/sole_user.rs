use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;

/// Whether this process answers one person alone, whoever is at its
/// terminal, its window or its screen: every server running is reached by the
/// operator of the process and nobody else ([`OperatorServers`]). What that
/// person holds is then theirs to be given with nothing asked of who they are,
/// ie the account they are signed in to or a shell.
///
/// A process serving anybody else, ie `--server=http,tui`, answers no sole
/// user, its own terminal's among them, and one that starts a server later
/// stops answering one.
#[derive(SystemParam)]
pub struct SoleUser<'w, 's> {
	servers: Query<
		'w,
		's,
		(
			&'static RunningSet<Request, Response>,
			Option<&'static OperatorServers>,
		),
	>,
}

impl SoleUser<'_, '_> {
	/// Whether every server running is the operator's own, as where none is.
	pub fn is_served(&self) -> bool {
		self.servers.iter().all(|(servers, operator_servers)| {
			servers.running().all(|label| {
				operator_servers.is_some_and(|own| own.0.contains(label))
			})
		})
	}
}

/// The labels of an entity's servers that only the operator of the process
/// reaches, ie its terminal's, each [declared](Self::declare) by the server
/// itself. Any other is taken to serve somebody else.
#[derive(Debug, Default, Clone, Component)]
pub struct OperatorServers(Vec<SmolStr>);

impl OperatorServers {
	/// Declares the server `label` of `entity` one only the operator of the
	/// process reaches, called beside its [`RunningSet::add`].
	pub fn declare(entity: &mut EntityCommands, label: impl Into<SmolStr>) {
		let label = label.into();
		entity
			.entry::<Self>()
			.or_default()
			.and_modify(move |mut servers| servers.0.push(label));
	}
}
