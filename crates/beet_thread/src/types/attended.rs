//! Whether a held thread is attended, as actions its tree can place: the
//! words are the model's, defined once in the [`table`](crate::table)
//! module docs.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;

/// `<Attended/>`: a condition passing while its held thread is attended, a
/// window other than its canonical one joined onto it, and failing
/// otherwise, at once.
///
/// It stops a behavior between turns, never mid turn: a failing condition
/// ends the `Repeat`, as any failing step of a `Sequence` under a
/// `Fallback` does.
///
/// ```bsx
/// <Fallback>
///     <Repeat><Sequence> ..the agent's turn.. <Attended/> ..the person's turn.. </Sequence></Repeat>
///     <EndWith/>
/// </Fallback>
/// ```
///
/// ## Errors
///
/// Errors outside a held thread ([`HoldThread`]), since a window held
/// otherwise is its thread's only view and would never read as attended.
#[action]
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn Attended(cx: ActionContext) -> Result<Outcome> {
	let root = HeldThread::of_behavior(&cx.caller, "<Attended/>").await?;
	match HeldThread::attended(&cx.world(), root).await? {
		true => Outcome::PASS,
		false => Outcome::FAIL,
	}
	.xok()
}

/// `<UntilUnattended linger="30s"/>`: a wait passing once its held thread
/// has been unattended for `linger`, the same wait the holder makes before
/// it stops a thread ([`HoldUntil::Unattended`]).
///
/// Raced against the turns of a thread held `until:Finished`, it stops a
/// behavior mid turn, then lets it tidy up: a `Race` drops the loser, whose
/// turn closes as interrupted.
///
/// ```bsx
/// <Sequence>
///     <Race>
///         <Repeat>..the turns..</Repeat>
///         <UntilUnattended linger="30s"/>
///     </Race>
///     ..write the notes..
/// </Sequence>
/// ```
///
/// ## Errors
///
/// Errors outside a held thread ([`HoldThread`]), and once it is torn down.
#[action(no_default)]
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn UntilUnattended(
	/// How long the thread is unattended before it passes.
	#[field]
	linger: Duration,
	cx: ActionContext,
) -> Result<Outcome> {
	let root =
		HeldThread::of_behavior(&cx.caller, "<UntilUnattended/>").await?;
	HeldThread::unattended_for(&cx.world(), root, linger).await?;
	Outcome::PASS.xok()
}

impl Default for UntilUnattended {
	fn default() -> Self {
		Self {
			linger: HoldUntil::DEFAULT_LINGER,
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::types::hold_thread::held_test::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// An agent's turn raced against the thread going unattended, then a
	/// step after the race.
	const RACE: &str = r#"
<Thread {Sequence}>
	<Race>
		<CreateActor name="Agent" kind="Agent" {MockPostStreamer{script:[Hold("thinking")]}}/>
		<UntilUnattended linger="0s"/>
	</Race>
	<CreateActor name="Scribe" kind="Agent" {MockPostStreamer{custom_response:"notes"}}/>
</Thread>
"#;

	/// An agent's turns, the thread's being attended checked between them.
	const BETWEEN: &str = r#"
<Thread {Sequence}>
	<Fallback>
		<Repeat><Sequence>
			<CreateActor name="Agent" kind="Agent" {MockPostStreamer{script:[Hold("one"), Hold("two")]}}/>
			<Attended/>
		</Sequence></Repeat>
		<EndWith/>
	</Fallback>
</Thread>
"#;

	async fn app() -> (App, Entity, BlobStore) {
		url_space(
			&[("Race.bsx", RACE), ("Between.bsx", BETWEEN)],
			r#"
<Route path="race/:topic" {(MountThreadStore{path:"race/{topic}"}, HoldThread{source:Document("Race.bsx"), until:Finished})}/>
<Route path="between/:topic" {(MountThreadStore{path:"between/{topic}"}, HoldThread{source:Document("Between.bsx"), until:Finished})}/>
"#,
		)
		.await
	}

	/// A tree racing its turns against `<UntilUnattended/>` under
	/// `until:Finished` closes the turn in flight as interrupted, then runs
	/// the step after the race before it is torn down.
	#[beet_core::test]
	async fn until_unattended_stops_mid_turn() {
		let (mut app, router, store) = app().await;
		let route = route(&mut app, "race/{topic}");
		let window = visit(&mut app, router, route, request("race", "rust"))
			.await
			.unwrap();
		pump_until(&mut app, "streamed", |world| {
			streams(world, window, "thinking")
		});
		app.world_mut().entity_mut(window).despawn();
		pump_until(&mut app, "torn down", |world| held(world).is_empty());
		texts(&stored(&store, "race/rust").await[0].1).xpect_eq(vec![
			"thinking (Interrupted)".to_string(),
			"notes".to_string(),
		]);
	}

	/// A tree checking `<Attended/>` between its turns ends at the turn
	/// boundary once unattended, never mid turn.
	#[beet_core::test]
	async fn attended_stops_between_turns() {
		let (mut app, router, store) = app().await;
		let route = route(&mut app, "between/{topic}");
		let window = visit(&mut app, router, route, request("between", "rust"))
			.await
			.unwrap();
		pump_until(&mut app, "streamed", |world| streams(world, window, "one"));
		app.world_mut().entity_mut(window).despawn();
		pump_for(&mut app, Duration::from_millis(100));
		let canonical = canonical(app.world_mut());
		streams(app.world(), canonical, "one").xpect_true();
		release(app.world_mut());
		pump_until(&mut app, "torn down", |world| held(world).is_empty());
		texts(&stored(&store, "between/rust").await[0].1)
			.xpect_eq(vec!["one".to_string()]);
	}

	/// `<Attended/>` outside a held thread errors naming `HoldThread`, since
	/// a window held otherwise is its thread's only view.
	#[beet_core::test]
	async fn attended_outside_a_hold_errors() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let thread = app
			.world_mut()
			.spawn((Thread::default(), Sequence::new(), RunThread, children![
				ThreadActor::user(),
				Attended
			]))
			.id();
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| {
				world
					.entity(thread)
					.call::<Request, Outcome>(Request::default())
					.await
			})
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`HoldThread`");
	}
}
