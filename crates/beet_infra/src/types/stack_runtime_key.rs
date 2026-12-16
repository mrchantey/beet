//! The package's [`RuntimeKey`] as its stack reads it: the ring a deployed
//! runtime lands from the stack's secret store, and the render refusing a
//! stack whose deploy never mints it. The mint and the roll are the deploy's
//! verbs, `EnsureRuntimeKey` and `RuntimeKeyRoll`; what a runtime does with
//! its ring is `beet_net`'s `runtime_key` module.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Observer: under remote access, land the [`RuntimeKeyring`] a
/// `<RuntimeKey/>` means on its entity, its ring read from the stack's secret
/// store by label, required, so a box whose store lacks it fails naming the
/// step that mints it. At the [local stage](StageName::LOCAL), which no
/// account holds, the ring is the launch's own as a local launch's is, the one
/// a Worker under `wrangler dev` reads. A local launch's keyring is
/// `beet_net`'s to land, and a Worker reads its binding. Deferred through the
/// command queue like every attach, so the stack's store declaration has
/// landed when it resolves.
pub(crate) fn attach_runtime_key(
	ev: On<Insert<RuntimeKey>>,
	mut commands: Commands,
) {
	if BootstrapConfig::get().service_access != ServiceAccess::Remote {
		return;
	}
	commands
		.entity(ev.entity)
		.queue(|mut entity: EntityWorldMut| -> Result {
			let key = entity.get_or_else::<RuntimeKey>()?.clone();
			let keyring =
				entity.with_state::<StackQuery, _>(|entity, stacks| {
					deployed_keyring(&stacks, entity, &key)
				})?;
			entity.insert(keyring);
			Ok(())
		});
}

/// The keyring a deployed role of `entity` reads `key` from: the launch's own
/// where its stack's secrets are read locally ([`StackQuery::secret_access`]),
/// else the stack's secret store.
fn deployed_keyring(
	stacks: &StackQuery,
	entity: Entity,
	key: &RuntimeKey,
) -> Result<RuntimeKeyring> {
	match stacks.secret_access(entity, ServiceAccess::Remote) {
		ServiceAccess::Local => {
			RuntimeKeyring::local(key.label().clone(), key.env()).xok()
		}
		ServiceAccess::Remote => stacks
			.secret_store(entity)
			.map(|store| stored_keyring(key, store)),
	}
}

/// The keyring of `key` in its stack's `store`, absence naming the step
/// that mints it.
pub(crate) fn stored_keyring(
	key: &RuntimeKey,
	store: SecretStore,
) -> RuntimeKeyring {
	RuntimeKeyring::stored(
		key.label().clone(),
		StoredSecret::new(store, SecretRef::new(key.label().clone())).required(
			"the deploy's `<EnsureRuntimeKey/>` mints it, ahead of the apply: \
			 deploy the stack",
		),
	)
}

/// The [`DeployRender`] render system, registered by [`InfraPlugin`]: a
/// stack declaring a `<RuntimeKey/>` whose deploy group has no
/// `<EnsureRuntimeKey/>` ahead of its first `<TofuApply/>` refuses to render,
/// since its runtimes would boot reading a ring nothing minted.
#[cfg(feature = "deploy")]
pub(crate) fn refuse_unminted_runtime_keys(
	mut scopes: AncestorQuery<&mut RenderScope>,
	keys: Query<(Entity, &RuntimeKey)>,
	deploy: StackDeployGroup,
	ensures: Query<(), With<EnsureRuntimeKey>>,
	applies: Query<(), With<TofuApply>>,
) {
	for (entity, key) in keys.iter() {
		let Ok(mut scope) = scopes.get_mut(entity) else {
			continue;
		};
		let minted = deploy.steps(entity).and_then(|steps| {
			let ensure = steps.iter().position(|step| ensures.contains(*step));
			let apply = steps.iter().position(|step| applies.contains(*step));
			match (ensure, apply) {
				(None, _) => bevybail!(
					"the stack's deploy group has no `<EnsureRuntimeKey/>`, \
					 which mints the key: declare it ahead of the \
					 `<TofuApply/>`"
				),
				(Some(ensure), Some(apply)) if ensure > apply => bevybail!(
					"the stack's `<EnsureRuntimeKey/>` runs after its first \
					 `<TofuApply/>`, which boots a runtime reading the key: \
					 declare it ahead"
				),
				_ => Ok(()),
			}
		});
		if let Err(err) = minted {
			scope.error(bevyhow!("RuntimeKey '{}': {err}", key.label()));
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn described(stage: StageName) -> String {
		let mut world = CorePlugin::world();
		world.init_resource::<RuntimeConfig>();
		let key = RuntimeKey::default().with_env("BEET_TEST_STAGE_RUNTIME_KEY");
		let entity = world
			.spawn((
				Stack::new(stack_name!("beetmania")).with_stage(stage),
				AwsRegion("us-west-2".into()),
			))
			.id();
		world
			.with_state::<StackQuery, _>(|stacks| {
				deployed_keyring(&stacks, entity, &key)
			})
			.unwrap()
			.describe()
	}

	/// The local stage's deployed role reads the launch's key, the one a
	/// Worker under `wrangler dev` reads, never its stack's store.
	#[beet_core::test]
	fn the_local_stage_reads_the_launchs_key() {
		described(StageName::LOCAL)
			.xpect_contains("BEET_TEST_STAGE_RUNTIME_KEY");
		described(StageName::DEV)
			.xnot()
			.xpect_contains("BEET_TEST_STAGE_RUNTIME_KEY");
	}
}
