//! `secrets/set`: one record written, its group re-sealed.

use super::DocumentParams;
use crate::prelude::*;
use beet_core::prelude::*;

/// Write one record to a document (created when it does not exist yet):
/// the value from `--value`, `--from-env`, `--copy` (another record's),
/// `--generate` (`--length` for other than 32 characters) or stdin, into
/// `--group`, with `--role`, `--note`, `--roll` and `--expires`, re-sealing
/// the group to its current recipient list.
///
/// A re-set states only what changes. The record's group, role, note and
/// roll describe the record, so each is kept unless its flag is passed,
/// `--group` moving it; its expiry, address, metadata and `modified`
/// describe the value, so a new value drops them. A new record lands in `default`.
///
/// ```sh
/// beet secrets/set OPENAI_API_KEY --role=env_var --note="openai api key" --roll="manual:platform.openai.com/api-keys"
/// beet secrets/set OPENAI_API_KEY                      # rolled: prompts, no echo
/// beet secrets/set OPENAI_API_KEY --from-env --note="a better note"
/// beet secrets/set TF_STATE_PASSPHRASE --generate --role=env_var
/// echo -n "$TOKEN" | beet secrets/set CF_API_TOKEN --group=agents
/// beet secrets/set dkim-example-com --document=mail-prod --value=..
/// ```
#[action(route = "set/:name")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn SecretsSet(
	/// The record, ie `OPENAI_API_KEY`.
	#[param]
	name: String,
	document: Params<DocumentParams>,
	/// The value. Absent and without `--from-env` or `--generate`, it is
	/// read from stdin: a prompt without echo on a terminal, else the piped
	/// input, since argv lands in shell history.
	#[param]
	value: Option<String>,
	/// Take the value from the process environment variable of the same
	/// name: the way out of a developer's `.env`, whose values the dotenv
	/// load already set.
	#[param]
	from_env: bool,
	/// Take the value of another record of the document, never printed: how
	/// a passphrase about to be rolled is kept beside its replacement
	/// (`secrets/set TF_STATE_PASSPHRASE_OLD --copy=TF_STATE_PASSPHRASE`).
	#[param]
	copy: Option<String>,
	/// Mint the value in-process: an unambiguous alphanumeric string from
	/// the platform entropy source, the alphabet every generated credential
	/// uses, never printed. How a passphrase is born.
	#[param]
	generate: bool,
	/// The length of a generated value, 32 characters when absent.
	#[param]
	length: Option<usize>,
	/// The group to seal the record in, moving it from its own; absent, the
	/// record stays where it is, a new one landing in `default`. Created on
	/// first use with this identity file's own recipients.
	#[param]
	group: Option<String>,
	/// What consumes the record: `env_var` loads it into the process
	/// environment when the document loads. Absent, a re-set keeps the
	/// record's own, and a new record is kept and viewed.
	#[param]
	role: Option<String>,
	/// A plaintext note for the index, never a secret: one line of what the
	/// value is. Absent, a re-set keeps the record's own.
	#[param]
	note: Option<String>,
	/// How the value is rolled: `manual:<where it is re-minted>` for a
	/// hand-made credential, the full url first and one dashboard step or
	/// permission per line (`manual:https://dash.cloudflare.com/profile/api-tokens
	/// > Create Token > beet-deploy`), `remint` for one `--generate` mints,
	/// `replace:<resource>` for one an apply derives. Absent, a re-set keeps
	/// the record's own.
	#[param]
	roll: Option<String>,
	/// When the value stops authenticating, for a credential issued with a
	/// lifetime: a day (`2027-01-05`, midnight UTC) or an ISO 8601 instant.
	/// Every launch that loads it warns in the fortnight before, and
	/// `secrets/check` fails after. It belongs to the value: a re-set of the
	/// same value keeps it, a new value drops it.
	#[param]
	expires: Option<String>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let handle = document.resolve(&cx.caller).await?;
	let mut document = handle.read_or_new().await?;
	let identity = AgeIdentityFile::require()?;
	let value = ValueSource::new(value, from_env, copy, generate, length)?
		.resolve(&name, &document, &identity)
		.await?;
	let held = document
		.open(&identity)
		.ok()
		.and_then(|opened| opened.get(&name).cloned());
	// the expiry, address, metadata and `modified` describe the value: kept
	// for the same value and dropped for a new one, so a new note never reads
	// as a roll (`modified` versions what a deploy writes from the record)
	let same_value = held
		.as_ref()
		.filter(|held| held.value.expose() == value)
		.map(|held| held.record.clone())
		.unwrap_or_default();
	// the group, role, note and roll describe the record: a flag replaces
	// each, else the record keeps its own
	let (held_group, held) = held
		.map(|held| (Some(held.group), held.record))
		.unwrap_or_default();
	let record = SecretRecord {
		role: role.as_deref().map(str::parse).transpose()?.or(held.role),
		note: note.map(SmolStr::new).or(held.note),
		roll: roll.as_deref().map(str::parse).transpose()?.or(held.roll),
		expires: expires
			.as_deref()
			.map(SecretsSet::expires)
			.transpose()?
			.or(same_value.expires),
		modified: same_value.modified,
		address: same_value.address,
		metadata: same_value.metadata,
	};
	let group = group
		.map(SmolStr::from)
		.or(held_group)
		.unwrap_or_else(|| SecretsDocument::DEFAULT_GROUP.into());
	document.set(&identity, &group, &name, &value, record)?;
	handle.write(&document).await?;
	Response::ok_text(format!(
		"set `{name}` in group `{group}` of {} ({} recipient(s))\n",
		handle.describe(),
		document.groups[group.as_str()].recipients.len()
	))
	.xok()
}

impl SecretsSet {
	/// `--expires`: a day, read as its midnight UTC, or a full instant.
	fn expires(text: &str) -> Result<Timestamp> {
		Timestamp::parse_rfc3339(text)
			.or_else(|| Date::parse(text).ok().map(|day| day.timestamp()))
			.ok_or_else(|| {
				bevyhow!(
					"`--expires={text}` is neither a day (`2027-01-05`) nor an \
					ISO 8601 instant (`2027-01-05T00:00:00Z`)"
				)
			})
	}
}

/// Where a set record's value comes from: exactly one of `--value`,
/// `--from-env`, `--copy` and `--generate`, else stdin.
enum ValueSource {
	Value(String),
	FromEnv,
	Copy(String),
	Generate(usize),
	Stdin,
}

impl ValueSource {
	/// The one source the flags name, refusing several.
	fn new(
		value: Option<String>,
		from_env: bool,
		copy: Option<String>,
		generate: bool,
		length: Option<usize>,
	) -> Result<Self> {
		let mut sources = [
			value.map(Self::Value),
			from_env.then_some(Self::FromEnv),
			copy.map(Self::Copy),
			generate.then(|| {
				Self::Generate(length.unwrap_or(SecretValue::GENERATED_LENGTH))
			}),
		]
		.into_iter()
		.flatten();
		match (sources.next(), sources.next()) {
			(Some(_), Some(_)) => bevybail!(
				"pass one of `--value`, `--from-env`, `--copy` and \
				`--generate`, not several"
			),
			(Some(source), None) => Ok(source),
			(None, _) => Ok(Self::Stdin),
		}
	}

	/// The value for the record `name`, refusing an empty one: no credential
	/// is empty, and a pipe whose source failed leaves stdin so, which would
	/// otherwise overwrite the record with nothing.
	async fn resolve(
		self,
		name: &str,
		document: &SecretsDocument,
		identity: &AgeIdentityFile,
	) -> Result<String> {
		let value = self.resolve_any(name, document, identity).await?;
		if value.is_empty() {
			bevybail!(
				"the value for `{name}` is empty, so nothing was written: a \
				pipe into `secrets/set` whose source failed leaves stdin empty"
			);
		}
		value.xok()
	}

	/// The value the source names, empty or not.
	async fn resolve_any(
		self,
		name: &str,
		document: &SecretsDocument,
		identity: &AgeIdentityFile,
	) -> Result<String> {
		match self {
			Self::Value(value) => value.xok(),
			Self::Copy(source) => document
				.open(identity)?
				.get(&source)
				.map(|secret| secret.value.expose().to_string())
				.ok_or_else(|| {
					bevyhow!(
						"`--copy`: no record `{source}` this identity can open \
						in the document"
					)
				}),
			Self::FromEnv => env_ext::var(name)
				.map(|value| value.to_string())
				.map_err(|_| {
					bevyhow!(
						"`--from-env`: `{name}` is not set in the process \
						environment"
					)
				}),
			Self::Generate(length) => SecretValue::generate(name, length)
				.map(|value| value.expose().to_string()),
			Self::Stdin => read_stdin_value().await,
		}
	}
}

/// The value typed or piped in: one line asked of the operator when stdin
/// is a terminal, else all of stdin with one trailing newline dropped. A host
/// with no stdin asks its operator prompt, which refuses naming what to pass
/// where nobody can answer.
async fn read_stdin_value() -> Result<String> {
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			OperatorPrompt::ask(SecretsSet::value_ask()).await
		} else {
			use std::io::IsTerminal;
			use std::io::Read;
			if std::io::stdin().is_terminal() {
				return OperatorPrompt::ask(SecretsSet::value_ask()).await;
			}
			let mut value = String::new();
			std::io::stdin().read_to_string(&mut value)?;
			value
				.strip_suffix('\n')
				.map(|value| value.strip_suffix('\r').unwrap_or(value))
				.unwrap_or(&value)
				.to_string()
				.xok()
		}
	}
}

impl SecretsSet {
	/// The ask a typed value is, and what to pass where nobody can type it.
	fn value_ask() -> OperatorAsk {
		OperatorAsk::secret_line("the value", "value: ").with_instead(
			"pass it with `--value`, `--from-env`, `--copy` or \
			`--generate`, or pipe it on stdin",
		)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::vault::test_support::VerbWorld;
	use beet_core::prelude::*;

	/// The first `set` creates the document and `default`; a second with
	/// `--group` creates that group; a `set` of an existing record moves it;
	/// the roll lands as typed and a day's expiry as its midnight.
	#[beet_core::test]
	async fn sets_creating_document_and_groups() {
		let mut fixture = VerbWorld::new();
		fixture
			.call_str(
				SecretsSet,
				Request::from_cli_str(
					"--value=sk-test --role=env_var --note=billing \
					--roll=manual:platform.openai.com/api-keys \
					--expires=2027-01-05",
				)
				.with_capture("name", "OPENAI_API_KEY"),
			)
			.await
			.unwrap()
			.xpect_contains("set `OPENAI_API_KEY` in group `default`")
			.xpect_contains("1 recipient(s)");
		fixture
			.call_str(
				SecretsSet,
				Request::from_cli_str("--value=cf-test --group=agents")
					.with_capture("name", "CF_API_TOKEN"),
			)
			.await
			.unwrap()
			.xpect_contains("in group `agents`");
		let document = fixture.document().await;
		document.groups.len().xpect_eq(2);
		let opened = document.open(&fixture.identities()).unwrap();
		let key = opened.get("OPENAI_API_KEY").unwrap();
		key.value.expose().xpect_eq("sk-test");
		key.record.role.xpect_eq(Some(SecretRole::EnvVar));
		key.record
			.note
			.clone()
			.unwrap()
			.as_str()
			.xpect_eq("billing");
		key.record
			.roll
			.clone()
			.xpect_eq(Some(SecretRoll::manual("platform.openai.com/api-keys")));
		key.record.modified.xpect_some();
		key.record
			.expires
			.xpect_eq(Some(Date::parse("2027-01-05").unwrap().timestamp()));
		// moved
		fixture
			.call_str(
				SecretsSet,
				Request::from_cli_str("--value=sk-test --group=agents")
					.with_capture("name", "OPENAI_API_KEY"),
			)
			.await
			.unwrap()
			.xpect_contains("in group `agents`");
		fixture
			.document()
			.await
			.open(&fixture.identities())
			.unwrap()
			.get("OPENAI_API_KEY")
			.unwrap()
			.group
			.as_str()
			.xpect_eq("agents");
		// a bad role names the good one, a bad roll the three forms
		fixture
			.call(
				SecretsSet,
				Request::from_cli_str("--value=x --role=admin")
					.with_capture("name", "X"),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("env_var");
		fixture
			.call(
				SecretsSet,
				Request::from_cli_str("--value=x --roll=weekly")
					.with_capture("name", "X"),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("replace:<resource>");
		fixture
			.call(
				SecretsSet,
				Request::from_cli_str("--value=x --expires=soon")
					.with_capture("name", "X"),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`2027-01-05`");
	}

	/// A record's metadata and `modified` describe its value: a re-set of the
	/// same value (a new note through `--from-env`) keeps them, a new value
	/// drops the metadata and moves `modified`.
	///
	/// REGRESSION: a new note restamped `modified`, which versions the
	/// parameter a `<SecretBlock/>` writes from the record, so re-wording a
	/// note planned the parameter's rewrite as if the value had rolled.
	#[beet_core::test]
	async fn keeps_metadata_only_for_the_same_value() {
		let sealed = Date::parse("2026-09-18").unwrap().timestamp();
		let mut fixture = VerbWorld::new();
		fixture
			.set("CLOUDFLARE_API_TOKEN", "token-a", SecretRecord {
				modified: Some(sealed),
				metadata: BTreeMap::from([(
					"grants".into(),
					"DNS Write".into(),
				)]),
				..default()
			})
			.await;
		let record = async |fixture: &mut VerbWorld| {
			fixture
				.document()
				.await
				.open(&fixture.identities())
				.unwrap()
				.get("CLOUDFLARE_API_TOKEN")
				.unwrap()
				.record
				.clone()
		};
		let set = async |fixture: &mut VerbWorld, args: &str| {
			fixture
				.call_str(
					SecretsSet,
					Request::from_cli_str(args)
						.with_capture("name", "CLOUDFLARE_API_TOKEN"),
				)
				.await
				.unwrap();
		};
		set(&mut fixture, "--value=token-a --note=renamed").await;
		let renamed = record(&mut fixture).await;
		renamed
			.metadata
			.get("grants")
			.cloned()
			.xpect_eq(Some(SmolStr::from("DNS Write")));
		renamed.modified.xpect_eq(Some(sealed));
		set(&mut fixture, "--value=token-b").await;
		let rolled = record(&mut fixture).await;
		rolled.metadata.is_empty().xpect_true();
		rolled.modified.xpect_some();
		(rolled.modified != Some(sealed)).xpect_true();
	}

	/// Rolling a value states only the value: the record keeps its group,
	/// role, note and roll, and drops the expiry of the value it replaced,
	/// while a flag still replaces what it names.
	#[beet_core::test]
	async fn a_roll_keeps_the_record() {
		let mut fixture = VerbWorld::new();
		let set = async |fixture: &mut VerbWorld, args: &str| {
			fixture
				.call_str(
					SecretsSet,
					Request::from_cli_str(args)
						.with_capture("name", "OPENAI_API_KEY"),
				)
				.await
				.unwrap();
		};
		let record = async |fixture: &mut VerbWorld| {
			fixture
				.document()
				.await
				.open(&fixture.identities())
				.unwrap()
				.get("OPENAI_API_KEY")
				.unwrap()
				.clone()
		};
		set(
			&mut fixture,
			"--value=sk-old --group=agents --role=env_var --note=billing \
			--roll=manual:platform.openai.com/api-keys --expires=2027-01-05",
		)
		.await;
		set(&mut fixture, "--value=sk-new").await;
		let rolled = record(&mut fixture).await;
		rolled.value.expose().xpect_eq("sk-new");
		rolled.group.as_str().xpect_eq("agents");
		rolled.record.role.xpect_eq(Some(SecretRole::EnvVar));
		rolled.record.note.xpect_eq(Some(SmolStr::from("billing")));
		rolled
			.record
			.roll
			.xpect_eq(Some(SecretRoll::manual("platform.openai.com/api-keys")));
		rolled.record.expires.xpect_none();

		set(&mut fixture, "--value=sk-new --note=renamed").await;
		let renamed = record(&mut fixture).await;
		renamed.record.note.xpect_eq(Some(SmolStr::from("renamed")));
		renamed
			.record
			.roll
			.xpect_eq(Some(SecretRoll::manual("platform.openai.com/api-keys")));
		renamed.record.modified.xpect_eq(rolled.record.modified);
	}

	/// `--copy` takes another record's value without printing it, and names
	/// a source it cannot read.
	#[beet_core::test]
	async fn copies_another_record() {
		let mut fixture = VerbWorld::new();
		fixture
			.set("TF_STATE_PASSPHRASE", "current", default())
			.await;
		fixture
			.call_str(
				SecretsSet,
				Request::from_cli_str(
					"--copy=TF_STATE_PASSPHRASE --role=env_var",
				)
				.with_capture("name", "TF_STATE_PASSPHRASE_OLD"),
			)
			.await
			.unwrap()
			.xpect_contains("set `TF_STATE_PASSPHRASE_OLD`")
			.xnot()
			.xpect_contains("current");
		fixture
			.document()
			.await
			.open(&fixture.identities())
			.unwrap()
			.get("TF_STATE_PASSPHRASE_OLD")
			.unwrap()
			.value
			.expose()
			.xpect_eq("current");
		fixture
			.call(
				SecretsSet,
				Request::from_cli_str("--copy=NOPE").with_capture("name", "X"),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no record `NOPE`");
	}

	/// `--generate` mints a value of the shared alphabet and never prints
	/// it; a length is honored; two sources refuse.
	#[beet_core::test]
	async fn generates_a_value() {
		let mut fixture = VerbWorld::new();
		fixture
			.call_str(
				SecretsSet,
				Request::from_cli_str("--generate --role=env_var")
					.with_capture("name", "TF_STATE_PASSPHRASE"),
			)
			.await
			.unwrap()
			.xpect_contains("set `TF_STATE_PASSPHRASE`");
		let value = fixture
			.document()
			.await
			.open(&fixture.identities())
			.unwrap()
			.get("TF_STATE_PASSPHRASE")
			.unwrap()
			.value
			.expose()
			.to_string();
		value.len().xpect_eq(SecretValue::GENERATED_LENGTH);
		value
			.chars()
			.all(|char| char.is_ascii_alphanumeric())
			.xpect_true();
		fixture
			.call_str(
				SecretsSet,
				Request::from_cli_str("--generate --length=20")
					.with_capture("name", "SHORT"),
			)
			.await
			.unwrap();
		fixture
			.document()
			.await
			.open(&fixture.identities())
			.unwrap()
			.get("SHORT")
			.unwrap()
			.value
			.expose()
			.len()
			.xpect_eq(20);
		fixture
			.call(
				SecretsSet,
				Request::from_cli_str("--generate --length=8")
					.with_capture("name", "X"),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("too short");
		fixture
			.call(
				SecretsSet,
				Request::from_cli_str("--generate --value=x")
					.with_capture("name", "X"),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("not several");
	}

	/// `--from-env` reads the process environment, the `.env` migration.
	/// Native only: the browser host has no mutable environment.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn sets_from_the_environment() {
		let mut fixture = VerbWorld::new();
		// SAFETY: test-only, a name no other test reads
		unsafe {
			env_ext::set_var("BEET_TEST_SET_FROM_ENV", "from-env").unwrap();
		}
		fixture
			.call_str(
				SecretsSet,
				Request::from_cli_str("--from-env")
					.with_capture("name", "BEET_TEST_SET_FROM_ENV"),
			)
			.await
			.unwrap()
			.xpect_contains("set `BEET_TEST_SET_FROM_ENV`");
		fixture
			.document()
			.await
			.open(&fixture.identities())
			.unwrap()
			.get("BEET_TEST_SET_FROM_ENV")
			.unwrap()
			.value
			.expose()
			.xpect_eq("from-env");
		fixture
			.call(
				SecretsSet,
				Request::from_cli_str("--from-env")
					.with_capture("name", "BEET_TEST_SET_UNSET"),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("not set");
		unsafe {
			env_ext::remove_var("BEET_TEST_SET_FROM_ENV").unwrap();
		}
	}

	/// An empty value writes nothing, the record keeping its own.
	///
	/// REGRESSION: `secrets/get X | secrets/set X` in one package emptied the
	/// record, the second launch refused by the first's hold on the package's
	/// compiled form, so `get` printed nothing and `set` read an empty stdin.
	#[beet_core::test]
	async fn refuses_an_empty_value() {
		let mut fixture = VerbWorld::new();
		fixture
			.call_str(
				SecretsSet,
				Request::from_cli_str("--value=hunter2")
					.with_capture("name", "TOKEN"),
			)
			.await
			.unwrap();
		fixture
			.call(
				SecretsSet,
				Request::from_cli_str("--value= --note=renamed")
					.with_capture("name", "TOKEN"),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("is empty, so nothing was written");
		let document = fixture.document().await;
		let opened = document.open(&fixture.identities()).unwrap();
		let token = opened.get("TOKEN").unwrap();
		token.value.expose().xpect_eq("hunter2");
		token.record.note.xpect_none();
	}

	/// Where nobody can type the value, the refusal says what to pass.
	#[beet_core::test]
	fn a_headless_set_says_what_to_pass() {
		RefusalPrompt::new("this launch is headless")
			.refusal(&SecretsSet::value_ask())
			.to_string()
			.xpect_contains(
				"`--value`, `--from-env`, `--copy` or `--generate`",
			);
	}
}
