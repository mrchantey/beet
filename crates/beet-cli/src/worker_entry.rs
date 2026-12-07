//! The Cloudflare Worker entry: a wasm `#[event(fetch)]` that serves the no-code
//! BSX entry from an R2 bucket through the beet render router.
//!
//! The Worker boots exactly as the native binary does: its process config is
//! [`BootstrapConfig::get`], read off the environment, which is the Worker's
//! `vars` seeded into the agnostic env on each `fetch` ([`seed_env`]). The
//! deploy bakes `BEET_PACKAGE=r2://<binding>` in there
//! (`PackageStoreQuery::source_bootstrap` on the `CloudflareWorkerBlock`), so the package
//! store is a declaration on the deploy side and a uri on this side, with no
//! binding name in between. The per-isolate world is a [`FetchWorld`], the
//! one a browser's service worker builds too, over this binary's [`CliApp`]:
//! what remains here is genuinely platform-specific, the env seed, the worker
//! request/response conversion, and rebuilding when the bucket's entry
//! version moves.

use crate::prelude::*;
use beet::prelude::*;
use worker::Context;
use worker::Env;
use worker::Request as WorkerRequest;
use worker::Response as WorkerResponse;
use worker::event;
use worker::js_sys;
use worker::wasm_bindgen::JsCast;

/// The Worker `fetch` handler: route an incoming request through the site world.
#[event(fetch)]
async fn fetch(
	req: WorkerRequest,
	env: Env,
	_ctx: Context,
) -> worker::Result<WorkerResponse> {
	console_error_panic_hook::set_once();

	// the Worker's config is its `vars`: seed them before the first
	// `BootstrapConfig::get()` memoizes, then stash the env so any binding (an
	// `R2WorkersStore`'s bucket, a `DurableObjectStore`'s namespace) resolves
	// for the duration of this invocation.
	seed_env(&env);
	WorkerEnv::set(env);

	// convert, route, convert back; map any beet error to a 500. `error!` reaches
	// `wrangler tail`: the site's `LogPlugin` installs a JS-console tracing
	// subscriber on wasm (see `PrettyTracing`), so the whole stack's diagnostics
	// surface, not just this entry.
	match handle(req).await {
		Ok(response) => Ok(response),
		Err(err) => {
			error!("worker fetch failed: {err}");
			WorkerResponse::error("Internal Server Error", 500)
		}
	}
}

/// Copy every string-valued var off the Worker's [`Env`] into the agnostic
/// environment, so `env_ext::var("BEET_PACKAGE")` answers in a Worker exactly as
/// it does natively. Every var, not only `BEET_*`: the env is the process's,
/// and a site's own actions read theirs through the same surface. A binding
/// (a bucket, a namespace) is an object and is skipped.
fn seed_env(env: &Env) {
	let keys = js_sys::Object::keys(env.unchecked_ref::<js_sys::Object>());
	for key in (0..keys.length()).filter_map(|i| keys.get(i).as_string()) {
		if let Some(value) = js_sys::Reflect::get(env, &key.as_str().into())
			.ok()
			.and_then(|value| value.as_string())
		{
			// SAFETY: the Worker runtime is single-threaded, so nothing reads
			// the environment concurrently.
			unsafe { env_ext::set_var(&key, &value) }.ok();
		}
	}
}

/// Convert the request, route it through the (lazily built, version-checked)
/// entry world, and convert the response back.
async fn handle(req: WorkerRequest) -> Result<WorkerResponse> {
	let request = WorkerEnv::to_request(req).await?;
	let config = BootstrapConfig::get();

	// the store the deploy baked in, the one kind a Worker serves from: its
	// concrete provider heads the entry for the version check, its erased form
	// is what the entry resolves through.
	let package_uri = config.package.as_ref().ok_or_else(|| {
		bevyhow!(
			"no `BEET_PACKAGE` var: the deploy bakes `r2://<binding>` into the \
			 Worker's vars"
		)
	})?;
	let BlobStoreProvider::R2(store) =
		BlobStoreProvider::from_uri(package_uri)?
	else {
		bevybail!(
			"`BEET_PACKAGE={package_uri}` is not an `r2://<binding>` uri, the one \
			 store a Worker serves from"
		);
	};
	let entry_name = entry_build::self_rooted_entry_name(
		&BlobStore::new(store.clone()),
		config.entry.as_deref(),
	)
	.await?;

	// one request at a time has the world, so a burst builds it once
	let _turn = FetchWorld::lock().await;
	// rebuild if absent or the bucket's entry version changed (a re-synced
	// entry reflects on the next request)
	let version = head_version(&store, &entry_name).await;
	let mut fetch_world = match FetchWorld::take()
		.filter(|built| built.version() == version.as_ref())
	{
		Some(built) => built,
		None => {
			let resolved = entry_build::resolve_entry(
				Some(package_uri),
				config.store_fork.as_ref(),
				config.entry.as_deref(),
			)
			.await?;
			FetchWorld::build(CliApp::new(FetchRuntimePlugin), resolved)
				.await?
				.with_version(version)
		}
	};
	let response = fetch_world.exchange(request).await;
	fetch_world.put();
	WorkerEnv::to_worker_response(response).await
}

/// The [`BlobVersion`] of `path`, the rebuild marker. `None` when `path` is
/// not a valid store path, the head lookup fails or the object is absent, in
/// which case every request rebuilds (a safe, if slower, fallback).
async fn head_version(
	store: &R2WorkersStore,
	path: &str,
) -> Option<BlobVersion> {
	store
		.head_version(&FwdPath::new(path).ok()?)
		.await
		.ok()
		.flatten()
}
