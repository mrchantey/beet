//! Cloudflare deploy actions, driven by the `wrangler` CLI as `ChildProcess`
//! `#[action]`s (mirroring [`BuildDockerImage`]). Used by the
//! [`CloudflareContainerBlock`] and [`CloudflareWorkerBlock`] examples.
//!
//! `wrangler` is the deploy tool (not OpenTofu): it has first-class
//! `r2 bucket create/delete`, `deploy`, `delete` and `tail`, and natively builds
//! + pushes a container image (or runs `worker-build` for a wasm Worker) on
//! `deploy`. The `cf` CLI is a thinner JSON-over-REST wrapper and is the
//! documented fallback.
//!
//! Live deploy needs `CLOUDFLARE_API_TOKEN` in the environment and a
//! `{CloudflareAccount("..")}` on the stack or an ancestor, and nothing else:
//! the R2 data-plane pair a deploy publishes the release with
//! ([`PackageStoreDecl::reach`]), the container reads it with
//! ([`S3Store::r2`]) and the teardown empties the bucket with is DERIVED from
//! that same token ([`CloudflareAccess::r2_credentials`]), never held as a
//! second credential. The Worker reads its bucket through the native
//! `worker::Bucket` binding. Each action declares the groups its calls need
//! on itself ([`CloudflareAccess`]), which is also how it reaches the token.
//! All commands are `--dry-run`-able; see each example's module doc.
use crate::actions::cloudflare_api_ext;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bytes::Bytes;

/// Where a Worker build publishes the deployable wasm artifacts (`index.js`,
/// `index_bg.wasm`, `package.json`), workspace-relative: a build output, so
/// under `target/`. `deploy` builds into it and points the generated
/// `wrangler.jsonc` `main` at it.
const WORKER_BUILD_DIR: &str = "target/worker";

/// The container Durable Object class name. Cloudflare derives the deployed
/// container application name as `<worker-name>-<lowercased class name>`
/// (eg `beet-hello-container-beetcontainer`) and names the managed-registry image
/// repository the same, which the teardown matches on to delete both.
const CONTAINER_CLASS: &str = "BeetContainer";

/// The container application + image repository name Cloudflare derives for a
/// given worker name (`<worker>-<lowercased class>`). Both the container app and
/// its registry image use this, so teardown lists by name and deletes both.
fn container_app_name(worker_name: &str) -> String {
	format!("{worker_name}-{}", CONTAINER_CLASS.to_lowercase())
}

// ───────────────────────────── shared wrangler helpers ─────────────────────

/// `<CloudflareBucketEnsure/>`: create the R2 bucket of the stack's
/// [`CloudflareContainerBlock`], the Cloudflare counterpart of a storage layer
/// apply, so the [`PackagePush`] after it has a bucket to publish into.
/// Idempotent: an existing bucket is left as it is. A Worker's bucket is an
/// [`R2BucketBlock`], which the stack's apply creates instead.
#[action]
#[derive(Debug, Default, Component, Reflect)]
#[reflect(Component, Default)]
#[require(CloudflareAccess = CloudflareAccess::new::<Self>(&[
	TokenPermission::ACCOUNT_SETTINGS_READ,
	TokenPermission::WORKERS_R2_STORAGE_WRITE,
]))]
pub async fn CloudflareBucketEnsure(
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let access = CloudflareAccess::resolve(&cx.caller).await?;
	let bucket = package_store_block::<CloudflareContainerBlock>(&cx)
		.await?
		.bucket()
		.clone();
	info!("ensuring R2 bucket `{bucket}`");
	// `run_async` errors on a non-zero exit, folding wrangler's stderr into the
	// error message, so match on that: `10004` / "already exists" / "already
	// owned" are the idempotent cases (the bucket is already there and ours).
	match access
		.wrangler()
		.with_args(["r2", "bucket", "create", bucket.as_str()])
		.run_async()
		.await
	{
		Ok(_) => {}
		Err(err)
			if err.to_string().contains("already")
				|| err.to_string().contains("10004") =>
		{
			info!("R2 bucket `{bucket}` already exists");
		}
		Err(err) => return Err(err),
	}
	Pass(cx.input).xok()
}

/// The [`CloudflareAccount`] the action's entity resolves by ancestry, an
/// error naming the spread when none is declared.
async fn cloudflare_account(
	cx: &ActionContext<Request>,
) -> Result<CloudflareAccount> {
	cx.caller
		.with_state::<StackQuery, _>(|entity, stacks| {
			stacks.resolve(entity).cloudflare_account().cloned()
		})
		.await?
}

/// The stack's package store declaration as a `T`, ie the
/// [`CloudflareContainerBlock`] a container deploy uploads: the block is the
/// package store, so a step finds it wherever the stack declares it, beside
/// the step or above several verbs sharing it. A Worker is no package store,
/// naming the bucket that is one ([`R2BucketRef`]).
pub(crate) async fn package_store_block<T: Component + Clone>(
	cx: &ActionContext<Request>,
) -> Result<T> {
	cx.caller
		.with_state::<(PackageStoreQuery, Query<&T>), _>(
			|entity, (package_stores, blocks)| -> Result<T> {
				let decl = package_stores.get(entity)?;
				blocks.get(decl.entity()).cloned().map_err(|_| {
					bevyhow!(
						"the package store `{}` is no `{}`: declare the \
						 package store as one",
						decl.root(),
						TypeName::of::<T>().short()
					)
				})
			},
		)
		.await?
}

// ───────────────────────────── container deploy ────────────────────────────

/// Deploy the release the stack's [`CloudflareContainerBlock`] serves to
/// Cloudflare Containers: its `linux-x64` runtime baked into the image, booting
/// the release pinned to its cid. Writes the project (Dockerfile, worker shim,
/// `wrangler.jsonc`), then `wrangler deploy`, which
/// builds and pushes the image to Cloudflare's managed registry and deploys
/// the fronting Worker. Declare it after the [`PackagePush`] publishing the
/// release.
#[action]
#[derive(Default, Component, Reflect)]
#[reflect(Component, Default)]
// `wrangler deploy` of the fronting Worker, the image it builds and pushes to
// the managed registry, and the bucket the container reads
#[require(CloudflareAccess = CloudflareAccess::new::<Self>(&[
	TokenPermission::ACCOUNT_SETTINGS_READ,
	TokenPermission::CLOUDCHAMBER_WRITE,
	TokenPermission::WORKERS_CONTAINERS_WRITE,
	TokenPermission::WORKERS_R2_STORAGE_WRITE,
	TokenPermission::WORKERS_SCRIPTS_WRITE,
]))]
pub async fn CloudflareContainerDeployAction(
	/// The runtime the container runs, the release's entry runtime for
	/// `linux-x64` when absent.
	#[field]
	runtime: Option<RuntimeName>,
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let access = CloudflareAccess::resolve(&cx.caller).await?;
	let block = package_store_block::<CloudflareContainerBlock>(&cx).await?;
	let served = served_or_err(&cx).await?;
	let (_, binary) = served
		.runtime_bytes(Platform::LinuxX64, runtime.as_ref())
		.await?;

	// the account is what addresses the managed registry on deploy, and the
	// R2 pair the container reads its bucket with
	let account = cloudflare_account(&cx).await?;
	let dir = wrangler_ext::project_dir(block.name())?;
	let binary_name = "beet";
	fs_ext::write(dir.join(binary_name), &binary)?;
	write_container_dockerfile(&dir, binary_name, &block, &served)?;
	write_container_worker_js(&dir, &block)?;
	write_container_wrangler(&dir, &block)?;
	write_container_package_json(&dir)?;
	let secrets_file =
		write_r2_secrets_file(&access, &dir, account.id()).await?;

	// `wrangler deploy` bundles `worker.js`, whose `@cloudflare/containers` import
	// is resolved from `node_modules`, so install deps before deploying.
	npm_install(&dir).await?;
	// upload the R2 keys as real Worker secrets with this version (`.dev.vars` is
	// otherwise local-only), so the container's `this.env.R2_*` reads resolve.
	wrangler_ext::deploy(&access, &dir, secrets_file.as_deref()).await?;
	info!(
		"deployed container worker `{}` serving {}",
		block.name(),
		served.describe()
	);
	Pass(cx.input).xok()
}

/// The release the stack's package store serves, refused where it serves
/// none: a Cloudflare deploy declares its [`PackagePush`] first.
pub(crate) async fn served_or_err(
	cx: &ActionContext<Request>,
) -> Result<ServedRelease> {
	ServedRelease::ensure(&cx.caller).await?.ok_or_else(|| {
		bevyhow!(
			"the stack's package store serves no release to deploy: declare a \
			 `<PackagePush package=\"..\"/>` before this step"
		)
	})
}

/// The Dockerfile: the release's native runtime on debian-slim, serving http
/// on the container port. The package is read from R2 at boot, not baked in:
/// the `CMD` renders the release's argv-channel [`BootstrapConfig`] (its
/// package uri and cid) and the `--server` selection, so deploy config
/// reaches the binary as argv; only the R2 credentials stay env (SDK
/// convention, injected by the fronting Worker).
fn write_container_dockerfile(
	dir: &AbsPath,
	binary_name: &str,
	block: &CloudflareContainerBlock,
	served: &ServedRelease,
) -> Result {
	let port = block.runtime_port();
	// the port is driven by the served site's markup `HttpServer{port}` (the
	// binary loads it from R2 at boot), so the container only needs to EXPOSE it.
	// A real JSON array, so the encoding is correct by construction.
	let cmd = block
		.cmd_bootstrap(served)
		.to_cmd_json("/app", block.exec_route())?;
	let dockerfile = format!(
		"FROM debian:bookworm-slim\n\
		 RUN apt-get update && apt-get install -y ca-certificates && rm -rf /var/lib/apt/lists/*\n\
		 COPY {binary_name} /app\n\
		 RUN chmod +x /app\n\
		 EXPOSE {port}\n\
		 CMD {cmd}\n"
	);
	fs_ext::write(dir.join("Dockerfile"), dockerfile)?;
	Ok(())
}

/// The fronting Worker: a `Container` Durable Object that proxies every request
/// to the container. The entry-store selection is baked into the image `CMD` as
/// args ([`write_container_dockerfile`]); env carries only what genuinely is env:
/// the R2 credentials (the SDK convention, read from the Worker's secrets) and
/// the host bind.
fn write_container_worker_js(
	dir: &AbsPath,
	block: &CloudflareContainerBlock,
) -> Result {
	let port = block.runtime_port();
	let sleep_after = block.sleep_after();
	// non-secret env as literals, rendered from the block's env-channel
	// `BootstrapConfig` and JSON-escaped through serde rather than hand-written.
	// `BEET_HOST=0.0.0.0` binds the server to all interfaces (matching Fargate /
	// Lightsail): the fronting Worker proxies to the container's own IP, so a
	// default localhost bind would be unreachable ("not listening in the TCP
	// address <ip>:<port>").
	let mut env_lines = block
		.runtime_bootstrap()
		.to_env()
		.iter()
		.map(|(key, value)| -> Result<String> {
			format!("    {key}: {},\n", json_ext::to_string(value.as_str())?)
				.xok()
		})
		.collect::<Result<String>>()?;
	// secrets (the R2 keys) read from `this.env` at runtime, never rendered as a
	// literal here.
	env_lines.push_str(
		"    AWS_ACCESS_KEY_ID: this.env.R2_ACCESS_KEY_ID,\n\
		 \x20   AWS_SECRET_ACCESS_KEY: this.env.R2_SECRET_ACCESS_KEY,\n",
	);
	for var in block.env_vars() {
		env_lines.push_str(&format!(
			"    {}: this.env.{},\n",
			var.key(),
			var.key()
		));
	}
	let js = format!(
		"import {{ Container, getContainer }} from \"@cloudflare/containers\";\n\
		 \n\
		 export class {CONTAINER_CLASS} extends Container {{\n\
		 \x20 defaultPort = {port};\n\
		 \x20 sleepAfter = \"{sleep_after}\";\n\
		 \x20 envVars = {{\n{env_lines}  }};\n\
		 }}\n\
		 \n\
		 export default {{\n\
		 \x20 async fetch(request, env) {{\n\
		 \x20   return getContainer(env.BEET_CONTAINER).fetch(request);\n\
		 \x20 }},\n\
		 }};\n"
	);
	fs_ext::write(dir.join("worker.js"), js)?;
	Ok(())
}

/// Version of `@cloudflare/containers` the generated worker imports.
const CONTAINERS_PKG_VERSION: &str = "^0.3.7";

/// Write the `package.json` declaring `@cloudflare/containers`, which the
/// generated `worker.js` imports. Wrangler's bundler resolves this from
/// `node_modules` on `deploy`, so without it the deploy fails with
/// `Could not resolve "@cloudflare/containers"`.
fn write_container_package_json(dir: &AbsPath) -> Result {
	let json = value!({
		"name": "beet-container-worker",
		"private": true,
		"dependencies": { "@cloudflare/containers": CONTAINERS_PKG_VERSION },
	})
	.to_json_pretty();
	fs_ext::write(dir.join("package.json"), json)?;
	Ok(())
}

/// `npm install` in the project dir, populating `node_modules` so wrangler can
/// bundle the worker's npm imports. Quiet + no audit/fund noise.
async fn npm_install(dir: &AbsPath) -> Result {
	info!("npm install ({})", dir);
	ChildProcess::new("npm")
		.with_args(["install", "--no-audit", "--no-fund", "--loglevel=error"])
		.with_cwd(dir.clone())
		.run_async()
		.await?;
	Ok(())
}

/// `wrangler.jsonc` binding the container Durable Object + the R2 bucket.
fn write_container_wrangler(
	dir: &AbsPath,
	block: &CloudflareContainerBlock,
) -> Result {
	let json = value!({
		"name": block.name(),
		"main": "worker.js",
		"compatibility_date": wrangler_ext::COMPATIBILITY_DATE,
		"containers": [{
			"class_name": CONTAINER_CLASS,
			"image": "./Dockerfile",
			"max_instances": block.max_instances(),
			// the smallest instance; wrangler 4.103 renamed the former "dev" to "lite".
			"instance_type": "lite",
		}],
		"durable_objects": {
			"bindings": [{ "name": "BEET_CONTAINER", "class_name": CONTAINER_CLASS }],
		},
		"migrations": [{ "tag": "v1", "new_sqlite_classes": [CONTAINER_CLASS] }],
	})
	.to_json_pretty();
	fs_ext::write(dir.join("wrangler.jsonc"), json)?;
	Ok(())
}

/// Write the R2 data-plane pair derived from the api token to a `.env`-format
/// secrets file (`secrets.env`) the deploy uploads as real Worker secrets
/// (`wrangler deploy --secrets-file`). Returns the file name (relative to the
/// project dir, which is the deploy cwd), or `None` with no token in the
/// environment, so a credential-free run still writes the project.
///
/// The container's env var names are the pair's, and what the Worker holds is
/// as wide as the token this deploy ran with: an example deployed by hand a
/// few times a year takes a wider credential for the command, and its bucket
/// holds nothing but the published site. A container of its own would take a
/// token scoped to one bucket's objects, the way an [`R2BucketBlock`]'s is.
async fn write_r2_secrets_file(
	access: &CloudflareAccess,
	dir: &AbsPath,
	account: &str,
) -> Result<Option<String>> {
	if access.token().is_err() {
		warn!(
			"CLOUDFLARE_API_TOKEN unset, so no R2 pair could be derived; the \
			 container cannot read R2 until one is uploaded as Worker secrets"
		);
		return None.xok();
	}
	let (access_key, secret_key) = access.r2_credentials(account).await?;
	let file_name = "secrets.env";
	fs_ext::write(
		dir.join(file_name),
		format!(
			"R2_ACCESS_KEY_ID={access_key}\nR2_SECRET_ACCESS_KEY={secret_key}\n"
		),
	)?;
	Some(file_name.to_string()).xok()
}

// ───────────────────────────── worker build ────────────────────────────────

/// Compile the wasm Worker and publish its artifacts to [`WORKER_BUILD_DIR`]
/// without deploying, making the artifacts (and the wasm size) visible before
/// an upload. `deploy` and `bench` run the same build themselves rather than
/// reuse this one's output, so an upload never ships a stale Worker, and one
/// after this finds it all built. Declare it before an apply that may replace
/// a box, whose new one is dark until the release after the upload.
#[action]
#[derive(Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn CloudflareWorkerBuildAction(
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let start = Instant::now();
	let (_, block) = WorkerProject::worker(&cx).await?;
	let artifacts = WorkerArtifacts::build(&block).await?;
	info!(
		"built worker: {artifacts} in {} (published to {WORKER_BUILD_DIR}/)",
		time_ext::pretty_print_duration(start.elapsed()),
	);
	Pass(cx.input).xok()
}

/// The deployable Worker in [`WORKER_BUILD_DIR`], ie the `index.js` and
/// `index_bg.wasm` wrangler uploads, and their sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WorkerArtifacts {
	/// The wasm-bindgen glue's size in bytes.
	js_size: u64,
	/// The optimized wasm's size in bytes.
	wasm_size: u64,
}

impl WorkerArtifacts {
	/// The cargo profile the Worker builds under: `wasm-release`, but for the
	/// `target_features` section, which wasm-bindgen needs and that profile
	/// strips (the root `Cargo.toml`).
	const PROFILE: &'static str = "worker-release";

	/// The oldest binaryen whose `wasm-opt` optimizes the Worker: an older one
	/// on `PATH` rejects the features rustc emits.
	const MIN_BINARYEN: u32 = 130;

	/// The flags of the step's own `wasm-opt` pass: `-Oz` for size, measured
	/// no slower than `-O` (`.agents/reports/workers-size.md`), and every name
	/// and producer section stripped.
	const WASM_OPT_ARGS: [&'static str; 4] = [
		"-Oz",
		"--all-features",
		"--strip-debug",
		"--strip-producers",
	];

	/// Compile the `beet-cli` crate to `block`'s wasm Worker (`--features
	/// cloudflare` and the block's own) with `worker-build` under
	/// [`PROFILE`](Self::PROFILE), optimize it with
	/// worker-build's own binaryen, and copy the deployable artifacts into
	/// [`WORKER_BUILD_DIR`]. worker-build emits `index.js` + `index_bg.wasm`
	/// under `<crate>/build/`; its own optimizer is skipped, since whatever
	/// flags its package metadata sets it adds `--debuginfo`, which keeps
	/// every function name. A build that compiled to what was optimized last,
	/// ie a deploy's after a [`CloudflareWorkerBuildAction`], is not optimized
	/// again.
	pub(crate) async fn build(block: &CloudflareWorkerBlock) -> Result<Self> {
		let checkout = block.checkout();
		let cli_dir = checkout.join("crates/beet-cli");
		let cli_arg = cli_dir.to_string();
		let features = core::iter::once("cloudflare")
			.chain(block.features().iter().map(SmolStr::as_str))
			.collect::<Vec<_>>()
			.join(",");
		info!(
			"building wasm worker (worker-build --profile {})",
			Self::PROFILE
		);
		ChildProcess::new("worker-build")
			.with_args([
				"--profile",
				Self::PROFILE,
				"--no-opt",
				cli_arg.as_str(),
				"--",
				"--no-default-features",
				"--features",
				features.as_str(),
			])
			.with_cwd(checkout)
			.run_async()
			.await?;
		let build_dir = cli_dir.join("build");
		let wasm = build_dir.join("index_bg.wasm");
		let optimized = build_dir.join("index_bg.opt.wasm");
		let out_dir = AbsPath::new_workspace_rel(WORKER_BUILD_DIR)?;
		// what the published wasm was optimized from, and how
		let source_file = out_dir.join("index_bg.source");
		let source = format!(
			"{} {}",
			Cid::raw(&fs_ext::read(&wasm)?),
			Self::WASM_OPT_ARGS.join(" ")
		);
		let published = out_dir.join("index_bg.wasm");
		let is_optimized = fs_ext::exists(&published)?
			&& fs_ext::read_to_string(&source_file)
				.is_ok_and(|held| held == source);
		match is_optimized {
			true => {
				fs_ext::copy(&published, &wasm)?;
			}
			false => {
				// gone until the wasm it names is published whole
				fs_ext::remove(&source_file).ok();
				Self::optimize(&Self::wasm_opt()?, &wasm, &optimized)
					.run_async()
					.await?;
				fs_ext::rename(&optimized, &wasm)?;
			}
		}
		// the `worker/shim.mjs` worker-build also writes is a backwards-compat
		// re-export of `index.js`, so these three files are the whole
		// deployable set
		let mut artifacts = Self {
			js_size: 0,
			wasm_size: 0,
		};
		for name in ["index.js", "index_bg.wasm", "package.json"] {
			let bytes = fs_ext::copy(build_dir.join(name), out_dir.join(name))?;
			match name {
				"index.js" => artifacts.js_size = bytes,
				"index_bg.wasm" => artifacts.wasm_size = bytes,
				_ => {}
			}
		}
		fs_ext::write(source_file, source)?;
		artifacts.xok()
	}

	/// The uncompressed size of the upload, the one size Cloudflare limits.
	pub(crate) fn upload_size(&self) -> u64 { self.js_size + self.wasm_size }

	/// Refuse an upload over the budget `block` declares, naming both.
	pub(crate) fn check_budget(&self, block: &CloudflareWorkerBlock) -> Result {
		let budget = block.size_budget_mib() as u64 * 1024 * 1024;
		if self.upload_size() > budget {
			bevybail!(
				"the worker `{}` is {} uncompressed, over its {} MiB budget \
				 (`size_budget_mib`): cut what it ships, or raise the budget \
				 up to Cloudflare's {} MiB limit",
				block.label(),
				fmt_bytes(self.upload_size()),
				block.size_budget_mib(),
				CloudflareWorkerBlock::SIZE_LIMIT_MIB
			);
		}
		Ok(())
	}

	/// The `wasm-opt` pass over `wasm` into `optimized`, with the step's own
	/// [`WASM_OPT_ARGS`](Self::WASM_OPT_ARGS).
	fn optimize(
		wasm_opt: &AbsPath,
		wasm: &AbsPath,
		optimized: &AbsPath,
	) -> ChildProcess {
		ChildProcess::new(wasm_opt.to_string()).with_args(
			Self::WASM_OPT_ARGS.map(SmolStr::from).into_iter().chain(
				[wasm.to_string(), "-o".into(), optimized.to_string()]
					.map(SmolStr::from),
			),
		)
	}

	/// worker-build's own `wasm-opt`, the newest binaryen it downloaded,
	/// refused when none is at least [`MIN_BINARYEN`](Self::MIN_BINARYEN).
	fn wasm_opt() -> Result<AbsPath> {
		let cache = fs_ext::home_dir()?.join(".cache/worker-build");
		let (_, wasm_opt) = ReadDir::dirs(&cache)
			.unwrap_or_default()
			.into_iter()
			.filter_map(|dir| {
				let version = dir
					.file_name()?
					.to_str()?
					.strip_prefix("wasm-opt-")?
					.rsplit('-')
					.next()?
					.parse::<u32>()
					.ok()?;
				(version >= Self::MIN_BINARYEN)
					.then(|| (version, dir.join("bin/wasm-opt")))
			})
			.max_by_key(|(version, _)| *version)
			.ok_or_else(|| {
				bevyhow!(
					"no binaryen {} or newer in `{}`: run `worker-build \
					 --release` once, which downloads it",
					Self::MIN_BINARYEN,
					cache.display()
				)
			})?;
		AbsPath::new(wasm_opt)?.xok()
	}
}

impl core::fmt::Display for WorkerArtifacts {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(
			f,
			"{} uncompressed ({} wasm)",
			fmt_bytes(self.upload_size()),
			fmt_bytes(self.wasm_size)
		)
	}
}

/// Format a byte count as a human-readable size, eg `17.4 MB`.
fn fmt_bytes(bytes: u64) -> String {
	const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
	let mut size = bytes as f64;
	let mut unit = 0;
	while size >= 1024.0 && unit < UNITS.len() - 1 {
		size /= 1024.0;
		unit += 1;
	}
	format!("{size:.1} {}", UNITS[unit])
}

// ───────────────────────────── worker deploy ───────────────────────────────

/// Deploy `beet-cli` (wasm) as a Cloudflare Worker booting the release its
/// stack's package store serves: build the artifacts, write `wrangler.jsonc`
/// pointing `main` at them plus the R2 binding and the release in its `vars`,
/// then `wrangler deploy` (an upload of what was just built, no further
/// compile). Reads the stack's [`CloudflareWorkerBlock`],
/// and runs after the [`PackagePush`] publishing the release, so a new
/// release is a new deploy of its vars, as a function's environment is.
///
/// The build belongs to the step that uploads it: an earlier `build` (or a
/// stale copy) is never reused, and one over the block's
/// [`size_budget_mib`](CloudflareWorkerBlock::size_budget_mib) is refused
/// before the upload ([`WorkerArtifacts`]).
#[action]
#[derive(Default, Component, Reflect)]
#[reflect(Component, Default)]
// the Worker upload, its secrets, the buckets it binds and the custom domain
// the upload provisions (with the record and certificate); a binding reads its
// bucket's configuration, never writes it, since the group that writes it also
// lifts any bucket's lock
#[require(CloudflareAccess = CloudflareAccess::new::<Self>(&[
	TokenPermission::ACCOUNT_SETTINGS_READ,
	TokenPermission::WORKERS_R2_STORAGE_READ,
	TokenPermission::WORKERS_ROUTES_WRITE,
	TokenPermission::WORKERS_SCRIPTS_WRITE,
]))]
pub async fn CloudflareWorkerDeployAction(
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	CloudflareWorkerDeployAction::deploy(&cx).await?;
	Pass(cx.input).xok()
}

impl CloudflareWorkerDeployAction {
	/// Moves the Worker of the stack `cx` runs in onto `release`, the one its
	/// package store serves now, ie after a `rollback`: the version that
	/// served it put back whole, code and vars and secrets
	/// ([`WorkerVersions::restore`]), so an older release is not run by newer
	/// code. Where Cloudflare holds none or refuses it, ie for a secret
	/// changed since, the stack's own `<CloudflareWorkerDeployAction/>` builds
	/// one from the checkout instead, and says so. Both go through that step's
	/// access, so the move needs nothing of the deploy token a deploy does
	/// not. Nothing for a stack declaring no Worker.
	///
	/// ## Errors
	/// Errors for a stack declaring a Worker but no deploy step for it, and
	/// as the deploy does.
	pub(crate) async fn restore(
		cx: &ActionContext<Request>,
		release: &ServedRelease,
	) -> Result {
		let Some(deploy) = Self::declared_step(&cx.caller).await? else {
			return OK;
		};
		let deploy = cx.caller.world().entity(deploy);
		let access = CloudflareAccess::resolve(&deploy).await?;
		let name = WorkerProject::worker_name(cx).await?;
		let versions = WorkerVersions::new(
			&cloudflare_account(cx).await?,
			&name,
			access.token()?,
		);
		let why = match versions.restore(&release.record().cid).await {
			Ok(Some(version)) => {
				info!(
					"the worker `{name}` is back on version {version}, which \
					 served {}",
					release.describe()
				);
				return OK;
			}
			Ok(None) => "Cloudflare holds no version that served it".into(),
			Err(err) => match err
				.downcast_ref::<cloudflare_api_ext::CloudflareApiError>()
			{
				Some(refused) => refused.to_string(),
				None => return Err(err),
			},
		};
		warn!(
			"building the worker `{name}` from this checkout to serve {}: {why}",
			release.describe()
		);
		deploy
			.call::<Request, Outcome<Request, Response>>(Request::from_parts(
				cx.input.parts().clone(),
				default(),
			))
			.await?;
		OK
	}

	/// The deploy step of the Worker the stack `caller` runs in declares,
	/// `None` where it declares no Worker, refused where it declares one
	/// and no step to deploy it, since a moved release would then leave
	/// the Worker serving the old one.
	pub(crate) async fn declared_step(
		caller: &AsyncEntity,
	) -> Result<Option<Entity>> {
		caller
			.with_state::<(
				StackQuery,
				Query<(), With<CloudflareWorkerBlock>>,
				Query<Entity, With<CloudflareWorkerDeployAction>>,
			), _>(|entity, (stacks, workers, deploys)| -> Result<_> {
				let (root, _) = stacks.root(entity)?;
				if !stacks
					.declared(entity)?
					.iter()
					.any(|child| workers.contains(*child))
				{
					return None.xok();
				}
				deploys
					.iter()
					.find(|deploy| {
						stacks
							.root(*deploy)
							.is_ok_and(|(other, _)| other == root)
					})
					.ok_or_else(|| {
						bevyhow!(
							"the stack declares a `<CloudflareWorkerBlock/>` \
							 but no `<CloudflareWorkerDeployAction/>`, so its \
							 Worker cannot follow the release: declare one in \
							 its deploy"
						)
					})?
					.xsome()
					.xok()
			})
			.await?
	}

	/// Builds and uploads the Worker of the stack `cx` runs in, with the
	/// release its package store serves pinned in its `vars`.
	async fn deploy(cx: &ActionContext<Request>) -> Result {
		let access = CloudflareAccess::resolve(&cx.caller).await?;
		let start = Instant::now();
		let served = served_or_err(cx).await?;
		let project = WorkerProject::resolve(cx).await?;
		let artifacts = WorkerArtifacts::build(project.block()).await?;
		artifacts.check_budget(project.block())?;
		info!("built worker: {artifacts}");
		let dir = project.write()?;
		let secrets = project.secrets().write_deploy(&dir)?;

		wrangler_ext::deploy(
			&access,
			&dir,
			secrets.as_ref().map(PrivateFile::name),
		)
		.await?;
		drop(secrets);
		info!(
			"deployed wasm worker `{}` serving {} in {}",
			project.name(),
			served.describe(),
			time_ext::pretty_print_duration(start.elapsed()),
		);
		Ok(())
	}
}

/// Render-set: a Worker deploy follows every apply of its sequence, so a
/// record the apply removes is gone before wrangler adds the custom domain
/// taking its name, and the bucket the Worker binds exists before the
/// upload binds it ([`DnsRecords::assert_one_owner`]).
pub(crate) fn assert_apply_before_worker(
	mut scopes: AncestorQuery<&mut RenderScope>,
	deploys: Query<(Entity, &ChildOf), With<CloudflareWorkerDeployAction>>,
	applies: Query<(), With<TofuApply>>,
	children: Query<&Children>,
) {
	for (deploy, parent) in deploys.iter() {
		let later_apply = children
			.get(parent.parent())
			.into_iter()
			.flat_map(|siblings| siblings.iter())
			.skip_while(|sibling| *sibling != deploy)
			.any(|sibling| applies.contains(sibling));
		if !later_apply {
			continue;
		}
		if let Ok(mut scope) = scopes.get_mut(deploy) {
			scope.error(bevyhow!(
				"a `<CloudflareWorkerDeployAction/>` runs before a \
				 `<TofuApply/>` of its sequence: declare the apply first, so a \
				 record it removes is gone before wrangler adds the custom \
				 domain taking its name"
			));
		}
	}
}

/// What the stack's Worker is called and binds at the account
/// ([`WorkerProject::names`]): all a teardown removes it by, and what a deploy
/// renders the rest of its project around.
pub(crate) struct WorkerNames {
	/// The Worker's name at the account.
	worker: SmolStr,
	/// Every bucket it binds, the package bucket first, each emptied for
	/// the apply's destroy.
	buckets: Vec<WorkerBucket>,
	/// The custom domains the launch's stage publishes for it.
	domains: Vec<SmolStr>,
}

/// A bucket a Worker binds, by its name at the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkerBucket {
	/// The bucket's name at the account.
	name: SmolStr,
	/// What the Worker reads it as, `None` where its declaration names none.
	binding: Option<R2Binding>,
	/// Whether it holds a lock rule ([`R2BucketBlock::locked`]), lifted
	/// before the empty, since R2 refuses to delete an object the rule
	/// still retains.
	locked: bool,
}

/// Everything a Worker's `wrangler.jsonc` renders, read off its stack: the
/// [`CloudflareWorkerBlock`] binding the package store's bucket, the names
/// both compose to, the `vars` it boots from, the table object namespaces it
/// binds and the cron triggers its schedules declare. The deploy and a local
/// `wrangler dev` write the same project.
#[derive(Get)]
pub(crate) struct WorkerProject {
	/// The stack's Worker.
	block: CloudflareWorkerBlock,
	/// The Worker's name at the account
	/// ([`CloudflareWorkerBlock::worker_name`]).
	name: SmolStr,
	/// The name of the package bucket it binds at the account.
	bucket: SmolStr,
	/// Every bucket of its stack it binds, by binding name: each
	/// [`R2BucketBlock`] spread with an [`R2Binding`], the package bucket it
	/// boots from and ie the archive its objects write cold days to, under
	/// its composed name.
	bound: BTreeMap<SmolStr, SmolStr>,
	/// The hosts it answers on as custom domains, its [`DnsRecord`]
	/// children the stage publishes.
	domains: Vec<SmolStr>,
	/// The `vars`: the release the package store serves pinned to its cid
	/// ([`PackageStoreQuery::bootstrap`]), read through the package bucket's
	/// binding, under the names the runtime parses; the stage it runs at; the
	/// [`CronInvokes`] its triggers are looked up in; then the block's own,
	/// resolved against the request.
	vars: BTreeMap<SmolStr, SmolStr>,
	/// The namespace binding of every [`DurableObjectStore`] the document
	/// declares, each bound to the one object class the Worker exports: the
	/// declaration is the store, so the deploy reads it rather than repeating
	/// it.
	objects: Vec<SmolStr>,
	/// The schedules invoking the Worker, by cron trigger.
	crons: CronInvokes,
	/// The secret bindings, uploaded with the version and rendered nowhere.
	secrets: WorkerSecrets,
	/// The answer of every [`ReleaseRoute`] by its path, uploaded with the
	/// version as its static assets, which Cloudflare serves without running
	/// the Worker.
	files: BTreeMap<FwdPath, Bytes>,
}

impl WorkerNames {
	/// The package bucket's name and the [`R2Binding`] `block` boots its
	/// release through, refusing a bucket naming none.
	fn package(
		&self,
		block: &CloudflareWorkerBlock,
	) -> Result<(SmolStr, R2Binding)> {
		self.buckets
			.first()
			.and_then(|bucket| {
				Some((bucket.name.clone(), bucket.binding.clone()?))
			})
			.ok_or_else(|| {
				bevyhow!(
					"the package bucket the Worker `{}` binds names no binding \
					 to boot its release through: spread one on its \
					 declaration, ie `{{(PackageStoreBlock, \
					 R2Binding(\"PACKAGE\"))}}`",
					block.label()
				)
			})
	}

	/// The name of each bucket by its binding, refusing a binding `block`
	/// has twice.
	fn bound(
		&self,
		block: &CloudflareWorkerBlock,
	) -> Result<BTreeMap<SmolStr, SmolStr>> {
		let mut bound = BTreeMap::new();
		for bucket in &self.buckets {
			let Some(binding) = &bucket.binding else {
				continue;
			};
			if bound
				.insert(binding.name().clone(), bucket.name.clone())
				.is_some()
			{
				bevybail!(
					"the Worker `{}` binds `{}` twice: name each \
					 `{{R2Binding(..)}}` apart",
					block.label(),
					binding.name()
				);
			}
		}
		bound.xok()
	}
}

impl WorkerProject {
	/// The stack's Worker and its entity: the one [`CloudflareWorkerBlock`]
	/// binding the bucket that is the stack's package store ([`R2BucketRef`]).
	pub(crate) async fn worker(
		cx: &ActionContext<Request>,
	) -> Result<(Entity, CloudflareWorkerBlock)> {
		cx.caller
			.with_state::<(
				PackageStoreQuery,
				Query<&R2BucketRefs>,
				Query<&CloudflareWorkerBlock>,
			), _>(
				|entity, (package_stores, consumers, workers)| -> Result<_> {
					let decl = package_stores.get(entity)?;
					let mut bound = consumers
						.get(decl.entity())
						.into_iter()
						.flat_map(|consumers| consumers.iter())
						.filter_map(|worker| {
							workers
								.get(worker)
								.ok()
								.map(|block| (worker, block.clone()))
						});
					match (bound.next(), bound.next()) {
						(Some(worker), None) => worker.xok(),
						(None, _) => bevybail!(
							"the package store `{}` is bound by no Worker: declare \
						 the `<R2BucketBlock/>` it is with a `bx:ref` and bind \
						 it, ie `<CloudflareWorkerBlock \
						 {{R2BucketRef($entity:package)}}/>`",
							decl.label()
						),
						(Some(_), Some(_)) => bevybail!(
							"the package store `{}` is bound by more than one \
						 Worker, and a deploy uploads one",
							decl.label()
						),
					}
				},
			)
			.await?
	}

	/// The project the stack `cx` runs in declares for its Worker.
	pub(crate) async fn resolve(cx: &ActionContext<Request>) -> Result<Self> {
		let (worker, block) = Self::worker(cx).await?;
		let names = Self::names_of(cx, worker, block.clone()).await?;
		let (bootstrap, stage, crons, is_local) = cx
			.caller
			.with_state::<(
				PackageStoreQuery,
				StackQuery,
				Query<&ComputeRefs>,
				Query<&ScheduledJobBlock>,
				AncestorQuery<&WranglerDev>,
			), _>(
				move |entity,
				      (
					package_stores,
					stacks,
					compute_refs,
					schedules,
					wrangler_dev,
				)|
				      -> Result<_> {
					let bootstrap = package_stores.bootstrap(entity)?;
					let mut crons = CronInvokes::default();
					for schedule in compute_refs
						.get(worker)
						.into_iter()
						.flat_map(|compute_refs| compute_refs.iter())
						.filter_map(|entity| schedules.get(entity).ok())
					{
						crons.insert(
							schedule.cron_trigger()?,
							schedule.invoke(),
						);
					}
					(
						bootstrap,
						stacks.resolve(worker).stage().clone(),
						crons,
						wrangler_dev.contains(entity),
					)
						.xok()
				},
			)
			.await??;
		// a local dev server claims no host: given a route, `wrangler dev`
		// rewrites each request's url onto it
		let domains = match is_local {
			true => Vec::new(),
			false => names.domains.clone(),
		};
		let (bucket, binding) = names.package(&block)?;
		let bound = names.bound(&block)?;
		// the stage it runs at and the services it reaches, as every compute
		// is handed them
		let mut vars = BootstrapConfig {
			stage,
			service_access: ServiceAccess::Remote,
			..Self::through_binding(bootstrap, &binding)
		}
		.to_env()
		.into_iter()
		.collect::<BTreeMap<_, _>>();
		if !crons.is_empty() {
			vars.insert(CronInvokes::VAR.into(), crons.to_var()?.into());
		}
		let parts = cx.input.parts();
		for var in block.env_vars() {
			vars.insert(var.key().clone(), var.resolve_value(parts)?);
		}
		let mut objects = cx
			.caller
			.world()
			.with_state::<Query<&DurableObjectStore>, _>(|stores| {
				stores
					.iter()
					.map(|store| store.binding().clone())
					.collect::<Vec<_>>()
			})
			.await;
		objects.sort();
		objects.dedup();
		let secrets = WorkerSecrets::resolve(cx, worker).await?;
		if let Some(name) =
			secrets.names().find(|name| vars.contains_key(*name))
		{
			bevybail!(
				"the Worker `{}` binds `{name}` both as a var and as a secret: \
				 a binding has one value",
				block.label()
			);
		}
		Self {
			name: names.worker,
			bucket,
			bound,
			domains,
			block,
			vars,
			objects,
			crons,
			secrets,
			files: Self::release_files(&cx.caller).await?,
		}
		.xok()
	}

	/// Answer each [`ReleaseRoute`] of the entry, by its path.
	///
	/// ## Errors
	/// Errors where one has no single path, or does not answer `200`, since
	/// the version would then serve no answer or a wrong one until the next.
	async fn release_files(
		caller: &AsyncEntity,
	) -> Result<BTreeMap<FwdPath, Bytes>> {
		let routes = caller
			.world()
			.with_state::<Query<(Entity, &PathPattern), With<ReleaseRoute>>, _>(
				|routes| {
					routes
						.iter()
						.map(|(entity, pattern)| (entity, pattern.clone()))
						.collect::<Vec<_>>()
				},
			)
			.await;
		let mut files = BTreeMap::new();
		for (entity, pattern) in routes {
			let path = pattern.annotated_path().clone();
			if !pattern.is_static() {
				bevybail!(
					"the route `/{path}` is a `ReleaseRoute`, whose answer is \
					 one file, and its path takes captures"
				);
			}
			let response = caller
				.world()
				.entity(entity)
				.call::<Request, Response>(Request::get(format!("/{path}")))
				.await?;
			if response.status() != StatusCode::OK {
				bevybail!(
					"the route `/{path}` is a `ReleaseRoute`, which the deploy \
					 uploads as a file, and it answered {}",
					response.status()
				);
			}
			files.insert(path, response.body.into_bytes().await?);
		}
		files.xok()
	}

	/// The Worker's name at the account, for a step that needs no more of the
	/// project, ie a watch.
	pub(crate) async fn worker_name(
		cx: &ActionContext<Request>,
	) -> Result<SmolStr> {
		Self::names(cx).await.map(|names| names.worker)
	}

	/// What the stack's Worker is called at the account, read off the
	/// declarations alone, so a teardown reaches it whatever a failed
	/// deploy left: no release, no secret, no bucket.
	pub(crate) async fn names(
		cx: &ActionContext<Request>,
	) -> Result<WorkerNames> {
		let (worker, block) = Self::worker(cx).await?;
		Self::names_of(cx, worker, block).await
	}

	/// [`names`](Self::names) of the Worker `block` on `worker`.
	async fn names_of(
		cx: &ActionContext<Request>,
		worker: Entity,
		block: CloudflareWorkerBlock,
	) -> Result<WorkerNames> {
		cx.caller
			.world()
			.with(move |world: &mut World| -> Result<_> {
				let stack = world.with_state::<StackQuery, _>(|stacks| {
					stacks.resolve(worker)
				});
				let package =
					world.get::<R2BucketRef>(worker).map(|bucket| bucket.0);
				// the package bucket, then every other the Worker binds by an
				// `R2Binding`, ie the cold archive its objects write
				let buckets =
					world.with_state::<(
						StackQuery,
						Query<(&R2BucketBlock, Option<&R2Binding>)>,
					), _>(|(stacks, buckets)| -> Result<_> {
						let (package, binding) = package
							.and_then(|package| buckets.get(package).ok())
							.ok_or_else(|| {
								bevyhow!(
									"the Worker `{}` binds no `<R2BucketBlock/>`",
									block.label()
								)
							})?;
						let declared = stacks.declared(worker)?;
						let bound = declared
							.into_iter()
							.filter_map(|entity| buckets.get(entity).ok())
							.filter(|(_, binding)| binding.is_some());
						let mut named = Vec::<WorkerBucket>::new();
						for (bucket, binding) in
							core::iter::once((package, binding)).chain(bound)
						{
							let name =
								SmolStr::from(bucket.bucket_name(&stack));
							if named.iter().all(|held| held.name != name) {
								named.push(WorkerBucket {
									name,
									binding: binding.cloned(),
									locked: bucket.locked(),
								});
							}
						}
						named.xok()
					})?;
				let domains = world.with_state::<DnsRecords, _>(|records| {
					records
						.published(worker)
						.into_iter()
						.map(|record| record.authority.clone())
						.collect()
				});
				WorkerNames {
					worker: block.worker_name(&stack).into(),
					buckets,
					domains,
				}
				.xok()
			})
			.await
	}

	/// `bootstrap` with its release read through the package bucket's
	/// `binding`, `r2://<binding>`, rather than the S3 api a native compute
	/// dials: one bucket, two ways in.
	fn through_binding(
		mut bootstrap: BootstrapConfig,
		binding: &R2Binding,
	) -> BootstrapConfig {
		if let Some(StoreUri::Atproto(package)) = &mut bootstrap.package {
			package.pds = Some(Box::new(StoreUri::R2 {
				name: binding.name().clone(),
				path_prefix: None,
			}));
		}
		bootstrap
	}

	/// Where the project directory holds its [`files`](Self::files).
	const FILES_DIR: &'static str = "files";

	/// Write `wrangler.jsonc` and the files beside it into the Worker's
	/// project directory, answering the directory.
	pub(crate) fn write(&self) -> Result<AbsPath> {
		// `main` is the built `index.js` (the wasm-bindgen entry; its
		// `index_bg.wasm` sibling resolves by relative import). An absolute path
		// outside this wrangler project dir is fine: wrangler bundles `main` and
		// follows its wasm import.
		let main_js =
			AbsPath::new_workspace_rel(WORKER_BUILD_DIR)?.join("index.js");
		let dir = wrangler_ext::project_dir(&self.name)?;
		fs_ext::write(
			dir.join("wrangler.jsonc"),
			self.to_json(&main_js.to_string())?,
		)?;
		// a file of an earlier release would be served as this one's
		let files = dir.join(Self::FILES_DIR);
		if fs_ext::exists(&files)? {
			fs_ext::remove(&files)?;
		}
		for (path, bytes) in &self.files {
			fs_ext::write(files.join(path.as_str()), bytes)?;
		}
		dir.xok()
	}

	/// `wrangler.jsonc` for the wasm Worker: `main` points at the built
	/// artifacts (no `build.command`, so the deploy uploads them as-is), plus
	/// every bucket its stack binds by an [`R2Binding`], the `vars`, Workers
	/// Cache,
	/// a custom domain per host it publishes, each table object namespace
	/// bound to [`DurableObjectStore::CLASS`] with the migration that makes it
	/// a SQLite class, the cron triggers, and the directory of its files.
	fn to_json(&self, main_js: &str) -> Result<String> {
		// `custom_domain` rather than a route pattern: wrangler then provisions
		// the zone record and the certificate, so a declared host is reachable
		// over https with nothing else to publish.
		let routes = self
			.domains
			.iter()
			.map(|host| {
				value!({
					"pattern": host,
					"custom_domain": true,
				})
			})
			.collect::<Vec<_>>();
		let mut config = value!({
			"name": self.name.as_str(),
			"main": main_js,
			"compatibility_date": wrangler_ext::COMPATIBILITY_DATE,
			"compatibility_flags": ["nodejs_compat"],
			"r2_buckets": self.bound.iter().map(|(binding, bucket)| value!({
				"binding": binding.as_str(),
				"bucket_name": bucket.as_str(),
			}))
			.collect::<Vec<_>>(),
			"vars": Map::new(self.vars.clone()),
			// Workers Cache, keyed per version (`cross_version_cache` left
			// off), so each publish starts cold with no purge; what is cached
			// is what the site's `CacheHeaders` declare, every other response
			// leaving the Worker `no-store`
			"cache": { "enabled": true },
		});
		// omitted rather than empty: wrangler treats an empty `routes` as
		// "serve nowhere" and unpublishes the `workers.dev` host.
		if !routes.is_empty() {
			config.insert("routes", routes)?;
		}
		// one class however many namespaces bind it; the migration tag is
		// applied once and kept, as wrangler requires of every migration it has
		// run
		if !self.objects.is_empty() {
			config.insert(
				"durable_objects",
				value!({
					"bindings": self.objects
						.iter()
						.map(|binding| value!({
							"name": binding,
							"class_name": DurableObjectStore::CLASS,
						}))
						.collect::<Vec<_>>(),
				}),
			)?;
			config.insert(
				"migrations",
				value!([{
					"tag": "beet-table-object-v1",
					"new_sqlite_classes": [DurableObjectStore::CLASS],
				}]),
			)?;
		}
		// omitted rather than empty: an empty list removes every trigger, which
		// is also what a Worker with none wants, but says nothing a reader needs
		if !self.crons.is_empty() {
			config.insert(
				"triggers",
				value!({
					"crons": self.crons.keys().map(|cron| value!(cron)).collect::<Vec<_>>(),
				}),
			)?;
		}
		// a request for one of them never reaches the Worker, and any other
		// always does: no path is guessed at, nor a miss answered
		if !self.files.is_empty() {
			config.insert(
				"assets",
				value!({
					"directory": Self::FILES_DIR,
					"html_handling": "none",
					"not_found_handling": "none",
				}),
			)?;
		}
		config.to_json_pretty().xok()
	}
}

/// A Worker's secret bindings: the value of each secret its
/// [`ReadsSecrets`] names, under the binding its runtime reads
/// ([`ReadSecret::env`]), read from the stack's [`SecretStore`] as the step
/// runs. Uploaded with the version they belong to (`wrangler deploy
/// --secrets-file`), so a deploy after `<EnsureRuntimeKey/>` delivers or
/// settles a ring hands the Worker the ring the box reads, and never written
/// into `wrangler.jsonc`, a plan or a state: tofu's `secret_text` binding
/// keeps its value in state with no write-only form.
#[derive(Default)]
pub(crate) struct WorkerSecrets(BTreeMap<SmolStr, SecretValue>);

impl WorkerSecrets {
	/// The file `wrangler deploy` uploads the values from.
	const DEPLOY_FILE: &'static str = "secrets.json";
	/// The file `wrangler dev` reads the values from, in the project dir.
	const DEV_FILE: &'static str = ".dev.vars";

	/// The secrets the Worker on `worker` reads, each required of the store,
	/// absence naming the step that writes it. Beneath a [`WranglerDev`] the
	/// store is the launch's own environment, as a local launch reads its
	/// runtime key ([`RuntimeKey`]), so a local Worker reaches no cloud.
	pub(crate) async fn resolve(
		cx: &ActionContext<Request>,
		worker: Entity,
	) -> Result<Self> {
		let (reads, store) = cx
			.caller
			.with_state::<(
				ReadsSecretsQuery,
				StackQuery,
				AncestorQuery<&WranglerDev>,
			), _>(move |caller, (reads, stacks, wrangler_dev)| -> Result<_> {
				let reads = reads.of(worker)?;
				let store = match (reads.is_empty(), wrangler_dev.get(caller)) {
					(true, _) => None,
					(false, Ok(_)) => Some(None),
					(false, Err(_)) => Some(Some(stacks.secret_store(worker)?)),
				};
				(reads, store).xok()
			})
			.await??;
		let mut secrets = BTreeMap::new();
		match store {
			None => {}
			Some(Some(store)) => {
				for read in &reads {
					let value = store
						.require(&read.secret(), || Self::written_by(read))
						.await?;
					secrets.insert(read.env().clone(), value);
				}
			}
			Some(None) => {
				for read in &reads {
					secrets
						.insert(read.env().clone(), Self::local(read).await?);
				}
			}
		}
		Self(secrets).xok()
	}

	/// The deploy step that writes `read` into the stack's store, for its
	/// absence.
	fn written_by(read: &ReadSecret) -> String {
		match read {
			ReadSecret::Block(_) => {
				"the stack's full `<TofuApply/>` writes it, \
			                         ahead of the Worker's deploy"
					.into()
			}
			ReadSecret::RuntimeKey(_) => "the deploy's `<EnsureRuntimeKey/>` \
			                              mints it, ahead of the Worker's deploy"
				.into(),
		}
	}

	/// `read` as the launch holds it: its environment record, the runtime
	/// key minted there first when the launch holds none
	/// ([`RuntimeKeyring::local`]), so the local Worker verifies what this
	/// launch and every beet child it starts signs.
	async fn local(read: &ReadSecret) -> Result<SecretValue> {
		if let ReadSecret::RuntimeKey(key) = read {
			RuntimeKeyring::local(key.label().clone(), key.env())
				.key_ids()
				.await?;
		}
		SecretStore::new(EnvSecretStore)
			.require(&SecretRef::new(read.env().clone()), || {
				format!(
					"a local Worker reads it from the launch's environment: \
					 set `{}` in the shell or the entry's `secrets.toml`",
					read.env()
				)
			})
			.await
	}

	/// The binding of every secret.
	pub(crate) fn names(&self) -> impl Iterator<Item = &SmolStr> {
		self.0.keys()
	}

	/// The json `wrangler deploy --secrets-file` uploads, written mode `0600`
	/// into `dir` and removed when the answered file drops, `None` for a
	/// Worker binding no secret.
	pub(crate) fn write_deploy(
		&self,
		dir: &AbsPath,
	) -> Result<Option<PrivateFile>> {
		self.write(dir, Self::DEPLOY_FILE, || {
			Map::new(
				self.0
					.iter()
					.map(|(name, value)| (name.clone(), value.expose().into()))
					.collect::<BTreeMap<SmolStr, SmolStr>>(),
			)
			.xmap(Value::from)
			.to_json_pretty()
		})
	}

	/// The `.dev.vars` a local `wrangler dev` binds the values from, written
	/// and removed as [`write_deploy`](Self::write_deploy)'s file is. A stale
	/// one is removed either way, so a Worker binding none reads none.
	pub(crate) fn write_dev(
		&self,
		dir: &AbsPath,
	) -> Result<Option<PrivateFile>> {
		fs_ext::remove(dir.join(Self::DEV_FILE)).ok();
		self.write(dir, Self::DEV_FILE, || {
			self.0
				.iter()
				.map(|(name, value)| {
					format!(
						"{name}=\"{}\"\n",
						value
							.expose()
							.replace('\\', "\\\\")
							.replace('"', "\\\"")
					)
				})
				.collect::<String>()
		})
	}

	/// `contents` written privately into `dir` as `name`, none when there is
	/// no secret.
	fn write(
		&self,
		dir: &AbsPath,
		name: &'static str,
		contents: impl FnOnce() -> String,
	) -> Result<Option<PrivateFile>> {
		if self.0.is_empty() {
			return Ok(None);
		}
		let path = dir.join(name);
		fs_ext::write_private(&path, contents())?;
		Some(PrivateFile { name, path }).xok()
	}
}

/// A file of secret values a child process reads, removed when dropped, so
/// the values outlive the step that needed them nowhere.
pub(crate) struct PrivateFile {
	/// Its name in the project dir, what the child is handed.
	name: &'static str,
	path: AbsPath,
}

impl PrivateFile {
	/// The file's name in its directory.
	pub(crate) fn name(&self) -> &str { self.name }
}

impl Drop for PrivateFile {
	fn drop(&mut self) { fs_ext::remove(&self.path).ok(); }
}

// ───────────────────────────── watch + destroy ─────────────────────────────

/// Tails a deployed Worker's logs via `wrangler tail`, the Cloudflare analogue
/// of [`AwsWatch`]. With a timeout it tails then stops; otherwise it follows.
#[action]
#[derive(Debug, Default, Component, Reflect)]
#[reflect(Component, Default)]
// `wrangler tail`, whose session is opened under the script's own group; a 403
// here is Cloudflare asking for `Workers Tail Read` instead, which no token of
// this account has ever held
#[require(CloudflareAccess = CloudflareAccess::new::<Self>(&[
	TokenPermission::ACCOUNT_SETTINGS_READ,
	TokenPermission::WORKERS_SCRIPTS_WRITE,
]))]
pub async fn CloudflareWatch(
	/// The Worker to tail, the stack's own ([`WorkerProject::worker`]) when
	/// absent.
	#[field]
	name: Option<SmolStr>,
	/// Optional poll timeout.
	#[field]
	timeout: Option<Duration>,
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let access = CloudflareAccess::resolve(&cx.caller).await?;
	let name = match name {
		Some(name) => name,
		None => WorkerProject::worker_name(&cx).await?,
	};
	info!("tailing worker `{name}`");
	// group: `wrangler` is a wrapper that spawns the real node process; a plain
	// kill orphans it and the leaked tail holds stdio open past process exit.
	let mut child = access
		.wrangler()
		.with_args(["tail", name.as_str(), "--format", "pretty"])
		.with_group(true)
		.spawn()?;
	if let Some(timeout) = timeout {
		time_ext::sleep(timeout).await;
		child.kill().ok();
	} else {
		child.status().await?;
	}
	Pass(cx.input).xok()
}

impl CloudflareWatch {
	/// Watch the named Worker.
	pub fn new(name: impl Into<SmolStr>) -> Self {
		Self {
			name: Some(name.into()),
			timeout: None,
		}
	}
}

/// Tears down a Cloudflare deploy: deletes the Worker (and any container app +
/// image), then empties every R2 bucket it binds, deleting a bucket it names.
///
/// `wrangler delete <worker>`, then every object of each bucket removed. A
/// bucket named here, a [`CloudflareContainerBlock`]'s, which a wrangler
/// deploy created, is then deleted with `wrangler r2 bucket delete`; with
/// neither named the stack's Worker is deleted and every [`R2BucketBlock`] it
/// binds emptied (the package bucket and each spread with an [`R2Binding`]),
/// for the [`TofuDestroy`] after it to delete, since R2 refuses to delete a
/// bucket holding anything. Missing resources are treated as
/// already-destroyed.
///
/// A [locked](R2BucketBlock::locked) bucket has its lock rules lifted first,
/// since R2 refuses to delete an object a rule still retains. A lock is bucket
/// configuration, which the deploy token only reads, so a teardown of a stage
/// holding one is elevated (`<stack>/destroy --elevated`): the gate refuses it
/// plainly on the lock's planned removal, and a token refused the lift here
/// fails naming the bucket.
#[action]
#[derive(Debug, Default, Component, Reflect)]
#[reflect(Component, Default)]
// deletes the script, its custom domain, the container application and its
// registry image; emptying a bucket, lifting its lock and deleting it is
// bucket configuration, elevated, as the teardown that removes the bucket is
#[require(CloudflareAccess = CloudflareAccess::new::<Self>(&[
	TokenPermission::ACCOUNT_SETTINGS_READ,
	TokenPermission::CLOUDCHAMBER_WRITE,
	TokenPermission::WORKERS_CONTAINERS_WRITE,
	TokenPermission::WORKERS_ROUTES_WRITE,
	TokenPermission::WORKERS_SCRIPTS_WRITE,
])
.with_elevated(&[TokenPermission::WORKERS_R2_STORAGE_WRITE]))]
pub async fn CloudflareDestroy(
	/// Worker name to delete, the stack's own when absent.
	#[field]
	name: Option<SmolStr>,
	/// R2 bucket to empty + delete, the stack's Worker's to empty alone when
	/// absent. Every object is removed regardless of prefix, so no
	/// local-directory hint is needed to find the synced keys.
	#[field]
	bucket: Option<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let access = CloudflareAccess::resolve(&cx.caller).await?;
	let account = cloudflare_account(&cx).await?;
	let WorkerNames {
		worker: name,
		buckets: emptied,
		domains,
	} = match (name, &bucket) {
		(Some(name), Some(bucket)) => WorkerNames {
			worker: name,
			buckets: vec![WorkerBucket {
				name: bucket.clone(),
				binding: None,
				locked: false,
			}],
			domains: default(),
		},
		_ => WorkerProject::names(&cx).await?,
	};
	// each custom domain the stage publishes, with the record its upload
	// made, so none outlives a Worker that is gone (an advanced certificate
	// issued for the hostname is not removed with it)
	for domain in &domains {
		match wrangler_ext::delete_custom_domain(&access, &account, domain)
			.await?
		{
			true => info!("removed the custom domain at {domain}"),
			false => info!("no custom domain at {domain}"),
		}
	}
	info!("deleting worker `{name}`");
	access
		.wrangler()
		.with_args(["delete", "--name", name.as_str(), "--force"])
		.run_async()
		.await
		.ok();
	// deleting the worker leaves the container application and its pushed
	// managed-registry image behind (they are not cascade-deleted), so remove both
	// explicitly or they keep billing.
	delete_container_app(&access, &name).await;
	delete_container_images(&access, &name).await;
	// empty each bucket first: a bucket delete refuses a non-empty bucket and
	// `wrangler r2 object` cannot list, so clear *every* object (any prefix,
	// eg `site/*` and `assets/*`) through the R2 S3 endpoint before deleting,
	// a locked bucket's rules lifted ahead of its empty
	for torn in &emptied {
		if torn.locked {
			CloudflareDestroy::lift_lock(&access, &account, &torn.name).await?;
		}
		empty_bucket(&access, &account, &torn.name).await?;
	}
	if let Some(bucket) = bucket {
		info!("deleting r2 bucket `{bucket}`");
		access
			.wrangler()
			.with_args(["r2", "bucket", "delete", bucket.as_str()])
			.run_async()
			.await
			.ok();
	}
	Pass(cx.input).xok()
}

impl CloudflareDestroy {
	/// Destroy the named Worker + bucket.
	pub fn new(name: impl Into<SmolStr>, bucket: impl Into<SmolStr>) -> Self {
		Self {
			name: Some(name.into()),
			bucket: Some(bucket.into()),
		}
	}

	/// Remove every lock rule of `bucket`, so its empty can delete what the
	/// rules retained; a bucket already gone has none.
	async fn lift_lock(
		access: &CloudflareAccess,
		account: &CloudflareAccount,
		bucket: &str,
	) -> Result {
		info!("lifting the lock rules of r2://{bucket}");
		cloudflare_api_ext::send_optional(
			Request::delete(format!(
				"{}/accounts/{}/r2/buckets/{bucket}/lock",
				cloudflare_api_ext::API_BASE,
				account.id()
			))
			.with_auth_bearer(&access.token()?),
			&format!("lifting the lock rules of r2://{bucket}"),
		)
		.await
		.map_err(|err| Self::lock_refusal(bucket, err))?;
		Ok(())
	}

	/// A refused lift named for what it is: a lock is bucket configuration,
	/// held by an elevated teardown alone. Any other failure is as it was.
	fn lock_refusal(bucket: &str, err: BevyError) -> BevyError {
		match err.downcast_ref::<cloudflare_api_ext::CloudflareApiError>() {
			Some(refused) if refused.refused_credential() => bevyhow!(
				"the teardown lifts the lock rules of r2://{bucket} before \
				 emptying it, and this token was refused ({}): a lock is \
				 bucket configuration the deploy token only reads, so run \
				 the teardown elevated, `<stack>/destroy --elevated`",
				refused.status
			),
			_ => err,
		}
	}
}

/// Delete the container application Cloudflare created for `worker_name`. Lists
/// the apps as json, finds the one named `<worker>-<class>` (the only stable
/// handle, since `wrangler containers delete` takes the generated id, not the
/// name), and deletes it by id. A worker with no container is a no-op.
async fn delete_container_app(access: &CloudflareAccess, worker_name: &str) {
	let app_name = container_app_name(worker_name);
	let Ok(json) = access
		.wrangler()
		.with_args(["containers", "list", "--json"])
		.run_async_stdout()
		.await
	else {
		return;
	};
	// `[{ id, name, ... }]`; match our app by name and delete by id. Explicit
	// loop rather than iterator closures: closures borrowing from `&Value` trip
	// a higher-ranked-lifetime inference bug once this future is boxed by `#[action]`.
	let mut id = None;
	if let Ok(Value::List(apps)) = Value::parse_json(&json) {
		for app in &apps {
			if app["name"].as_str().ok() == Some(app_name.as_str()) {
				id = app["id"].as_str().ok().map(str::to_string);
				break;
			}
		}
	}
	if let Some(id) = id {
		info!("deleting container app `{app_name}` ({id})");
		access
			.wrangler()
			.with_args(["containers", "delete", &id])
			.run_async()
			.await
			.ok();
	}
}

/// Delete every managed-registry image pushed for `worker_name`. Lists the repos
/// as json (`[{ name, tags }]`), then deletes each `<repo>:<tag>` whose repo is
/// the container app's. An empty registry is a no-op.
async fn delete_container_images(access: &CloudflareAccess, worker_name: &str) {
	let repo = container_app_name(worker_name);
	let Ok(json) = access
		.wrangler()
		.with_args(["containers", "images", "list", "--json"])
		.run_async_stdout()
		.await
	else {
		return;
	};
	let Ok(Value::List(repos)) = Value::parse_json(&json) else {
		return;
	};
	// Explicit loops over the json (see `delete_container_app`): iterator closures
	// borrowing from `&Value` break HRTB inference inside the boxed `#[action]` future.
	for entry in &repos {
		if entry["name"].as_str().ok() != Some(repo.as_str()) {
			continue;
		}
		let Some(tags) = entry["tags"].as_list().ok() else {
			continue;
		};
		for tag in tags {
			let Ok(tag) = tag.as_str() else {
				continue;
			};
			let image = format!("{repo}:{tag}");
			info!("deleting container image `{image}`");
			access
				.wrangler()
				.with_args(["containers", "images", "delete", &image])
				.run_async()
				.await
				.ok();
		}
	}
}

/// Empty `bucket` completely — delete *every* object regardless of prefix — through
/// the R2 S3-compatible endpoint of `account`. `wrangler r2 object` cannot list
/// objects, so it cannot find keys synced under a prefix (eg the `assets/*`
/// mount); [`S3Store::clear`] lists and deletes them all, which `wrangler r2
/// bucket delete` then requires (it refuses a non-empty bucket). The S3 pair is
/// derived from the api token the teardown already runs with; with no token the
/// empty is skipped with a warning so a no-creds teardown still deletes the
/// worker.
async fn empty_bucket(
	access: &CloudflareAccess,
	account: &CloudflareAccount,
	bucket: &str,
) -> Result {
	if access.token().is_err() {
		warn!(
			"CLOUDFLARE_API_TOKEN unset, so no R2 pair could be derived; \
			 skipping the R2 empty (bucket delete fails if non-empty)"
		);
		return Ok(());
	}
	let (access_key, secret_key) = access.r2_credentials(account.id()).await?;
	info!("emptying all objects from r2://{bucket}");
	// an already-deleted bucket has nothing to empty, so a repeat teardown is
	// idempotent (mirrors `CloudflareBucketEnsure`'s "already exists")
	let removed = S3Store::r2(account.id(), bucket)
		.with_credentials(AwsCredentials::new(access_key, secret_key))
		.clear()
		.await?;
	info!("removed {removed} object(s) from r2://{bucket}");
	Ok(())
}

#[cfg(test)]
mod test {
	use super::*;
	use beet_router::prelude::*;

	impl WorkerProject {
		/// The project of `block` alone, with no vars, objects or triggers.
		fn test(block: CloudflareWorkerBlock) -> Self {
			Self {
				name: block.label().clone(),
				bucket: "package".into(),
				bound: default(),
				domains: default(),
				block,
				vars: default(),
				objects: default(),
				crons: default(),
				secrets: default(),
				files: default(),
			}
		}

		fn test_json(&self) -> String { self.to_json("index.js").unwrap() }
	}

	/// The `wrangler.jsonc`, or the refusal, of a `stage` stack whose
	/// package bucket `block` binds, serving `served` where given, with
	/// `extra` declared beside them by their entities, resolved by an action
	/// beneath the stack as a deploy step is.
	async fn worker_json(
		stage: StageName,
		block: CloudflareWorkerBlock,
		served: Option<ServedRelease>,
		extra: impl FnOnce(&mut World, Entity, Entity),
	) -> String {
		probe_worker(stage, block, served, extra, async |cx| {
			let json = match WorkerProject::resolve(&cx).await {
				Ok(project) => project.to_json("index.js")?,
				Err(err) => err.to_string(),
			};
			Response::ok_text(json).xok()
		})
		.await
	}

	/// The answer of `probe`, run as an action of a stack at `stage`
	/// declaring `block` over its package bucket, `served` the release the
	/// bucket serves and `extra` given the world, the stack and the Worker.
	async fn probe_worker<Func, Fut>(
		stage: StageName,
		block: CloudflareWorkerBlock,
		served: Option<ServedRelease>,
		extra: impl FnOnce(&mut World, Entity, Entity),
		probe: Func,
	) -> String
	where
		Func: 'static
			+ Send
			+ Sync
			+ Clone
			+ FnOnce(ActionContext<Request>) -> Fut,
		Fut: 'static + MaybeSend + Future<Output = Result<Response>>,
	{
		let mut world = (AsyncPlugin, InfraPlugin).into_world();
		world.init_resource::<RuntimeConfig>();
		let stack = world
			.spawn((
				Stack::new(stack_name!("beetmania")).with_stage(stage),
				CloudflareAccount::new("acct123"),
			))
			.id();
		let bucket = world
			.spawn((
				ChildOf(stack),
				R2BucketBlock::new("package").with_accept_data_loss(true),
				PackageStoreBlock,
				R2Binding("PACKAGE".into()),
			))
			.id();
		if let Some(served) = served {
			world.entity_mut(bucket).insert(served);
		}
		let worker = world
			.spawn((ChildOf(stack), block, R2BucketRef(bucket)))
			.id();
		extra(&mut world, stack, worker);
		let probe = world
			.spawn((
				ChildOf(stack),
				Action::<Request, Response>::new_async(probe),
			))
			.flush();
		world
			.entity_mut(probe)
			.exchange_str(Request::get("/"))
			.await
	}

	/// A [`ReleaseRoute`]'s answer is uploaded as a file at its path, and one
	/// that does not answer stops the deploy.
	#[beet_core::test]
	async fn uploads_a_release_route_as_a_file() {
		let resolve = async |response: fn() -> Response| {
			probe_worker(
				StageName::PROD,
				CloudflareWorkerBlock::new("site"),
				None,
				move |world, _, _| {
					world.spawn((
						PathPartial::new("oauth/client.json"),
						Action::<Request, Response>::new_pure(
							move |_: ActionContext<Request>| response().xok(),
						),
						ReleaseRoute,
					));
					world.spawn((
						PathPartial::new("live"),
						Action::<Request, Response>::new_pure(
							|_: ActionContext<Request>| {
								Response::ok_text("live").xok()
							},
						),
					));
				},
				async |cx| {
					match WorkerProject::resolve(&cx).await {
						Ok(project) => format!(
							"{:?} {}",
							project.files,
							project.to_json("index.js")?
						),
						Err(err) => err.to_string(),
					}
					.xmap(Response::ok_text)
					.xok()
				},
			)
			.await
		};
		resolve(|| Response::ok_text("{\"a\":1}"))
			.await
			.xpect_contains("oauth/client.json")
			.xpect_contains("\"directory\": \"files\"")
			.xnot()
			.xpect_contains("live");
		resolve(|| Response::from_status(StatusCode::NOT_FOUND))
			.await
			.xpect_contains("/oauth/client.json")
			.xpect_contains("404");
		WorkerProject::test(CloudflareWorkerBlock::new("site"))
			.test_json()
			.xnot()
			.xpect_contains("assets");
	}

	/// Workers Cache is on and keyed per version, so a publish starts cold.
	#[beet_core::test]
	fn enables_the_cache_per_version() {
		WorkerProject::test(CloudflareWorkerBlock::new("site"))
			.test_json()
			.as_str()
			.xpect_contains("\"cache\": {\n    \"enabled\": true\n  }")
			.xnot()
			.xpect_contains("cross_version_cache");
	}

	/// The optimizer runs with the step's own flags, the features rustc
	/// emits among them.
	///
	/// REGRESSION: a second `with_args` replaced the flags, so `wasm-opt`
	/// refused the module's exception handling tags and no Worker built.
	#[beet_core::test]
	fn optimizes_with_every_flag() {
		let dir = AbsPath::new_workspace_rel("target/worker").unwrap();
		WorkerArtifacts::optimize(
			&dir.join("wasm-opt"),
			&dir.join("index_bg.wasm"),
			&dir.join("index_bg.opt.wasm"),
		)
		.to_string()
		.xpect_contains(" -Oz --all-features --strip-debug --strip-producers ")
		.xpect_ends_with(format!(
			"index_bg.wasm -o {}",
			dir.join("index_bg.opt.wasm")
		));
	}

	/// An upload over the block's budget is refused naming its size and the
	/// budget, the glue counted with the wasm; one at the budget passes.
	#[beet_core::test]
	fn refuses_an_upload_over_its_budget() {
		let block = CloudflareWorkerBlock::new("site").with_size_budget_mib(2);
		let mib = 1024 * 1024;
		WorkerArtifacts {
			js_size: mib,
			wasm_size: mib,
		}
		.check_budget(&block)
		.unwrap();
		WorkerArtifacts {
			js_size: mib,
			wasm_size: mib + 1,
		}
		.check_budget(&block)
		.unwrap_err()
		.to_string()
		.xpect_contains("the worker `site` is")
		.xpect_contains("over its 2 MiB budget");
	}

	/// Each record the stage publishes lands as a wrangler custom domain, so
	/// wrangler creates its record and certificate, and a record naming
	/// another stage lands nowhere. Without one the key is absent entirely:
	/// an empty `routes` array means "serve nowhere" and takes the
	/// `workers.dev` host down with it.
	#[beet_core::test]
	async fn records_render_as_custom_domains() {
		let json = async |stage| {
			worker_json(
				stage,
				CloudflareWorkerBlock::new("site"),
				None,
				|world, _, worker| {
					world.spawn((ChildOf(worker), DnsRecord {
						authority: "beetmania.org".into(),
						stage: Some(StageName::PROD),
						..default()
					}));
					world.spawn((ChildOf(worker), DnsRecord {
						authority: "dev.beetmania.org".into(),
						stage: Some(StageName::DEV),
						..default()
					}));
				},
			)
			.await
		};
		json(StageName::PROD)
			.await
			.xpect_contains("\"pattern\": \"beetmania.org\"")
			.xpect_contains("\"custom_domain\": true")
			.xnot()
			.xpect_contains("dev.beetmania.org");
		json(StageName::DEV)
			.await
			.xpect_contains("\"pattern\": \"dev.beetmania.org\"");
		json(StageName::parse("staging").unwrap())
			.await
			.xnot()
			.xpect_contains("routes");
	}

	/// A teardown names the Worker, every bucket it binds (the package bucket
	/// first, the locked archive marked so its rules are lifted ahead of its
	/// empty) and the custom domains its stage publishes, off the
	/// declarations alone, with no release served, so it reaches what a
	/// failed deploy left.
	#[beet_core::test]
	async fn a_teardown_names_what_it_removes() {
		probe_worker(
			StageName::PROD,
			CloudflareWorkerBlock::new("site"),
			None,
			|world, stack, worker| {
				world.spawn((
					ChildOf(stack),
					R2BucketBlock::new("cold-archive").with_retain_days(30),
					R2Binding("ARCHIVE".into()),
				));
				// a bucket the Worker binds by no name is not its to empty
				world.spawn((
					ChildOf(stack),
					R2BucketBlock::new("unbound").with_accept_data_loss(true),
				));
				for (authority, stage) in [
					("beetmania.org", StageName::PROD),
					("dev.beetmania.org", StageName::DEV),
				] {
					world.spawn((ChildOf(worker), DnsRecord {
						authority: authority.into(),
						stage: Some(stage),
						..default()
					}));
				}
			},
			async |cx| {
				let names = WorkerProject::names(&cx).await?;
				Response::ok_text(format!(
					"{} {:?} {:?}",
					names.worker,
					names
						.buckets
						.iter()
						.map(|torn| format!(
							"{} locked={}",
							torn.name, torn.locked
						))
						.collect::<Vec<_>>(),
					names.domains
				))
				.xok()
			},
		)
		.await
		.xpect_eq(
			"beetmania--prod--site [\"beetmania--prod--package locked=false\", \
			 \"beetmania--prod--cold-archive locked=true\"] [\"beetmania.org\"]",
		);
	}

	/// Beneath a `WranglerDev` the Worker claims no host, since `wrangler
	/// dev` would rewrite each request onto it, and reads each secret from
	/// the launch, its runtime key minted there when unset, so a local
	/// Worker reaches no stack store.
	#[beet_core::test]
	async fn a_local_worker_reads_the_launch() {
		// apart from any other test's key
		const KEY_ENV: &str = "BEET_TEST_LOCAL_WORKER_KEY";
		let served = ServedRelease::test_at(
			StoreUri::parse("s3://beetmania--dev--package").unwrap(),
		)
		.await;
		probe_worker(
			StageName::DEV,
			CloudflareWorkerBlock::new("site"),
			Some(served),
			|world, stack, worker| {
				world.entity_mut(stack).insert(WranglerDev);
				let key = world
					.spawn((
						ChildOf(stack),
						RuntimeKey::default().with_env(KEY_ENV),
					))
					.id();
				world.entity_mut(worker).insert(ReadsSecrets(vec![key]));
				world.spawn((ChildOf(worker), DnsRecord {
					authority: "dev.beetmania.org".into(),
					stage: Some(StageName::DEV),
					..default()
				}));
			},
			async |cx| {
				let project = WorkerProject::resolve(&cx).await?;
				Response::ok_text(format!(
					"{:?} {}",
					project.secrets().names().collect::<Vec<_>>(),
					project.to_json("index.js")?
				))
				.xok()
			},
		)
		.await
		.xpect_contains(&format!("[\"{KEY_ENV}\"]"))
		.xnot()
		.xpect_contains("routes");
		env_ext::var(KEY_ENV).is_ok().xpect_true();
	}

	/// A lift the token is refused names the bucket and the elevated
	/// teardown, since a lock is configuration the deploy token only reads;
	/// any other failure passes through as it was.
	#[beet_core::test]
	fn a_refused_lift_names_the_elevated_teardown() {
		let failure = |status: u16| -> BevyError {
			cloudflare_api_ext::CloudflareApiError {
				what: "lifting".into(),
				status: StatusCode::new(status),
				body: default(),
			}
			.into()
		};
		CloudflareDestroy::lock_refusal(
			"beetmania--dev--cold-archive",
			failure(403),
		)
		.to_string()
		.xpect_contains("r2://beetmania--dev--cold-archive")
		.xpect_contains("`<stack>/destroy --elevated`");
		CloudflareDestroy::lock_refusal(
			"beetmania--dev--cold-archive",
			failure(500),
		)
		.to_string()
		.xnot()
		.xpect_contains("--elevated");
	}

	/// The package bucket is bound under its binding by its composed name,
	/// and the `vars` carry the release read through that binding rather than
	/// the S3 api the bucket's own uri names, pinned to its cid, so the Worker
	/// boots the release from the same binding wrangler bound.
	#[beet_core::test]
	async fn binds_the_bucket_and_bakes_the_release() {
		let served = ServedRelease::test_at(
			StoreUri::parse(
				"s3://beetmania--prod--package?endpoint=https://acct123.r2.cloudflarestorage.com&region=auto&profile=package",
			)
			.unwrap(),
		)
		.await;
		let cid = served.record().cid.clone();
		worker_json(
			StageName::PROD,
			CloudflareWorkerBlock::new("site"),
			Some(served),
			|world, _, worker| {
				let bucket = world.get::<R2BucketRef>(worker).unwrap().0;
				world.entity_mut(bucket).insert(R2Binding("SITE".into()));
			},
		)
		.await
		.xpect_contains("\"name\": \"beetmania--prod--site\"")
		.xpect_contains("\"binding\": \"SITE\"")
		.xpect_contains("\"bucket_name\": \"beetmania--prod--package\"")
		.xpect_contains(
			"\"BEET_PACKAGE\": \"at://did:web:localhost/todos@1.0.0?pds=r2://SITE\"",
		)
		.xpect_contains(&format!("\"BEET_PACKAGE_CID\": \"{cid}\""));
	}

	/// A bucket of the stack spread with an `R2Binding` is bound beside the
	/// package bucket under that name, by its composed name; a binding named
	/// twice is refused, the package bucket's included.
	#[beet_core::test]
	async fn binds_each_named_bucket() {
		let json = async |binding: &'static str| {
			worker_json(
				StageName::PROD,
				CloudflareWorkerBlock::new("site"),
				None,
				move |world, stack, _| {
					world.spawn((
						ChildOf(stack),
						R2BucketBlock::new("archive").with_retain_days(30),
						R2Binding(binding.into()),
					));
				},
			)
			.await
		};
		json("ARCHIVE")
			.await
			.xpect_contains("\"binding\": \"PACKAGE\"")
			.xpect_contains("\"binding\": \"ARCHIVE\"")
			.xpect_contains("\"bucket_name\": \"beetmania--prod--archive\"");
		json("PACKAGE")
			.await
			.xpect_contains("binds `PACKAGE` twice");
	}

	/// A package bucket naming no binding is refused, naming the spread that
	/// binds it: the Worker would have no way to its release.
	#[beet_core::test]
	async fn refuses_a_package_bucket_bound_by_no_name() {
		worker_json(
			StageName::PROD,
			CloudflareWorkerBlock::new("site"),
			None,
			|world, _, worker| {
				let bucket = world.get::<R2BucketRef>(worker).unwrap().0;
				world.entity_mut(bucket).remove::<R2Binding>();
			},
		)
		.await
		.xpect_contains("names no binding to boot its release through");
	}

	/// Each stage deploys its own Worker over its own bucket, told the stage
	/// it runs at and that its services are remote, so dev and prod name
	/// nothing in common.
	#[beet_core::test]
	async fn each_stage_deploys_its_own_worker() {
		let json = async |stage| {
			worker_json(
				stage,
				CloudflareWorkerBlock::new("site"),
				None,
				|_, _, _| {},
			)
			.await
		};
		let dev = json(StageName::DEV).await;
		let prod = json(StageName::PROD).await;
		dev.as_str()
			.xpect_contains("\"name\": \"beetmania--dev--site\"")
			.xpect_contains("\"bucket_name\": \"beetmania--dev--package\"")
			.xpect_contains("\"BEET_SERVICE_ACCESS\": \"remote\"")
			.xnot()
			.xpect_contains("prod");
		prod.as_str()
			.xpect_contains("\"name\": \"beetmania--prod--site\"")
			.xpect_contains("\"bucket_name\": \"beetmania--prod--package\"")
			.xpect_contains("\"BEET_STAGE\": \"prod\"")
			.xpect_contains("\"BEET_SERVICE_ACCESS\": \"remote\"")
			.xnot()
			.xpect_contains("dev");
	}

	/// Each table object namespace is bound to the one class, made a SQLite
	/// class by the migration; a Worker with none renders neither.
	#[beet_core::test]
	fn binds_table_objects() {
		let block = CloudflareWorkerBlock::new("hello");
		WorkerProject::test(block.clone())
			.test_json()
			.as_str()
			.xnot()
			.xpect_contains("durable_objects");
		WorkerProject {
			objects: vec!["TABLES".into()],
			..WorkerProject::test(block)
		}
		.test_json()
		.as_str()
		.xpect_contains("\"name\": \"TABLES\"")
		.xpect_contains("\"class_name\": \"BeetTableObject\"")
		.xpect_contains(
			"\"new_sqlite_classes\": [\n        \"BeetTableObject\"",
		);
	}

	/// The `wrangler.jsonc`, or the refusal, of a stack whose Worker a
	/// schedule `schedule` invokes.
	async fn scheduled_worker(schedule: &str) -> String {
		worker_json(
			StageName::PROD,
			CloudflareWorkerBlock::new("site"),
			None,
			|world, stack, worker| {
				world.spawn((
					ChildOf(stack),
					ScheduledJobBlock::new("rollup-daily")
						.with_schedule(schedule)
						.with_path("rollup"),
					ComputeRef(worker),
				));
			},
		)
		.await
	}

	/// A schedule invoking the Worker renders its cron trigger and the
	/// table the handler looks it up in; one a Worker cannot express fails
	/// the deploy naming it.
	#[beet_core::test]
	async fn renders_cron_triggers() {
		scheduled_worker("0 3 * * *")
			.await
			.xpect_contains("\"crons\": [\n      \"0 3 * * *\"")
			.xpect_contains(CronInvokes::VAR)
			.xpect_contains("beet.scheduled_invoke.v1");
		scheduled_worker("rate(1 day)")
			.await
			.xpect_contains("rollup-daily")
			.xpect_contains("cannot express");
	}

	/// The runtime key a Worker reads goes up as a secret binding under its
	/// env name, in a private file the deploy hands wrangler and removes
	/// after, and is in no rendered config; a ring the store lacks fails the
	/// deploy naming the step that mints it.
	#[beet_core::test]
	async fn binds_its_secrets_privately() {
		use crate::types::test_support::*;
		let render = async |stored: bool| -> String {
			let mut world = infra_world();
			let root = stack_root(
				&mut world,
				(
					DocumentSecrets::new(fwd_path!("secrets.toml")),
					CloudflareAccount::new("acct123"),
				),
			);
			let key = world.spawn((ChildOf(root), RuntimeKey::default())).id();
			let bucket = world
				.spawn((
					ChildOf(root),
					R2BucketBlock::new("package").with_accept_data_loss(true),
					PackageStoreBlock,
					R2Binding("PACKAGE".into()),
				))
				.id();
			world.spawn((
				ChildOf(root),
				CloudflareWorkerBlock::new("site"),
				R2BucketRef(bucket),
				ReadsSecrets(vec![key]),
			));
			world.flush();
			if stored {
				world
					.with_state::<StackQuery, _>(|stacks| {
						stacks.secret_store(root)
					})
					.unwrap()
					.create(
						&SecretRef::new(RuntimeKey::LABEL),
						"ring-value",
						None,
						SecretRoll::Remint,
					)
					.await
					.unwrap();
			}
			let probe = world
				.spawn((
					ChildOf(root),
					Action::<Request, Response>::new_async(
						async |cx: ActionContext<Request>| {
							let project = match WorkerProject::resolve(&cx)
								.await
							{
								Ok(project) => project,
								Err(err) => {
									return Response::ok_text(err.to_string())
										.xok();
								}
							};
							let dir = TempDir::new()?;
							let file = project
								.secrets()
								.write_deploy(dir.path())?
								.unwrap();
							let path = dir.path().join(file.name());
							let private = fs_ext::is_private(&path)?;
							let uploaded = fs_ext::read_to_string(&path)?;
							drop(file);
							Response::ok_text(format!(
								"{}\n---\n{uploaded}\n---\nprivate {private}, removed {}",
								project.to_json("index.js")?,
								!fs_ext::exists(&path)?
							))
							.xok()
						},
					),
				))
				.flush();
			world
				.entity_mut(probe)
				.exchange_str(Request::get("/"))
				.await
		};
		let out = render(true).await;
		let (config, rest) = out.split_once("\n---\n").unwrap();
		config.xnot().xpect_contains("ring-value");
		rest.xpect_contains("\"BEET_RUNTIME_KEY\": \"ring-value\"")
			.xpect_contains("private true, removed true");
		render(false)
			.await
			.xpect_contains("runtime-key")
			.xpect_contains("<EnsureRuntimeKey/>");
	}

	/// A Worker deploy declared before an apply of its sequence is refused at
	/// render; after it, it renders.
	#[beet_core::test]
	fn the_apply_precedes_the_worker_deploy() {
		let render = |apply_first: bool| {
			let (scope, _dir) =
				RenderScope::test_render_zoned("example.org", move |parent| {
					let mut sequence = parent.spawn(ExchangeSequence);
					match apply_first {
						true => sequence.with_children(|steps| {
							steps.spawn(TofuApply::default());
							steps.spawn(CloudflareWorkerDeployAction);
						}),
						false => sequence.with_children(|steps| {
							steps.spawn(CloudflareWorkerDeployAction);
							steps.spawn(TofuApply::default());
						}),
					};
				});
			scope.finish().map(|_| ())
		};
		render(true).unwrap();
		render(false)
			.unwrap_err()
			.to_string()
			.xpect_contains("runs before a `<TofuApply/>`");
	}

	#[beet_core::test]
	fn fmt_bytes_scales_units() {
		fmt_bytes(512).as_str().xpect_eq("512.0 B");
		fmt_bytes(1024).as_str().xpect_eq("1.0 KB");
		fmt_bytes(1536).as_str().xpect_eq("1.5 KB");
		fmt_bytes(17_500_000).as_str().xpect_eq("16.7 MB");
	}
}
