//! Turning a start into a run: the [`CallOnStart`] verb calls an entity's action
//! when the run it lives under starts.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;

/// Start verb: when a swept run start reaches this entity, call this entity's
/// action with the start request, detached.
///
/// The [`CallOnReady`] counterpart for the other lifecycle edge, and the same
/// shape: `Ready` sweeps a loaded subtree, and a run root declaring
/// [`SweepDescendants`] sweeps its [`StartRunning<Request>`] over the started
/// one, so each verb sits on the action it drives and observes its own entity.
/// The sweep never leaves its root's subtree, which is what keeps co-resident
/// entries from starting each other's work. The declaration is deliberate: a
/// root without it fires its start on itself alone, and this verb never hears
/// it.
///
/// ```bsx
/// <CallOnReady {(TuiServer, HttpServer, SweepDescendants)}>  // the run
///     <Router>
///         <Route path="/">..</Route>            // what it serves
///         <Repeat {CallOnStart}>..</Repeat>     // what it drives alongside
///     </Router>
/// </CallOnReady>
/// ```
///
/// Nothing awaits the call: it is made with a handler of its own
/// ([`OutHandler::default`]), so it is one of the entity's [`ActionCalls`]
/// and no task holds it. A finite behavior completes while the servers keep
/// serving, an endless one simply never returns, and only a despawn or an
/// [`InterruptRun`] above it stops it. It owns no action slot and never writes
/// [`AppExit`]: process lifetime belongs to the run, not to what it started.
///
/// The call resolves whichever shape the entity serves:
///
/// - `Request -> Outcome`, for a behavior whose start depends on the request
///   (a thread reading `--new`)
/// - `Request -> Response`, for a second server the run keeps, ie one its
///   operator alone reaches, `<HttpServer unix_socket=".." {CallOnStart}>`
/// - `() -> Outcome`, a plain behavior
///
/// The outcome is the behavior's own; nothing above a start consumes it, so
/// only an error propagates, through the world's error handler. An [`Inert`]
/// subtree starts nothing.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::observe(on_start_call))]
pub struct CallOnStart;

/// On the start sweep reaching this entity, call its action with the start
/// request, so a parked behavior never holds the sweep up, unless the subtree
/// is [`Inert`]. A run announces its own start here too, which starts nothing.
fn on_start_call(
	ev: On<StartRunning<Request>>,
	inert: AncestorQuery<(), With<Inert>>,
	metas: Query<&ActionMeta>,
	running: Query<(), Or<(With<Running<Response>>, With<Running<Outcome>>)>>,
	mut commands: Commands,
) -> Result {
	if inert.contains(ev.entity) || running.contains(ev.entity) {
		return Ok(());
	}
	let parts = ev.with(|request| request.parts().clone())?;
	let mut entity = commands.entity(ev.entity);
	let request = Request::from_parts(parts, default());
	match metas.get(ev.entity) {
		Ok(meta) if meta.matches::<Request, Outcome>() => {
			entity.call::<Request, Outcome>(request, OutHandler::default())
		}
		Ok(meta) if meta.matches::<Request, Response>() => {
			entity.call::<Request, Response>(request, OutHandler::default())
		}
		_ => entity.call::<(), Outcome>((), OutHandler::default()),
	}
	Ok(())
}

#[cfg(test)]
mod test {
	use super::*;

	/// Sweep a start over a root holding one [`CallOnStart`] behavior, `extra`
	/// on the root, answering whether the behavior ran.
	fn ran_under(extra: impl Bundle) -> bool {
		let ran = Store::new(false);
		let recorded = ran.clone();
		let mut world =
			(MinimalPlugins, AsyncPlugin, ActionPlugin).into_world();
		world
			.spawn((
				extra,
				SweepDescendants::<StartRunning<Request>>::default(),
				children![(
					CallOnStart,
					Action::<(), Outcome>::new_pure(
						move |_: ActionContext| -> Result<Outcome> {
							recorded.set(true);
							Outcome::PASS.xok()
						}
					),
				)],
			))
			.trigger(|entity| StartRunning::new(entity, Request::default()));
		world.flush();
		world.update_local();
		ran.get()
	}

	/// A run starts the server beneath it, once.
	#[beet_core::test]
	fn starts_a_server() {
		let started = Store::new(0);
		let recorded = started.clone();
		let mut world =
			(MinimalPlugins, AsyncPlugin, ActionPlugin).into_world();
		let root = world
			.spawn((
				SweepDescendants::<StartRunning<Request>>::default(),
				children![(
					CallOnStart,
					ContinueRun::<Request, Response>::default(),
				)],
			))
			.id();
		let server = world.entity(root).get::<Children>().unwrap()[0];
		world.entity_mut(server).observe(
			move |ev: On<StartRunning<Request>>| -> Result {
				if ev.with(|request| request.has_param("port"))? {
					recorded.set(recorded.get() + 1);
				}
				OK
			},
		);
		world.entity_mut(root).trigger(|entity| {
			StartRunning::new(
				entity,
				Request::default().with_param("port", "1"),
			)
		});
		world.flush();
		world.update_local();
		world
			.entity(server)
			.contains::<Running<Response>>()
			.xpect_true();
		// the sweep's, then the run's own
		started.get().xpect_eq(2);
	}

	/// A start reaches its verb, and none in an [`Inert`] subtree.
	#[beet_core::test]
	fn an_inert_subtree_starts_nothing() {
		ran_under(()).xpect_true();
		ran_under(Inert).xpect_false();
	}
}
