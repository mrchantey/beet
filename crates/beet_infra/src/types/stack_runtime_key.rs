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
/// step that mints it. A local launch's keyring is `beet_net`'s to land, and
/// a Worker reads its binding. Deferred through the command queue like every
/// attach, so the stack's store declaration has landed when it resolves.
#[cfg(not(target_arch = "wasm32"))]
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
			let store =
				entity.with_state::<StackQuery, _>(|entity, stacks| {
					stacks.secret_store(entity)
				})?;
			entity.insert(stored_keyring(&key, store));
			Ok(())
		});
}

/// The keyring of `key` in its stack's `store`, absence naming the step
/// that mints it.
#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(all(feature = "deploy", not(target_arch = "wasm32")))]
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
