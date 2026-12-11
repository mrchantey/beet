//! The `<Secrets>` declaration and the runner's convention for the same
//! file.

use crate::prelude::*;
#[cfg(feature = "vault")]
use std::path::Path;
#[cfg(feature = "vault")]
use std::path::PathBuf;

/// A secrets document an entry declares, `<Secrets path="secrets.toml"/>`:
/// the file at `path` in the nearest ancestor store (the package store, or a
/// `StoreRef` target's beside it), named by `label` on every document verb's
/// `--document`. A `path` may climb above the store with `..`
/// (`<Secrets path="../secrets.toml"/>` from an entry in a subdirectory of
/// the source directory, whose document is the source directory's), which a filesystem store
/// re-roots for and a bucket refuses (`BlobStore::rebase_at`).
///
/// Loaded twice, by design. Compiling the entry hoists every declaration
/// with no `bx:cfg` of its own and naming no other store into its package
/// record ([`EntrySecrets`]), and the launch sets their `EnvVar` records into
/// the process environment (existing wins) before the entry activates, so a
/// declaration constructed in the build walk finds them set; a lean build
/// keeps the declaration as an inert tag. Then, when the entity
/// is ready, the document is read again, every group the discovered identity
/// opens is verified and the opened document is inserted as [`OpenSecrets`]
/// on the same entity, for a verb reading a non-env record by name. A
/// document with no identity on the machine is one warning and nothing
/// loaded, never an error: a cloud box's package store never carries one, and a
/// contributor without it still builds. A declaration naming another store
/// (`{StoreRef($entity:cold)}`) is an export target the verbs read and write, never
/// loaded into an environment.
///
/// The loads themselves live beside the store I/O in `beet_net`.
///
/// ```rsx
/// <Secrets/>
/// <Secrets label="mail-prod" path="infra/secrets/mail--prod.toml"/>
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(SceneMeta))]
pub struct Secrets {
	/// How a verb names this document, `secrets` by default.
	pub label: SmolStr,
	/// The file within its store, its format named by its extension; a
	/// leading `..` climbs above the store.
	pub path: SmolPath,
}

impl Default for Secrets {
	fn default() -> Self {
		Self {
			label: Self::DEFAULT_LABEL.into(),
			path: SmolPath::new(Self::DEFAULT_PATH),
		}
	}
}

impl Secrets {
	/// The label an undeclared or lone document answers to.
	pub const DEFAULT_LABEL: &'static str = "secrets";
	/// The file a document lives in by convention, beside an entry.
	pub const DEFAULT_PATH: FwdPath = fwd_path!("secrets.toml");

	/// The document at `path`, labelled by default.
	pub fn new(path: impl AsRef<str>) -> Self {
		Self {
			path: SmolPath::new(path),
			..default()
		}
	}

	/// The declaration with `label`.
	pub fn with_label(mut self, label: impl Into<SmolStr>) -> Self {
		self.label = label.into();
		self
	}

	/// Whether `key`, a path within a store, is where this document lands in
	/// a copy of the store it sits in: its own path, or that path at the end
	/// of a longer key (a copy rooted elsewhere). A document beside the entry
	/// it belongs to never travels with that entry's published tree, so no
	/// assemble copies it and no static route serves or lists it. One that
	/// climbs above its store (`..`) lands in no copy of it.
	pub fn lands_at(&self, key: &str) -> bool {
		let key = key.trim_start_matches('/');
		self.within_store().is_some_and(|path| {
			key == path || key.ends_with(&format!("/{path}"))
		})
	}

	/// The document's path within the store it sits in, `None` when it
	/// climbs above it (`..`), so a copy of the store never holds it.
	pub fn within_store(&self) -> Option<&str> {
		Some(self.path.as_str().trim_start_matches("./"))
			.filter(|path| !path.is_empty() && !path.starts_with(".."))
	}
}

/// `org.beet.core#entrySecrets`, scene meta of an entry and package meta of
/// the package record compiled from it: every [`Secrets`] the entry declares
/// with no `bx:cfg` of its own and naming no other store, in document order,
/// which a launch loads into the process environment before the entry
/// activates.
#[cfg(feature = "serde")]
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct EntrySecrets(pub Vec<Secrets>);

/// A declaration hoists unless its own `bx:cfg` or a store it names (a
/// `StoreRef` spread, an export target the verbs read) makes it the build's
/// to answer.
#[cfg(feature = "serde")]
impl SceneMeta for Secrets {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		let body = cx.body.entities.get(cx.key);
		let elsewhere = body.is_some_and(|body| {
			body.contains_typed::<Cfg>()
				|| body.0.keys().any(|key| key.ends_with("::StoreRef"))
		});
		if !elsewhere {
			let secrets = cx.get::<Self>()?.clone();
			cx.meta_mut::<EntrySecrets>().0.push(secrets);
		}
		Ok(())
	}
}

/// The document itself, only in a build that can open one.
#[cfg(feature = "vault")]
impl Secrets {
	/// The formats a conventional document may be written in, by extension.
	const EXTENSIONS: &'static [&'static str] = &["toml", "json"];

	/// The document's format, from its path.
	pub fn media_type(&self) -> Result<MediaType> {
		SecretsDocument::media_type_of(self.path.as_str())
	}

	/// The test runner's convention: the nearest `secrets.<format>` in the
	/// current directory or its ancestors (the source directory's, from any crate's own
	/// directory), found exactly as a `.env` is and loaded after it, its
	/// failure one stderr line since the runner has no logger yet.
	pub fn load_env_vars_nearest() {
		let Some(dir) = Self::nearest_dir() else {
			return;
		};
		if let Err(err) = Self::load_env_vars_from(&dir) {
			crate::cross_log_error!("warning: {err}");
		}
	}

	/// The nearest ancestor of the current directory (itself included)
	/// holding a `secrets.<format>`, `None` when none does.
	pub fn nearest_dir() -> Option<PathBuf> {
		let cwd = fs_ext::current_dir().ok()?;
		cwd.ancestors()
			.find(|dir| matches!(Self::find_in_dir(dir), Ok(Some(_))))
			.map(Path::to_path_buf)
	}

	/// Load the `EnvVar` records of the one `secrets.<format>` in `dir` into
	/// the process environment (existing wins), answering how many landed:
	/// none when there is no such file, an error naming both when there are
	/// two, and an error naming the identity path and the file when there is
	/// no identity to open it with or it opens no group. Each variable set
	/// rolls back into the file ([`EnvSource`]).
	pub fn load_env_vars_from(dir: &Path) -> Result<usize> {
		Self::load_env_vars_where(dir, |_| true)
	}

	/// Load the one `EnvVar` record `name` of the `secrets.<format>` in
	/// `dir`, as [`load_env_vars_from`](Self::load_env_vars_from) loads
	/// them all, answering whether it landed: how a test reads a credential
	/// another entry's document keeps, and rolls it back there.
	pub fn load_env_var_from(dir: &Path, name: &str) -> Result<bool> {
		Self::load_env_vars_where(dir, |record| record == name)?
			.xmap(|count| count == 1)
			.xok()
	}

	fn load_env_vars_where(
		dir: &Path,
		filter: impl Fn(&str) -> bool,
	) -> Result<usize> {
		let Some(path) = Self::find_in_dir(dir)? else {
			return 0.xok();
		};
		let file = path.display();
		let media_type =
			SecretsDocument::media_type_of(&path.to_string_lossy())?;
		let document =
			SecretsDocument::parse(media_type, &fs_ext::read(&path)?)
				.map_err(|err| bevyhow!("`{file}`: {err}"))?;
		let Some(identities) = AgeIdentityFile::discover()? else {
			bevybail!(
				"no age identity at `{}` to open `{file}` with: its {} record(s) \
				were not loaded (`beet vault/keygen` makes one, \
				`vault/restore-identity` restores one)",
				AgeIdentityFile::default_path()?.display(),
				document.record_count()
			);
		};
		let mut opened = document.open(&identities)?;
		if opened.opened.is_empty() && !document.groups.is_empty() {
			bevybail!(
				"this identity opens no group of `{file}` (locked: {}; pending a \
				`secrets/rekey`: {}): its {} record(s) were not loaded",
				list(&opened.locked),
				list(&opened.pending),
				document.record_count()
			);
		}
		opened.secrets.retain(|name, _| filter(name));
		let names = opened.set_env_vars()?;
		let count = names.len();
		EnvSecretStore::loaded_from(
			names,
			alloc::sync::Arc::new(DocumentFile(path)),
		);
		count.xok()
	}

	/// The one `secrets.<format>` in `dir` (`secrets.toml`, `secrets.json`),
	/// `None` when there is none, an error naming both when there are two.
	/// Probes the names rather than listing the
	/// directory: a listing on a js host is a recursive walk, and a source
	/// directory's root holds a `target/`.
	fn find_in_dir(dir: &Path) -> Result<Option<PathBuf>> {
		let found = Self::EXTENSIONS
			.iter()
			.map(|extension| {
				dir.join(format!("{}.{extension}", SecretsDocument::FILE_STEM))
			})
			.filter(|path| fs_ext::exists(path).unwrap_or(false))
			.collect::<Vec<_>>();
		match found.as_slice() {
			[] => None.xok(),
			[one] => Some(one.clone()).xok(),
			many => bevybail!(
				"{} holds {} secrets documents ({}): the runner loads one by \
				convention, so keep one `secrets.<format>` in a directory",
				dir.display(),
				many.len(),
				many.iter()
					.map(|path| path.display().to_string())
					.collect::<Vec<_>>()
					.join(", ")
			),
		}
	}
}

/// A secrets document on the filesystem, the runner convention's, as the
/// source of the variables it loaded.
#[cfg(feature = "vault")]
struct DocumentFile(PathBuf);

#[cfg(feature = "vault")]
impl EnvSource for DocumentFile {
	fn describe(&self) -> String { self.0.display().to_string() }

	fn roll(&self, name: SmolStr, value: SmolStr) -> SendBoxedFuture<Result> {
		let path = self.0.clone();
		Box::pin(async move {
			let media_type =
				SecretsDocument::media_type_of(&path.to_string_lossy())?;
			let mut document =
				SecretsDocument::parse(media_type, &fs_ext::read(&path)?)?;
			document.roll(&AgeIdentityFile::require()?, &name, &value)?;
			fs_ext::write(&path, document.to_bytes()?)?;
			Ok(())
		})
	}
}

/// Group names for a message, `none` when empty.
#[cfg(feature = "vault")]
fn list(names: &[SmolStr]) -> String {
	match names.is_empty() {
		true => "none".to_string(),
		false => names.join(", "),
	}
}

#[cfg(all(test, feature = "vault"))]
mod test {
	use crate::prelude::*;

	/// A temp dir of its own per test.
	#[cfg(not(target_arch = "wasm32"))]
	fn temp_dir(name: &str) -> std::path::PathBuf {
		let dir = std::env::temp_dir()
			.join(format!("beet-secrets-{name}-{}", Timestamp::now().millis()));
		fs_ext::create_dir_all(&dir).unwrap();
		dir
	}

	#[crate::test]
	fn defaults_and_media_type() {
		let secrets = Secrets::default();
		secrets.label.as_str().xpect_eq("secrets");
		secrets.path.as_str().xpect_eq("secrets.toml");
		secrets.media_type().unwrap().xpect_eq(MediaType::Toml);
		Secrets::new("infra/x.json")
			.with_label("mail")
			.media_type()
			.unwrap()
			.xpect_eq(MediaType::Json);
	}

	/// A document lands at its own path in a copy of its store, at the end of
	/// a longer key in a copy rooted elsewhere, and nowhere when it climbs
	/// above the store.
	#[crate::test]
	fn lands_at_its_path_in_a_copy_of_its_store() {
		Secrets::default().lands_at("secrets.toml").xpect_true();
		Secrets::default().lands_at("/secrets.toml").xpect_true();
		Secrets::default()
			.lands_at("site/secrets.toml")
			.xpect_true();
		Secrets::default()
			.lands_at("secrets.toml.bak")
			.xpect_false();
		Secrets::default().lands_at("my-secrets.toml").xpect_false();
		Secrets::new("infra/mail.toml")
			.lands_at("infra/mail.toml")
			.xpect_true();
		Secrets::new("../secrets.toml")
			.lands_at("secrets.toml")
			.xpect_false();
	}

	/// Native only: the document is found on the filesystem and the identity
	/// is set through the environment.
	#[cfg(not(target_arch = "wasm32"))]
	#[crate::test]
	fn loads_env_vars_by_convention() {
		let dir = temp_dir("load");
		// no document: nothing to do
		Secrets::load_env_vars_from(&dir).unwrap().xpect_eq(0);
		let identity = AgeIdentity::generate();
		let mut identities = AgeIdentityFile::default();
		identities.push(identity.clone());
		let mut document = SecretsDocument::default();
		document
			.set(
				&identities,
				"default",
				"BEET_TEST_CONVENTION_VAR",
				"loaded",
				SecretRecord {
					role: Some(SecretRole::EnvVar),
					..default()
				},
			)
			.unwrap();
		document
			.set(
				&identities,
				"default",
				"BEET_TEST_CONVENTION_NOTE",
				"kept",
				default(),
			)
			.unwrap();
		fs_ext::write(dir.join("secrets.toml"), document.to_bytes().unwrap())
			.unwrap();
		// a stray file with the stem is not a document
		fs_ext::write(dir.join("secrets.md"), "# notes").unwrap();

		// no identity anywhere discovery looks: the error names the file and
		// the path
		let previous = env_ext::var(AgeIdentityFile::ENV_VAR).ok();
		let previous_xdg = env_ext::var("XDG_CONFIG_HOME").ok();
		let previous_home = env_ext::var("HOME").ok();
		let no_config = dir.join("no-config").to_string_lossy().to_string();
		// SAFETY: test-only; the discovery test restores the same variables
		unsafe {
			env_ext::remove_var(AgeIdentityFile::ENV_VAR).unwrap();
			env_ext::set_var("XDG_CONFIG_HOME", &no_config).unwrap();
			env_ext::set_var("HOME", &no_config).unwrap();
		}
		let err = Secrets::load_env_vars_from(&dir).unwrap_err().to_string();
		err.as_str()
			.xpect_contains("secrets.toml")
			.xpect_contains("no age identity")
			.xpect_contains("2 record(s)");

		// a stranger's identity opens nothing
		unsafe {
			env_ext::set_var(
				AgeIdentityFile::ENV_VAR,
				&AgeIdentity::generate().to_string(),
			)
			.unwrap();
		}
		Secrets::load_env_vars_from(&dir)
			.unwrap_err()
			.to_string()
			.xpect_contains("opens no group")
			.xpect_contains("locked: default");

		// the identity: the env var lands, the roleless record does not
		unsafe {
			env_ext::set_var(AgeIdentityFile::ENV_VAR, &identity.to_string())
				.unwrap();
		}
		Secrets::load_env_vars_from(&dir).unwrap().xpect_eq(1);
		env_ext::var("BEET_TEST_CONVENTION_VAR")
			.unwrap()
			.xpect_eq("loaded");
		env_ext::var("BEET_TEST_CONVENTION_NOTE").unwrap_err();
		// existing wins: a second load sets nothing
		Secrets::load_env_vars_from(&dir).unwrap().xpect_eq(0);

		// two documents is an error naming both
		fs_ext::write(dir.join("secrets.json"), b"{}").unwrap();
		Secrets::load_env_vars_from(&dir)
			.unwrap_err()
			.to_string()
			.xpect_contains("secrets.json")
			.xpect_contains("secrets.toml");

		unsafe {
			match previous {
				Some(value) => {
					env_ext::set_var(AgeIdentityFile::ENV_VAR, &value)
				}
				None => env_ext::remove_var(AgeIdentityFile::ENV_VAR),
			}
			.unwrap();
			match previous_xdg {
				Some(value) => env_ext::set_var("XDG_CONFIG_HOME", &value),
				None => env_ext::remove_var("XDG_CONFIG_HOME"),
			}
			.unwrap();
			match previous_home {
				Some(value) => env_ext::set_var("HOME", &value),
				None => env_ext::remove_var("HOME"),
			}
			.unwrap();
			env_ext::remove_var("BEET_TEST_CONVENTION_VAR").unwrap();
		}
		fs_ext::remove(&dir).unwrap();
	}
}
