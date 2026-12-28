//! How every runner's session stands, live, on every machine and in the
//! cloud.
//!
//! Each runner's state is on a branch of its own in the factory's
//! repository, which the factory's `live-state.py` writes and reads: a
//! session in an editor or the cloud reports through its harness's hooks,
//! and one held here through [`report_live_states`].
use crate::prelude::*;
use std::path::Path;
use std::path::PathBuf;

/// One runner's session, as its machine last reported it.
#[derive(
	Debug, Clone, PartialEq, Eq, Reflect, serde::Serialize, serde::Deserialize,
)]
pub struct LiveState {
	/// The runner, ie `r3`.
	pub runner: SmolStr,
	/// The machine it is on, `cloud` for every one of the cloud's.
	pub machine: SmolStr,
	/// The plan it works.
	pub plan: SmolStr,
	/// Where it stands, a [`SessionState`]'s word.
	pub state: SmolStr,
	/// When it came to stand so, ie `2026-12-26T08:10:47Z`.
	pub since: SmolStr,
	/// When the session last said it still does.
	pub heard: SmolStr,
	/// Why it stopped, where that was an error, ie `rate_limit`.
	#[serde(default)]
	pub reason: Option<SmolStr>,
	/// A cloud session's own page.
	#[serde(default)]
	pub link: Option<SmolStr>,
	/// The minutes since it was heard from, of a running session silent for
	/// longer than one is, ie on a machine asleep.
	#[serde(default)]
	pub quiet: Option<u32>,
}

impl LiveState {
	/// Where it stands.
	pub fn state(&self) -> Option<SessionState> {
		SessionState::parse(&self.state)
	}

	/// Its own page, only ever the harness vendor's.
	pub fn page(&self) -> Option<&SmolStr> {
		self.link
			.as_ref()
			.filter(|link| link.starts_with("https://claude.ai/"))
	}

	/// How it stands, ie `waiting`, `stopped, rate limit` or `running, not
	/// heard from in 50 minutes`.
	pub fn describe(&self) -> String {
		match (&self.quiet, &self.reason) {
			(Some(quiet), _) => {
				format!("{}, not heard from in {quiet} minutes", self.state)
			}
			(None, Some(reason)) => {
				format!("{}, {}", self.state, reason.replace('_', " "))
			}
			(None, None) => self.state.to_string(),
		}
	}
}

/// Every session's [`LiveState`], on the [`RunnerSessions`] whose factory
/// they are of, fetched each [`EVERY`](Self::EVERY) while a [`SessionList`]
/// is on a surface and never otherwise.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub struct LiveStates {
	/// The states last fetched.
	pub states: Vec<LiveState>,
	/// When they were last asked for, as the app's [`Time<Real>`] elapsed.
	asked: Option<Duration>,
	/// Whether an answer is awaited.
	asking: bool,
}

impl LiveStates {
	/// How long a fetch stands while a list is on a surface.
	pub const EVERY: Duration = Duration::from_secs(10);

	/// The state of the session `runner` on `machine` has with `plan`. A
	/// runner's last word on another plan is no word on this one.
	pub fn of(
		&self,
		runner: &str,
		machine: &str,
		plan: &str,
	) -> Option<&LiveState> {
		self.states.iter().find(|live| {
			(&*live.runner, &*live.machine, &*live.plan)
				== (runner, machine, plan)
		})
	}
}

/// What a held session last reported of itself.
#[derive(Debug, Clone, Component)]
pub(crate) struct ReportedState {
	state: SessionState,
	at: Duration,
	/// Whether its report is on its way, a session having one at a time so
	/// none arrives after a later one.
	sending: bool,
	/// Whether its last report failed, so it is sent again.
	failed: bool,
}

impl ReportedState {
	/// How long after a report that failed the next is sent.
	const RETRY: Duration = Duration::from_secs(60);
	/// How often a running session is reported again. The script sends one
	/// that says nothing new only as often as the list needs.
	const EVERY: Duration = Duration::from_secs(10 * 60);
}

/// The factory's script, `None` where it has none, ie a test's.
fn script(factory: &Path) -> Option<PathBuf> {
	let script = factory.join(".agents/scripts/live-state.py");
	script.exists().then_some(script)
}

/// Report each held session's state as it changes, one that failed to send
/// again after [`ReportedState::RETRY`] and a running one each
/// [`ReportedState::EVERY`], so every machine's list shows it. One whose plan
/// was set down is reported no more, `plan.sh` having cleared it.
pub(crate) fn report_live_states(
	mut commands: Commands,
	time: Res<Time<Real>>,
	services: Query<&RunnerSessions>,
	sessions: Query<(
		Entity,
		&RunnerSession,
		&SessionState,
		&ChildOf,
		Option<&ReportedState>,
	)>,
) -> Result {
	for (entity, session, state, parent, reported) in &sessions {
		let due = reported.is_none_or(|reported| {
			let again = match (reported.failed, state) {
				(true, _) => Some(ReportedState::RETRY),
				(false, SessionState::Running) => Some(ReportedState::EVERY),
				(false, _) => None,
			};
			!reported.sending
				&& (reported.state != *state
					|| again.is_some_and(|again| {
						time.elapsed() - reported.at >= again
					}))
		});
		if !due {
			continue;
		}
		let Ok(service) = services.get(parent.parent()) else {
			continue;
		};
		if !service.holds(session) {
			continue;
		}
		let Some(script) = script(&service.factory()?) else {
			continue;
		};
		let report = ChildProcess::new(script.to_string_lossy().to_string())
			.with_args([
				"report",
				session.runner.as_str(),
				session.plan.as_str(),
				state.as_str(),
			])
			.with_env(
				"FACTORY_RUNNERS",
				service.root().to_string_lossy().to_string(),
			);
		commands
			.entity(entity)
			.insert(ReportedState {
				state: *state,
				at: time.elapsed(),
				sending: true,
				failed: false,
			})
			.queue(move |mut entity: EntityWorldMut| {
				entity.run_async(async move |session| -> Result {
					let sent = report.run_async().await;
					if let Err(err) = &sent {
						warn!("a session's state was not reported: {err}");
					}
					let failed = sent.is_err();
					session
						.with_world(move |world, entity| {
							if let Some(mut reported) =
								world.get_mut::<ReportedState>(entity)
							{
								reported.sending = false;
								reported.failed = failed;
							}
						})
						.await
				});
			});
	}
	Ok(())
}

/// Fetch every session's state while a [`SessionList`] is on a surface, one
/// fetch at a time, keeping the last where one fails.
pub(crate) fn fetch_live_states(
	mut commands: Commands,
	time: Res<Time<Real>>,
	lists: Query<(), With<DrawnSessions>>,
	mut services: Query<(Entity, &RunnerSessions, &mut LiveStates)>,
) -> Result {
	if lists.is_empty() {
		return Ok(());
	}
	for (entity, service, mut live) in &mut services {
		if live.asking
			|| live
				.asked
				.is_some_and(|asked| time.elapsed() - asked < LiveStates::EVERY)
		{
			continue;
		}
		let Some(script) = script(&service.factory()?) else {
			continue;
		};
		live.asked = Some(time.elapsed());
		live.asking = true;
		let list = ChildProcess::new(script.to_string_lossy().to_string())
			.with_args(["list", "json"]);
		commands
			.entity(entity)
			.queue(move |mut entity: EntityWorldMut| {
				entity.run_async(async move |service| -> Result {
					let states = async {
						json_ext::from_str::<Vec<LiveState>>(
							&list.run_async_stdout().await?,
						)
					}
					.await;
					service
						.with_world(|world, entity| {
							let Some(mut live) =
								world.get_mut::<LiveStates>(entity)
							else {
								return;
							};
							live.asking = false;
							match states {
								Ok(states) => live.states = states,
								Err(err) => {
									warn!(
										"the live states were not read: {err}"
									)
								}
							}
						})
						.await
				});
			});
	}
	Ok(())
}
