//! Converging one account's server side rules, signed in as the account: its
//! folders, then its one Sieve script.
use crate::prelude::*;
use beet_core::prelude::*;

/// What converging an account's script did, for provision's log and its
/// second run, which changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptChange {
	/// No filters and no `beet` script.
	Absent,
	/// The installed script is the rendered one and active.
	Unchanged,
	/// The `beet` script was created and activated.
	Created,
	/// The `beet` script was replaced and activated.
	Updated,
	/// The installed script was the rendered one but inactive, and was
	/// activated.
	Activated,
	/// The mailbox declares no filters, so its `beet` script was deactivated
	/// and destroyed.
	Removed,
}

impl AccountPlan {
	/// Sign in as this account on `domain` with its parked credential and
	/// converge its folders, then its script (D5 to D7 of the mail rules).
	///
	/// Runs after the restart, when the server serves its full JMAP surface,
	/// and for every account: one declaring no filters may still hold a
	/// `beet` script to remove.
	pub async fn converge_filters(
		&self,
		mail: &MailStack,
		domain: &str,
	) -> Result {
		let address = self.address(domain);
		let password = mail
			.secrets
			.require(&self.secret, || {
				format!(
					"provision mints the {address} credential before it files anything"
				)
			})
			.await?;
		let client = JmapClient::connect(
			mail.public_origin(),
			&address,
			password.expose(),
		)
		.await?;
		let folders = self.converge_folders(&client).await?;
		let script = self.converge_script(&client, &address).await?;
		info!(
			"{address}: {} filter(s), {folders} folder change(s), script {script:?}",
			self.filters.len()
		);
		Ok(())
	}

	/// Create every declared folder missing and subscribe every one that is
	/// not, so a client showing only subscribed folders shows them (D4).
	/// Returns how many folders it created or subscribed.
	pub async fn converge_folders(&self, client: &JmapClient) -> Result<usize> {
		let declared = self.folders();
		if declared.is_empty() {
			return Ok(0);
		}
		let account_id = client.mail_account()?.to_string();
		let existing = client
			.call_mail(
				"Mailbox/get",
				value!({
					"accountId": &account_id,
					"ids": Value::Null,
					"properties": ["id", "name", "parentId", "isSubscribed"],
				}),
			)
			.await?["list"]
			.clone()
			.into_serde::<Vec<ExistingFolder>>()?;
		let plan = FolderPlan::new(&existing, &declared);
		if let Some(args) = plan.set_args(&account_id) {
			let result = client.call_mail("Mailbox/set", args).await?;
			for key in ["notCreated", "notUpdated"] {
				JmapClient::reject_set_errors("Mailbox", &result, key)?;
			}
		}
		Ok(plan.len())
	}

	/// Install the rendered script as the account's active `beet` script, or
	/// remove it when there are no filters (D5), writing nothing when the
	/// installed script is already the rendered one and active (R6).
	pub async fn converge_script(
		&self,
		client: &JmapClient,
		address: &str,
	) -> Result<ScriptChange> {
		let account_id = client.mail_account()?.to_string();
		let using = [
			JmapClient::CORE_CAPABILITY,
			JmapClient::SIEVE_CAPABILITY,
			JmapClient::BLOB_CAPABILITY,
		];
		let responses = client
			.call_many_using(&using, vec![(
				"SieveScript/get".into(),
				value!({
					"accountId": &account_id,
					"ids": Value::Null,
					"properties": ["id", "name", "blobId", "isActive"],
				}),
				"g".into(),
			)])
			.await?;
		let installed =
			JmapClient::result_of(&responses, "g", "SieveScript/get")?["list"]
				.clone()
				.into_serde::<Vec<InstalledScript>>()?
				.into_iter()
				.find(|script| {
					script.name.eq_ignore_ascii_case(MailFilter::SCRIPT_NAME)
				});

		let (calls, change) =
			match (MailFilter::sieve(&self.filters), &installed) {
				(None, None) => return Ok(ScriptChange::Absent),
				// an active script refuses destroy, and a deactivation in the
				// same call runs only after the destroy is refused, so the
				// deactivation is its own call first
				(None, Some(script)) => {
					let mut calls = Vec::new();
					if script.is_active {
						calls.push(Self::sieve_set(
							&account_id,
							"d",
							value!({ "onSuccessDeactivateScript": true }),
						));
					}
					calls.push(Self::sieve_set(
						&account_id,
						"s",
						value!({ "destroy": [&script.id] }),
					));
					(calls, ScriptChange::Removed)
				}
				(Some(text), Some(script)) => {
					let id = script.id.as_str();
					let current =
						Self::script_text(client, &using, &account_id, script)
							.await?;
					match (
						current.as_deref() == Some(text.as_str()),
						script.is_active,
					) {
						(true, true) => return Ok(ScriptChange::Unchanged),
						(true, false) => (
							vec![Self::sieve_set(
								&account_id,
								"s",
								value!({ "onSuccessActivateScript": id }),
							)],
							ScriptChange::Activated,
						),
						(false, _) => (
							vec![
								Self::upload(&account_id, &text),
								Self::sieve_set(
									&account_id,
									"s",
									value!({
										"update": { id: { "blobId": "#script" } },
										"onSuccessActivateScript": id,
									}),
								),
							],
							ScriptChange::Updated,
						),
					}
				}
				(Some(text), None) => (
					vec![
						Self::upload(&account_id, &text),
						Self::sieve_set(
							&account_id,
							"s",
							value!({
								"create": { "beet": {
									"name": MailFilter::SCRIPT_NAME,
									"blobId": "#script",
								} },
								"onSuccessActivateScript": "#beet",
							}),
						),
					],
					ScriptChange::Created,
				),
			};
		let responses = client.call_many_using(&using, calls).await?;
		if responses.iter().any(|(_, _, id)| id == "u") {
			let upload = JmapClient::result_of(&responses, "u", "Blob/upload")?;
			JmapClient::reject_set_errors("Blob/upload", upload, "notCreated")?;
		}
		if responses.iter().any(|(_, _, id)| id == "d") {
			JmapClient::result_of(&responses, "d", "SieveScript/set")?;
		}
		let set = JmapClient::result_of(&responses, "s", "SieveScript/set")?;
		JmapClient::reject_set_errors("SieveScript", set, "notDestroyed")?;
		for key in ["notCreated", "notUpdated"] {
			if let Some((_, error)) = set[key]
				.as_map()
				.ok()
				.and_then(|failures| failures.iter().next())
			{
				bevybail!(
					"the {address} filter script was refused: {} {}",
					error["type"].as_str().ok().unwrap_or("(unknown)"),
					error["description"].as_str().ok().unwrap_or_default()
				);
			}
		}
		Ok(change)
	}

	/// The installed script's text, `None` when its blob reads as nothing.
	async fn script_text(
		client: &JmapClient,
		using: &[&str],
		account_id: &str,
		script: &InstalledScript,
	) -> Result<Option<String>> {
		let responses = client
			.call_many_using(using, vec![(
				"Blob/get".into(),
				value!({
					"accountId": account_id,
					"ids": [&script.blob_id],
					"properties": ["data:asText"],
				}),
				"b".into(),
			)])
			.await?;
		JmapClient::result_of(&responses, "b", "Blob/get")?["list"]
			.as_list()
			.ok()
			.and_then(|list| list.first())
			.and_then(|blob| blob["data:asText"].as_str().ok())
			.map(String::from)
			.xok()
	}

	/// The `Blob/upload` call carrying `text`, its blob referenced by a later
	/// call of the same request as `#script`.
	fn upload(account_id: &str, text: &str) -> (String, Value, String) {
		(
			"Blob/upload".into(),
			value!({
				"accountId": account_id,
				"create": { "script": {
					"data": [{ "data:asText": text }],
					"type": "application/sieve",
				} },
			}),
			"u".into(),
		)
	}

	/// A `SieveScript/set` call with `args` beside the account id.
	fn sieve_set(
		account_id: &str,
		call_id: &str,
		mut args: Value,
	) -> (String, Value, String) {
		if let Ok(map) = args.as_map_mut() {
			map.insert("accountId", Value::from(account_id));
		}
		("SieveScript/set".into(), args, call_id.into())
	}
}

/// A folder the account already holds, as `Mailbox/get` returns it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExistingFolder {
	/// The server's id for it.
	pub id: SmolStr,
	/// Its own name, one path segment.
	pub name: SmolStr,
	/// The folder it sits in, `None` at the top level.
	#[serde(default)]
	pub parent_id: Option<SmolStr>,
	/// Whether the account shows it in a client listing subscribed folders.
	#[serde(default)]
	pub is_subscribed: bool,
}

/// A Sieve script the account holds, as `SieveScript/get` returns it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstalledScript {
	id: SmolStr,
	name: SmolStr,
	blob_id: SmolStr,
	#[serde(default)]
	is_active: bool,
}

/// The `Mailbox/set` that makes every declared folder exist subscribed: the
/// pure half of [`AccountPlan::converge_folders`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FolderPlan {
	/// Folders to create, parents before children.
	pub creates: Vec<FolderCreate>,
	/// Existing unsubscribed folders on a declared path, by id.
	pub subscribes: Vec<SmolStr>,
}

/// One folder [`FolderPlan`] creates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderCreate {
	/// Its creation id in the `Mailbox/set`, ie `f0`.
	pub creation_id: String,
	/// Its own name, one path segment.
	pub name: SmolStr,
	/// Where it is created.
	pub parent: FolderParent,
}

/// Where a [`FolderCreate`] sits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderParent {
	/// The top level.
	Root,
	/// A folder that exists, by id.
	Existing(SmolStr),
	/// A folder created earlier in the same call, by creation id.
	Created(String),
}

impl FolderPlan {
	/// Plan `declared` paths against the `existing` folders: every level of
	/// every path is created when missing and subscribed when not, matched
	/// case-insensitively as the server files.
	pub fn new(existing: &[ExistingFolder], declared: &[Vec<SmolStr>]) -> Self {
		let mut known = existing
			.iter()
			.filter_map(|folder| {
				Self::path_of(existing, folder).map(|path| {
					(
						path,
						FolderParent::Existing(folder.id.clone()),
						folder.is_subscribed,
					)
				})
			})
			.collect::<Vec<_>>();
		let mut plan = Self::default();
		for path in declared {
			for depth in 1..=path.len() {
				let prefix = &path[..depth];
				match known
					.iter()
					.find(|(known, ..)| Self::same_path(known, prefix))
				{
					Some((_, FolderParent::Existing(id), false)) => {
						if !plan.subscribes.contains(id) {
							plan.subscribes.push(id.clone());
						}
					}
					Some(_) => {}
					None => {
						let parent = match depth {
							1 => FolderParent::Root,
							_ => known
								.iter()
								.find(|(known, ..)| {
									Self::same_path(known, &path[..depth - 1])
								})
								.map(|(_, parent, _)| parent.clone())
								.unwrap_or(FolderParent::Root),
						};
						let creation_id = format!("f{}", plan.creates.len());
						known.push((
							prefix.to_vec(),
							FolderParent::Created(creation_id.clone()),
							true,
						));
						plan.creates.push(FolderCreate {
							name: path[depth - 1].clone(),
							creation_id,
							parent,
						});
					}
				}
			}
		}
		plan
	}

	/// Whether two folder paths name one folder, ie equal ignoring case.
	pub fn same_path(left: &[SmolStr], right: &[SmolStr]) -> bool {
		left.len() == right.len()
			&& left.iter().zip(right).all(|(left, right)| {
				left.to_lowercase() == right.to_lowercase()
			})
	}

	/// How many folders this creates or subscribes.
	pub fn len(&self) -> usize { self.creates.len() + self.subscribes.len() }

	/// Whether there is nothing to do.
	pub fn is_empty(&self) -> bool { self.len() == 0 }

	/// The `Mailbox/set` arguments, `None` when there is nothing to do.
	pub fn set_args(&self, account_id: &str) -> Option<Value> {
		if self.is_empty() {
			return None;
		}
		let create = self
			.creates
			.iter()
			.map(|create| {
				let parent = match &create.parent {
					FolderParent::Root => Value::Null,
					FolderParent::Existing(id) => Value::from(id.as_str()),
					FolderParent::Created(id) => Value::from(format!("#{id}")),
				};
				(
					SmolStr::from(create.creation_id.as_str()),
					value!({
						"name": &create.name,
						"parentId": parent,
						"isSubscribed": true,
					}),
				)
			})
			.collect::<Map>();
		let update = self
			.subscribes
			.iter()
			.map(|id| (id.clone(), value!({ "isSubscribed": true })))
			.collect::<Map>();
		value!({
			"accountId": account_id,
			"create": Value::Map(create),
			"update": Value::Map(update),
		})
		.xsome()
	}

	/// `folder`'s path from the top level, `None` for a parent chain that
	/// does not resolve or loops.
	fn path_of(
		existing: &[ExistingFolder],
		folder: &ExistingFolder,
	) -> Option<Vec<SmolStr>> {
		let mut path = vec![folder.name.clone()];
		let mut parent = folder.parent_id.clone();
		while let Some(id) = parent {
			if path.len() > existing.len() {
				return None;
			}
			let next = existing.iter().find(|folder| folder.id == id)?;
			path.insert(0, next.name.clone());
			parent = next.parent_id.clone();
		}
		Some(path)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn folder(
		id: &str,
		name: &str,
		parent: Option<&str>,
		subscribed: bool,
	) -> ExistingFolder {
		ExistingFolder {
			id: id.into(),
			name: name.into(),
			parent_id: parent.map(SmolStr::from),
			is_subscribed: subscribed,
		}
	}

	fn path(text: &str) -> Vec<SmolStr> {
		text.split('/').map(SmolStr::from).collect()
	}

	fn inbox() -> ExistingFolder { folder("a", "Inbox", None, true) }

	#[beet_core::test]
	fn plans_nested_folders_parent_first() {
		let plan = FolderPlan::new(&[inbox()], &[path("Reports/Robots/Daily")]);
		plan.creates.xpect_eq(vec![
			FolderCreate {
				creation_id: "f0".into(),
				name: "Reports".into(),
				parent: FolderParent::Root,
			},
			FolderCreate {
				creation_id: "f1".into(),
				name: "Robots".into(),
				parent: FolderParent::Created("f0".into()),
			},
			FolderCreate {
				creation_id: "f2".into(),
				name: "Daily".into(),
				parent: FolderParent::Created("f1".into()),
			},
		]);
		let args = plan.set_args("acc").unwrap();
		args["create"]["f1"]["parentId"]
			.as_str()
			.unwrap()
			.xpect_eq("#f0");
		args["create"]["f0"]["parentId"].is_null().xpect_true();
		args["create"]["f2"]["isSubscribed"]
			.as_bool()
			.unwrap()
			.xpect_true();
	}

	/// A missing child of an existing folder hangs off its id.
	#[beet_core::test]
	fn creates_under_an_existing_parent() {
		let plan =
			FolderPlan::new(&[inbox(), folder("r", "reports", None, true)], &[
				path("Reports/Robots"),
			]);
		plan.creates.xpect_eq(vec![FolderCreate {
			creation_id: "f0".into(),
			name: "Robots".into(),
			parent: FolderParent::Existing("r".into()),
		}]);
	}

	#[beet_core::test]
	fn subscribes_an_existing_unsubscribed_folder() {
		let plan = FolderPlan::new(
			&[
				inbox(),
				folder("r", "Reports", None, false),
				folder("b", "Robots", Some("r"), false),
			],
			&[path("Reports/Robots"), path("Reports")],
		);
		plan.creates.is_empty().xpect_true();
		plan.subscribes
			.xpect_eq(vec![SmolStr::from("r"), SmolStr::from("b")]);
		plan.set_args("acc").unwrap()["update"]["b"]["isSubscribed"]
			.as_bool()
			.unwrap()
			.xpect_true();
	}

	#[beet_core::test]
	fn existing_subscribed_folders_plan_nothing() {
		let plan = FolderPlan::new(
			&[
				inbox(),
				folder("r", "Reports", None, true),
				folder("b", "Robots", Some("r"), true),
			],
			&[path("reports/ROBOTS")],
		);
		plan.is_empty().xpect_true();
		plan.set_args("acc").xpect_none();
	}

	/// The same folder declared twice in different case is planned once.
	#[beet_core::test]
	fn an_account_lists_each_folder_once() {
		AccountPlan {
			filters: vec![
				MailFilter::new("Reports").with_subject(vec!["a".into()]),
				MailFilter::new("reports").with_subject(vec!["b".into()]),
				MailFilter::new("Reports/Robots")
					.with_subject(vec!["c".into()]),
			],
			name: "info".into(),
			admin: false,
			aliases: Vec::new(),
			secret: SecretRef::new("mail-account-info"),
		}
		.folders()
		.xpect_eq(vec![path("Reports"), path("Reports/Robots")]);
	}
}
