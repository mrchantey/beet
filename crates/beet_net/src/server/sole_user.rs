use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;

/// Whether this process answers one person alone, whoever is at its
/// terminal or its window: every server running is reached by the operator of the process
/// and nobody else ([`OWN`](Self::OWN)). What that person holds is then
/// theirs to be given with nothing asked of who they are, ie the account they
/// are signed in to or a shell.
///
/// A process serving anybody else, ie `--server=http,tui`, answers no sole
/// user, its own terminal's among them, and one that starts a server later
/// stops answering one.
#[derive(SystemParam)]
pub struct SoleUser<'w, 's> {
	servers: Query<'w, 's, &'static RunningSet<Request, Response>>,
}

impl SoleUser<'_, '_> {
	/// The label of each server only the operator of the process reaches.
	const OWN: [&'static str; 4] = ["tui", "window", "cli", "repl"];

	/// Whether every server running is the operator's own, as where none is.
	pub fn is_served(&self) -> bool {
		self.servers
			.iter()
			.flat_map(RunningSet::running)
			.all(|label| Self::OWN.contains(&label.as_str()))
	}
}
