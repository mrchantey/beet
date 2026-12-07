//! Versioned artifact storage for deploy, rollback, and rollforward.
//!
//! Every read and write here goes through a [`BlobStore`], so nothing in this
//! module knows or cares which backend holds the versions.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use bytes::Bytes;

/// Metadata about a deployed version, published by [`ArtifactsClient`] into
/// the stack's package store under this layout:
///
/// ```text
/// <id>/package/           the document, the mirror root a process boots from
/// <id>/bin/<label>     each artifact binary
/// <id>/ledger.json     this record
/// current/ledger.json  the version being served
/// current/<label>.env  the per-artifact release pointers
/// ```
///
/// Every key composes through this type, so the uri a compute bakes, the
/// prefix a sync writes and the object a prune removes cannot describe the
/// store differently. The document sits one level down deliberately: a
/// content-only sync mirrors `package/` alone, so it can never delete the binary
/// beside it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtifactLedger {
	pub deploy_id: Uuid,
	pub timestamp: String,
	pub artifacts: HashMap<SmolStr, ArtifactEntry>,
	/// The package store this version's documents were published to, rooted at this
	/// version's own prefix.
	///
	/// It rides the ledger because a machine that resolves its release per start
	/// has to resolve its DOCUMENT per start too, or a rollback would move the
	/// binary and leave it reading a newer deploy's document. See
	/// [`release_pointer`](Self::release_pointer).
	///
	/// Defaulted on read: ledgers published before this field existed are still
	/// rollback targets, and a deploy that could not parse them could not roll
	/// back to them.
	#[serde(default)]
	pub package: Option<StoreUri>,
	/// The source tree this version was built from, see [`DeploySource`].
	///
	/// Defaulted on read to [`DeploySource::default`], which reads as not
	/// recorded, for the same reason as [`package`](Self::package).
	#[serde(default)]
	pub source: DeploySource,
	/// The [`TypeSchemas`] of the package this version's binary was deployed
	/// with, compiled from the source it was built from: how a content-only
	/// verb tells whether the binary reads what it is about to publish
	/// ([`check_reads`](Self::check_reads)).
	///
	/// `None` where the deploy linked no package, and on a ledger published
	/// before this field existed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub schemas: Option<TypeSchemas>,
}

impl ArtifactLedger {
	/// The env name a release pointer publishes the versioned artifact key
	/// under, read by the machine's fetch script.
	pub const ARTIFACT_KEY_VAR: &'static str = "BEET_ARTIFACT_KEY";

	/// Create a new ledger with the given deploy id and timestamp.
	pub fn new(deploy_id: Uuid, timestamp: String) -> Self {
		Self {
			deploy_id,
			timestamp,
			artifacts: default(),
			package: None,
			source: default(),
			schemas: None,
		}
	}

	/// Check that this version's binary reads a package whose scenes compiled
	/// to `compiled`, what a content-only verb asks before publishing into
	/// it: a binary reflecting one of their types differently fails to boot
	/// from them.
	///
	/// ## Errors
	/// Errors, naming the `deploy` that ships a binary reading them, when
	/// the binary reflects a type differently or is not known to hold one,
	/// and when this version recorded no schemas to compare.
	pub fn check_reads(&self, compiled: &TypeSchemas) -> Result {
		let Some(live) = &self.schemas else {
			bevybail!(
				"the live {} recorded no type schemas, so whether its binary \
				 reads this package is unknown. Run the stack's `deploy` verb.",
				self.describe()
			);
		};
		compiled.read_by(live).map_err(|err| {
			bevyhow!(
				"the live {} cannot read this package: its binary {err}. Run \
				 the stack's `deploy` verb, which ships a binary built from \
				 this source.",
				self.describe()
			)
		})
	}

	/// The [`TypeSchemas`] of the package the launch at `caller` linked,
	/// `None` where it links none or its record holds none.
	///
	/// ## Errors
	/// Errors when the record's schemas do not read.
	pub async fn linked_schemas(
		caller: &AsyncEntity,
	) -> Result<Option<TypeSchemas>> {
		caller
			.with_state::<LinkedPackageQuery, _>(|entity, linked| {
				linked
					.get(entity)
					.ok()
					.map(|linked| {
						linked.package().body().try_get::<TypeSchemas>()
					})
					.transpose()
					.map(Option::flatten)
			})
			.await?
	}

	/// One line naming this version and the source it was built from, ie
	/// `version 0199.. built from 38f6913-dirty (38f69137d.., uncommitted diff
	/// 5c1e..)`, what a verb moving the current version reports.
	pub fn describe(&self) -> String {
		format!("version {} built from {}", self.deploy_id, self.source)
	}

	/// Record the package store this version's documents live in, so the release
	/// pointer can publish it. See [`package`](Self::package).
	pub fn with_package(mut self, package: StoreUri) -> Self {
		self.package = Some(package);
		self
	}
	#[cfg(test)]
	fn default_test() -> Self { Self::new(uuid_ext::now_v7(), now_timestamp()) }

	/// Register an artifact in this ledger.
	/// Returns an error if an artifact with this label already exists.
	fn push_artifact(
		&mut self,
		label: impl Into<SmolStr>,
		entry: ArtifactEntry,
	) -> Result<()> {
		let label = label.into();
		if self.artifacts.contains_key(&label) {
			bevybail!(
				"artifact with label '{}' already exists in ledger {}",
				label,
				self.deploy_id
			);
		}
		self.artifacts.insert(label, entry);
		Ok(())
	}

	/// The ledger's own key relative to [`version_prefix`](Self::version_prefix).
	const LEDGER_NAME: FwdPath = fwd_path!("ledger.json");
	/// The directory under a version prefix holding the document.
	const PACKAGE_DIR: FwdPath = fwd_path!("package");
	/// The directory under a version prefix holding the artifact binaries.
	const BIN_DIR: FwdPath = fwd_path!("bin");
	/// The prefix holding what is current: the ledger and the release pointers.
	const CURRENT_DIR: FwdPath = fwd_path!("current");

	/// The key prefix holding everything one version owns: its document, its
	/// ledger and each artifact binary it published.
	pub fn version_prefix(uuid: &Uuid) -> FwdPath {
		PathSegment::of(uuid).into()
	}
	/// The mirror root of one version's document, the uri a process boots
	/// from: `<id>/package`.
	pub fn version_package_dir(uuid: &Uuid) -> FwdPath {
		Self::version_prefix(uuid).join(&Self::PACKAGE_DIR)
	}
	/// One version's artifact binary: `<id>/bin/<name>`.
	///
	/// # Errors
	/// Errors when `artifact_name` is no path within the version.
	pub fn version_artifact_key(
		uuid: &Uuid,
		artifact_name: &str,
	) -> Result<FwdPath> {
		Self::version_prefix(uuid)
			.join(&Self::BIN_DIR)
			.try_join(artifact_name)
	}
	fn version_ledger_key(uuid: &Uuid) -> FwdPath {
		Self::version_prefix(uuid).join(&Self::LEDGER_NAME)
	}
	/// This version's key for `artifact_name`, see
	/// [`version_artifact_key`](Self::version_artifact_key).
	///
	/// # Errors
	/// Errors when `artifact_name` is no path within the version.
	pub fn artifact_key(&self, artifact_name: &str) -> Result<FwdPath> {
		Self::version_artifact_key(&self.deploy_id, artifact_name)
	}
	fn ledger_key(&self) -> FwdPath {
		Self::version_ledger_key(&self.deploy_id)
	}
	/// The key naming the version being served: `current/ledger.json`.
	fn current_ledger_key() -> FwdPath {
		Self::CURRENT_DIR.join(&Self::LEDGER_NAME)
	}

	/// The stable key naming the current release of one artifact, ie
	/// `current/my-app.env`.
	///
	/// The indirection that lets a deployed machine be described without naming
	/// a deploy: a boot script pointed at this key resolves the current binary
	/// at every start, so the machine's own config never mentions a version and
	/// never changes when only the code does. [`publish_ledger`] and
	/// [`set_current`] are the only writers, so rolling back re-points it too.
	///
	/// [`publish_ledger`]: ArtifactsClient::publish_ledger
	/// [`set_current`]: ArtifactsClient::set_current
	///
	/// # Errors
	/// Errors when `artifact_name` is no file name.
	pub fn release_pointer_key(artifact_name: &str) -> Result<FwdPath> {
		Self::CURRENT_DIR.try_join(format!("{artifact_name}.env"))
	}

	/// The pointer body: an env file, so one file serves both readers a
	/// deployed box needs, a shell `.` and a systemd `EnvironmentFile=`.
	///
	/// The deploy identity and the package store render through
	/// [`BootstrapConfig::to_env`], the same table the runtime parses, so the
	/// names cannot drift. The artifact key is the pointer's own knob, not a
	/// bootstrap one: it tells the machine what to download, not the process how
	/// to boot.
	///
	/// The package store is here rather than on the machine's own config because it
	/// changes every deploy, and a machine whose config changes every deploy is
	/// rebuilt every deploy. Publishing it here means the box resolves its
	/// binary AND the document that binary was built against from one file, at
	/// every start, and a rollback moves both because it rewrites this file.
	fn release_pointer(&self, artifact_name: &str) -> Result<String> {
		let entry = self.artifacts.get(artifact_name).ok_or_else(|| {
			bevyhow!(
				"no artifact '{artifact_name}' in ledger {}",
				self.deploy_id
			)
		})?;
		let mut body = BootstrapConfig {
			deploy_id: Some(self.deploy_id.to_string().into()),
			deploy_timestamp: Some(self.timestamp.clone().into()),
			package: self.package.clone(),
			..default()
		}
		.to_env()
		.iter()
		.map(|(key, value)| format!("{key}={value}\n"))
		.collect::<String>();
		body.push_str(&format!(
			"{}={}\n",
			Self::ARTIFACT_KEY_VAR,
			entry.bucket_key
		));
		body.xok()
	}
}

/// Metadata about a single artifact within a version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtifactEntry {
	/// The artifact's key within the artifact store.
	pub bucket_key: SmolStr,
	/// Base64-encoded SHA256 hash for Terraform source_code_hash
	pub source_hash: SmolStr,
}

impl ArtifactEntry {
	#[cfg(test)]
	fn default_test() -> Self {
		Self {
			bucket_key: "test-key".into(),
			source_hash: "test-hash".into(),
		}
	}
}

/// Runtime client for artifact operations on a provisioned store.
#[derive(Debug, Clone, Get)]
pub struct ArtifactsClient {
	store: BlobStore,
	ledger: ArtifactLedger,
}

impl ArtifactsClient {
	pub fn new(store: BlobStore, ledger: ArtifactLedger) -> Self {
		Self { store, ledger }
	}

	pub fn deploy_id(&self) -> &Uuid { &self.ledger.deploy_id }

	/// Record the package store this deploy publishes its documents to, so the
	/// ledger and every release pointer it writes name it. See
	/// [`ArtifactLedger::package`].
	pub fn with_package(mut self, package: StoreUri) -> Self {
		self.ledger.package = Some(package);
		self
	}

	/// Record the source tree this deploy was built from. See
	/// [`ArtifactLedger::source`].
	pub fn with_source(mut self, source: DeploySource) -> Self {
		self.ledger.source = source;
		self
	}

	/// Record the schemas of the package this deploy ships with. See
	/// [`ArtifactLedger::schemas`].
	pub fn with_schemas(mut self, schemas: Option<TypeSchemas>) -> Self {
		self.ledger.schemas = schemas;
		self
	}

	/// Upload a single artifact binary to the versioned path.
	pub async fn upload_artifact(
		&mut self,
		artifact_name: &str,
		bytes: impl Into<Bytes>,
		entry: ArtifactEntry,
	) -> Result {
		self.ledger.push_artifact(artifact_name, entry)?;
		let key = self.ledger.artifact_key(artifact_name)?;
		self.store.insert(&key, bytes).await
	}

	/// Upload the version ledger and set it as current.
	pub async fn publish_ledger(&self) -> Result {
		let bytes = MediaType::Json
			.serialize_with_options(&self.ledger, SerializeOptions {
				pretty: true,
			})?;
		// store version ledger
		self.store
			.insert(&self.ledger.ledger_key(), bytes.clone())
			.await?;
		// set as current
		self.store
			.insert(&ArtifactLedger::current_ledger_key(), bytes)
			.await?;
		self.publish_release_pointers(&self.ledger).await
	}

	/// Re-point every artifact's stable release pointer at `ledger`, see
	/// [`ArtifactLedger::release_pointer_key`]. Runs on every write of the
	/// current pointer, so a rollback moves the machines' view of "current" with
	/// the ledger rather than leaving them on the version they last booted.
	async fn publish_release_pointers(
		&self,
		ledger: &ArtifactLedger,
	) -> Result {
		for artifact_name in ledger.artifacts.keys() {
			self.store
				.insert(
					&ArtifactLedger::release_pointer_key(artifact_name)?,
					ledger.release_pointer(artifact_name)?.into_bytes(),
				)
				.await?;
		}
		Ok(())
	}

	/// Read the current ledger.
	pub async fn current_ledger(&self) -> Result<Option<ArtifactLedger>> {
		let key = ArtifactLedger::current_ledger_key();
		if !self.store.exists(&key).await? {
			return Ok(None);
		}
		let bytes = self.store.get(&key).await?;
		MediaType::Json.deserialize(&bytes).map(Some)
	}

	/// Download an artifact by name and version.
	pub async fn download(
		&self,
		artifact_name: &str,
		version: &Uuid,
	) -> Result<Bytes> {
		let key = ArtifactLedger::version_artifact_key(version, artifact_name)?;
		self.store.get(&key).await
	}

	/// Set a specific version as the current version, returning its ledger.
	pub async fn set_current(&self, version: &Uuid) -> Result<ArtifactLedger> {
		let key = ArtifactLedger::version_ledger_key(version);
		let ledger_bytes = self.store.get(&key).await?;
		let ledger: ArtifactLedger =
			MediaType::Json.deserialize(&ledger_bytes)?;
		self.store
			.insert(&ArtifactLedger::current_ledger_key(), ledger_bytes)
			.await?;
		self.publish_release_pointers(&ledger).await?;
		ledger.xok()
	}

	/// List all deployed versions, sorted chronologically: every
	/// `<uuid>/ledger.json`, which excludes the served one under `current/`.
	pub async fn list_versions(&self) -> Result<Vec<Uuid>> {
		let mut versions = self
			.store
			.list()
			.await?
			.iter()
			.filter_map(|key| {
				let key = key.to_string();
				let (version, name) = key.split_once('/')?;
				(name == ArtifactLedger::LEDGER_NAME.as_str())
					.then(|| Uuid::parse_str(version).ok())
					.flatten()
			})
			.collect::<Vec<_>>();
		versions.sort();
		versions.xok()
	}

	/// Roll back N versions from the current version, returning the ledger
	/// now current.
	pub async fn rollback(&self, count: usize) -> Result<ArtifactLedger> {
		let versions = self.list_versions().await?;
		let current = self
			.current_ledger()
			.await?
			.ok_or_else(|| bevyhow!("no current version to rollback from"))?;
		let current_idx = versions
			.iter()
			.position(|ver| *ver == current.deploy_id)
			.ok_or_else(|| {
				bevyhow!("current version not found in version list")
			})?;
		let target_idx = current_idx.checked_sub(count).ok_or_else(|| {
			bevyhow!(
				"cannot rollback {count} versions, only {current_idx} available"
			)
		})?;
		self.set_current(&versions[target_idx]).await
	}

	/// The versions a retention of `keep` drops: everything older than the newest
	/// `keep`, and never the current one.
	///
	/// The current version is excluded even when it falls outside the window,
	/// because "current" is where a rollback counts back FROM: pruning it would
	/// leave the ledger pointing at a version whose artifacts are gone. In the
	/// ordinary case it is the newest and inside the window anyway.
	///
	/// What is retained IS the rollback range, since [`rollback`](Self::rollback)
	/// indexes into [`list_versions`](Self::list_versions). So this is one
	/// decision, not a cleanup: raising `keep` lengthens how far back a rollback
	/// can reach.
	pub async fn prunable_versions(&self, keep: usize) -> Result<Vec<Uuid>> {
		let versions = self.list_versions().await?;
		let current =
			self.current_ledger().await?.map(|ledger| ledger.deploy_id);
		let retained = versions.len().saturating_sub(keep);
		versions[..retained]
			.iter()
			.filter(|version| Some(**version) != current)
			.copied()
			.collect::<Vec<_>>()
			.xok()
	}

	/// Remove one version whole: its ledger first, then everything else under
	/// its prefix, the binaries and the document alike.
	///
	/// The ledger goes first because it is what [`list_versions`] answers from,
	/// so the version leaves the rollback range before any binary it names does.
	/// A failure part way through therefore leaves an unreachable orphan rather
	/// than a listed version whose binary has already gone.
	///
	/// [`list_versions`]: ArtifactsClient::list_versions
	pub async fn remove_version(&self, version: &Uuid) -> Result {
		let store = self
			.store
			.with_subdir(ArtifactLedger::version_prefix(version));
		let ledger = ArtifactLedger::LEDGER_NAME;
		if store.exists(&ledger).await? {
			store.remove(&ledger).await?;
		}
		for key in store.list().await? {
			store.remove(&key).await?;
		}
		Ok(())
	}

	/// Roll forward to the latest version, returning the ledger now current.
	pub async fn rollforward(&self) -> Result<ArtifactLedger> {
		let versions = self.list_versions().await?;
		let target = versions.last().ok_or_else(|| {
			bevyhow!("no versions available to rollforward to")
		})?;
		self.set_current(target).await
	}
}

pub(crate) fn now_timestamp() -> String {
	format!("{}s", time_ext::now().as_secs())
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A machine that resolves its release per start has to resolve its DOCUMENT
	/// per start too, or a rollback moves the binary and leaves it reading a
	/// newer deploy's document. The pointer is the one file it reads, so the
	/// store rides it beside the artifact key, and `set_current` rewrites both
	/// together.
	#[beet_core::test]
	async fn the_pointer_carries_the_package_store() {
		let store = BlobStore::temp();
		let uri = |version: &str| {
			StoreUri::parse(&format!("s3://beet-site--prod--package/{version}"))
				.unwrap()
		};
		let first = test_ledger(vec![("app", "versions/v1/app", "h1")])
			.with_package(uri("v1"));
		let second = test_ledger(vec![("app", "versions/v2/app", "h2")])
			.with_package(uri("v2"));
		let client = ArtifactsClient::new(store.clone(), first.clone());
		client.publish_ledger().await.unwrap();
		ArtifactsClient::new(store.clone(), second.clone())
			.publish_ledger()
			.await
			.unwrap();

		let pointer = async || {
			String::from_utf8(
				store
					.get(&ArtifactLedger::release_pointer_key("app").unwrap())
					.await
					.unwrap()
					.to_vec(),
			)
			.unwrap()
		};
		pointer()
			.await
			.as_str()
			.xpect_contains("BEET_PACKAGE=s3://beet-site--prod--package/v2");
		// the whole point: a rollback moves the document with the binary
		client.set_current(&first.deploy_id).await.unwrap();
		pointer()
			.await
			.as_str()
			.xpect_contains("BEET_PACKAGE=s3://beet-site--prod--package/v1")
			.xpect_contains("BEET_ARTIFACT_KEY=versions/v1/app");
	}

	/// The ledger names the source each version was built from, and a
	/// rollback answers with the version it moved to, so the verb can say what
	/// now serves.
	#[beet_core::test]
	async fn the_ledger_records_its_source() {
		let store = BlobStore::temp();
		let source = |commit: &str| DeploySource::Git {
			commit: commit.into(),
			describe: commit[..7].into(),
			diff_hash: None,
		};
		let first = ArtifactsClient::new(
			store.clone(),
			test_ledger(vec![("app", "versions/v1/app", "h1")]),
		)
		.with_source(source("38f69137d0"));
		first.publish_ledger().await.unwrap();
		ArtifactsClient::new(
			store.clone(),
			test_ledger(vec![("app", "versions/v2/app", "h2")]),
		)
		.with_source(source("c86e14a0a0"))
		.publish_ledger()
		.await
		.unwrap();
		first
			.rollback(1)
			.await
			.unwrap()
			.source
			.xpect_eq(source("38f69137d0"));
	}

	/// A sync publishes into the live version without replacing its binary,
	/// so it is refused where that binary reflects a type of the package
	/// differently: a field added since the deploy failed every boot after
	/// a sync restarted the function.
	#[beet_core::test]
	fn checks_its_binary_reads_the_package() {
		let schemas = |digest: &str| {
			TypeSchemas(
				[(
					"beet_core::package::runtime::Runtime".into(),
					digest.into(),
				)]
				.into(),
			)
		};
		let mut ledger = test_ledger(vec![("app", "versions/v1/app", "h1")]);
		ledger
			.check_reads(&schemas("01"))
			.unwrap_err()
			.to_string()
			.xpect_contains("recorded no type schemas")
			.xpect_contains("`deploy`");
		ledger.schemas = Some(schemas("01"));
		ledger.check_reads(&schemas("01")).unwrap();
		ledger
			.check_reads(&schemas("02"))
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"reflects `beet_core::package::runtime::Runtime` differently",
			)
			.xpect_contains("`deploy`");
	}

	/// A ledger published before the store and the source rode it is still a
	/// rollback target, and a deploy that could not parse one could not roll
	/// back to it.
	#[beet_core::test]
	async fn a_ledger_without_a_repo_still_parses() {
		let store = BlobStore::temp();
		let ledger = test_ledger(vec![("app", "versions/v1/app", "h1")]);
		let json = value!({
			"deploy_id": (Value::from_serde(&ledger.deploy_id).unwrap()),
			"timestamp": (&ledger.timestamp),
			"artifacts": (Value::from_serde(&ledger.artifacts).unwrap()),
		});
		store
			.insert(
				&ArtifactLedger::current_ledger_key(),
				MediaType::Json.serialize(&json).unwrap(),
			)
			.await
			.unwrap();
		let ledger =
			ArtifactsClient::new(store, ArtifactLedger::default_test())
				.current_ledger()
				.await
				.unwrap()
				.unwrap();
		ledger.package.xpect_none();
		ledger.source.xpect_eq(DeploySource::default());
	}

	fn test_ledger(artifacts: Vec<(&str, &str, &str)>) -> ArtifactLedger {
		let mut ledger =
			ArtifactLedger::new(uuid_ext::now_v7(), now_timestamp());
		for (name, artifact_key, hash) in artifacts {
			ledger
				.push_artifact(name, ArtifactEntry {
					bucket_key: artifact_key.into(),
					source_hash: hash.into(),
				})
				.unwrap();
		}
		ledger
	}

	#[beet_core::test]
	async fn upload_and_download() {
		let mut client = ArtifactsClient::new(
			BlobStore::temp(),
			ArtifactLedger::default_test(),
		);
		let bytes = b"hello world".to_vec();
		client
			.upload_artifact(
				"my-app.zip",
				bytes.clone(),
				ArtifactEntry::default_test(),
			)
			.await
			.unwrap();
		let uuid = client.ledger().deploy_id;
		let downloaded = client.download("my-app.zip", &uuid).await.unwrap();
		downloaded.to_vec().xpect_eq(bytes);
	}

	#[beet_core::test]
	async fn publish_and_read_ledger() {
		let ledger =
			test_ledger(vec![("app.zip", "versions/x/app.zip", "abc123")]);
		let client = ArtifactsClient::new(BlobStore::temp(), ledger.clone());
		client.current_ledger().await.unwrap().xpect_eq(None);
		client.publish_ledger().await.unwrap();
		let current = client.current_ledger().await.unwrap().unwrap();
		current.deploy_id.xpect_eq(ledger.deploy_id);
		current.artifacts.len().xpect_eq(1);
	}

	/// Publishing a ledger also re-points each artifact's stable release
	/// pointer, and a rollback moves it back: this is the only channel a
	/// deployed machine learns which binary is current through, so it has to
	/// track the ledger rather than the boot it happened to start from.
	#[beet_core::test]
	async fn release_pointer_tracks_the_current_ledger() {
		let store = BlobStore::temp();
		let first = test_ledger(vec![("app", "versions/v1/app", "h1")]);
		let second = test_ledger(vec![("app", "versions/v2/app", "h2")]);
		let client = ArtifactsClient::new(store.clone(), first.clone());
		client.publish_ledger().await.unwrap();
		ArtifactsClient::new(store.clone(), second.clone())
			.publish_ledger()
			.await
			.unwrap();

		let pointer = async || {
			String::from_utf8(
				store
					.get(&ArtifactLedger::release_pointer_key("app").unwrap())
					.await
					.unwrap()
					.to_vec(),
			)
			.unwrap()
		};
		pointer()
			.await
			.as_str()
			.xpect_contains("BEET_ARTIFACT_KEY=versions/v2/app")
			.xpect_contains(&format!("BEET_DEPLOY_ID={}", second.deploy_id));
		// a rollback re-points it, so the next unit start pulls the older binary
		client.set_current(&first.deploy_id).await.unwrap();
		pointer()
			.await
			.as_str()
			.xpect_contains("BEET_ARTIFACT_KEY=versions/v1/app")
			.xpect_contains(&format!("BEET_DEPLOY_ID={}", first.deploy_id));
	}

	#[beet_core::test]
	async fn list_versions_sorted() {
		let store = BlobStore::temp();
		let client1 = ArtifactsClient::new(
			store.clone(),
			test_ledger(vec![("app.zip", "v1", "h1")]),
		);
		let client2 = ArtifactsClient::new(
			store.clone(),
			test_ledger(vec![("app.zip", "v2", "h2")]),
		);
		client1.publish_ledger().await.unwrap();
		client2.publish_ledger().await.unwrap();
		let versions = client1.list_versions().await.unwrap();
		versions.xpect_eq(vec![
			client1.deploy_id().clone(),
			client2.deploy_id().clone(),
		]);
	}

	#[beet_core::test]
	async fn rollback_and_rollforward() {
		let mut client = ArtifactsClient::new(
			BlobStore::temp(),
			ArtifactLedger::default_test(),
		);
		let ledger1 = test_ledger(vec![("app.zip", "v1", "h1")]);
		let ledger2 = test_ledger(vec![("app.zip", "v2", "h2")]);
		let ledger3 = test_ledger(vec![("app.zip", "v3", "h3")]);
		client.ledger = ledger1.clone();
		client.publish_ledger().await.unwrap();
		client.ledger = ledger2.clone();
		client.publish_ledger().await.unwrap();
		client.ledger = ledger3.clone();
		client.publish_ledger().await.unwrap();
		// rollback from latest
		client.rollback(1).await.unwrap().xpect_eq(ledger2);
		client.rollback(1).await.unwrap().xpect_eq(ledger1);
		// rollforward to latest
		client.rollforward().await.unwrap().xpect_eq(ledger3);
	}

	/// Retention is by COUNT over the ledger's list, so a stack that has not
	/// deployed in a year still has every version it kept. `keep` IS the
	/// rollback range, since `rollback` counts back through what is retained.
	#[beet_core::test]
	async fn prunes_to_the_retained_count() {
		let store = BlobStore::temp();
		let mut ledgers = Vec::new();
		for idx in 0..5 {
			let ledger = test_ledger(vec![("app.zip", "key", "hash")]);
			ArtifactsClient::new(store.clone(), ledger.clone())
				.publish_ledger()
				.await
				.unwrap();
			ledgers.push(ledger);
			let _ = idx;
		}
		let client =
			ArtifactsClient::new(store.clone(), ArtifactLedger::default_test());
		// the oldest two, the newest three retained
		client
			.prunable_versions(3)
			.await
			.unwrap()
			.xpect_eq(vec![ledgers[0].deploy_id, ledgers[1].deploy_id]);
		// ..and the current one is never a candidate, even rolled back onto
		// the oldest version of all
		client.set_current(&ledgers[0].deploy_id).await.unwrap();
		client
			.prunable_versions(3)
			.await
			.unwrap()
			.xpect_eq(vec![ledgers[1].deploy_id]);
		// keeping more than exist prunes nothing
		client
			.prunable_versions(10)
			.await
			.unwrap()
			.xpect_eq(Vec::<Uuid>::new());
	}

	/// A pruned version leaves the rollback range before anything else it owns
	/// goes: the ledger is what `list_versions` answers from, so a failure part
	/// way through strands an unreachable orphan rather than a listed version
	/// whose binary has already gone. The document under `package/` goes with it,
	/// since a version is one prefix.
	#[beet_core::test]
	async fn removing_a_version_takes_its_whole_prefix() {
		let store = BlobStore::temp();
		let mut client =
			ArtifactsClient::new(store.clone(), ArtifactLedger::default_test());
		let version = *client.deploy_id();
		client
			.upload_artifact("app.zip", b"binary".to_vec(), ArtifactEntry {
				bucket_key: "key".into(),
				source_hash: "hash".into(),
			})
			.await
			.unwrap();
		client.publish_ledger().await.unwrap();
		let document = ArtifactLedger::version_package_dir(&version)
			.join(&fwd_path!("main.bsx"));
		store.insert(&document, "<div/>").await.unwrap();
		client.list_versions().await.unwrap().len().xpect_eq(1);

		client.remove_version(&version).await.unwrap();
		client
			.list_versions()
			.await
			.unwrap()
			.xpect_eq(Vec::<Uuid>::new());
		store
			.exists(
				&ArtifactLedger::version_artifact_key(&version, "app.zip")
					.unwrap(),
			)
			.await
			.unwrap()
			.xpect_false();
		store.exists(&document).await.unwrap().xpect_false();
		// the served pointer is outside every version prefix, so it survives
		store
			.exists(&ArtifactLedger::current_ledger_key())
			.await
			.unwrap()
			.xpect_true();
	}

	#[beet_core::test]
	async fn rollback_too_far_fails() {
		let mut client = ArtifactsClient::new(
			BlobStore::temp(),
			ArtifactLedger::default_test(),
		);
		let ledger = test_ledger(vec![("app.zip", "v1", "h1")]);
		client.ledger = ledger.clone();
		client.publish_ledger().await.unwrap();
		client.rollback(1).await.unwrap_err();
	}
}
