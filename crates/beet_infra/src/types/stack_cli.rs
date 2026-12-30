use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;

/// `<DeployRoutes deploy=$entity:up destroy=$entity:down/>` — the standard IaC verb routes
/// as children: the two lifecycle verbs that run this stack's own groups
/// (`deploy` forward, `destroy` in reverse), the raw tofu lifecycle
/// (validate/plan/apply/show/list) and the release a stage serves moved
/// back and forward (rollback/rollforward).
///
/// Each verb resolves its stack by ancestry, so this carries no identity of its
/// own and hosting it is the whole declaration: author it under a `<Stack>` and
/// that stack has a lifecycle. That separation is the point, because a stage or
/// stack name riding a TEMPLATE prop is absent from any binary that did not link
/// the template, which is exactly how a `shared` scope can go missing in a lean
/// build.
///
/// The two groups are the exception, and they are references rather than names:
/// what a stack's deploy DOES is the document's to say, and both halves of it
/// are declared beside the blocks they act on.
///
/// ```bsx
/// <Group bx:ref="up">
///     <TofuApply/>
/// </Group>
/// <Group bx:ref="down">
///     <StackTeardown/>
///     <TofuDestroy/>
/// </Group>
/// <DeployRoutes deploy=$entity:up destroy=$entity:down/>
/// ```
///
/// Both lifecycle verbs pass through the [`DeployGate`]: each runs plainly as
/// the package's stored deploy credentials, refusing before its first step when
/// they cannot do what it is about to, and `--elevated` runs it with the human
/// factor instead.
///
/// Both are required and there is no compatibility mode: a stack that can be
/// brought up and not taken down is the thing this replaced. They are separate
/// declarations rather than one reversible group because a deploy is not a
/// teardown read backwards: a deploy provisions and probes, a teardown removes.
/// What IS the same list backwards is the teardown's own order, which is why
/// `destroy` runs its group in reverse.
#[template]
pub fn DeployRoutes(
	/// The group `deploy` runs, forward.
	#[prop(required)]
	deploy: Entity,
	/// The group `destroy` runs, in reverse. Authored in convergence order like
	/// every other group, so its first member is torn down last.
	#[prop(required)]
	destroy: Entity,
) -> impl Bundle {
	children![
		(
			PathPartial::new("deploy"),
			ExchangeGroup::default(),
			RunGroup::<Request, Response>::new(deploy),
			// the gate's overload in place of the group's own, declared rather
			// than required so it wins
			DeployGate::Deploy.guard(Action::new_async(ExchangeGroup::run)),
		),
		(
			PathPartial::new("destroy"),
			ExchangeGroup::forced_by("force"),
			RunGroup::<Request, Response>::reversed(destroy),
			DeployGate::Destroy.guard(Action::new_async(ExchangeGroup::run)),
		),
		route::new("validate", Validate),
		route::new("plan", Plan),
		route::new("apply", Apply),
		route::new("show", ShowState),
		route::new("list", List),
		route::new("forget", Forget),
		route::new("taint", Taint),
		route::new("roll-state", RollState),
		route::new("rollback", Rollback),
		route::new("rollforward", Rollforward)
	]
}

impl terra::Project {
	/// Build a project from `caller`'s nearest ancestor [`Stack`], the
	/// resolution every stack verb starts from.
	pub async fn resolve(caller: &AsyncEntity) -> Result<Self> {
		let backend = Self::resolve_backend(caller).await?;
		caller
			.with_world(move |world, entity| {
				Self::resolve_in(world, entity, backend)
			})
			.await?
	}

	/// The launch's state backend, resolved: the async half of building a
	/// project, since the world pass that builds one is sync. An action that
	/// runs its own world pass resolves this first and hands it over, which is
	/// what makes holding a project proof that the discovery ran.
	pub async fn resolve_backend(
		caller: &AsyncEntity,
	) -> Result<ResolvedBackend> {
		caller
			.world()
			.with_resource::<Deployment, _>(|deployment| {
				deployment.backend().clone()
			})
			.await
			.resolve()
			.await
	}

	/// [`resolve`](Self::resolve) with the world in hand: the stack rendered
	/// against `backend`, and its secret store attached so a content variable
	/// resolves.
	pub fn resolve_in(
		world: &mut World,
		entity: Entity,
		backend: ResolvedBackend,
	) -> Result<Self> {
		let secrets = world.with_state::<StackQuery, _>(|stacks| {
			stacks.secret_store(entity)
		})?;
		RenderScope::render(world, entity)?
			.project(backend)?
			.with_secret_store(secrets)
			.xok()
	}
}

/// Serve the release `pick` chooses among the releases the stack's package
/// store holds, oldest first, and the index of the one it serves now, then
/// re-apply so every compute boots it, and move a Worker and roll a box onto
/// it, the Worker first as a deploy does.
async fn serve_release(
	cx: &ActionContext<Request>,
	pick: impl FnOnce(&[ServedRelease], usize) -> Result<usize>,
) -> Result<ServedRelease> {
	let caller = &cx.caller;
	// refused before `latest` moves, so a Worker never misses the move
	#[cfg(feature = "cloudflare_block")]
	CloudflareWorkerDeployAction::declared_step(caller).await?;
	let served = ServedRelease::ensure(caller).await?.ok_or_else(|| {
		bevyhow!("the stack's package store serves no release to move from")
	})?;
	let releases = served.releases().await?;
	// by cid: what the store serves is its `latest` copy, the same bytes at
	// another rkey
	let current = releases
		.iter()
		.position(|release| release.record().cid == served.record().cid)
		.ok_or_else(|| {
			bevyhow!(
				"the store serves {}, which is no plain version of its own",
				served.describe()
			)
		})?;
	let target =
		ServedRelease::serve(&releases[pick(&releases, current)?]).await?;
	info!("the stage now serves {}", target.describe());
	let decl = caller
		.with_state::<PackageStoreQuery, _>(|entity, package_stores| {
			package_stores.get(entity).map(|decl| decl.entity())
		})
		.await??;
	caller.world().entity(decl).insert(target.clone()).await?;

	#[cfg(feature = "lambda_block")]
	LambdaBlock::prepare(caller).await?;
	let result = terra::Project::resolve(caller).await?.apply().await?;
	info!("{result}");
	#[cfg(feature = "cloudflare_block")]
	CloudflareWorkerDeployAction::restore(cx, &target).await?;
	#[cfg(feature = "lightsail_block")]
	if caller
		.with_state::<(StackQuery, Query<&LightsailBlock>), _>(
			|entity, (stacks, blocks)| {
				stacks.declared(entity).is_ok_and(|declared| {
					declared.iter().any(|child| blocks.contains(*child))
				})
			},
		)
		.await?
	{
		LightsailRelease::default().roll(caller).await?;
	}
	target.xok()
}

/// What moving a stage between releases leaves, the last line of its report.
const NOT_MOVED: &str = "Left as they are: a box's configuration, cron \
	triggers, custom domains and published records, lexicons among them.\n";

/// Validate the stack configuration.
#[action(exchange)]
#[derive(Component)]
pub async fn Validate(cx: ActionContext) -> Result<String> {
	terra::Project::resolve(&cx.caller).await?.validate().await
}

/// Show the execution plan.
#[action(exchange)]
#[derive(Component)]
pub async fn Plan(cx: ActionContext) -> Result<String> {
	terra::Project::resolve(&cx.caller).await?.plan().await
}

/// Apply the execution plan.
#[action(exchange)]
#[derive(Component)]
pub async fn Apply(cx: ActionContext) -> Result<String> {
	terra::Project::resolve(&cx.caller).await?.apply().await
}

/// Show the current state.
#[action(exchange)]
#[derive(Component)]
pub async fn ShowState(cx: ActionContext) -> Result<String> {
	terra::Project::resolve(&cx.caller).await?.show().await
}

/// List all resources in the state.
#[action(exchange)]
#[derive(Component)]
pub async fn List(cx: ActionContext) -> Result<String> {
	terra::Project::resolve(&cx.caller).await?.list().await
}

/// Remove resources from the stack's state without touching them: the live
/// resource stays where it is and simply stops being managed (`tofu state
/// rm`). For a resource whose declaration moved out of the apply, whose next
/// plan would otherwise DESTROY what the config no longer renders; `tofu
/// import` is the way back.
#[action(exchange)]
#[derive(Component)]
pub async fn Forget(
	/// The state addresses to forget, comma separated, spelled as `list`
	/// prints them.
	#[param]
	resources: String,
	cx: ActionContext<Request>,
) -> Result<String> {
	let resources = str_ext::csv(&resources).collect::<Vec<_>>();
	if resources.is_empty() {
		bevybail!(
			"`forget` names no resource: pass `--resources=<address>,..`"
		);
	}
	let project = terra::Project::resolve(&cx.caller).await?;
	let mut report = String::new();
	for resource in resources {
		report.push_str(&project.remove(resource).await?);
	}
	report.xok()
}

/// Mark resources for replacement by the next deploy (`tofu taint`): the
/// way to rebuild a resource whose declaration has not changed, ie a box
/// whose first boot failed, so its `user_data` runs again. Writes the state
/// alone; the next deploy's gate plans the replacement and its apply makes
/// it, once.
#[action(exchange)]
#[derive(Component)]
pub async fn Taint(
	/// The state addresses to replace, comma separated, spelled as `list`
	/// prints them.
	#[param]
	resources: String,
	cx: ActionContext<Request>,
) -> Result<String> {
	let resources = str_ext::csv(&resources).collect::<Vec<_>>();
	if resources.is_empty() {
		bevybail!("`taint` names no resource: pass `--resources=<address>,..`");
	}
	let project = terra::Project::resolve(&cx.caller).await?;
	let mut report = String::new();
	for resource in resources {
		report.push_str(&project.taint(resource).await?);
	}
	report.xok()
}

/// Re-encrypt the stack's state under its current passphrase, see
/// [`terra::Project::roll_state`]: the stack half of rolling
/// `TF_STATE_PASSPHRASE`, run once per stack after the document holds the
/// new value and `<variable>_OLD` the old. Also the one command that
/// encrypts a stack whose state is still plaintext.
#[action(exchange)]
#[derive(Component)]
pub async fn RollState(
	/// The environment variable holding the passphrase the state is encrypted
	/// under now; the stack's `state_passphrase` variable holds the one it
	/// moves to. `<that variable>_OLD` unless given.
	#[param]
	retiring: Option<String>,
	cx: ActionContext<Request>,
) -> Result<String> {
	terra::Project::resolve(&cx.caller)
		.await?
		.roll_state(retiring.as_deref())
		.await
}

/// Roll the stage back to an older release: `latest` in its package store
/// moved to the release `count` plain versions before the one it serves,
/// then the stack re-applied so every compute boots it, and a box rolled
/// onto it ([`LightsailRelease`]). A Worker goes back to the version that
/// served the release, not to a build of this checkout. Nothing is deleted, so
/// a rollforward returns.
///
/// It moves what runs, never what a deploy left elsewhere: the stack is
/// applied as this checkout declares it, so a box keeps its present
/// configuration, a Worker its present cron triggers and custom domains, and
/// every record already published, ie a lexicon, stays as it is.
#[action(exchange)]
#[derive(Component)]
pub async fn Rollback(
	/// Number of versions to roll back, defaults to 1.
	#[param]
	count: Option<usize>,
	cx: ActionContext<Request>,
) -> Result<String> {
	let count = count.unwrap_or(1);
	let target = serve_release(&cx, |_, current| {
		current.checked_sub(count).ok_or_else(|| {
			bevyhow!(
				"cannot roll back {count} versions, only {current} are older"
			)
		})
	})
	.await?;
	format!("Rolled back to {}\n{NOT_MOVED}", target.describe()).xok()
}

/// Roll the stage forward to the newest release its package store holds,
/// as [`Rollback`] does to an older one.
#[action(exchange)]
#[derive(Component)]
pub async fn Rollforward(cx: ActionContext<Request>) -> Result<String> {
	let target =
		serve_release(&cx, |releases, _| (releases.len() - 1).xok()).await?;
	format!("Rolled forward to {}\n{NOT_MOVED}", target.describe()).xok()
}

#[cfg(test)]
mod tests {
	use super::*;
	use beet_router::prelude::RouteTree;

	fn cli_world() -> World {
		(AsyncPlugin, RouterPlugin, InfraPlugin).into_world()
	}

	/// A stack with a lifecycle: two empty groups and the verbs that run them,
	/// built through `<DeployRoutes/>` exactly as an entry authors it.
	fn stack_with_verbs(world: &mut World) -> Entity {
		let deploy = world.spawn(Group).flush();
		let destroy = world.spawn(Group).flush();
		let root = world
			.spawn((
				Stack::new(stack_name!("test-app")),
				CliServer::default(),
				children![Router::with_defaults()],
			))
			.flush();
		let router = world.entity(root).get::<Children>().unwrap()[0];
		world
			.entity_mut(router)
			.insert_template(DeployRoutes {
				deploy: Some(deploy),
				destroy: Some(destroy),
			})
			.unwrap();
		world.flush();
		root
	}

	#[beet_core::test]
	fn routes_discoverable() {
		let mut world = cli_world();
		let root = stack_with_verbs(&mut world);
		let tree = RouteTree::of(&world, root).unwrap();
		// the lifecycle verbs
		tree.find(&["deploy"]).xpect_some();
		tree.find(&["destroy"]).xpect_some();
		// standard IaC routes
		tree.find(&["validate"]).xpect_some();
		tree.find(&["plan"]).xpect_some();
		tree.find(&["apply"]).xpect_some();
		tree.find(&["show"]).xpect_some();
		tree.find(&["list"]).xpect_some();
		tree.find(&["forget"]).xpect_some();
		tree.find(&["taint"]).xpect_some();
		tree.find(&["roll-state"]).xpect_some();
		// artifact routes
		tree.find(&["rollback"]).xpect_some();
		tree.find(&["rollforward"]).xpect_some();
	}

	/// Each co-located reader declares its own: `ExchangeGroup` the
	/// `--force` it is forced by, `DeployGate` its elevation params.
	#[beet_core::test]
	fn destroy_has_force_param() {
		let mut world = cli_world();
		let root = stack_with_verbs(&mut world);
		let tree = RouteTree::of(&world, root).unwrap();
		let destroy_node = tree.find(&["destroy"]).unwrap();
		destroy_node.params.declares_flag("force").xpect_true();
		destroy_node.params.declares_flag("elevated").xpect_true();
	}
}
