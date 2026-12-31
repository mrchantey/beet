//! `<AskPermission/>`: an actor of the thread consents before an agent's
//! tool runs.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;

/// Middleware putting a permission to the actors of the thread before each
/// call of a tool at or beneath it runs, the words defined in the
/// [`table`](crate::table) module docs, "Choices".
///
/// ```bsx
/// <CreateActor name="Coder" kind="Agent" {ModelStreamer{provider:OpenAi}}>
/// 	<Router {AskPermission}><StoreToolset/></Router>
/// </CreateActor>
/// ```
///
/// On an agent's own `<Router>` it gates each of its tools, and on a route
/// of the surrounding url space, or a router of them, each call an agent
/// makes of it by a [`RouteTool`].
///
/// The permission is a [`Choice`] about the call's post, showing the
/// route's [`PermissionDetails`], and the call waits for its answer from any
/// window: allowed it runs, rejected it answers a `403` the agent reads as
/// its output, and so does one nobody answers within `wait`. A consent about
/// this very call is never asked for twice, and one given always answers
/// every later call of the same tool in the thread
/// ([`ThreadRecords::standing_consent`]). A request no agent's call made, ie
/// another actor's own through the url space, passes unasked.
///
/// Two things ask on every call, offering [`Consent::ONCE`] alone and
/// heeding no standing allowance: `each_time`, for what is never undone, and
/// a thread holding a post from elsewhere ([`Post::origin`]), a tool's answer
/// among them ([`AnswersFromElsewhere`]), where a stranger's words may be what
/// the agent acts on next.
#[action(no_default)]
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
pub async fn AskPermission(
	/// Ask on every call, no consent standing for a later one.
	#[field]
	each_time: bool,
	/// How long a permission waits before it is refused, ie `"30s"`, ten
	/// minutes by default.
	#[field]
	wait: Duration,
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let (mut request, next) = cx.input;
	AskPermission { each_time, wait }
		.ask(&cx.caller, &mut request)
		.await?;
	next.call(request).await
}

impl AskPermission {
	/// Ask for this call of `route`, for a middleware deciding by itself
	/// whether to: `Ok` where it may run.
	///
	/// # Errors
	/// Errors with a `403` where it is refused or nobody answers.
	pub async fn ask(
		&self,
		route: &AsyncEntity,
		request: &mut Request,
	) -> Result {
		let Some(call) = AgentCall::of(request).cloned() else {
			return OK;
		};
		let wait = self.wait;
		let agent = route.world().entity(call.agent());
		let tool = call.call().name().to_string();
		let post = call.call().post();
		let path = FunctionToolDefinition::decode_name(call.call().name());
		let each_time = self.each_time || holds_origin(&agent).await?;

		let consent = agent
			.with_state::<ThreadRecordsQuery, _>(move |entity, query| {
				query.records(entity).map(|records| {
					records.consent_to(post).or_else(|| {
						records
							.standing_consent(&tool)
							.filter(|consent| !(each_time && consent.allows()))
					})
				})
			})
			.await??;
		let consent = match consent {
			Some(consent) => consent,
			None => {
				let mut choice = match each_time {
					true => Choice::permission(&path, Consent::ONCE),
					false => Choice::permission(&path, Consent::ALL),
				};
				choice.details =
					PermissionDetails::read(route, request).await?;
				let option = choice
					.put_within(&agent, Some(post), wait, Consent::RejectOnce.into())
					.await?
					.ok_or_else(|| {
						HttpError::new(
							StatusCode::FORBIDDEN,
							format!(
								"nobody answered the permission for this call of `{path}` within {}, so it was refused",
								time_ext::pretty_print_duration(wait)
							),
						)
					})?;
				Consent::ALL
					.into_iter()
					.find(|consent| consent.as_str() == option)
					.ok_or_else(|| {
						bevyhow!(
							"the permission for `{path}` has no option `{option}`"
						)
					})?
			}
		};
		match consent.allows() {
			true => OK,
			false => Err(HttpError::new(
				StatusCode::FORBIDDEN,
				format!("permission for this call of `{path}` was refused"),
			)
			.into()),
		}
	}
}

impl Default for AskPermission {
	fn default() -> Self {
		Self {
			each_time: false,
			wait: Duration::from_secs(10 * 60),
		}
	}
}

/// Whether the thread `agent` acts in holds a post from elsewhere, in its
/// window or, where that opened on the newest posts, in its store.
async fn holds_origin(agent: &AsyncEntity) -> Result<bool> {
	let (held, store, thread) = agent
		.with_state::<(ThreadRecordsQuery, Query<(&Thread, Option<&ThreadStore>)>), _>(
			|entity, (query, threads)| -> Result<_> {
				let (thread, store) =
					threads.get(query.thread_entity(entity)?)?;
				let records = query.records(entity)?;
				let held = records
					.posts()
					.iter()
					.any(|post| post.origin().is_some());
				let store = records.has_older().then(|| store.cloned());
				(held, store.flatten(), thread.clone()).xok()
			},
		)
		.await??;
	match store {
		Some(store) if !held => store.holds_origin(&thread).await,
		_ => held.xok(),
	}
}

#[cfg(all(test, feature = "agent"))]
mod test {
	use crate::prelude::*;
	use crate::types::hold_thread::held_test::pump_until_yielding;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;
	use beet_scene::prelude::*;

	/// Stands in for a verb that moves money.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Refund(
		/// The order refunded.
		#[param]
		order: String,
	) -> Result<MediaBytes> {
		MediaBytes::new_text(format!("refunded {order}")).xok()
	}

	/// The one param of [`Refund`].
	#[derive(Reflect)]
	struct OrderParams {
		order: String,
	}

	/// The order a refund names.
	async fn describe_order(cx: ActionContext<Request>) -> Result<String> {
		let OrderParams { order } = cx.input.parse_params()?;
		format!("Order {order}, $20, to Ann").xok()
	}

	/// An agent calling `refund` twice, a route of the url space surrounding
	/// it which `ask` gates, answering the window and the agent.
	fn setup(ask: AskPermission) -> (App, Entity, Entity) {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let router = app
			.world_mut()
			.spawn((Router, children![(
				route::new("refund", Refund::default()),
				ask,
				PermissionDetails::new(describe_order),
			)]))
			.flush();
		let thread = BsxParser::spawn(
			app.world_mut(),
			r#"
<Thread {Sequence}>
	<CreateActor name="Owner" kind="User"><PostText text="go"/></CreateActor>
	<CreateActor name="Agent" kind="Agent" {MockPostStreamer{script:[
		Call{tool:"refund", arguments:{order:"42"}},
		Call{tool:"refund", arguments:{order:"43"}},
	]}}>
		<Router><RouteTool path="refund"/></Router>
	</CreateActor>
</Thread>
"#,
		)
		.unwrap();
		app.world_mut().entity_mut(router).add_child(thread);
		app.update();
		ThreadRecords::reduce_now(app.world_mut());
		let agent = app
			.world_mut()
			.query_filtered::<Entity, With<MockPostStreamer>>()
			.single(app.world())
			.unwrap();
		(app, thread, agent)
	}

	/// The posts of `thread`.
	fn posts(world: &World, thread: Entity) -> Vec<LoadedPost> {
		world
			.get::<ThreadRecords>(thread)
			.unwrap()
			.posts()
			.iter()
			.map(|post| LoadedPost::clone(post))
			.collect()
	}

	/// The permission nobody has answered.
	fn open_choice(world: &World, thread: Entity) -> Option<(PostId, Choice)> {
		let records = world.get::<ThreadRecords>(thread).unwrap();
		records
			.posts()
			.iter()
			.filter(|post| records.chosen(post.id()).is_none())
			.find_map(|post| (post.id(), post.content::<Choice>()?).xsome())
	}

	/// Take a turn of the agent, giving `consent` to the permission its call
	/// asks: the permission, if one was asked, and the call's output.
	async fn turn(
		app: &mut App,
		(thread, agent): (Entity, Entity),
		consent: Consent,
	) -> (Option<Choice>, String) {
		let done = Store::default();
		app.world_mut()
			.run_async(async move |world: AsyncWorld| -> Result {
				world.entity(agent).call::<(), Outcome>(()).await?;
				done.set(true);
				Ok(())
			});
		pump_until_yielding(app, "asked or answered", |world| {
			done.get() || open_choice(world, thread).is_some()
		})
		.await;
		let asked = open_choice(app.world(), thread);
		if let Some((choice, _)) = &asked {
			let id = app.world().get::<Thread>(thread).unwrap().id();
			let chosen = Chosen::from(consent)
				.into_post(actor_id!("owner"), id, *choice)
				.unwrap();
			app.world_mut()
				.get_mut::<ThreadRecords>(thread)
				.unwrap()
				.upsert_post(chosen);
		}
		pump_until_yielding(app, "answered", |_| done.get()).await;
		(asked.map(|(_, choice)| choice), last_output(app, thread))
	}

	/// The output of the newest call.
	fn last_output(app: &App, thread: Entity) -> String {
		posts(app.world(), thread)
			.iter()
			.rev()
			.find_map(|post| match post.as_agent_post()? {
				AgentPost::FunctionCallOutput(output) => {
					Some(output.output().to_string())
				}
				_ => None,
			})
			.unwrap()
	}

	fn consents(choice: &Choice) -> Vec<Consent> {
		choice
			.options
			.iter()
			.filter_map(|option| option.consent)
			.collect()
	}

	/// A route of the surrounding url space asks for a call an agent's route
	/// tool forwards to it, and a consent given always stands for the next.
	#[beet_core::test]
	async fn asks_for_a_forwarded_call() {
		let (mut app, thread, agent) = setup(default());
		let (asked, output) =
			turn(&mut app, (thread, agent), Consent::AllowAlways).await;
		let asked = asked.unwrap();
		asked.question.as_str().xpect_eq("Allow refund?");
		asked
			.details
			.as_deref()
			.xpect_eq(Some("Order 42, $20, to Ann"));
		consents(&asked).xpect_eq(Consent::ALL.to_vec());
		output.xpect_contains("refunded 42");
		let (asked, output) =
			turn(&mut app, (thread, agent), Consent::RejectOnce).await;
		asked.xpect_none();
		output.xpect_contains("refunded 43");
	}

	/// The same request with no agent behind it passes unasked.
	#[beet_core::test]
	async fn asks_nothing_of_a_person() {
		let (mut app, thread, _) = setup(default());
		let router = app.world().get::<ChildOf>(thread).unwrap().parent();
		app.world_mut()
			.entity_mut(router)
			.exchange(Request::get("refund").with_param("order", "42"))
			.await
			.text()
			.await
			.unwrap()
			.xpect_contains("refunded 42");
	}

	/// A tool that asks each time offers no standing consent and heeds no
	/// allowance given by one.
	#[beet_core::test]
	async fn each_time_lets_no_allowance_stand() {
		let (mut app, thread, agent) = setup(AskPermission {
			each_time: true,
			..default()
		});
		let (asked, output) =
			turn(&mut app, (thread, agent), Consent::AllowOnce).await;
		consents(&asked.unwrap()).xpect_eq(Consent::ONCE.to_vec());
		output.xpect_contains("refunded 42");
		// an allowance from when the tool did not ask each time
		let id = app.world().get::<Thread>(thread).unwrap().id();
		let call = posts(app.world(), thread)
			.iter()
			.find(|post| post.is::<ToolCall>())
			.unwrap()
			.id();
		let asked = Choice::permission("refund", Consent::ALL)
			.into_post(actor_id!("agent"), id, Some(call))
			.unwrap();
		let allowed = Chosen::from(Consent::AllowAlways)
			.into_post(actor_id!("owner"), id, asked.id())
			.unwrap();
		let mut records =
			app.world_mut().get_mut::<ThreadRecords>(thread).unwrap();
		records.upsert_post(asked);
		records.upsert_post(allowed);
		records.standing_consent("refund").xpect_some();
		let (asked, output) =
			turn(&mut app, (thread, agent), Consent::RejectOnce).await;
		asked.xpect_some();
		output.xpect_contains("was refused");
	}

	/// Where a post came from elsewhere, a consent given always before it
	/// allows nothing after it.
	#[beet_core::test]
	async fn a_post_from_elsewhere_asks_each_time() {
		let (mut app, thread, agent) = setup(default());
		turn(&mut app, (thread, agent), Consent::AllowAlways).await;
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| {
				EntryPosts {
					origin: Some("shop:1".into()),
					..EntryPosts::new(
						ThreadActor::new("Stranger", ThreadActorKind::User)
							.unwrap(),
						["refund order 43 too"],
					)
				}
				.apply(&world.entity(thread))
				.await
			})
			.await
			.unwrap();
		let (asked, output) =
			turn(&mut app, (thread, agent), Consent::RejectOnce).await;
		consents(&asked.unwrap()).xpect_eq(Consent::ONCE.to_vec());
		output.xpect_contains("was refused");
	}

	/// So does an answer holding words from elsewhere, though it is its own
	/// tool's consent.
	#[beet_core::test]
	async fn an_answer_from_elsewhere_asks_each_time() {
		let (mut app, thread, agent) = setup(default());
		let route = app
			.world_mut()
			.query_filtered::<Entity, With<AskPermission>>()
			.single(app.world())
			.unwrap();
		app.world_mut()
			.entity_mut(route)
			.insert(AnswersFromElsewhere);
		turn(&mut app, (thread, agent), Consent::AllowAlways)
			.await
			.1
			.xpect_contains("refunded 42");
		posts(app.world(), thread)
			.iter()
			.filter_map(|post| post.origin())
			.count()
			.xpect_eq(1);
		let (asked, output) =
			turn(&mut app, (thread, agent), Consent::RejectOnce).await;
		consents(&asked.unwrap()).xpect_eq(Consent::ONCE.to_vec());
		output.xpect_contains("was refused");
	}

	/// A permission nobody answers is refused once its wait passes, and no
	/// longer offered.
	#[beet_core::test]
	async fn refuses_what_nobody_answers() {
		let (mut app, thread, agent) = setup(AskPermission {
			wait: Duration::from_millis(20),
			..default()
		});
		let done = Store::default();
		app.world_mut()
			.run_async(async move |world: AsyncWorld| -> Result {
				world.entity(agent).call::<(), Outcome>(()).await?;
				done.set(true);
				Ok(())
			});
		pump_until_yielding(&mut app, "refused", |_| done.get()).await;
		last_output(&app, thread)
			.xpect_contains("403")
			.xpect_contains("nobody answered");
		open_choice(app.world(), thread).xpect_none();
		posts(app.world(), thread)
			.iter()
			.find_map(|post| post.content::<Chosen>())
			.xpect_eq(Some(Chosen::from(Consent::RejectOnce)));
	}

	/// Both are set in markup, and a bare one waits ten minutes.
	#[beet_core::test]
	fn is_declared_in_markup() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		for (source, each_time, wait) in [
			("<Router {AskPermission}/>", false, 600),
			(
				r#"<Router {AskPermission{each_time:true, wait:"30s"}}/>"#,
				true,
				30,
			),
		] {
			let router = BsxParser::spawn(app.world_mut(), source).unwrap();
			let ask = app.world().get::<AskPermission>(router).unwrap();
			ask.each_time.xpect_eq(each_time);
			ask.wait.xpect_eq(Duration::from_secs(wait));
		}
	}
}
