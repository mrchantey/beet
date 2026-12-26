//! The service worker entry: the binary built for a browser's service worker
//! (`web_sw`) answers its origin's navigations from the same replica the tab
//! writes.
//!
//! Its script (`<ServiceWorker>`) routes each navigation and calls the
//! binary's exported `respond` ([`ServiceWorkerEntry::respond`]) for those
//! the world answers. The world is a
//! [`FetchWorld`] over this binary's [`CliApp`], built on the first call from
//! the launch the script set ([`BootstrapConfig::GLOBAL`]) and kept for the
//! worker's life, its package record read again on every call so it follows
//! the tab's writes.
use crate::prelude::*;
use beet::prelude::*;
use wasm_bindgen::JsValue;

/// The worker's world.
static WORLD: FetchSlot = FetchSlot::new();

/// The service worker's half of the `beet` binary, which the binary exports
/// as `respond`.
pub struct ServiceWorkerEntry;

impl ServiceWorkerEntry {
	/// Answer a navigation from the worker's world: its response, or
	/// `undefined` for one its router does not serve, which the script passes
	/// to the network. `warm` renders the page and answers nothing, filling
	/// this browser's stores so the page serves offline once the network has
	/// answered it.
	///
	/// A world that cannot be built or a page that fails answers the error
	/// page, so a navigation never hangs on the worker.
	pub async fn respond(request: web_sys::Request, warm: bool) -> JsValue {
		console_error_panic_hook::set_once();
		match Self::answer(request, warm).await {
			Ok(Some(response)) => response.into(),
			Ok(None) => JsValue::UNDEFINED,
			Err(err) => {
				error!("service worker: {err}");
				Response::from_status_body(
					StatusCode::SERVICE_UNAVAILABLE,
					format!("this page could not be served offline: {err}"),
					MediaType::Text,
				)
				.into_web_sys()
				.await
				.map(JsValue::from)
				.unwrap_or(JsValue::UNDEFINED)
			}
		}
	}

	/// The world's answer to `request`, `None` where it serves no such page
	/// or was only warming.
	async fn answer(
		request: web_sys::Request,
		warm: bool,
	) -> Result<Option<web_sys::Response>> {
		let request = Request::from_web_sys(&request).await?;
		// one navigation at a time has the world, so a burst builds it once
		let mut turn = WORLD.lock().await;
		if let Some(built) = turn.world() {
			// each account's records are its own, so the page is rendered in
			// those of whoever a tab signed in since
			#[cfg(feature = "atproto")]
			built.land_account(Self::account().await);
			built.follow().await;
		}
		let fetch_world = turn.get_or_build(Self::build).await?;
		let response = match fetch_world.serves(request.parts()) {
			true => Some(fetch_world.exchange(request).await),
			false => None,
		};
		drop(turn);
		match (response, warm) {
			(Some(response), false) => response.into_web_sys().await?.xsome(),
			_ => None,
		}
		.xok()
	}

	/// Who a tab signed in, a visitor where that cannot be read.
	#[cfg(feature = "atproto")]
	async fn account() -> UserAccount {
		UserSignIn::recognize().await.unwrap_or_else(|err| {
			warn!("the user's account was not read: {err}");
			UserAccount::default()
		})
	}

	/// The world the worker's launch names, built and settled.
	async fn build() -> Result<FetchWorld> {
		let config = BootstrapConfig::get();
		let resolved = entry_build::resolve_entry(
			config.package.as_ref(),
			config.replica.as_ref(),
			config.entry.as_deref(),
		)
		.await?;
		let mut app = CliApp::new(FetchRuntimePlugin);
		// the tab's home, so the page renders in what its user set everywhere
		if let Some(home) = HomeTableStore::device()? {
			app.world_mut().global_mut().insert(home);
		}
		#[cfg(feature = "atproto")]
		Self::account()
			.await
			.land(&mut app.world_mut().global_mut());
		FetchWorld::build(app, resolved).await
	}
}
