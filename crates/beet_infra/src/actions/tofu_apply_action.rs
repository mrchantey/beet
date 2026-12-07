//! Tofu apply step for deploy sequences.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The deploy step that converges the stack, whole or one layer at a time.
///
/// A deploy publishes into its stores and then rolls the service that reads
/// them, so the route applies once per phase: `<TofuApply layer="storage"/>`
/// brings up the buckets, the image registry and the tables, the image push and
/// the content sync fill them, and a bare `<TofuApply/>` converges the whole
/// stack, rolling a task definition onto content that is already there. One
/// apply cannot express that ordering: it rolls the new task definition while
/// the bucket is still empty, so the task boots, finds no entry document in its
/// store and exits, and it names an image tag the push has not created yet.
///
/// A layer is a named set of `tofu apply -target` addresses under the one stack
/// state, declared by blocks via
/// [`Config::add_layer_resource`](terra::Config::add_layer_resource): milestones
/// through the graph rather than partitions of it, since a targeted apply pulls
/// in each target's dependencies. Blocks default their publish-into resources to
/// the [`STORAGE_LAYER`](terra::Config::STORAGE_LAYER) convention and expose the
/// assignment as a field, so a route can declare more layers and order them
/// freely.
///
/// Every apply first reads the release the stack's package store serves
/// ([`ServedRelease`]), the one a [`PackagePush`] earlier in the deploy just
/// published, so each compute renders booting it, and a full apply prepares
/// what a compute uploads with it (a function's zip, [`LambdaBlock::prepare`])
/// before it renders.
///
/// A declared [`SecretBlock`] needs nothing here: its parameter is a resource
/// of the stack, written by the apply itself through a write-only value the
/// project resolves from the launch's environment, and every apply refuses,
/// naming the record, when the launch lacks it.
///
/// What a deploy may change at all is decided before its first step, by the
/// route's [`DeployGate`]: a change no stored credential may make is refused
/// there, before this or any other step writes anything.
#[action]
#[derive(Debug, Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn TofuApply(
	/// The layer this apply converges, the whole stack when absent. A layered
	/// apply prepares no function's code: that belongs to the full apply,
	/// which alone converges the computes booting the release. Naming a
	/// layer no resource declares is an error, never a silent no-op.
	#[field]
	layer: Option<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	// step 1: the release each compute boots, and a function's zip of it
	ServedRelease::ensure(&cx.caller).await?;
	#[cfg(feature = "lambda_block")]
	if layer.is_none() {
		LambdaBlock::prepare(&cx.caller).await?;
	}

	// step 2: build the project
	let backend = terra::Project::resolve_backend(&cx.caller).await?;
	let project = cx
		.caller
		.with_world(move |world, entity| -> Result<_> {
			let scope = RenderScope::render(world, entity)?;
			let variables = scope.variables();
			let secrets = world.with_state::<StackQuery, _>(|stacks| {
				stacks.secret_store(entity)
			})?;
			let (stack, deployment, config) = scope.finish()?;
			// with the declared variables, so the apply resolves the content
			// ones from their source rather than expecting them on the request
			terra::Project::new_with_variables(
				stack, deployment, config, backend, variables,
			)
			.with_secret_store(secrets)
			.xok()
		})
		.await??;

	// step 3: apply, narrowed to the layer's addresses when one is named. An
	// unknown layer errors rather than silently widening to the whole stack.
	let resolved_vars = project.ambient_vars(cx.input.parts())?;
	let targets: &[String] = match layer.as_ref() {
		None => &[],
		Some(layer) => project.config().layer_targets(layer)?,
	};
	let result = project.apply_with_vars(&resolved_vars, targets).await?;
	trace!("TofuApply: terraform apply complete");
	trace!("{result}");
	// the summary alone at info: a deploy log must show what each apply did
	// without carrying tofu's full narration, which repeats the plan
	let scope = layer.as_deref().unwrap_or("stack");
	for line in result.lines().filter(|line| {
		line.starts_with("Apply complete!") || line.starts_with("No changes.")
	}) {
		info!("tofu apply ({scope}): {line}");
	}
	Pass(cx.input).xok()
}

impl TofuApply {
	/// Converge only the named layer, rather than the whole stack.
	pub fn for_layer(layer: impl Into<SmolStr>) -> Self {
		Self {
			layer: Some(layer.into()),
		}
	}
}
