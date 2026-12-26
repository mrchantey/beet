//! The Cloudflare Worker entry: a wasm `#[event(fetch)]` that serves a
//! package release from an R2 bucket through the beet render router, the
//! `scheduled` handler its cron triggers dispatch their jobs through, and the
//! handler its Durable Objects run their partition actions with.
//!
//! The Worker boots exactly as the native binary does: its process config is
//! [`BootstrapConfig::get`], read off the environment, which is the Worker's
//! `vars` seeded into the agnostic env on each `fetch` ([`seed_env`]). The
//! deploy bakes the release its stack serves into them, read through the
//! bucket's binding and pinned to its cid (`BEET_PACKAGE=at://..?pds=r2://<binding>`
//! and `BEET_PACKAGE_CID`), so the package store is a declaration on the
//! deploy side and a uri on this side, with no binding name in between. The
//! per-isolate world is a [`FetchWorld`], the one a browser's service worker
//! builds too, over this binary's [`CliApp`], built once, and again only where
//! one is held long by a request waiting on another service ([`WORLDS`]): a new release is a
//! new deploy of the vars, so nothing an isolate serves moves under it. What
//! remains here is genuinely platform-specific, the env seed and the worker
//! request/response conversion.
//!
//! An object's partition actions run in a second world of the same entry
//! and release, a [`DurableObjectWorld`] in a slot of its own, built on the
//! isolate's first action and never by a request only the wire answers.
//! Apart from the Worker's world, so a Worker awaiting its own object in one
//! isolate never waits on itself.

use crate::prelude::*;
use beet::exports::SendWrapper;
use beet::prelude::*;
use worker::Context;
use worker::Env;
use worker::Request as WorkerRequest;
use worker::Response as WorkerResponse;
use worker::event;
use worker::js_sys;
use worker::wasm_bindgen::JsCast;
use worker::wasm_bindgen::JsValue;

/// The most worlds an isolate stands for a role. A request may wait on a
/// service that asks this Worker something before it answers, ie a PDS reading
/// the client document of the runtime asking it for consent, so one alone would
/// wait on itself; an isolate's 128 MB holds no more of a large package.
const WORLDS: usize = 3;

/// The Worker's worlds.
static WORKER_WORLD: FetchSlot = FetchSlot::new().with_worlds(WORLDS);

/// The worlds its objects run their partition actions in.
static OBJECT_WORLD: FetchSlot = FetchSlot::new().with_worlds(WORLDS);

/// Register the objects' handler as the isolate starts, ahead of any
/// object's first request, which may reach an isolate before the Worker's.
#[event(start)]
fn start() {
	console_error_panic_hook::set_once();
	if let Err(err) =
		DurableObjectStore::set_object_handler(PartitionHandler::new(
			|request| SendWrapper::new(object_action(request)),
		)) {
		// no world is built yet, so no subscriber carries an `error!`
		worker::console_error!("{err}");
	}
}

/// The Worker `fetch` handler: route an incoming request through the site world.
#[event(fetch)]
async fn fetch(
	req: WorkerRequest,
	env: Env,
	ctx: Context,
) -> worker::Result<WorkerResponse> {
	// the Worker's config is its `vars`: seed them before the first
	// `BootstrapConfig::get()` memoizes, then stash the env so any binding (an
	// `R2WorkersStore`'s bucket, a `DurableObjectStore`'s namespace) resolves
	// for the duration of this invocation.
	seed_env(&env);
	WorkerEnv::set(env);
	WorkerEnv::set_context(&ctx);

	// convert, route, convert back; map any beet error to a 500. `error!` reaches
	// `wrangler tail`: the site's `LogPlugin` installs a JS-console tracing
	// subscriber on wasm (see `PrettyTracing`), so the whole stack's diagnostics
	// surface, not just this entry.
	match handle(req, &ctx).await {
		Ok(response) => Ok(response),
		Err(err) => {
			error!("worker fetch failed: {err}");
			WorkerResponse::error("Internal Server Error", 500)
		}
	}
}

/// The Worker `scheduled` handler: dispatch every [`ScheduledInvoke`] the
/// deploy's [`CronInvokes`] names for the trigger that fired through the
/// Worker's world, exactly as the Lambda adapter dispatches its payload, a
/// failed invoke failing the invocation. An invoke runs one of the entry's
/// commands ([`FetchWorld::exchange_command`]), which no fetch reaches, as
/// a function runs the command it launches on.
// written out rather than `#[event(scheduled)]`, whose export resolves every
// invocation as a success whatever the handler did
#[wasm_bindgen::prelude::wasm_bindgen]
pub async fn scheduled(
	event: worker::worker_sys::ScheduledEvent,
	env: Env,
	_ctx: worker::worker_sys::ScheduleContext,
) -> core::result::Result<JsValue, JsValue> {
	seed_env(&env);
	WorkerEnv::set(env);
	let cron = worker::ScheduledEvent::from(event).cron();
	match dispatch_scheduled(&cron).await {
		Ok(()) => Ok(JsValue::UNDEFINED),
		Err(err) => {
			error!("the cron trigger `{cron}` failed: {err}");
			Err(JsValue::from_str(&err.to_string()))
		}
	}
}

/// Dispatch each invoke `cron` fires, in the order its schedules were
/// declared, stopping at the first to fail.
async fn dispatch_scheduled(cron: &str) -> Result {
	let invokes = CronInvokes::from_env()?;
	for invoke in invokes.fired_by(cron)?.iter().cloned() {
		let mut turn = turn(&WORKER_WORLD).await;
		let heartbeat = turn.heartbeat();
		let world = turn.get_or_build(build_worker_world).await?;
		let report = heartbeat
			.during(invoke.dispatch(async |request| {
				world.exchange_command(request).await
			}))
			.await?;
		heartbeat.during(world.settle()).await;
		info!("⏱ {report}");
	}
	Ok(())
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
async fn handle(req: WorkerRequest, ctx: &Context) -> Result<WorkerResponse> {
	let request = WorkerEnv::to_request(req).await?;
	// one request at a time has a world, so a burst builds it once
	let mut turn = turn(&WORKER_WORLD).await;
	let heartbeat = turn.heartbeat();
	let world = turn.get_or_build(build_worker_world).await?;
	let response = heartbeat.during(world.exchange(request)).await;
	// the turn spans the settle: the work this request left in flight runs
	// after the response, in this request's context and before the next
	// request's exchange, never on another's or lost with the isolate
	ctx.wait_until(turn.settle());
	// a response declaring no cache policy is stored by nothing, Workers
	// Cache holding an undeclared one for hours
	WorkerEnv::to_worker_response(CacheHeaders::or_no_store(response)).await
}

/// Answer an object's partition action through the objects' world, the
/// object having set the env it was constructed with.
async fn object_action(request: Request) -> Result<Response> {
	// an object may be this isolate's first invocation
	WorkerEnv::with(|env| {
		seed_env(env);
		Ok(())
	})?;
	let mut turn = turn(&OBJECT_WORLD).await;
	let heartbeat = turn.heartbeat();
	let fetch_world = turn
		.get_or_build(async || {
			build(CliApp::new((FetchRuntimePlugin, DurableObjectWorld))).await
		})
		.await?;
	heartbeat
		.during(DurableObjectWorld::call(fetch_world.world_mut(), request))
		.await
}

/// The Worker's world, over this binary's [`CliApp`].
async fn build_worker_world() -> Result<FetchWorld> {
	build(CliApp::new(FetchRuntimePlugin)).await
}

/// Build `app` over the release the launch names, pinned to its cid.
async fn build(app: App) -> Result<FetchWorld> {
	let config = BootstrapConfig::get();
	let resolved = entry_build::resolve_entry(
		config.package.as_ref(),
		config.replica.as_ref(),
		config.entry.as_deref(),
	)
	.await?
	.pinned(config.package_cid.as_ref())?;
	FetchWorld::build(app, resolved).await
}

/// A turn with `slot`'s world, polled on this request's own timer, in
/// arrival order. The runtime cancels as hung a request whose context has
/// nothing pending, which a request parked on the lock while another awaits
/// a bucket or an object would be, and abandons a cancelled request's
/// future undropped, so each turn beats while it works ([`Heartbeat`]) and
/// one gone silent is taken over rather than held forever.
async fn turn(slot: &FetchSlot) -> FetchTurn<'_> {
	slot.polled(Duration::from_millis(1)).await
}
