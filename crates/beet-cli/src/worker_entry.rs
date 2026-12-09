//! The Cloudflare Worker entry: a wasm `#[event(fetch)]` that serves a
//! package release from an R2 bucket through the beet render router.
//!
//! The Worker boots exactly as the native binary does: its process config is
//! [`BootstrapConfig::get`], read off the environment, which is the Worker's
//! `vars` seeded into the agnostic env on each `fetch` ([`seed_env`]). The
//! deploy bakes the release its stack serves into them, read through the
//! bucket's binding and pinned to its cid (`BEET_PACKAGE=at://..?pds=r2://<binding>`
//! and `BEET_PACKAGE_CID`), so the package store is a declaration on the
//! deploy side and a uri on this side, with no binding name in between. The
//! per-isolate world is a [`FetchWorld`], the one a browser's service worker
//! builds too, over this binary's [`CliApp`], built once: a new release is a
//! new deploy of the vars, so nothing an isolate serves moves under it. What
//! remains here is genuinely platform-specific, the env seed and the worker
//! request/response conversion.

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
/// and a site's own actions read theirs through the same surface. A secret
/// binding is a string too and is copied, as a local launch holds its secrets
/// in its environment; a binding of another kind (a bucket, a namespace) is
/// an object and is skipped.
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

/// Convert the request, route it through the (lazily built) entry world, and
/// convert the response back.
async fn handle(req: WorkerRequest) -> Result<WorkerResponse> {
	let request = WorkerEnv::to_request(req).await?;
	let config = BootstrapConfig::get();

	// one request at a time has the world, so a burst builds it once
	let _turn = turn().await;
	let mut fetch_world = match FetchWorld::take() {
		Some(built) => built,
		None => {
			let resolved = entry_build::resolve_entry(
				config.package.as_ref(),
				config.store_fork.as_ref(),
				config.entry.as_deref(),
			)
			.await?
			.pinned(config.package_cid.as_ref())?;
			FetchWorld::build(CliApp::new(FetchRuntimePlugin), resolved).await?
		}
	};
	let response = fetch_world.exchange(request).await;
	fetch_world.put();
	WorkerEnv::to_worker_response(response).await
}

/// This isolate's turn with the world, polled on this request's own timer.
/// The runtime cancels as hung a request whose context has nothing pending,
/// which a request parked on the lock while another awaits a bucket or an
/// object would be: the release wakes it from the other request's context.
async fn turn() -> FetchTurn {
	loop {
		if let Some(guard) = FetchWorld::try_lock() {
			return guard;
		}
		time_ext::sleep_millis(1).await;
	}
}
