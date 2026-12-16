//! The recurring timer: a schedule invoking a declared runtime with the request
//! it should dispatch, an EventBridge schedule for a lambda or a cron trigger
//! for a Worker.
#[cfg(feature = "scheduled_job_block")]
use crate::bindings::*;
use crate::prelude::*;
#[cfg(feature = "scheduled_job_block")]
use crate::terra::ResourceDef;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Run one route on a schedule: a timer, the runtime it invokes (a
/// [`LambdaBlock`] or a [`CloudflareWorkerBlock`]), and the request that invoke
/// dispatches.
///
/// A deployed box is destroyed and recreated by every deploy, so it can own no
/// durable timer, and a batch job has no business on a serving world's thread
/// anyway. The cloud primitive for both is a schedule invoking a function, and
/// this is its declaration: "dispatch `path` every `schedule`, on the lambda
/// this points at".
///
/// The invoke carries a [`ScheduledInvoke`] payload, so the timer names a route
/// rather than a handler and the target binary dispatches it exactly as it would
/// a request that arrived over http. A lambda is handed the payload by its
/// EventBridge schedule; a Worker's cron trigger carries none, so its deploy
/// renders the [`CronInvokes`] table the trigger is looked up in.
///
/// Authored directly from markup beside the runtime it drives, related through
/// [`InvokeTarget`], ie
/// ```html
/// <LambdaBlock bx:ref="rollup" label="rollup"/>
/// <ScheduledJobBlock label="rollup-daily" {InvokeTarget($entity:rollup)}
///   schedule="0 3 * * *" path="analytics/rollup"/>
/// ```
#[derive(
	Debug, Clone, Get, SetWith, Serialize, Deserialize, Component, Reflect,
)]
#[reflect(Component, Default)]
#[component(immutable, on_insert = ErasedBlock::on_insert::<Self>,
	on_remove = ErasedBlock::on_remove
)]
pub struct ScheduledJobBlock {
	/// The unprefixed schedule label (eg `rollup-daily`), which names the
	/// schedule and its invoke role.
	label: SmolStr,
	/// When to run: five cron fields, minute, hour, day of month, month and
	/// day of week (`1` or `SUN` is Sunday, as both providers number it), ie
	/// `0 3 * * *`, the one spelling every provider lowers. A lambda's
	/// schedule may also be a `rate(1 day)` interval or a one-shot
	/// `at(2026-01-01T03:00:00)`, which a Worker's cron triggers cannot
	/// express. Validated at render against the target's provider, so a typo
	/// fails the deploy rather than the job.
	schedule: SmolStr,
	/// The route each invoke dispatches, optionally carrying query params, ie
	/// `analytics/rollup?full=true`.
	path: SmolStr,
	/// The method the dispatched request carries. A job acts rather than
	/// fetches, so `Post` by default; a route declaring a method only dispatches
	/// to that method.
	method: HttpMethod,
	/// The IANA timezone [`schedule`](Self::schedule) is read in. `UTC` by
	/// default: a local timezone silently moves the run twice a year, and a
	/// Worker's cron triggers run in UTC alone.
	timezone: SmolStr,
}

impl Default for ScheduledJobBlock {
	fn default() -> Self { Self::new("") }
}

/// The runtime a schedule invokes: the source half of the [`Invokers`]
/// relationship, on the [`ScheduledJobBlock`] entity, targeting a declaration
/// carrying a [`LambdaBlock`] or a [`CloudflareWorkerBlock`]. Authored in
/// markup as `{InvokeTarget($entity:rollup)}` beside a `<LambdaBlock
/// bx:ref="rollup" http=false/>`.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Component)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = Invokers)]
pub struct InvokeTarget(#[entities] pub Entity);

/// Every schedule invoking a runtime: the target half of the [`InvokeTarget`]
/// relationship, on the runtime's declaration entity.
#[derive(Debug, Default, Reflect, Component)]
#[reflect(Component)]
#[relationship_target(relationship = InvokeTarget)]
pub struct Invokers(Vec<Entity>);

impl ScheduledJobBlock {
	/// A schedule labelled `label`, which must be given an [`InvokeTarget`]
	/// relation, a [`schedule`](Self::schedule) expression and a
	/// [`path`](Self::path) before it renders.
	pub fn new(label: impl Into<SmolStr>) -> Self {
		Self {
			label: label.into(),
			schedule: default(),
			path: default(),
			method: HttpMethod::Post,
			timezone: Self::UTC.into(),
		}
	}

	/// The timezone a schedule is read in unless one is declared.
	pub const UTC: &'static str = "UTC";

	/// Build a prefixed label for this schedule's terraform resources.
	pub fn build_label(&self, suffix: &str) -> String {
		format!("{}--{suffix}", self.label)
	}

	/// The payload each invoke delivers, the request the target binary
	/// dispatches.
	pub fn invoke(&self) -> ScheduledInvoke {
		ScheduledInvoke::new(self.path.clone()).with_method(self.method)
	}

	/// The schedule as EventBridge Scheduler reads it: five cron fields
	/// become its six, the year appended and `?` put in whichever day field is
	/// unrestricted, since it refuses a schedule restricting both; a `rate()`
	/// or an `at()` passes through.
	pub fn eventbridge_expression(&self) -> Result<SmolStr> {
		match self.expression()? {
			ScheduleExpression::Cron(
				[minute, hour, day_of_month, month, day_of_week],
			) => {
				let (day_of_month, day_of_week) =
					match (day_of_month, day_of_week) {
						(_, "*") => (day_of_month, "?"),
						("*", _) => ("?", day_of_week),
						_ => bevybail!(
							"the schedule '{}' restricts both the day of \
							 month and the day of week, which EventBridge \
							 cannot express: leave one of them `*`",
							self.label
						),
					};
				format!(
					"cron({minute} {hour} {day_of_month} {month} {day_of_week} *)"
				)
				.into()
			}
			ScheduleExpression::Interval => self.schedule.clone(),
		}
		.xok()
	}

	/// The schedule as a Worker's cron trigger, its five fields single
	/// spaced, refused as a `rate()`, an `at()` or a timezone other than UTC,
	/// none of which a cron trigger can express.
	pub fn cron_trigger(&self) -> Result<SmolStr> {
		if self.timezone != Self::UTC {
			bevybail!(
				"the schedule '{}' is read in `{}`, but a Worker's cron \
				 triggers run in UTC alone: declare it in UTC",
				self.label,
				self.timezone
			);
		}
		match self.expression()? {
			ScheduleExpression::Cron(fields) => {
				fields.join(" ").xinto::<SmolStr>().xok()
			}
			ScheduleExpression::Interval => bevybail!(
				"the schedule '{}' is `{}`, which a Worker's cron triggers \
				 cannot express: declare five cron fields, ie `0 3 * * *`",
				self.label,
				self.schedule
			),
		}
	}

	/// The declaration's [`ScheduleExpression`], refused naming the schedule
	/// and the grammar when it routes nothing or cannot parse, so a misdeclared
	/// job fails the deploy rather than being accepted by the provider's api
	/// and never firing.
	fn expression(&self) -> Result<ScheduleExpression<'_>> {
		if self.path.is_empty() {
			bevybail!(
				"the schedule '{}' names no route to dispatch, ie `path=\"analytics/rollup\"`",
				self.label
			);
		}
		ScheduleExpression::parse(&self.schedule)
			.map_err(|err| bevyhow!("the schedule '{}' {err}", self.label))
	}
}

/// A [`ScheduledJobBlock`]'s schedule, parsed.
enum ScheduleExpression<'a> {
	/// Five cron fields, which every provider lowers.
	Cron([&'a str; 5]),
	/// A `rate()` or an `at()`, EventBridge's alone and passed to it as
	/// written.
	Interval,
}

impl<'a> ScheduleExpression<'a> {
	fn parse(expression: &'a str) -> Result<Self> {
		let malformed = || {
			bevyhow!(
				"has the unparseable expression '{expression}', expected five \
				 cron fields `0 3 * * *`, or for a lambda alone \
				 `rate(<n> minutes|hours|days)` or a one-shot \
				 `at(2026-01-01T03:00:00)`"
			)
		};
		let Some((kind, args)) = expression
			.split_once('(')
			.and_then(|(kind, rest)| Some((kind, rest.strip_suffix(')')?)))
		else {
			let fields = expression.split_whitespace().collect::<Vec<_>>();
			// `?` is EventBridge's own, which the lowering puts in for it
			return match <[&str; 5]>::try_from(fields) {
				Ok(fields)
					if !fields.iter().any(|field| field.contains('?')) =>
				{
					Self::Cron(fields).xok()
				}
				_ => Err(malformed()),
			};
		};
		match kind {
			// the scheduler accepts a singular unit only for a value of one,
			// which is a rule worth failing on here rather than at the api.
			"rate" => match args.split_whitespace().collect::<Vec<_>>()[..] {
				[value, unit]
					if value.parse::<u32>().is_ok_and(|value| value > 0)
						&& matches!(
							(unit, value),
							("minute" | "hour" | "day", "1")
								| ("minutes" | "hours" | "days", _)
						) =>
				{
					Self::Interval.xok()
				}
				_ => Err(malformed()),
			},
			"at" if !args.is_empty() => Self::Interval.xok(),
			_ => Err(malformed()),
		}
	}
}

impl Block for ScheduledJobBlock {
	fn label(&self) -> &SmolStr { &self.label }
}

/// The [`DeployRender`] render system, registered by [`InfraPlugin`] beside
/// the type registration.
impl ScheduledJobBlock {
	/// Render the schedule and its invoke role into the config, resolving the
	/// [`InvokeTarget`] relation to the runtime it invokes. A Worker's cron
	/// triggers are its deploy's, rendered by wrangler rather than tofu, so a
	/// schedule targeting one only validates here, failing the render as the
	/// lambda's does.
	pub(crate) fn render(
		mut scopes: AncestorQuery<&mut RenderScope>,
		stacks: StackQuery,
		blocks: Query<(Entity, &ScheduledJobBlock, Option<&InvokeTarget>)>,
		#[cfg(feature = "scheduled_job_block")] lambdas: Query<&LambdaBlock>,
		#[cfg(feature = "cloudflare_block")] workers: Query<
			(),
			With<CloudflareWorkerBlock>,
		>,
	) {
		for (entity, block, target) in blocks.iter() {
			// skip blocks outside every rendering scope before anything errors
			if scopes.get_entity(entity).is_err() {
				continue;
			}
			let target = crate::types::related_entity(
				&scopes,
				entity,
				target.map(|target| target.0),
				"InvokeTarget",
				block.label(),
			);
			let Ok(mut scope) = scopes.get_mut(entity) else {
				continue;
			};
			let stack = stacks.resolve(entity);
			let (_deployment, config) = scope.cx();
			let rendered: Result = target.and_then(|target| {
				#[cfg(feature = "cloudflare_block")]
				if workers.contains(target) {
					return block.cron_trigger().map(|_| ());
				}
				#[cfg(feature = "scheduled_job_block")]
				if let Ok(lambda) = lambdas.get(target) {
					return block.emit(&stack, config, lambda).map_err(|err| {
						bevyhow!("ScheduledJobBlock '{}': {err}", block.label())
					});
				}
				bevybail!(
					"the `InvokeTarget` of '{}' targets {target}, which carries \
					 no runtime this build can schedule, a `LambdaBlock` \
					 (`scheduled_job_block`) or a `CloudflareWorkerBlock` \
					 (`cloudflare_block`)",
					block.label()
				)
			});
			if let Err(err) = rendered {
				scope.error(err);
			}
		}
	}

	/// Emit the EventBridge schedule, the invoke role scoped to the one function it targets,
	/// and that role's policy. Validates the declaration first, so a misdeclared
	/// job fails the deploy rather than rendering a timer that fires into nothing.
	#[cfg(feature = "scheduled_job_block")]
	fn emit(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		lambda: &LambdaBlock,
	) -> Result {
		let schedule_expression = self.eventbridge_expression()?;
		let region = stack.aws_region()?.clone();
		let function_arn = lambda.arn(stack);
		let boundary = RuntimeBoundary::arn(stack, config)?;

		// The invoke identity: the scheduler assumes this role to call the one
		// function it targets, and can do nothing else with it. The function's
		// own role governs what the job may touch once it is running.
		let role = ResourceDef::new_primary(
			stack.resource_ident(self.build_label("invoke-role")),
			AwsIamRoleDetails {
				assume_role_policy: value!({
					"Version": "2012-10-17",
					"Statement": [{
						"Action": "sts:AssumeRole",
						"Effect": "Allow",
						"Principal": { "Service": "scheduler.amazonaws.com" }
					}]
				})
				.to_json_string()
				.into(),
				// every principal a credentialed deploy creates is capped by its app's
				// boundary, which is what stops an `iam:*` on this app's names
				// from being a route to an administrator
				permissions_boundary: boundary,
				..default()
			},
		);
		let policy_ident =
			stack.resource_ident(self.build_label("invoke-policy"));
		let policy = ResourceDef::new_secondary(
			policy_ident.clone(),
			AwsIamRolePolicyDetails {
				name: Some(policy_ident.primary_identifier().clone()),
				role: role.field_ref("name").into(),
				policy: IamPolicy::new(region.clone(), "scheduled job")
					.statement(value!({
						"Sid": "InvokeTarget",
						"Effect": "Allow",
						"Action": "lambda:InvokeFunction",
						"Resource": &function_arn
					}))
					.render()?
					.into(),
				..default()
			},
		);

		let ident = stack.resource_ident(self.label.clone());
		let schedule = ResourceDef::new_secondary(
			ident.clone(),
			AwsSchedulerScheduleDetails {
				name: Some(ident.primary_identifier().clone()),
				schedule_expression,
				schedule_expression_timezone: Some(self.timezone.clone()),
				// `OFF` runs at the declared time. A flexible window exists to
				// spread load across many schedules, which is not what a single
				// nightly job wants.
				flexible_time_window: Some(vec![
					AwsSchedulerScheduleResourceBlockTypeFlexibleTimeWindow {
						mode: "OFF".into(),
						..default()
					},
				]),
				region: Some(region),
				target: Some(vec![
					AwsSchedulerScheduleResourceBlockTypeTarget {
						arn: function_arn.into(),
						role_arn: role.field_ref("arn").into(),
						// the request, rendered by the one type the adapter
						// deserializes, so tofu never hand-crafts an event
						input: Some(
							json_ext::to_string(&self.invoke())?.into(),
						),
						..default()
					},
				]),
				..default()
			},
		);

		config
			.add_resource(&role)?
			.add_resource(&policy)?
			.add_resource(&schedule)?;
		Ok(())
	}
}

// the lowering every case renders a lambda with
#[cfg(all(test, feature = "scheduled_job_block"))]
mod test {
	use super::*;

	/// The rendered json for a valid schedule related to the `rollup` lambda.
	fn build_json(block: &ScheduledJobBlock) -> Result<String> {
		build_config(block)?.to_json_string().xok()
	}

	fn build_config(block: &ScheduledJobBlock) -> Result<terra::Config> {
		let (scope, _dir) = RenderScope::test_render(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			let lambda = parent
				.spawn(LambdaBlock::default().with_label("rollup"))
				.id();
			parent.spawn((block.clone(), InvokeTarget(lambda)));
		});
		let (_stack, _deployment, config) = scope.finish()?;
		config.xok()
	}

	fn rollup_daily() -> ScheduledJobBlock {
		ScheduledJobBlock::new("rollup-daily")
			.with_schedule("0 3 * * *")
			.with_path("analytics/rollup")
	}

	/// The declaration renders a schedule, an invoke role scoped to the one
	/// function it targets, and the payload that function dispatches.
	#[beet_core::test]
	fn emits_a_schedule_and_its_invoke_role() {
		let (stack, _deployment, _dir) = ResolvedStack::default_local();
		let json = build_json(&rollup_daily()).unwrap();
		json.as_str()
			.xpect_contains("aws_scheduler_schedule")
			.xpect_contains(&stack.resource_name("rollup-daily"))
			.xpect_contains("cron(0 3 * * ? *)")
			.xpect_contains("\"schedule_expression_timezone\":\"UTC\"")
			.xpect_contains("\"mode\":\"OFF\"")
			.xpect_contains("scheduler.amazonaws.com")
			.xpect_contains("lambda:InvokeFunction")
			// the payload the adapter deserializes, escaped into the target input
			.xpect_contains("beet.scheduled_invoke.v1")
			.xpect_contains("analytics/rollup");
		// the invoke role reaches exactly one function, never a wildcard
		json.as_str()
			.xpect_contains(&format!(
				"aws_lambda_function.{}.arn",
				stack.resource_ident("rollup--function").label()
			))
			.xnot()
			.xpect_contains("\"Resource\":\"*\"");
	}

	/// The schedule targets the ident the lambda block emits, composed by the
	/// one block both sides go through.
	#[beet_core::test]
	fn targets_the_ident_the_lambda_emits() {
		let lambda = LambdaBlock::default().with_label("rollup");
		let (scope, _dir) = RenderScope::test_render(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			let target = parent
				.spawn(LambdaBlock::default().with_label("rollup"))
				.id();
			parent.spawn((rollup_daily(), InvokeTarget(target)));
		});
		let (stack, _deployment, config) = scope.finish().unwrap();
		// the schedule's interpolation names a resource this config declares
		let json = config.to_json_string();
		let address =
			format!("aws_lambda_function.{}", lambda.ident(&stack).label());
		json.matches(&address).count().xpect_greater_than(1);
	}

	/// The rendered schedule is a pure function of the DECLARATION: two deploys
	/// render it byte-identically, so a plan shows no diff when nothing changed
	/// and a deploy-scoped value cannot leak into the payload unnoticed. (The
	/// target lambda legitimately carries the deploy id in its artifact key, so
	/// the comparison is the schedule's resource alone.)
	#[beet_core::test]
	fn renders_deterministically() {
		let schedule = || {
			build_config(&rollup_daily())
				.unwrap()
				.to_json()
				.get("resource")
				.and_then(|resource| resource.get("aws_scheduler_schedule"))
				.cloned()
				.unwrap()
		};
		schedule().xpect_eq(schedule());
	}

	/// An unparseable expression fails the DEPLOY, naming the schedule and the
	/// grammar. A schedule the api rejects is a job that silently never runs.
	#[beet_core::test]
	fn an_invalid_expression_fails_the_deploy() {
		for expression in [
			"every day",
			"0 3 * *",
			"0 3 * * * *",
			"0 3 * * ?",
			"cron(0 3 * * ? *)",
			"rate(0 days)",
			"rate(2 day)",
			"rate(day)",
			"at()",
			"weekly(1)",
		] {
			build_json(&rollup_daily().with_schedule(expression))
				.unwrap_err()
				.to_string()
				.xpect_contains("rollup-daily")
				.xpect_contains(expression);
		}
		for expression in [
			"0 3 * * *",
			"rate(1 day)",
			"rate(30 minutes)",
			"at(2026-01-01T03:00:00)",
		] {
			build_json(&rollup_daily().with_schedule(expression)).unwrap();
		}
	}

	/// Five cron fields lower for EventBridge with the year appended and `?`
	/// in the unrestricted day field, refused where both are restricted; an
	/// interval passes as written.
	#[beet_core::test]
	fn lowers_for_eventbridge() {
		let lowered = |schedule: &str| {
			rollup_daily()
				.with_schedule(schedule)
				.eventbridge_expression()
		};
		lowered("0 3 * * *").unwrap().xpect_eq("cron(0 3 * * ? *)");
		lowered("30 2 1 * *")
			.unwrap()
			.xpect_eq("cron(30 2 1 * ? *)");
		lowered("0 18 * * 6L")
			.unwrap()
			.xpect_eq("cron(0 18 ? * 6L *)");
		lowered("rate(1 day)").unwrap().xpect_eq("rate(1 day)");
		lowered("0 3 1 * MON")
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"restricts both the day of month and the day of week",
			);
	}

	/// Five cron fields lower for a Worker single spaced; an interval, a
	/// one-shot or a timezone other than UTC is refused naming the schedule.
	#[beet_core::test]
	fn lowers_for_a_worker() {
		rollup_daily()
			.with_schedule("0  3 * *   *")
			.cron_trigger()
			.unwrap()
			.xpect_eq("0 3 * * *");
		for schedule in ["rate(1 day)", "at(2026-01-01T03:00:00)"] {
			rollup_daily()
				.with_schedule(schedule)
				.cron_trigger()
				.unwrap_err()
				.to_string()
				.xpect_contains("rollup-daily")
				.xpect_contains("cannot express");
		}
		rollup_daily()
			.with_timezone("Australia/Sydney")
			.cron_trigger()
			.unwrap_err()
			.to_string()
			.xpect_contains("run in UTC alone");
	}

	/// A schedule targeting a Worker renders nothing into tofu, its triggers
	/// being the Worker deploy's, and fails the render as the lambda's does.
	#[cfg(feature = "cloudflare_block")]
	#[beet_core::test]
	fn a_worker_target_validates_and_renders_nothing() {
		let render = |block: ScheduledJobBlock| {
			let (scope, _dir) = RenderScope::test_render(|parent| {
				let worker =
					parent.spawn(CloudflareWorkerBlock::new("site")).id();
				parent.spawn((block, InvokeTarget(worker)));
			});
			scope.finish().map(|(_, _, config)| config.to_json_string())
		};
		render(rollup_daily())
			.unwrap()
			.xnot()
			.xpect_contains("aws_scheduler_schedule");
		render(rollup_daily().with_schedule("rate(1 day)"))
			.unwrap_err()
			.to_string()
			.xpect_contains("cannot express");
	}

	/// The provider accepts what this block renders, which no amount of
	/// contains-assertions can prove: a misnamed nested block or a field the
	/// schema does not carry only surfaces at apply otherwise. Rendered with the
	/// lambda it targets, since the invoke reference must resolve.
	// drives the native tofu Project, so it cannot compile for wasm
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn validate() {
		let (scope, _dir) = RenderScope::test_render(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			let target = parent
				.spawn(LambdaBlock::default().with_label("rollup"))
				.id();
			parent.spawn((rollup_daily(), InvokeTarget(target)));
		});
		StateEncryption::ensure_test_passphrase();
		scope
			.resolve_project()
			.await
			.unwrap()
			.validate_offline()
			.await
			.unwrap();
	}

	/// A schedule with nothing to invoke, a target that is not a lambda, or
	/// nothing to dispatch fails naming what it is missing rather than rendering
	/// a timer that fires into nothing.
	#[beet_core::test]
	fn an_unpointed_schedule_fails_the_deploy() {
		let (scope, _dir) = RenderScope::test_render(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			parent.spawn(rollup_daily());
		});
		scope
			.finish()
			.unwrap_err()
			.to_string()
			.xpect_contains("declares no `InvokeTarget`")
			.xpect_contains("rollup-daily");
		// a target carrying no LambdaBlock is a dangling reference, not a timer
		let (scope, _dir) = RenderScope::test_render(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			let target = parent.spawn(()).id();
			parent.spawn((rollup_daily(), InvokeTarget(target)));
		});
		scope
			.finish()
			.unwrap_err()
			.to_string()
			.xpect_contains("carries no runtime this build can schedule");
		build_json(&rollup_daily().with_path(""))
			.unwrap_err()
			.to_string()
			.xpect_contains("names no route to dispatch");
	}
}
