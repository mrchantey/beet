//! Group-run routes: a route whose endpoint is a [`RunGroup`], served through an
//! [`ExchangeOverload`] rather than a bespoke wrapper action.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Marker for a route that runs a [`Group`], forward or reversed:
///
/// ```
/// # use beet_action::prelude::*;
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # use beet_router::prelude::*;
/// # let mut world = (AsyncPlugin, RouterPlugin).into_world();
/// let up = world.spawn(Group).id();
/// let down = world.spawn(Group).id();
/// world.spawn((Router, children![
/// 	(
/// 		PathPartial::new("deploy"),
/// 		ExchangeGroup::default(),
/// 		RunGroup::<Request, Response>::new(up),
/// 	),
/// 	(
/// 		PathPartial::new("destroy"),
/// 		ExchangeGroup::forced_by("force"),
/// 		RunGroup::<Request, Response>::reversed(down),
/// 	),
/// ]));
/// ```
///
/// The sibling of [`ExchangeSequence`], and the same shell: route dispatch
/// reaches the run through the required [`ExchangeOverload`], mapping `Pass` to
/// `200` and `Fail` to the failing step's response, and members that carry no
/// action at all (a config block) or a differently-shaped one are skipped via
/// [`BypassErrors`]. What differs is where the steps come from: a sequence runs
/// its children, a group runs its [`Members`], so the steps are authored where
/// they belong rather than under the verb that runs them.
///
/// [`NONE_VALID`](ChildError::NONE_VALID) is deliberately NOT bypassed, for the
/// reason it is not bypassed there either: a run that skipped every member ran
/// nothing, and a `200` for work that never happened is the one outcome worse
/// than a failure. An empty group is a different thing and stays a clean no-op.
///
/// The [`RunGroup`] the route dispatches is taken by value at call time, so the
/// run mode can be decided per request: `force_param` names the flag that
/// switches it to continue-on-failure, which is what `--force` means on a
/// teardown. The flag is data rather than a type, so the group declares it
/// from its own hook.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(
	BypassErrors = BypassErrors(ChildError::NO_ACTION | ChildError::ACTION_MISMATCH),
	RunGroup<Request, Response>,
	ExchangeOverload = group_overload(),
)]
#[component(on_insert = ExchangeGroup::declare_force_param)]
pub struct ExchangeGroup {
	/// The request param that switches this run into continue-on-failure mode,
	/// ie `force` on a teardown. Absent, the run is whatever the [`RunGroup`]
	/// declared.
	pub force_param: Option<SmolStr>,
}

impl ExchangeGroup {
	/// A route whose `param` flag switches the run into continue-on-failure.
	pub fn forced_by(param: impl Into<SmolStr>) -> Self {
		Self {
			force_param: Some(param.into()),
		}
	}

	/// The `on_insert` hook declaring the [`force_param`](Self::force_param)
	/// flag at route reach, re-run when a scene load re-inserts the group.
	fn declare_force_param(mut world: DeferredWorld, cx: HookContext) {
		let Some(flag) = world
			.get::<Self>(cx.entity)
			.and_then(|group| group.force_param.clone())
		else {
			return;
		};
		let field = match Self::force_field(&flag) {
			Ok(field) => field,
			Err(err) => {
				return world.commands().handle_command_error::<Self>(err);
			}
		};
		ParamsScope::Route.queue_push(
			&mut world.commands(),
			cx.entity,
			ParamsDeclaration::named(
				TypeName::of::<Self>().short(),
				[field],
				false,
			),
		);
	}

	/// The force flag named `flag`, a bool.
	fn force_field(flag: &str) -> Result<ParamField> {
		ParamField::of_type::<bool>(flag)?
			.with_description("Keep going past a failing step.")
			.xok()
	}

	/// Whether `params` set the force flag named `flag`, read as a bool, so
	/// `--force=false` does not force.
	fn forced(flag: &str, params: &RequestParams) -> Result<bool> {
		let field = Self::force_field(flag)?;
		let key = SmolStr::from(field.key());
		ParamContract::new([field])
			.resolver()
			.resolve(params)?
			.value
			.0
			.get(key.as_str())
			.is_some_and(|value| *value == Value::Bool(true))
			.xok()
	}
}

impl ExchangeGroup {
	/// Run the route's [`RunGroup`] for `cx`: `Pass` becomes a `200`, `Fail`
	/// the failing step's response. What this shell's overload does, and what
	/// a shell that wraps it (a deploy gated by its credentials) calls once it
	/// has decided the run may go ahead.
	pub async fn run(cx: ActionContext<Request>) -> Result<Response> {
		let forced = match cx
			.caller
			.get(|shell: &ExchangeGroup| shell.force_param.clone())
			.await?
		{
			Some(flag) => Self::forced(&flag, cx.input.params())?,
			None => false,
		};
		// by value, so the request's flag decides this run's mode without
		// editing the route's declaration.
		let mut run = cx
			.caller
			.get(|run: &RunGroup<Request, Response>| run.clone())
			.await?;
		run.continue_on_failure |= forced;
		let caller = cx.caller.clone();
		match caller.call_detached(run.into_action(), cx.input).await {
			Ok(Pass(_)) => Response::ok().xok(),
			Ok(Fail(response)) => response.xok(),
			Err(err) => Err(name_unregistered_members(&caller, err).await),
		}
	}
}

/// The [`ExchangeOverload`] serving dispatch from a [`RunGroup<Request, Response>`],
/// see [`ExchangeGroup::run`].
fn group_overload() -> ExchangeOverload {
	ActionOverload::new(Action::new_async(ExchangeGroup::run))
}

/// Append the names of everything [`Unregistered`] under a failed run's
/// members, the group counterpart of the sequence's descendant sweep: a
/// group's steps are authored anywhere, so what did not link is found through
/// [`Members`] rather than through the group's own hierarchy.
async fn name_unregistered_members(
	caller: &AsyncEntity,
	err: BevyError,
) -> BevyError {
	caller
		.with_state::<(
			UnregisteredQuery,
			Query<&Members>,
			Query<&RunGroup<Request, Response>>,
		), _>(|entity, (unregistered, members, runs)| {
			runs.get(entity)
				.ok()
				.and_then(|run| run.group.clone())
				.and_then(|group| members.get(group).ok())
				.map(|members| {
					members
						.iter()
						.flat_map(|member| unregistered.names(member))
						.map(|name| format!("`{name}`"))
						.collect::<Vec<_>>()
				})
				.unwrap_or_default()
		})
		.await
		.ok()
		.filter(|tags| !tags.is_empty())
		.map(|tags| {
			bevyhow!(
				"{err}\nnote: this binary did not register: {}",
				tags.join(", ")
			)
		})
		.unwrap_or(err)
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	fn router_world() -> World { (AsyncPlugin, RouterPlugin).into_world() }

	/// The force flag is read as a bool, so `--force=false` does not force,
	/// and a value no bool reads is refused rather than taken as presence.
	#[beet_core::test]
	fn force_is_read_as_a_bool() {
		let forced = |args: &str| {
			ExchangeGroup::forced("force", CliArgs::parse(args).params.xref())
		};
		forced("--force").unwrap().xpect_true();
		forced("--force=true").unwrap().xpect_true();
		forced("--force=false").unwrap().xpect_false();
		forced("").unwrap().xpect_false();
		forced("--force=yes").unwrap_err();
	}

	fn passing_step() -> Action<Request, Outcome<Request, Response>> {
		Action::new_pure(|cx: ActionContext<Request>| {
			Outcome::Pass(cx.take()).xok()
		})
	}
	fn failing_step() -> Action<Request, Outcome<Request, Response>> {
		Action::new_pure(|_: ActionContext<Request>| {
			Outcome::<Request, Response>::Fail(Response::from_status(
				StatusCode::IM_A_TEAPOT,
			))
			.xok()
		})
	}

	#[beet_core::test]
	async fn a_passing_group_responds_ok() {
		let mut world = router_world();
		let group = world
			.spawn((Group, children![passing_step(), passing_step()]))
			.flush();
		world
			.spawn((Router::with_defaults(), children![(
				PathPartial::new("run"),
				ExchangeGroup::default(),
				RunGroup::<Request, Response>::new(group),
			)]))
			.exchange(Request::get("run"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
	}

	#[beet_core::test]
	async fn a_failing_member_returns_its_response() {
		let mut world = router_world();
		let group = world
			.spawn((Group, children![
				passing_step(),
				failing_step(),
				passing_step()
			]))
			.flush();
		world
			.spawn((Router::with_defaults(), children![(
				PathPartial::new("run"),
				ExchangeGroup::default(),
				RunGroup::<Request, Response>::new(group),
			)]))
			.exchange(Request::get("run"))
			.await
			.status()
			.xpect_eq(StatusCode::IM_A_TEAPOT);
	}

	/// The declared flag switches the run mode per request, so the same route
	/// serves both `destroy` and `destroy --force`.
	#[beet_core::test]
	async fn the_force_param_continues_past_a_failure() {
		let mut world = router_world();
		let group = world
			.spawn((Group, children![failing_step(), passing_step()]))
			.flush();
		let router = world
			.spawn((Router::with_defaults(), children![(
				PathPartial::new("run"),
				ExchangeGroup::forced_by("force"),
				RunGroup::<Request, Response>::new(group),
			)]))
			.flush();
		// without the flag the failing member's response is the answer
		world
			.entity_mut(router)
			.exchange(Request::get("run"))
			.await
			.status()
			.xpect_eq(StatusCode::IM_A_TEAPOT);
		// with it the run finishes, then reports what failed
		world
			.entity_mut(router)
			.exchange(Request::get("run?force"))
			.await
			.into_result()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("1 failed");
	}

	/// A run over members that are all inert — the shape a lean binary loads an
	/// undeclared deploy verb as — fails rather than serving a `200`, and names
	/// the tags that did not link.
	#[beet_core::test]
	async fn inert_members_fail_loudly() {
		let mut world = router_world();
		let group = world
			.spawn((Group, children![Unregistered::new(
				"TofuApply",
				Value::map()
			)]))
			.flush();
		world
			.spawn((Router::with_defaults(), children![(
				PathPartial::new("deploy"),
				ExchangeGroup::default(),
				RunGroup::<Request, Response>::new(group),
			)]))
			.exchange(Request::get("deploy"))
			.await
			.into_result()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("skipped all 1 of its steps")
			.xpect_contains("this binary did not register: `TofuApply`");
	}
}
