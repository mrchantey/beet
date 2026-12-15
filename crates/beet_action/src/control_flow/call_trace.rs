//! [`CallTrace`], every call of the actions beneath it reported as it begins
//! and ends on its clock.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::atomic::AtomicUsize;
use bevy::platform::sync::atomic::Ordering;
use core::time::Duration;

/// Above an action, makes each call of it report when it began and when it
/// ended on its clock, a [`TracedCall`] triggered on this entity, so a
/// recording sees every call a run makes, an instant one beginning and
/// ending at once.
///
/// [`Action::call`] and the call's [`OutHandler`] are the two points every
/// call passes, each reading a count of the traces anywhere first, so a
/// world with none pays one read per call and triggers nothing.
///
/// ```
/// # use beet_action::prelude::*;
/// # use beet_core::prelude::*;
/// # use core::time::Duration;
/// let mut world = (AsyncPlugin, ActionPlugin).into_world();
/// let calls = Store::<Vec<CallChange>>::default();
/// let store = calls.clone();
/// let trace = world
/// 	.spawn(CallTrace)
/// 	.observe(move |ev: On<TracedCall>| store.push(ev.change))
/// 	.id();
/// world
/// 	.spawn((ChildOf(trace), EndWith::new(Outcome::PASS)))
/// 	.call_blocking::<(), Outcome>(())
/// 	.unwrap();
/// calls.get().xpect_eq(vec![
/// 	CallChange::Began(Duration::ZERO),
/// 	CallChange::Ended(Duration::ZERO),
/// ]);
/// ```
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = CallTrace::on_add, on_remove = CallTrace::on_remove)]
pub struct CallTrace;

/// One call beneath a [`CallTrace`] beginning or ending, triggered on the
/// trace.
#[derive(Debug, Clone, EntityEvent)]
pub struct TracedCall {
	/// The trace above the action.
	#[event_target]
	pub trace: Entity,
	/// The action called.
	pub action: Entity,
	/// Which call of it this is, the same as it begins and ends, so two
	/// calls of one action running at once are told apart.
	pub call: usize,
	/// Whether it began or ended, and when on its clock.
	pub change: CallChange,
}

/// When a [`TracedCall`] began or ended, on the clock its action keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallChange {
	/// The call began.
	Began(Duration),
	/// The call's output was delivered.
	Ended(Duration),
}

/// How many traces exist anywhere, read before every call.
static TRACES: AtomicUsize = AtomicUsize::new(0);

/// The last call numbered.
static CALLS: AtomicUsize = AtomicUsize::new(0);

impl CallTrace {
	fn on_add(_world: DeferredWorld, _cx: HookContext) {
		TRACES.fetch_add(1, Ordering::Relaxed);
	}

	fn on_remove(_world: DeferredWorld, _cx: HookContext) {
		TRACES.fetch_sub(1, Ordering::Relaxed);
	}

	/// `call` reporting as it begins and ends to the trace above its action,
	/// itself where no trace exists anywhere.
	pub(crate) fn traced<'w, 's, In, Out: 'static>(
		mut call: ActionCall<'w, 's, In, Out>,
	) -> ActionCall<'w, 's, In, Out> {
		if TRACES.load(Ordering::Relaxed) == 0 {
			return call;
		}
		let action = call.caller;
		let id = CALLS.fetch_add(1, Ordering::Relaxed);
		call.commands.commands.queue(move |world: &mut World| {
			Self::report(world, action, id, CallChange::Began)
		});
		let delivered = core::mem::take(&mut call.out_handler);
		let cancel_token = delivered.cancel_token();
		call.out_handler = OutHandler::new(move |mut commands, result| {
			commands.commands.queue(move |world: &mut World| {
				Self::report(world, action, id, CallChange::Ended)
			});
			delivered.call(commands, result)
		})
		.with_cancel_token(cancel_token);
		call
	}

	/// Triggers the change of call `id` of `action` on the trace above it,
	/// timed by its clock, where it has both.
	fn report(
		world: &mut World,
		action: Entity,
		id: usize,
		change: fn(Duration) -> CallChange,
	) {
		let found = world
			.with_state::<(AncestorQuery<(), With<CallTrace>>, ClockQuery), _>(
				|(traces, clocks)| {
					(traces.get_entity(action).ok(), clocks.now(action).ok())
				},
			);
		if let (Some(trace), Some(now)) = found {
			world.trigger(TracedCall {
				trace,
				action,
				call: id,
				change: change(now),
			});
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use core::time::Duration;

	/// Every report the trace hears, by action.
	fn hear(
		world: &mut World,
		trace: Entity,
	) -> Store<Vec<(Entity, CallChange)>> {
		let heard = Store::<Vec<(Entity, CallChange)>>::default();
		let store = heard.clone();
		world.entity_mut(trace).observe(move |ev: On<TracedCall>| {
			store.push((ev.action, ev.change))
		});
		heard
	}

	/// A sequence and each child, every one called, beginning and ending in
	/// the order they ran.
	#[beet_core::test]
	async fn reports_every_call_beneath_it() {
		let mut world = (AsyncPlugin, ActionPlugin).into_world();
		let trace = world.spawn(CallTrace).id();
		let heard = hear(&mut world, trace);
		let sequence = world
			.spawn((ChildOf(trace), Sequence::new(), children![
				EndWith::new(Outcome::PASS),
				EndWith::new(Outcome::PASS),
			]))
			.id();
		let children = world
			.get::<Children>(sequence)
			.unwrap()
			.iter()
			.collect::<Vec<_>>();
		world
			.entity_mut(sequence)
			.call::<(), Outcome>(())
			.await
			.unwrap();
		let zero = Duration::ZERO;
		heard.get().xpect_eq(vec![
			(sequence, CallChange::Began(zero)),
			(children[0], CallChange::Began(zero)),
			(children[0], CallChange::Ended(zero)),
			(children[1], CallChange::Began(zero)),
			(children[1], CallChange::Ended(zero)),
			(sequence, CallChange::Ended(zero)),
		]);
	}

	/// With no trace above it a call triggers nothing.
	#[beet_core::test]
	async fn a_world_with_no_trace_hears_nothing() {
		let mut world = (AsyncPlugin, ActionPlugin).into_world();
		let heard = Store::<usize>::default();
		let store = heard.clone();
		world.add_observer(move |_: On<TracedCall>| store.set(store.get() + 1));
		world
			.spawn(EndWith::new(Outcome::PASS))
			.call::<(), Outcome>(())
			.await
			.unwrap();
		heard.get().xpect_eq(0);
	}
}
