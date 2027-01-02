//! The process-config type every beet binary boots from.

use crate::prelude::*;
use bevy::platform::sync::LazyLock;
use bevy::reflect::TypeInfo;
use bevy::reflect::Typed;
use core::net::IpAddr;
use heck::ToShoutySnakeCase;

/// Every pre-scene knob a beet process boots from, in one type.
///
/// ## What it is, and is not
///
/// A `BootstrapConfig` describes **one process launch**. There are exactly two
/// things to do with one: read the launch *this* process booted from
/// ([`get`](Self::get) / [`from_env`](Self::from_env)), or construct one to
/// describe the launch of a process you are about to start, rendered through
/// [`to_argv`](Self::to_argv) / [`to_env`](Self::to_env) /
/// [`to_cmd_json`](Self::to_cmd_json) by `ChildProcess::with_bootstrap` and the
/// deploy blocks.
///
/// It is **not** a params parser. A route reading one flag off its request
/// takes that flag (an `#[action]`'s `#[param]`, so `--help` documents it),
/// because a request is not a process launch: pulling a whole config out of one
/// to reach a single field silently drags the `BEET_*` environment in behind it
/// and hides the flag from the route's own help.
///
/// ## The transport rule
///
/// Each field's doc comment is its `--help` description, so it is written as
/// plain text, its first sentence alone the line a runtime with nothing to run
/// lists it by.
///
/// One rule, derived from the reflected fields with no per-field exceptions:
/// **a knob's flag is its kebab-case field name and its environment variable is
/// `BEET_` plus its screaming snake field name, and argv wins**, so `--package` /
/// `BEET_PACKAGE`, `--replica` / `BEET_REPLICA`. An unqualified `port` is
/// the http port, everywhere: the field, the flag and the variable. A list knob
/// is comma separated on either transport. Both channels exist because both are
/// natural affordances: a human types argv, a platform writes env into a unit
/// file or a task definition.
///
/// ## The process request
///
/// The same argv is the process request a `CliServer` dispatches, so the
/// launch only knobs are [stripped](Self::strip) from it first: the request
/// keeps only the [`REQUEST_RANK`](Self::REQUEST_RANK) knobs, the ones a server
/// overlays at request rank. The root `--help` lists the rest under "Launch".
///
/// ## Reading it
///
/// **The process config is a process-global singleton, not a resource.** Launch
/// arguments are a fact about the process, not state a runtime owns: there is one
/// argv, it never changes, and it must be readable from places that have no
/// world at all (a [`Default`] impl, a deploy [`Stack`]'s stage resolution, a
/// plugin's `build`, the
/// binary's pre-world entry resolution). Modelling it as a resource forced world
/// access into all of those *and* left two sources of truth, since a `Default`
/// impl could only reach the environment. So it follows `CanonicalPort`: one
/// static, read through [`get`](Self::get) from anywhere.
///
/// - [`get`](Self::get): the process config, parsed from argv + env on first
///   read and memoized. Never fails; a malformed field warns and falls back to
///   its static default, since a `Default` impl has no error channel.
/// - [`from_env`](Self::from_env): the same parse, *strict*. `BootstrapPlugin`
///   runs it so a malformed `--port=nope` exits with the usage code instead of
///   only warning.
///
/// ## Rendering it
///
/// [`to_argv`](Self::to_argv), [`to_env`](Self::to_env) and
/// [`to_cmd_json`](Self::to_cmd_json) are the deploy side of the same names, so
/// the deploy and the runtime cannot disagree about what a knob is called. Only
/// a field differing from its default renders, so a default config renders to
/// nothing and the renderers round-trip exactly.
///
/// Secrets are deliberately absent: the type has no secret field, so no renderer
/// can put one on an argv line, a `CMD` array or a systemd `ExecStart`. Secrets
/// stay env on their existing channels.
#[derive(Debug, Clone, PartialEq, Eq, Reflect)]
#[reflect(Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct BootstrapConfig {
	/// The file to run, or a folder holding a `main.bsx`. A package store
	/// rooted at itself, ie a bucket, takes the entry's name within it.
	pub entry: Option<SmolStr>,
	/// The package to run, ie `at://<did>/<name>`. Any package store the entry
	/// loads through, ie `s3://<bucket>`.
	pub package: Option<StoreUri>,
	/// The one release of the package to run, by its cid. Any other is refused,
	/// so a deployed process runs exactly the release its deploy published.
	pub package_cid: Option<Cid>,
	/// A local store to keep edits in, ie `fs:edits`. Reads fall
	/// through to the package store and edits land here until pushed, so a
	/// process on a remote one keeps its edits rather than writing back.
	/// Absent, a browser whose package store is remote replicates it into
	/// IndexedDB; every other launch reads its own directly.
	// the browser default is `entry_build::default_replica`
	pub replica: Option<StoreUri>,
	/// Follow each change to the entry's files as it runs, rather than go on
	/// with the files it starts with.
	pub watch: bool,
	/// The page this launch boots in was served by its package's source
	/// launch, which writes a file of the package its author commits from
	/// the page through its records route, so the page offers the commit.
	pub source_origin: bool,
	/// The path the entry's url space is served below, ie
	/// `/@beetmania.beet.org` for a package a host serves by its handle, so
	/// the tab a page of it boots routes its own urls and roots its links
	/// there, as its server did.
	pub url_mount: Option<SmolStr>,
	/// The hosts the page this launch boots in may fetch from, comma
	/// separated, as the `Content-Security-Policy` it was served under names
	/// them, empty for its own origin alone: a tab keeps that policy whatever
	/// its own copy of the package says. Unset where nothing bounds the page.
	pub page_sources: Option<SmolStr>,
	/// Which of the entry's servers to start, ie `cli,http`.
	pub server: Option<ServerFilter>,
	/// The route a terminal or an ssh session opens at.
	pub path: Option<SmolStr>,
	/// The address to listen on, ie `0.0.0.0` for any machine.
	// usually read through `host_octets`
	pub host: Option<IpAddress>,
	/// The port an http server listens on.
	pub port: Option<u16>,
	/// The port an ssh server listens on.
	pub ssh_port: Option<u16>,
	/// The infrastructure stage to run in, `dev` unless named.
	pub stage: StageName,
	/// Whose services to use, `local` ones here or `remote` ones in the cloud.
	/// Local unless named.
	pub service_access: ServiceAccess,
	/// Turn TLS on or off. Overrides the managed-platform detection, the
	/// default of a declared `Tls`, which the server's `--tls` overlays.
	pub tls: Option<bool>,
	/// The folder the dev certificate is kept in. The default of a declared
	/// `Tls`, which the server's `--tls-dir` overlays.
	pub tls_dir: Option<SmolPath>,
	/// Draw terminal pages without touching the terminal, ie in a test.
	pub headless: bool,
	/// Capture the first window to this png and exit.
	pub screenshot: Option<SmolPath>,
	/// The frame to capture the screenshot on.
	pub screenshot_frame: Option<u32>,
}

/// Every field's static default, ie what an unset knob resolves to. Also the
/// baseline the renderers diff against, so a field left at its default never
/// reaches an argv line or an env pair, and the base a launch description is
/// built over: `BootstrapConfig { package, ..default() }`.
impl Default for BootstrapConfig {
	fn default() -> Self {
		Self {
			entry: None,
			package: None,
			package_cid: None,
			replica: None,
			watch: false,
			source_origin: false,
			url_mount: None,
			page_sources: None,
			server: None,
			path: None,
			host: None,
			port: None,
			ssh_port: None,
			stage: default(),
			service_access: default(),
			tls: None,
			tls_dir: None,
			headless: false,
			screenshot: None,
			screenshot_frame: None,
		}
	}
}

impl BootstrapConfig {
	/// The `type` of the `<script>` a served page carries its browser launch
	/// in, see [`to_script`](Self::to_script).
	pub const SCRIPT_TYPE: &'static str = "application/vnd.beet.bootstrap";
	/// The global a service worker's script carries its launch in, the same
	/// text a page's bootstrap script holds ([`to_script`](Self::to_script)):
	/// a worker has no document to carry a script element.
	pub const GLOBAL: &'static str = "beetBootstrap";
	/// The knobs that stay in the process request when the rest are
	/// [stripped](Self::strip), as flags: a server reads them at request rank,
	/// overlaying them above its markup-declared fields, so `serve
	/// --server=http --port=8080` reaches the server the `serve` route boots.
	pub const REQUEST_RANK: [&'static str; 7] = [
		"server", "path", "host", "port", "ssh-port", "tls", "tls-dir",
	];

	/// The knobs a server writes into a page for the runtime it boots there, as
	/// flags, which nobody types.
	pub const PAGE_KNOBS: [&'static str; 3] =
		["source-origin", "url-mount", "page-sources"];

	/// Parse this process's argv, with the `BEET_*` environment as the fallback for
	/// every field argv did not set. Strict: a malformed value errors.
	///
	/// Most callers want [`get`](Self::get), which memoizes and cannot fail. This
	/// is what [`BootstrapPlugin`] runs at [`PreStartup`] so a malformed value,
	/// a [`ParamError`], still stops the process.
	///
	/// In a browser [`env_ext::args`] yields the location query plus the page's
	/// bootstrap script ([`to_script`](Self::to_script)), so a served page names
	/// the launch and `?server=http` still selects; in a Cloudflare Worker argv
	/// is empty and the environment is the Worker's `vars`, seeded into
	/// [`env_ext`] by its entry before this first reads, so `BEET_PACKAGE` selects
	/// the store exactly as `--package` does.
	pub fn from_env() -> Result<Self> {
		Self::parse(&CliArgs::parse_env().params, &Self::env_var)
	}

	/// The launch of a program this process runs, asked for by `args`, the
	/// argv it was handed, beside what of them is left for the program: each
	/// knob is taken out, and one none of them sets falls back to this
	/// process's `BEET_*` environment as its own would. Everything else is
	/// left as written, a `--` and what follows it included. Strict: a
	/// malformed value errors.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let (launch, args) = BootstrapConfig::from_nested_args(
	/// 	["--entry=main.bsx", "--exact", "some/filter"].map(SmolStr::from),
	/// )
	/// .unwrap();
	/// launch.entry.unwrap().as_str().xpect_eq("main.bsx");
	/// args.xpect_eq(vec!["--exact".to_string(), "some/filter".into()]);
	/// ```
	pub fn from_nested_args(
		args: impl IntoIterator<Item = SmolStr>,
	) -> Result<(Self, Vec<SmolStr>)> {
		let mut knobs = RequestParams::new();
		let mut rest = Vec::new();
		let mut args = args.into_iter();
		while let Some(token) = args.next() {
			match RequestParams::parse_cli_token(&token) {
				Some(entry) if Self::is_knob(Self::root(&entry.key)) => {
					knobs.push(entry.key, entry.input);
				}
				_ => {
					let ends_flags = token == "--";
					rest.push(token);
					if ends_flags {
						rest.extend(args.by_ref());
					}
				}
			}
		}
		(Self::parse(&knobs, &Self::env_var)?, rest).xok()
	}

	/// The process config, parsed from argv + env on first read and memoized
	/// forever.
	///
	/// The single read path, callable from anywhere: a `Default` impl, a plugin's
	/// `build`, a world-free helper. Never fails, because most callers have no
	/// error channel; a malformed field warns and falls back to its static
	/// default, and [`BootstrapPlugin`] re-runs the strict
	/// [`from_env`](Self::from_env) at [`PreStartup`] to turn that into a real
	/// error.
	pub fn get() -> &'static Self { &BOOTSTRAP }

	/// Remove every launch only knob from `params`, leaving the
	/// [`REQUEST_RANK`](Self::REQUEST_RANK) ones: the process request a
	/// `CliServer` dispatches carries what its routes and servers read, never
	/// `--entry` or `--stage`, which the launch already consumed.
	pub fn strip(params: &mut RequestParams) {
		params.retain(|entry| !Self::is_launch_only(Self::root(&entry.key)));
	}

	/// The root of the dotted request `key`, which is what a knob is named by.
	fn root(key: &str) -> &str { key.split('.').next().unwrap_or_default() }

	/// A `BEET_*` name resolved from the real process environment, the fallback
	/// channel of [the transport rule](Self#the-transport-rule).
	fn env_var(key: &str) -> Option<SmolStr> {
		env_ext::var(key).ok().map(SmolStr::from)
	}

	/// Every field name, in declaration order: the one enumeration of the
	/// knobs, so a new field is a knob on both transports by being declared.
	fn field_names() -> impl Iterator<Item = &'static str> {
		Self::type_info()
			.as_struct()
			.into_iter()
			.flat_map(|info| info.iter().map(|field| field.name()))
	}

	/// The environment variable a field reads, ie `BEET_REPLICA`.
	fn env_name(field: &str) -> SmolStr {
		format!("BEET_{}", field.to_shouty_snake_case()).into()
	}

	/// Whether the request `key` names a knob, as its field or its flag, ie
	/// `package_cid` or `package-cid`, derived from the field names.
	pub fn is_knob(key: &str) -> bool {
		Self::field_names().any(|field| field_name_ext::same_key(field, key))
	}

	/// Whether the request `key` names a launch only knob, one
	/// [`strip`](Self::strip) removes: every knob but the
	/// [request rank](Self::REQUEST_RANK) ones.
	pub fn is_launch_only(key: &str) -> bool {
		Self::is_knob(key)
			&& !Self::REQUEST_RANK
				.iter()
				.any(|rank| field_name_ext::same_key(rank, key))
	}

	/// Every environment variable name a beet launch reads, derived from the
	/// field names so a new knob cannot be forgotten.
	///
	/// Every one is `BEET_*`, `BEET_WORKSPACE_ROOT` included, so
	/// [`ChildProcess::without_launch_env`]'s prefix scrub already reaches them
	/// all and this is belt and braces for a name that happens to be unset.
	pub(crate) fn env_names() -> impl Iterator<Item = SmolStr> {
		let names = Self::field_names().map(Self::env_name);
		// the workspace root is the std filesystem's own variable
		#[cfg(feature = "std")]
		let names = names.chain([SmolStr::from(fs_ext::WORKSPACE_ROOT)]);
		names
	}

	/// The one parse. `env` resolves a `BEET_*` name, and is consulted only for a
	/// field the params did not set.
	fn parse(
		params: &RequestParams,
		env: &dyn Fn(&str) -> Option<SmolStr>,
	) -> Result<Self> {
		let mut config = Self::default();
		for field in Self::field_names() {
			config.apply_field(field, params, env)?;
		}
		config.xok()
	}

	/// [`parse`](Self::parse) with each malformed field warned about and left
	/// at its default instead of failing the whole parse.
	fn parse_lenient(
		params: &RequestParams,
		env: &dyn Fn(&str) -> Option<SmolStr>,
	) -> Self {
		let mut config = Self::default();
		for field in Self::field_names() {
			if let Err(err) = config.apply_field(field, params, env) {
				warn!("{err}");
			}
		}
		config
	}

	/// Apply one field over its current value: its occurrences when the
	/// request names it, else its `BEET_*` variable, through the same
	/// resolution every request param takes. A malformed value is a
	/// [`ParamError`] naming both transports.
	fn apply_field(
		&mut self,
		field: &'static str,
		params: &RequestParams,
		env: &dyn Fn(&str) -> Option<SmolStr>,
	) -> Result {
		let flag = field_name_ext::flag(field);
		let env_name = Self::env_name(field);
		let info = Self::type_info()
			.as_struct()?
			.field(field)
			.and_then(|field| field.type_info());
		let present = params
			.iter()
			.filter(|entry| field_name_ext::same_key(field, &entry.key))
			.map(|entry| entry.input.clone())
			.collect::<Vec<_>>();
		let Some(inputs) = Self::present(present, info).or_else(|| {
			env(&env_name).map(|value| vec![ParamInput::Text(value)])
		}) else {
			return Ok(());
		};
		let inputs = match Self::is_list(info) {
			true => Self::list_items(inputs, Self::leaf(info)),
			false => inputs,
		};
		inputs
			.into_iter()
			.map(|input| ParamEntry::new(field, input))
			.collect::<RequestParams>()
			.apply(self)
			.map_err(|err| {
				let reason = match err.downcast_ref::<ParamError>() {
					Some(param) => match param.problem() {
						ParamProblem::Invalid { reason } => reason.clone(),
						_ => param.to_string(),
					},
					None => err.to_string(),
				};
				ParamError::invalid(
					&flag,
					format!("{reason} (`--{flag}` / `{env_name}`)"),
				)
				.into()
			})
	}

	/// The inputs a present knob carries, `None` to fall back to env: a bare
	/// key is a flag's `true` and a list's empty, but names no value for any
	/// other knob.
	fn present(
		inputs: Vec<ParamInput>,
		info: Option<&TypeInfo>,
	) -> Option<Vec<ParamInput>> {
		let flag_like = Self::is_list(info)
			|| Self::leaf(info).is_some_and(|leaf| {
				leaf.type_id() == core::any::TypeId::of::<bool>()
			});
		match inputs.iter().all(|input| *input == ParamInput::Bare) {
			_ if inputs.is_empty() => None,
			true if !flag_like => None,
			_ => Some(inputs),
		}
	}

	/// A list knob's inputs as one comma separated list, every occurrence
	/// accumulating and a bare key the empty list: one text for a type
	/// reading the list itself ([`ServerFilter`]), else each name an item.
	fn list_items(
		inputs: Vec<ParamInput>,
		leaf: Option<&TypeInfo>,
	) -> Vec<ParamInput> {
		let names = inputs
			.iter()
			.filter_map(|input| match input {
				ParamInput::Text(text) => Some(text.as_str()),
				_ => None,
			})
			.flat_map(str_ext::csv)
			.collect::<Vec<_>>();
		let parsed = leaf
			.is_some_and(|leaf| LiteralParser::get(leaf.type_id()).is_some());
		match (parsed, names.is_empty()) {
			(true, _) => vec![ParamInput::Text(names.join(",").into())],
			(false, true) => vec![ParamInput::Json("[]".into())],
			(false, false) => names
				.into_iter()
				.map(|name| ParamInput::Text(name.into()))
				.collect(),
		}
	}

	/// A field type with any `Option` wrapper seen through.
	fn leaf(info: Option<&TypeInfo>) -> Option<&TypeInfo> {
		info.map(|info| reflect_ext::option_some_inner(info).unwrap_or(info))
	}

	/// Whether a field is a list knob, comma separated on either transport: a
	/// list, or a newtype over one ([`ServerFilter`]).
	fn is_list(info: Option<&TypeInfo>) -> bool {
		match Self::leaf(info) {
			Some(TypeInfo::List(_)) => true,
			Some(TypeInfo::TupleStruct(newtype)) => newtype
				.field_at(0)
				.and_then(|field| field.type_info())
				.is_some_and(|inner| matches!(inner, TypeInfo::List(_))),
			_ => false,
		}
	}

	/// The launch a runtime this process serves starts from, a tab's or a
	/// service worker's: its stage, so the page that runtime renders shows
	/// what this process's does (a draft or unlisted route hidden in
	/// production), every other knob its default.
	pub fn served_launch(&self) -> Self {
		Self {
			stage: self.stage.clone(),
			..default()
		}
	}

	/// Whether this process runs in the [production stage](StageName::PROD),
	/// the one stage that changes behavior rather than just naming resources (a
	/// draft route is hidden there).
	pub fn is_prod(&self) -> bool { self.stage.is_prod() }

	/// The stage as a renderable value, `None` when it is the
	/// [default](StageName::DEV): a field left at its default parses back to
	/// that default anyway, so rendering it would only add noise.
	fn rendered_stage(&self) -> Option<String> {
		(self.stage != StageName::default()).then(|| self.stage.to_string())
	}

	/// The service access as a renderable value, `None` when it is the default.
	/// See [`rendered_stage`](Self::rendered_stage).
	fn rendered_service_access(&self) -> Option<String> {
		(self.service_access != ServiceAccess::default())
			.then(|| self.service_access.to_string())
	}

	/// Every set field as `--key=value` argv tokens, shell-safe by construction.
	///
	/// Each token is validated against a conservative charset (see
	/// [`validate_token`](Self::validate_token)), so a systemd `ExecStart` or a
	/// `sh -c` exec line can space-join them: a violation is a loud error here
	/// rather than a silently corrupted unit file.
	pub fn to_argv(&self) -> Result<Vec<SmolStr>> {
		let mut argv = Vec::new();
		let mut push = |field: &str, value: Option<String>| {
			if let Some(value) = value {
				argv.push(SmolStr::from(format!(
					"--{}={value}",
					field_name_ext::flag(field)
				)));
			}
		};
		self.render(&mut push);
		// bare flags: `--watch` parses back as a flag, so no value is rendered.
		for (field, set) in [
			("watch", self.watch),
			("source_origin", self.source_origin),
			("headless", self.headless),
		] {
			if set {
				argv.push(SmolStr::from(format!(
					"--{}",
					field_name_ext::flag(field)
				)));
			}
		}
		for token in &argv {
			Self::validate_token(token)?;
		}
		argv.xok()
	}

	/// This launch as the text of a served page's bootstrap script, the
	/// `command` route's segments then the [`to_argv`](Self::to_argv) tokens,
	/// space-joined (each is whitespace-free by construction), read back by
	/// [`script_argv`](Self::script_argv). A page renders it in a
	/// `<script type="application/vnd.beet.bootstrap">`
	/// ([`SCRIPT_TYPE`](Self::SCRIPT_TYPE)) beside its module loader, and the
	/// browser process appends it to the location's own argv.
	///
	/// `command` is the route of an entry that is its own CLI which serves the
	/// page, ie `serve`, empty for an entry whose root is its server. A page
	/// naming one opens at its location rather than dispatching it, see
	/// `js_runtime::args`.
	pub fn to_script(&self, command: &str) -> Result<String> {
		Self::command_tokens(command)?
			.into_iter()
			.chain(self.to_argv()?)
			.collect::<Vec<_>>()
			.join(" ")
			.xok()
	}

	/// The positional tokens of `command`, a route of an entry that is its own
	/// CLI (`serve`, `tools/serve`), one per segment and each validated like an
	/// argv token; none for an empty command.
	fn command_tokens(command: &str) -> Result<Vec<SmolStr>> {
		command
			.split('/')
			.filter(|segment| !segment.is_empty())
			.map(|segment| {
				Self::validate_token(segment)?;
				SmolStr::from(segment).xok()
			})
			.collect()
	}

	/// The argv a bootstrap script's text carries, the inverse of
	/// [`to_script`](Self::to_script).
	pub fn script_argv(text: &str) -> Vec<SmolStr> {
		text.split_whitespace().map(SmolStr::from).collect()
	}

	/// Every valued knob in render order, handed to `push` as
	/// `(field, value)`, the one enumeration [`to_argv`](Self::to_argv) and
	/// [`to_env`](Self::to_env) share so the two channels cannot drift. The
	/// round trip test pins it to the parse.
	fn render(&self, push: &mut impl FnMut(&str, Option<String>)) {
		fn shown(value: Option<&impl ToString>) -> Option<String> {
			value.map(ToString::to_string)
		}
		push("entry", shown(self.entry.as_ref()));
		push("package", shown(self.package.as_ref()));
		push("package_cid", shown(self.package_cid.as_ref()));
		push("replica", shown(self.replica.as_ref()));
		push("url_mount", shown(self.url_mount.as_ref()));
		push("page_sources", shown(self.page_sources.as_ref()));
		push("server", shown(self.server.as_ref()));
		push("path", shown(self.path.as_ref()));
		push("host", shown(self.host.as_ref()));
		push("port", shown(self.port.as_ref()));
		push("ssh_port", shown(self.ssh_port.as_ref()));
		push("stage", self.rendered_stage());
		push("service_access", self.rendered_service_access());
		push("tls", shown(self.tls.as_ref()));
		push("tls_dir", shown(self.tls_dir.as_ref()));
		push("screenshot", shown(self.screenshot.as_ref()));
		push("screenshot_frame", shown(self.screenshot_frame.as_ref()));
	}

	/// Every set field as `BEET_*` environment pairs, the exact names the parse
	/// reads back. Consumed by a task definition, a systemd unit's
	/// `Environment=` lines, a lambda function env and a Worker's env object.
	pub fn to_env(&self) -> Vec<(SmolStr, SmolStr)> {
		let mut pairs: Vec<(SmolStr, SmolStr)> = Vec::new();
		let mut push = |field: &str, value: Option<String>| {
			if let Some(value) = value {
				pairs.push((Self::env_name(field), value.into()));
			}
		};
		self.render(&mut push);
		// a flag's text is `true`, the one spelling a bool reads
		push("watch", self.watch.then(|| "true".to_string()));
		push(
			"source_origin",
			self.source_origin.then(|| "true".to_string()),
		);
		push("headless", self.headless.then(|| "true".to_string()));
		pairs
	}

	/// `[binary, ..to_argv(), ..command]` as a JSON array, the container
	/// `CMD` form, `command` the route an entry that is its own CLI boots
	/// (`serve`), empty for an entry whose root is its server.
	///
	/// Correct by construction: every element is validated by
	/// [`to_argv`](Self::to_argv) (and `binary` and `command` by the same
	/// charset), so no element can carry a quote, backslash or control
	/// character needing an escape.
	pub fn to_cmd_json(&self, binary: &str, command: &str) -> Result<String> {
		Self::validate_token(binary)?;
		let elements = core::iter::once(SmolStr::from(binary))
			.chain(self.to_argv()?)
			.chain(Self::command_tokens(command)?)
			.map(|token| format!("\"{token}\""))
			.collect::<Vec<_>>()
			.join(", ");
		format!("[{elements}]").xok()
	}

	/// Split into the `(argv, env)` pair a platform encoder emits, each field on
	/// its documented default channel: boot selection (the package store, the server
	/// selection, the opening path) is visible on argv, ambient service config
	/// (the bind address, the ports, the stage) rides env.
	///
	/// The dev-harness fields (`entry`, `watch`, `source_origin`, `url_mount`,
	/// `page_sources`, `tls_dir`, `headless`, `screenshot*`) belong to neither deploy channel and
	/// are dropped: a deploy has no use for them, and a deployed process probes
	/// its package store for the entry rather than being told.
	pub fn split_channels(self) -> (Self, Self) {
		let argv = Self {
			package: self.package,
			package_cid: self.package_cid,
			replica: self.replica,
			server: self.server,
			path: self.path,
			..default()
		};
		let env = Self {
			host: self.host,
			port: self.port,
			ssh_port: self.ssh_port,
			stage: self.stage,
			service_access: self.service_access,
			tls: self.tls,
			..default()
		};
		(argv, env)
	}

	/// This launch's bind address as IPv4 octets, see
	/// [`ipv4_octets`](Self::ipv4_octets).
	pub fn host_octets(&self) -> Option<[u8; 4]> {
		self.host.and_then(|host| Self::ipv4_octets(*host))
	}

	/// A `--host` address as IPv4 octets, the form the server components hold.
	///
	/// A markup-declarable server field stays `[u8; 4]`; the typed parse still
	/// lives here, which is what fixes the old literal `"0.0.0.0"` check (every
	/// other value, including a real address, silently became localhost). An
	/// IPv6 address warns and yields `None`: the listeners bind a v4 socket.
	///
	/// The one place that rule lives, shared with the boot-request overlay a
	/// server applies over its declared host.
	pub fn ipv4_octets(host: IpAddr) -> Option<[u8; 4]> {
		match host {
			IpAddr::V4(addr) => Some(addr.octets()),
			IpAddr::V6(addr) => {
				warn!(
					"ignoring --host / BEET_HOST `{addr}`: beet servers bind IPv4"
				);
				None
			}
		}
	}

	/// Whether a token is safe to embed verbatim in a shell exec line, a JSON
	/// `CMD` array or a systemd `ExecStart`: no whitespace, quotes, backslashes
	/// or control characters.
	///
	/// The [`StoreUri`] and [`ServerFilter`] grammars cannot produce one, so a
	/// violation means malformed input rather than a gap in the encoding.
	fn validate_token(token: &str) -> Result {
		if let Some(bad) = token.chars().find(|char| {
			char.is_whitespace()
				|| char.is_control()
				|| matches!(char, '"' | '\'' | '\\')
		}) {
			bevybail!(
				"bootstrap arg `{token}` contains {bad:?}, which cannot be \
				rendered into a shell exec line or a container CMD"
			);
		}
		Ok(())
	}
}

/// The process config, parsed on first read and never mutated.
///
/// A [`LazyLock`] rather than a settable cell: argv and env do not change, so the
/// value is the same whenever it is computed and *when* it freezes cannot matter.
/// That removes the whole class of ordering hazards a mutable global carries (a
/// lost write, a read that freezes the wrong value) rather than mitigating them.
/// no_std-capable, like [`CanonicalPort`](crate::prelude::CanonicalPort).
///
/// The initializer is deliberately the *lenient* parse: a panicking [`LazyLock`]
/// initializer poisons the cell, and this is reached from `Default` impls that
/// cannot fail.
static BOOTSTRAP: LazyLock<BootstrapConfig> = LazyLock::new(|| {
	BootstrapConfig::parse_lenient(
		&CliArgs::parse_env().params,
		&BootstrapConfig::env_var,
	)
});

/// Loads a developer's `.env` into the process environment, validates the
/// process [`BootstrapConfig`] at [`PreStartup`], and registers
/// [`RuntimeConfig`], inserting one for the readers that expect it.
///
/// The `.env` load ([`env_ext::load_dotenv`]) runs at build, so it lands
/// before the first [`BootstrapConfig::get`] freezes the environment and no
/// binary's `main` has to remember it; a plugin group puts this plugin first
/// for the same reason. `.env` is a developer's own file of flags, plaintext
/// and never committed: nothing beet needs lives there, since an entry's
/// secrets ride its `<Secrets>` document, loaded by the launch before the
/// entry builds.
///
/// It does not *assign* the config: [`BootstrapConfig::get`] owns that, lazily and
/// immutably. What this adds is the strict [`BootstrapConfig::from_env`] parse, so
/// a malformed `--port=nope` exits with the usage code before anything runs,
/// instead of only warning. That matters more than it looks: the lazy parse can happen before
/// `LogPlugin` initializes, where its warnings go nowhere, while a `PreStartup`
/// system runs with logging up.
#[derive(Default)]
pub struct BootstrapPlugin;

impl Plugin for BootstrapPlugin {
	fn build(&self, app: &mut App) {
		// a missing `.env` is the common case; a host with no environment to
		// load into (no_std, a browser tab) is the other non-failure
		env_ext::load_dotenv().ok();
		app.add_systems(PreStartup, validate_process_config);
		// Registered here rather than by a router, so a routerless runtime can
		// author `<RuntimeConfig package=".."/>` and a deploy can resolve it.
		//
		// Inserted at BUILD time, not from a schedule: a template build (and the
		// stack resolution under it) can run before the first `PreStartup`, so a
		// seed system would leave `Res<RuntimeConfig>` genuinely absent for the
		// readers that need it most. `init_resource` yields to a host that
		// already supplied a `pkg_config!()`, and a markup `<RuntimeConfig/>`
		// patches it afterwards, keeping whatever it does not name.
		app.register_type::<RuntimeConfig>()
			.init_resource::<RuntimeConfig>();
	}
}

/// The [`PreStartup`] validation, see [`BootstrapPlugin`]. The parsed value is
/// discarded: [`BootstrapConfig::get`] already holds the equivalent lenient parse,
/// so this exists purely to raise on a malformed field.
///
/// A malformed knob is the caller's mistake, so it exits with the usage code
/// before anything runs; without `std` it raises through the error handler.
fn validate_process_config() -> Result {
	let Err(err) = BootstrapConfig::from_env() else {
		return Ok(());
	};
	#[cfg(feature = "std")]
	if let Some(param) = err.downcast_ref::<ParamError>() {
		error!("{param}\n`--help` lists the params it takes");
		process_ext::exit(ParamError::EXIT_CODE);
	}
	Err(err)
}

#[cfg(test)]
mod test {
	use super::BootstrapConfig;
	use crate::prelude::*;

	/// Parse an argv line alone, with no environment. The real parse is reached
	/// through [`BootstrapConfig::from_env`], which is not test-drivable (it reads
	/// the harness's own argv), so the cases exercise the shared inner parse.
	fn parse_argv(args: &str) -> Result<BootstrapConfig> {
		BootstrapConfig::parse(&CliArgs::parse(args).params, &|_| None)
	}

	/// A hosted program's knobs are taken out wherever they stand, in either
	/// spelling, up to its own `--`, and everything else is left as written.
	#[crate::test]
	fn splits_a_nested_programs_knobs() {
		let (config, rest) = BootstrapConfig::from_nested_args(
			[
				"--nocapture",
				"--port=8",
				"some/filter",
				"--ssh_port=2",
				"--",
				"--port=9",
			]
			.map(SmolStr::from),
		)
		.unwrap();
		config.port.xpect_eq(Some(8));
		config.ssh_port.xpect_eq(Some(2));
		rest.xpect_eq(vec![
			"--nocapture".to_string(),
			"some/filter".into(),
			"--".into(),
			"--port=9".into(),
		]);
		BootstrapConfig::from_nested_args(["--port=nope".into()]).xpect_err();
	}

	/// A config with every field set, so a round trip exercises each one.
	fn full() -> BootstrapConfig {
		BootstrapConfig {
			entry: Some("main.bsx".into()),
			package: Some(
				StoreUri::parse("s3://site?region=us-west-2").unwrap(),
			),
			package_cid: Some(Cid::raw(b"release")),
			replica: Some(StoreUri::parse("fs:/tmp/replica").unwrap()),
			watch: true,
			source_origin: true,
			url_mount: Some("/@beetmania.beet.org".into()),
			page_sources: Some("example.org,*.example.com:8443".into()),
			server: Some(ServerFilter::new("http,ssh")),
			path: Some("/docs".into()),
			host: Some("0.0.0.0".parse().unwrap()),
			port: Some(8337),
			ssh_port: Some(2222),
			stage: StageName::PROD,
			service_access: ServiceAccess::Remote,
			tls: Some(true),
			tls_dir: Some("/tmp/tls".into()),
			headless: true,
			screenshot: Some("/tmp/shot.png".into()),
			screenshot_frame: Some(30),
		}
	}

	/// The renderer invariant: argv round-trips through the argv parse, and env
	/// through the env parse. This is the whole point of the type, the deploy
	/// side and the runtime side cannot disagree about a name.
	#[crate::test]
	fn renderers_round_trip() {
		let config = full();
		// argv: render, re-tokenize as a shell would, parse back
		let argv = config.to_argv().unwrap();
		let params = CliArgs::parse_tokens(argv).params;
		BootstrapConfig::parse(&params, &|_| None)
			.unwrap()
			.xpect_eq(config.clone());
		// env: render, look the pairs back up by name
		let pairs = config.to_env();
		let lookup = |key: &str| {
			pairs
				.iter()
				.find(|(name, _)| name == key)
				.map(|(_, value)| value.clone())
		};
		BootstrapConfig::parse(&default(), &lookup)
			.unwrap()
			.xpect_eq(config);
	}

	/// A page allowed its own origin alone says so, where one no policy bounds
	/// says nothing.
	#[crate::test]
	fn empty_page_sources_are_said() {
		let config = BootstrapConfig {
			page_sources: Some("".into()),
			..default()
		};
		let argv = BootstrapConfig::script_argv(&config.to_script("").unwrap());
		argv.clone()
			.xpect_eq(vec![SmolStr::from("--page-sources=")]);
		BootstrapConfig::parse(&CliArgs::parse_tokens(argv).params, &|_| None)
			.unwrap()
			.xpect_eq(config);
	}

	/// A default config renders to nothing on either channel.
	#[crate::test]
	fn default_renders_empty() {
		BootstrapConfig::default()
			.to_argv()
			.unwrap()
			.len()
			.xpect_eq(0);
		BootstrapConfig::default().to_env().len().xpect_eq(0);
	}

	/// A field with a static default renders only when it differs from it: the
	/// deploy never writes `BEET_STAGE=dev` because the runtime resolves `dev`
	/// anyway, while a named stage always reaches both channels.
	#[crate::test]
	fn defaulted_fields_render_only_when_named() {
		BootstrapConfig {
			stage: StageName::parse("staging").unwrap(),
			service_access: ServiceAccess::Remote,
			..default()
		}
		.to_argv()
		.unwrap()
		.join(" ")
		.xpect_eq("--stage=staging --service-access=remote");
		// the defaults are what an unset knob parses back to, so dropping them is
		// lossless
		parse_argv("").unwrap().xpect_eq(BootstrapConfig::default());
	}

	/// Argv beats env, per field, with no exceptions.
	#[crate::test]
	fn argv_beats_env() {
		let params = CliArgs::parse("--port=9000").params;
		let env = |key: &str| match key {
			"BEET_PORT" => Some(SmolStr::from("8337")),
			"BEET_STAGE" => Some(SmolStr::from("prod")),
			_ => None,
		};
		let config = BootstrapConfig::parse(&params, &env).unwrap();
		config.port.xpect_eq(Some(9000));
		// a field argv did not set still falls back to env
		config.stage.as_str().xpect_eq("prod");
	}

	/// A token the renderers cannot encode is a loud error, not a corrupted
	/// exec line: the caveat the hand-written encoders carried becomes a type
	/// error.
	#[crate::test]
	fn rejects_unencodable_tokens() {
		BootstrapConfig {
			entry: Some("my entry.bsx".into()),
			..default()
		}
		.to_argv()
		.unwrap_err()
		.to_string()
		.xpect_contains("cannot be rendered");
		BootstrapConfig {
			entry: Some("say\"hi\"".into()),
			..default()
		}
		.to_cmd_json("/app", "")
		.unwrap_err()
		.to_string()
		.xpect_contains("cannot be rendered");
	}

	#[crate::test]
	fn renders_cmd_json() {
		BootstrapConfig {
			package: Some(StoreUri::parse("s3://site").unwrap()),
			server: Some(ServerFilter::new("http,ssh")),
			..default()
		}
		.to_cmd_json("/app", "")
		.unwrap()
		.xpect_eq(r#"["/app", "--package=s3://site", "--server=http,ssh"]"#);
		// an entry that is its own CLI boots its command, trailing every flag
		BootstrapConfig {
			server: Some(ServerFilter::new("http")),
			..default()
		}
		.to_cmd_json("/app", "serve")
		.unwrap()
		.xpect_eq(r#"["/app", "--server=http", "serve"]"#);
	}

	/// Boot selection rides argv, ambient service config rides env, and the
	/// dev-harness fields ride neither.
	#[crate::test]
	fn splits_channels() {
		let (argv, env) = full().split_channels();
		argv.to_argv().unwrap().join(" ").xpect_eq(format!(
			"--package=s3://site?region=us-west-2 --package-cid={} \
			 --replica=fs:/tmp/replica --server=http,ssh --path=/docs",
			Cid::raw(b"release")
		));
		env.to_env()
			.iter()
			.map(|(key, _)| key.as_str())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"BEET_HOST",
				"BEET_PORT",
				"BEET_SSH_PORT",
				"BEET_STAGE",
				"BEET_SERVICE_ACCESS",
				"BEET_TLS",
			]);
	}

	/// A malformed value errors at parse rather than silently taking a default.
	#[crate::test]
	fn malformed_errors() {
		let port = parse_argv("--port=nope").unwrap_err();
		port.to_string()
			.xpect_contains(
				"invalid param `--port`: expected an unsigned integer",
			)
			.xpect_contains("(`--port` / `BEET_PORT`)");
		// the caller's mistake, which a launch exits on with the usage code
		port.downcast_ref::<ParamError>()
			.unwrap()
			.key()
			.xpect_eq("port");
		parse_argv("--host=nope")
			.unwrap_err()
			.to_string()
			.xpect_contains("invalid param `--host`")
			.xpect_contains("`BEET_HOST`");
		// a typed knob refuses at launch what it would only refuse later
		parse_argv("--package-cid=bafyreirelease")
			.unwrap_err()
			.to_string()
			.xpect_contains("invalid param `--package-cid`");
		parse_argv("--stage=Prod")
			.unwrap_err()
			.to_string()
			.xpect_contains("is no stage name");
	}

	/// A repeated knob is last wins, so a route run as this launch overrides
	/// the knobs carried before it.
	#[crate::test]
	fn a_repeated_knob_is_last_wins() {
		parse_argv("--stage=dev --stage=prod")
			.unwrap()
			.stage
			.as_str()
			.xpect_eq("prod");
		// every occurrence still validates
		parse_argv("--port=nope --port=80").unwrap_err();
	}

	/// A `Default` impl has no error channel, so one malformed field warns and
	/// resolves to `None` while every other field still parses.
	#[crate::test]
	fn lenient_drops_only_the_malformed_field() {
		let config = BootstrapConfig::parse_lenient(
			&CliArgs::parse("--port=nope --stage=prod").params,
			&|_| None,
		);
		config.port.xpect_none();
		config.stage.as_str().xpect_eq("prod");
	}

	/// `--server` present but empty is a selection with no constraint, distinct
	/// from an absent `--server` (which leaves each server's `default_boot` to
	/// decide).
	#[crate::test]
	fn empty_server_selection_is_present() {
		parse_argv("--server")
			.unwrap()
			.server
			.unwrap()
			.passes("http")
			.xpect_true();
		parse_argv("").unwrap().server.xpect_none();
	}

	/// The browser channel: a page's bootstrap script appended to the
	/// location's own argv parses back to the launch, with the location's
	/// path and query still positionals and flags of the same request, and the
	/// `--server` it carries selects the facet by name.
	#[crate::test]
	fn script_appends_to_the_location_argv() {
		let launch = BootstrapConfig {
			entry: Some("scene_editor.bsx".into()),
			package: Some(StoreUri::parse("http:examples/ui").unwrap()),
			server: Some(ServerFilter::new("dom")),
			..default()
		};
		let script = launch.to_script("").unwrap();
		script.xpect_eq(
			"--entry=scene_editor.bsx --package=http:examples/ui --server=dom",
		);
		// the page at `/docs?color-scheme=dark` booting through the script
		let mut argv = vec![SmolStr::new("docs"), "--color-scheme=dark".into()];
		argv.extend(BootstrapConfig::script_argv(&script));
		let args = CliArgs::parse_tokens(argv);
		args.path.xpect_eq(vec![SmolStr::new("docs")]);
		args.params.get("color-scheme").xpect_eq(Some("dark"));
		BootstrapConfig::parse(&args.params, &|_| None)
			.unwrap()
			.xpect_eq(launch);
		let filter = ServerFilter::from_params(&args.params).unwrap();
		filter.passes("dom").xpect_true();
		filter.passes("tui").xpect_false();
	}

	/// A page served by an entry's command leads its script with that
	/// command, and with the location as the opening route the request
	/// dispatches the command rather than the page.
	#[crate::test]
	fn script_leads_with_the_command() {
		let launch = BootstrapConfig {
			entry: Some("main.bsx".into()),
			server: Some(ServerFilter::new("dom")),
			..default()
		};
		let script = launch.to_script("serve").unwrap();
		script.xpect_eq("serve --entry=main.bsx --server=dom");
		let mut argv = vec![SmolStr::new("--path=/docs?color-scheme=dark")];
		argv.extend(BootstrapConfig::script_argv(&script));
		let args = CliArgs::parse_tokens(argv);
		args.path.xpect_eq(vec![SmolStr::new("serve")]);
		BootstrapConfig::parse(&args.params, &|_| None)
			.unwrap()
			.path
			.xpect_eq(Some("/docs?color-scheme=dark".into()));
		// a nested command is one positional per segment, and a segment the
		// script cannot carry is refused
		launch
			.to_script("tools/serve")
			.unwrap()
			.xpect_starts_with("tools serve --entry");
		launch.to_script("my serve").unwrap_err();
	}

	/// The process request keeps only the knobs a server reads at request
	/// rank, in either spelling, and every param that is no knob at all.
	#[crate::test]
	fn strip_keeps_the_request_rank() {
		let mut params = CliArgs::parse(
			"--entry=site --replica=fs:/tmp --port=9090 --server=http --fix",
		)
		.params;
		BootstrapConfig::strip(&mut params);
		// in the order written
		params.to_argv().xpect_eq(vec![
			"--port=9090".to_string(),
			"--server=http".into(),
			"--fix".into(),
		]);
	}

	/// The knob names derive from the fields: the field or its flag, and the
	/// `BEET_` screaming snake variable.
	#[crate::test]
	fn names_derive_from_the_fields() {
		BootstrapConfig::is_knob("package-cid").xpect_true();
		BootstrapConfig::is_knob("package_cid").xpect_true();
		BootstrapConfig::is_knob("replicas").xpect_false();
		BootstrapConfig::env_names()
			.any(|name| name == "BEET_REPLICA")
			.xpect_true();
		BootstrapConfig::REQUEST_RANK
			.iter()
			.all(|knob| BootstrapConfig::is_knob(knob))
			.xpect_true();
		BootstrapConfig::is_launch_only("entry").xpect_true();
		BootstrapConfig::is_launch_only("ssh_port").xpect_false();
	}
}
