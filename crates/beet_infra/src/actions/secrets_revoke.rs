//! Removing a human from a stack's secrets: re-seal what they could read,
//! roll what they could have read.
use crate::actions::secret_store;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use core::fmt::Write;

/// `<Route path="secrets/revoke" {SecretsRevoke}/>` — remove a human from a
/// stack: re-seal every group of every declared document to its current
/// list, then roll every secret in the stack's store through its declared
/// [`SecretRoll`], and print what needs a hand. A leaf answering its
/// ledger, so it rides its route rather than stepping in an
/// `{ExchangeSequence}`.
///
/// Git history and the cold bucket keep old ciphertext a removed human can
/// still read, so removal means re-sealing every group they were in AND
/// rolling every secret those groups held. The recipient must already be
/// out of the lists (the verb refuses while they are listed, since a rekey
/// to a list that still names them changes nothing). Then every secret of
/// the store rolls by what minted it declared: a [`SecretRoll::Replace`]
/// through `tofu apply -replace` on its resource, a [`SecretRoll::Remint`] by
/// deleting the entry and running the stack's `deploy` group, which mints a
/// fresh one and re-provisions its consumer, and a [`SecretRoll::Manual`] is
/// printed with its reason as the residue, as is a secret with no roll
/// declared (one parked by hand). It never reports a roll it did not
/// perform, and ends with the count of each.
///
/// ```sh
/// beet mail/secrets/revoke --recipient=age1.. --stage=prod --dry-run
/// beet mail/secrets/revoke --recipient=age1.. --stage=prod
/// ```
#[action]
#[derive(Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn SecretsRevoke(
	/// The recipient (`age1..`) being removed. It must already be out of
	/// every group's list in every declared document: the human edits the
	/// lists first, and the verb refuses while they are still listed.
	#[param]
	recipient: Option<String>,
	/// Print the ledger of what would be re-sealed and rolled and change
	/// nothing.
	#[param]
	dry_run: bool,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let recipient = recipient
		.as_deref()
		.ok_or_else(|| {
			bevyhow!(
				"name the recipient being removed, ie `--recipient=age1..`"
			)
		})?
		.parse::<AgeRecipient>()?;
	let mut ledger = String::new();
	if dry_run {
		writeln!(ledger, "dry run: nothing below is changed")?;
	}

	// the documents: refused while the recipient is listed, re-sealed else
	let documents = SecretsHandle::declared(&cx.caller)
		.await?
		.into_iter()
		.map(|(label, handle)| {
			handle.map_err(|err| bevyhow!("document `{label}`: {err}"))
		})
		.collect::<Result<Vec<_>>>()?;
	let mut opened = Vec::new();
	for handle in &documents {
		if !handle.exists().await? {
			continue;
		}
		let document = handle.read().await?;
		if let Some((group, _)) = document
			.groups
			.iter()
			.find(|(_, group)| group.recipients.contains(&recipient))
		{
			bevybail!(
				"{recipient} is still listed in group `{group}` of document {}: \
				remove it from every list first, then revoke",
				handle.describe()
			);
		}
		opened.push((handle, document));
	}
	let identities = AgeIdentityFile::require()?;
	for (handle, mut document) in opened {
		let report = match dry_run {
			true => RekeyReport {
				rekeyed: document
					.sealed
					.keys()
					.filter(|name| document.is_member(name, &identities))
					.cloned()
					.collect(),
				locked: Vec::new(),
			},
			false => {
				let report = document.rekey(&identities)?;
				handle.write(&document).await?;
				report
			}
		};
		writeln!(
			ledger,
			"document {}: {} group(s) re-sealed{}{}",
			handle.describe(),
			report.rekeyed.len(),
			match report.rekeyed.is_empty() {
				true => String::new(),
				false => format!(" ({})", report.rekeyed.join(", ")),
			},
			match report.locked.is_empty() {
				true => String::new(),
				false => format!(
					"; not a member of {}, a member re-seals those",
					report.locked.join(", ")
				),
			}
		)?;
	}

	// the store: every secret by its declared roll
	let store = secret_store(&cx.caller).await?;
	let plan = RevokePlan::new(store.list().await?);
	for (secret, resource) in &plan.replace {
		writeln!(ledger, "replace `{secret}`: tofu apply -replace={resource}")?;
	}
	for secret in &plan.remint {
		writeln!(
			ledger,
			"remint `{secret}`: deleted, the next deploy mints it"
		)?;
	}
	for (secret, why) in &plan.manual {
		writeln!(ledger, "manual `{secret}`: {why}")?;
	}
	for secret in &plan.undeclared {
		writeln!(
			ledger,
			"manual `{secret}`: no roll declared (parked by hand), roll \
			it where it was made"
		)?;
	}
	if !dry_run {
		if !plan.replace.is_empty() {
			let project = terra::Project::resolve(&cx.caller).await?;
			let resources = plan.resources();
			info!(
				"replacing {} resource(s): {}",
				resources.len(),
				resources.join(", ")
			);
			project.apply_replacing(&resources).await?;
		}
		if !plan.remint.is_empty() {
			let labels = plan
				.remint
				.iter()
				.map(|label| SecretRef::new(label.clone()))
				.collect::<Vec<_>>();
			let deleted = store.delete(&labels).await?;
			for secret in &deleted {
				info!("deleted secret {} for re-minting", secret.label());
			}
			run_deploy(&cx.caller).await?;
		}
	}
	writeln!(
		ledger,
		"{}: {} replaced, {} re-minted, {} manual",
		match dry_run {
			true => "would roll",
			false => "rolled",
		},
		plan.replace.len(),
		plan.remint.len(),
		plan.manual.len() + plan.undeclared.len()
	)?;
	Response::ok_text(ledger).xok()
}

/// A store's secrets sorted by how each rolls.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RevokePlan {
	/// Label and the terraform resource to replace.
	pub replace: Vec<(SmolStr, SmolStr)>,
	/// Labels to delete ahead of a deploy.
	pub remint: Vec<SmolStr>,
	/// Label and why a hand rolls it.
	pub manual: Vec<(SmolStr, SmolStr)>,
	/// Labels with no roll stored, parked by hand.
	pub undeclared: Vec<SmolStr>,
}

impl RevokePlan {
	/// Sort `entries` by roll.
	pub fn new(entries: Vec<SecretEntry>) -> Self {
		let mut plan = Self::default();
		for entry in entries {
			let label = entry.secret.label().clone();
			match entry.roll {
				Some(SecretRoll::Replace { resource }) => {
					plan.replace.push((label, resource))
				}
				Some(SecretRoll::Remint) => plan.remint.push(label),
				// a revoke cannot ask a person for the human factor, so the
				// elevated roll is residue like a manual one, naming the run
				Some(SecretRoll::Elevated) => plan.manual.push((
					label,
					"deploy the stack with `--elevated --roll`, which asks for \
					the human factor"
						.into(),
				)),
				Some(SecretRoll::Manual { why }) => {
					plan.manual.push((label, why))
				}
				None => plan.undeclared.push(label),
			}
		}
		plan
	}

	/// The distinct resources to replace, in first-seen order: two secrets
	/// derived from one resource are one replacement.
	pub fn resources(&self) -> Vec<String> {
		let mut resources = Vec::<String>::new();
		for (_, resource) in &self.replace {
			if !resources.iter().any(|seen| seen == resource.as_str()) {
				resources.push(resource.to_string());
			}
		}
		resources
	}
}

/// Run the stack's `deploy` verb (the forward group `<DeployRoutes/>` names),
/// which mints every re-minted secret and re-provisions its consumer.
async fn run_deploy(caller: &AsyncEntity) -> Result {
	let deploy = caller
		.with_state::<StackDeployGroup, _>(|entity, group| group.route(entity))
		.await??;
	info!("running the stack's deploy to re-mint");
	let response = caller
		.world()
		.entity(deploy)
		.call::<Request, Response>(Request::get("/deploy"))
		.await?;
	match response.status().is_ok() {
		true => Ok(()),
		false => bevybail!(
			"the re-minting deploy failed with {}: {}",
			response.status(),
			response.text().await.unwrap_or_default()
		),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::types::test_support::*;
	use beet_router::prelude::*;
	use beet_scene::prelude::*;

	/// A stack with a document store holding one secret of each roll and a
	/// minted runtime key, an entry document listing the process identity
	/// and alice in `default`, a deploy group minting the runtime key and
	/// the verb routes.
	async fn revocable_stack(
		world: &mut World,
	) -> (Entity, SecretStore, AgeIdentity, SecretsHandle) {
		let alice = AgeIdentity::generate();
		let deploy = world.spawn(Group).id();
		let destroy = world.spawn(Group).id();
		let root = world
			.spawn((
				Stack::new(stack_name!("mail")).with_stage(StageName::PROD),
				BlobStore::temp(),
				PackageStore,
				DocumentSecrets::new(fwd_path!("store.toml")),
				children![
					Secrets::default(),
					Router::with_defaults(),
					RuntimeKey::default()
				],
			))
			.id();
		world.spawn((EnsureRuntimeKey, ChildOf(root), MemberOf(deploy)));
		world.flush();
		let router = world.entity(root).get::<Children>().unwrap()[1];
		world
			.entity_mut(router)
			.insert_template(DeployRoutes {
				deploy: Some(deploy),
				destroy: Some(destroy),
			})
			.unwrap();
		world.flush();
		let store = world
			.with_state::<StackQuery, _>(|stacks| stacks.secret_store(root))
			.unwrap();
		for (label, roll) in [
			(
				"cold-access-key-id",
				SecretRoll::replace("cloudflare_account_token.x"),
			),
			(
				"cold-secret-access-key",
				SecretRoll::replace("cloudflare_account_token.x"),
			),
			("mail-admin-password", SecretRoll::Remint),
			("dkim-example-com", SecretRoll::manual("a new selector")),
		] {
			store
				.create(&SecretRef::new(label), "x", None, roll)
				.await
				.unwrap();
		}
		// the runtime key a deploy minted
		store
			.create(
				&SecretRef::new(RuntimeKey::LABEL),
				RuntimeKeyValue::mint(RuntimeKey::LABEL)
					.unwrap()
					.to_value()
					.expose(),
				None,
				SecretRoll::Remint,
			)
			.await
			.unwrap();
		// one parked by hand, with no roll
		store
			.overwrite(&SecretRef::new("comail-did"), "did:plc", None, None)
			.await
			.unwrap();
		// the entry document, sealed to both humans
		let entry = SecretsHandle::new(
			world.get::<BlobStore>(root).unwrap().clone(),
			"secrets.toml",
		)
		.unwrap();
		let mut identities = AgeIdentityFile::default();
		identities.push(process_identity());
		let mut document = SecretsDocument::default();
		document.groups.insert(
			"default".into(),
			SecretsGroup::new(vec![
				process_identity().to_recipient(),
				alice.to_recipient(),
			]),
		);
		document
			.set(&identities, "default", "TOKEN", "1", default())
			.unwrap();
		entry.write(&document).await.unwrap();
		(root, store, alice, entry)
	}

	async fn revoke(
		world: &mut World,
		root: Entity,
		args: &str,
	) -> Result<String> {
		let request = Request::from_cli_str(args);
		world
			.spawn((SecretsRevoke, ChildOf(root)))
			.run_async_then(|entity| async move {
				entity.call::<Request, Response>(request).await
			})
			.await?
			.into_result()
			.await?
			.unwrap_str()
			.await
			.xok()
	}

	/// The documented mount: a leaf answering its ledger rides its route,
	/// `<Route path="secrets/revoke" {SecretsRevoke}/>`, and the router
	/// dispatches to it by path.
	#[beet_core::test]
	async fn rides_its_route() {
		let mut world = infra_world();
		let (root, _, alice, _) = revocable_stack(&mut world).await;
		let router = world.entity(root).get::<Children>().unwrap()[1];
		let body = BsxParser::body(
			&world,
			r#"<Route path="secrets/revoke" {SecretsRevoke}/>"#,
		)
		.unwrap();
		world.spawn(ChildOf(router)).insert_template(body).unwrap();
		world.flush();
		world
			.entity_mut(router)
			.exchange(Request::from_cli_str(&format!(
				"secrets/revoke --recipient={} --dry-run",
				alice.to_recipient()
			)))
			.await
			.into_result()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("still listed in group `default`");
	}

	/// Refused while the recipient is listed; a dry run then prints the
	/// whole ledger and changes nothing; the real run re-seals so alice can
	/// no longer read, deletes the re-mintable secrets and runs the deploy,
	/// which mints the runtime key afresh.
	#[beet_core::test]
	async fn revokes_a_recipient() {
		let mut world = infra_world();
		let (root, store, alice, entry) = revocable_stack(&mut world).await;
		let alice_recipient = alice.to_recipient().to_string();
		let args = format!("--recipient={alice_recipient}");
		revoke(&mut world, root, &args)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("still listed in group `default`");

		// the human takes alice out of the list
		let mut document = entry.read().await.unwrap();
		document
			.groups
			.get_mut("default")
			.unwrap()
			.recipients
			.retain(|recipient| recipient != &alice.to_recipient());
		entry.write(&document).await.unwrap();
		let mut alice_file = AgeIdentityFile::default();
		alice_file.push(alice.clone());
		entry
			.read()
			.await
			.unwrap()
			.open(&alice_file)
			.unwrap()
			.get("TOKEN")
			.xpect_some();

		let ledger = revoke(&mut world, root, &format!("{args} --dry-run"))
			.await
			.unwrap();
		ledger
			.as_str()
			.xpect_contains("dry run")
			.xpect_contains("document `secrets` (secrets.toml): 1 group(s) re-sealed (default)")
			.xpect_contains("replace `cold-access-key-id`: tofu apply -replace=cloudflare_account_token.x")
			.xpect_contains("remint `mail-admin-password`")
			.xpect_contains("manual `dkim-example-com`: a new selector")
			.xpect_contains("manual `comail-did`: no roll declared")
			.xpect_contains("remint `runtime-key`")
			.xpect_contains("would roll: 2 replaced, 2 re-minted, 2 manual");
		// nothing changed
		entry
			.read()
			.await
			.unwrap()
			.open(&alice_file)
			.unwrap()
			.get("TOKEN")
			.xpect_some();
		store.list().await.unwrap().len().xpect_eq(6);
		let runtime_key = || async {
			store
				.get(&SecretRef::new(RuntimeKey::LABEL))
				.await
				.unwrap()
				.map(|value| {
					RuntimeKeyValue::parse(RuntimeKey::LABEL, &value)
						.unwrap()
						.key_ids()
				})
		};
		let minted = runtime_key().await.unwrap();

		// the store here has a `replace`, which needs tofu: dry runs only
		// for it, so the live run is against the rest
		store
			.delete(&[
				SecretRef::new("cold-access-key-id"),
				SecretRef::new("cold-secret-access-key"),
			])
			.await
			.unwrap();
		let ledger = revoke(&mut world, root, &args).await.unwrap();
		ledger
			.as_str()
			.xpect_contains("rolled: 0 replaced, 2 re-minted, 2 manual");
		// the runtime key is cut, and the deploy the revoke ran minted afresh
		(runtime_key().await.unwrap() != minted).xpect_true();
		entry
			.read()
			.await
			.unwrap()
			.open(&alice_file)
			.unwrap()
			.get("TOKEN")
			.xpect_none();
		store
			.get(&SecretRef::new("mail-admin-password"))
			.await
			.unwrap()
			.xpect_none();
		store
			.get(&SecretRef::new("dkim-example-com"))
			.await
			.unwrap()
			.xpect_some();
	}

	/// Two secrets derived from one resource are one replacement.
	#[beet_core::test]
	fn a_plan_sorts_by_roll() {
		let entry = |label: &str, roll: Option<SecretRoll>| SecretEntry {
			secret: SecretRef::new(label),
			address: label.into(),
			note: None,
			modified: None,
			roll,
		};
		let plan = RevokePlan::new(vec![
			entry("a", Some(SecretRoll::replace("r.x"))),
			entry("b", Some(SecretRoll::replace("r.x"))),
			entry("c", Some(SecretRoll::replace("r.y"))),
			entry("d", Some(SecretRoll::Remint)),
			entry("e", Some(SecretRoll::manual("why"))),
			entry("f", None),
		]);
		plan.resources()
			.xpect_eq(vec!["r.x".to_string(), "r.y".to_string()]);
		plan.remint.xpect_eq(vec![SmolStr::new("d")]);
		plan.manual.xpect_eq(vec![("e".into(), "why".into())]);
		plan.undeclared.xpect_eq(vec![SmolStr::new("f")]);
	}
}
