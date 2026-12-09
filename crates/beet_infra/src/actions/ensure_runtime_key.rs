//! The deploy half of a package's runtime key: minting, delivering and
//! settling its ring in the stack's secret store, and the plain verb pushing
//! a pending key. What a runtime holds of it, and the protocol, is
//! `beet_net`'s `runtime_key` module; the rules are `beet_core`'s `secrets`
//! module docs, "Runtime keys".
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use core::fmt::Write;

/// `<EnsureRuntimeKey/>`: bring the ring of every `<RuntimeKey/>` under the
/// stack one step along its roll, before the apply that boots a runtime
/// reading it. For each, no stored ring mints a ring of one, a pending key
/// is delivered (its mark cleared, both kept, so this deploy hands both to
/// every runtime), and a ring of two settles to its newest, every runtime
/// having held it since the deploy before.
///
/// Declared ahead of the `<TofuApply/>` in a stack declaring a
/// `<RuntimeKey/>`, which refuses to render without it, as
/// `<EnsureSshAuthority/>` is for a box trusting the stack's authority. The
/// stored roll is [`SecretRoll::Remint`]: `secrets/revoke` deletes the ring,
/// a hard cut, and the next deploy mints afresh. Its log names labels and key
/// ids, never a value.
#[action]
#[derive(Debug, Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn EnsureRuntimeKey(
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let (store, stack, keys) = cx
		.caller
		.with_state::<StackRuntimeKeys, _>(|entity, keys| {
			keys.resolve(entity, "<EnsureRuntimeKey/>")
		})
		.await??;
	for key in &keys {
		EnsureRuntimeKey::ensure(&store, &stack, key).await?;
	}
	Pass(cx.input).xok()
}

impl EnsureRuntimeKey {
	/// Move `key`'s ring in `store` one step: mint, deliver or settle.
	async fn ensure(
		store: &SecretStore,
		stack: &ResolvedStack,
		key: &RuntimeKey,
	) -> Result {
		let label = key.label();
		let secret = SecretRef::new(label.clone());
		let note = Self::note(stack, key);
		let (value, minted) = store
			.ensure(&secret, Some(&note), SecretRoll::Remint, async || {
				RuntimeKeyValue::mint(label).map(|ring| ring.to_value())
			})
			.await?;
		let ring = RuntimeKeyValue::parse(label, &value)?;
		if minted {
			info!(
				"minted runtime key `{label}` at {}, key {}",
				store.address(&secret),
				ring.key_ids().join(" ")
			);
			return Ok(());
		}
		let next = match ring.is_pending() {
			true => ring.deliver(),
			false => ring.settle(),
		};
		if next == ring {
			info!(
				"runtime key `{label}` holds key {}",
				ring.key_ids().join(" ")
			);
			return Ok(());
		}
		store
			.overwrite(
				&secret,
				next.to_value().expose(),
				Some(&note),
				Some(SecretRoll::Remint),
			)
			.await?;
		match ring.is_pending() {
			true => info!(
				"delivered runtime key `{label}`'s pending key {}, keeping {}: \
				 the next deploy settles to it",
				next.key_ids()[0],
				next.key_ids()[1]
			),
			false => info!(
				"settled runtime key `{label}` to key {}, dropping {}",
				next.key_ids()[0],
				ring.key_ids()[1]
			),
		}
		Ok(())
	}

	/// The note stored beside a ring: the stack it belongs to and what reads
	/// it.
	fn note(stack: &ResolvedStack, key: &RuntimeKey) -> String {
		format!(
			"the runtime key of the stack `{}--{}`, read by every runtime of \
			 its package through `<RuntimeKey/>`: a box granted it by \
			 `ReadsSecrets`, a Worker as its `{}` binding. A deploy mints and \
			 settles it, `runtime-key/roll` pushes a pending key",
			stack.app_name(),
			stack.stage(),
			key.env()
		)
	}
}

/// `<Route path="runtime-key/roll" {RuntimeKeyRoll}/>`, mounted beside
/// `secrets/revoke`: push a fresh pending key in front of every
/// `<RuntimeKey/>`'s ring under the stack, which nothing signs with until a
/// deploy has delivered it to every runtime. A plain verb under the plain
/// deploy credential, asking for no human factor, since a runtime key's
/// power is its own package's tables and cache. Refuses, changing nothing,
/// while any ring already holds a pending key (deploy first) or none is
/// stored (deploy to mint one), and answers the key ids and the two deploys
/// still to run: the first delivers, the second settles.
///
/// ```sh
/// beet site/runtime-key/roll --stage=prod
/// ```
#[action]
#[derive(Debug, Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn RuntimeKeyRoll(cx: ActionContext<Request>) -> Result<Response> {
	let (store, stack, keys) = cx
		.caller
		.with_state::<StackRuntimeKeys, _>(|entity, keys| {
			keys.resolve(entity, "`runtime-key/roll`")
		})
		.await??;
	// every ring read and rolled before any is written, so a refusal
	// changes nothing
	let mut rolled = Vec::new();
	for key in &keys {
		let label = key.label();
		let secret = SecretRef::new(label.clone());
		let value = store
			.require(&secret, || {
				"no ring to roll: deploy the stack, whose \
				 `<EnsureRuntimeKey/>` mints it"
					.into()
			})
			.await?;
		let next =
			RuntimeKeyValue::parse(label, &value)?.push_pending(label)?;
		rolled.push((key, secret, next));
	}
	let mut ledger = String::new();
	for (key, secret, next) in &rolled {
		store
			.overwrite(
				secret,
				next.to_value().expose(),
				Some(&EnsureRuntimeKey::note(&stack, key)),
				Some(SecretRoll::Remint),
			)
			.await?;
		let ids = next.key_ids();
		info!(
			"pushed pending key {} in front of runtime key `{}`'s {}",
			ids[0],
			key.label(),
			ids[1]
		);
		writeln!(
			ledger,
			"runtime key `{}`: pending key {} pushed in front of {}",
			key.label(),
			ids[0],
			ids[1]
		)?;
	}
	writeln!(
		ledger,
		"deploy the stack twice: the first delivers the pending key to every \
		 runtime, which then signs with it, and the second settles to it"
	)?;
	Response::ok_text(ledger).xok()
}

/// The stack's secret store and every `<RuntimeKey/>` declared under it:
/// what [`EnsureRuntimeKey`] and [`RuntimeKeyRoll`] work on.
#[derive(SystemParam)]
pub(crate) struct StackRuntimeKeys<'w, 's> {
	stacks: StackQuery<'w, 's>,
	keys: Query<'w, 's, &'static RuntimeKey>,
}

impl StackRuntimeKeys<'_, '_> {
	/// The store, the stack and its keys, refusing a stack declaring none
	/// with `step` named: the step would work on nothing.
	fn resolve(
		&self,
		entity: Entity,
		step: &str,
	) -> Result<(SecretStore, ResolvedStack, Vec<RuntimeKey>)> {
		let store = self.stacks.secret_store(entity)?;
		let (_, stack) = self.stacks.root(entity)?;
		let keys = self
			.stacks
			.declared(entity)?
			.into_iter()
			.filter_map(|declared| self.keys.get(declared).ok().cloned())
			.collect::<Vec<_>>();
		if keys.is_empty() {
			bevybail!(
				"{step} found no `<RuntimeKey/>` under the stack `{}--{}`: \
				 declare one, or remove the step",
				stack.app_name(),
				stack.stage()
			);
		}
		(store, stack, keys).xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::types::test_support::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A stack over a document store declaring the package's runtime key,
	/// and that store.
	fn keyed_stack(world: &mut World) -> (Entity, SecretStore) {
		let root =
			stack_root(world, DocumentSecrets::new(fwd_path!("secrets.toml")));
		world.spawn((RuntimeKey::default(), ChildOf(root)));
		world.flush();
		let store = world
			.with_state::<StackQuery, _>(|stacks| stacks.secret_store(root))
			.unwrap();
		(root, store)
	}

	/// Run `step` under `root` as its verb would.
	async fn run<Out: 'static + Send + Sync>(
		world: &mut World,
		root: Entity,
		step: impl Bundle,
	) -> Result<Out> {
		world
			.spawn((step, ChildOf(root)))
			.run_async_then(|entity| async move {
				entity.call::<Request, Out>(Request::get("")).await
			})
			.await
	}

	/// One deploy's `<EnsureRuntimeKey/>`.
	async fn deploy(world: &mut World, root: Entity) {
		match run::<Outcome<Request, Response>>(world, root, EnsureRuntimeKey)
			.await
			.unwrap()
		{
			Outcome::Pass(_) => {}
			Outcome::Fail(response) => panic!("failed: {}", response.status()),
		}
	}

	/// `runtime-key/roll`, answering its ledger.
	async fn roll(world: &mut World, root: Entity) -> Result<String> {
		run::<Response>(world, root, RuntimeKeyRoll)
			.await?
			.into_result()
			.await?
			.unwrap_str()
			.await
			.xok()
	}

	/// The ring the store holds now.
	async fn stored(store: &SecretStore) -> RuntimeKeyValue {
		let value = store
			.get(&SecretRef::new(RuntimeKey::LABEL))
			.await
			.unwrap()
			.unwrap();
		RuntimeKeyValue::parse(RuntimeKey::LABEL, &value).unwrap()
	}

	/// A runtime started now: its keyring reads the stored ring on first
	/// use, and keeps it.
	async fn runtime(store: &SecretStore) -> RuntimeKeyring {
		let keyring = stored_keyring(&RuntimeKey::default(), store.clone());
		keyring.key_ids().await.unwrap();
		keyring
	}

	/// A request `signer` signs, as `mount` answers it.
	async fn exchange(
		signer: &RuntimeKeyring,
		mount: &RuntimeKeyring,
	) -> Result<(), RuntimeKeyRefusal> {
		let request = signer
			.sign(Request::get("https://beet.org/tables/rows"))
			.await
			.unwrap();
		mount.verify(request).await.map(|_| ())
	}

	/// A roll with a mount verifying throughout: the verb pushes a pending
	/// key no signer uses, a deploy delivers it so every runtime started
	/// since signs with it while one still holding the first ring is
	/// answered by either, and the next deploy settles, refusing the first.
	#[beet_core::test]
	async fn rolls_without_cutting_anyone_off() {
		let mut world = infra_world();
		let (root, store) = keyed_stack(&mut world);
		// the first deploy mints a ring of one, and the next holds it
		deploy(&mut world, root).await;
		let first = stored(&store).await;
		first.key_ids().len().xpect_eq(1);
		deploy(&mut world, root).await;
		stored(&store).await.xpect_eq(first.clone());
		let old = runtime(&store).await;

		// the verb pushes a pending key, which nothing signs with
		let ledger = roll(&mut world, root).await.unwrap();
		let rolled = stored(&store).await;
		rolled.is_pending().xpect_true();
		ledger
			.as_str()
			.xpect_contains(rolled.key_ids()[0].as_str())
			.xpect_contains(first.key_ids()[0].as_str())
			.xpect_contains("deploy the stack twice");
		exchange(&runtime(&store).await, &old).await.xpect_ok();
		// a second roll waits for the deploy delivering the first
		roll(&mut world, root)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("deploy the stack to deliver it");
		stored(&store).await.xpect_eq(rolled.clone());

		// a deploy delivers it: a runtime started since signs with it
		deploy(&mut world, root).await;
		let delivered = stored(&store).await;
		delivered.is_pending().xpect_false();
		delivered.key_ids().xpect_eq(rolled.key_ids());
		let fresh = runtime(&store).await;
		exchange(&fresh, &runtime(&store).await).await.xpect_ok();
		matches!(
			exchange(&fresh, &old).await,
			Err(RuntimeKeyRefusal::UnknownKey { .. })
		)
		.xpect_true();
		// while one still holding the first ring is answered by either
		exchange(&old, &runtime(&store).await).await.xpect_ok();
		exchange(&old, &old).await.xpect_ok();

		// the next deploy settles, and the first key is refused
		deploy(&mut world, root).await;
		let settled = stored(&store).await;
		settled
			.key_ids()
			.xpect_eq(vec![delivered.key_ids()[0].clone()]);
		matches!(
			exchange(&old, &runtime(&store).await).await,
			Err(RuntimeKeyRefusal::UnknownKey { .. })
		)
		.xpect_true();
		exchange(&fresh, &runtime(&store).await).await.xpect_ok();
		deploy(&mut world, root).await;
		stored(&store).await.xpect_eq(settled);
	}

	/// A ring is stored with its roll and a note naming its stack, and a
	/// roll before any deploy refuses naming the step that mints it.
	#[beet_core::test]
	async fn mints_with_its_roll_and_note() {
		let mut world = infra_world();
		let (root, store) = keyed_stack(&mut world);
		roll(&mut world, root)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`<EnsureRuntimeKey/>` mints it");
		deploy(&mut world, root).await;
		let entries = store.list().await.unwrap();
		entries.len().xpect_eq(1);
		entries[0]
			.roll
			.clone()
			.unwrap()
			.xpect_eq(SecretRoll::Remint);
		entries[0]
			.note
			.clone()
			.unwrap()
			.as_str()
			.xpect_contains("`app--prod`")
			.xpect_contains("`BEET_RUNTIME_KEY` binding");
	}

	/// A stack declaring no key refuses either step by name.
	#[beet_core::test]
	async fn refuses_a_stack_without_a_key() {
		let mut world = infra_world();
		let root =
			stack_root(&mut world, DocumentSecrets::new(fwd_path!("s.toml")));
		run::<Outcome<Request, Response>>(&mut world, root, EnsureRuntimeKey)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("<EnsureRuntimeKey/> found no `<RuntimeKey/>`");
	}

	/// A stack declaring a key renders only when its deploy group mints it
	/// ahead of the apply booting a runtime that reads it.
	#[beet_core::test]
	fn renders_only_when_minted() {
		let error = |func: fn(&mut ChildSpawner)| {
			RenderScope::test_render(|parent| {
				parent.spawn(RuntimeKey::default());
				func(parent);
			})
			.0
			.finish()
			.map(|_| ())
			.map_err(|err| err.to_string())
		};
		error(|_| {})
			.unwrap_err()
			.as_str()
			.xpect_contains("RuntimeKey 'runtime-key'")
			.xpect_contains("no `deploy` route");
		error(|parent| {
			let group = StackDeployGroup::spawn_test(parent);
			parent.spawn((TofuApply::default(), MemberOf(group)));
		})
		.unwrap_err()
		.as_str()
		.xpect_contains("no `<EnsureRuntimeKey/>`");
		error(|parent| {
			let group = StackDeployGroup::spawn_test(parent);
			parent.spawn((TofuApply::default(), MemberOf(group)));
			parent.spawn((EnsureRuntimeKey, MemberOf(group)));
		})
		.unwrap_err()
		.as_str()
		.xpect_contains("runs after its first `<TofuApply/>`");
		error(|parent| {
			let group = StackDeployGroup::spawn_test(parent);
			parent.spawn((EnsureRuntimeKey, MemberOf(group)));
			parent.spawn((TofuApply::default(), MemberOf(group)));
		})
		.xpect_ok();
	}
}
