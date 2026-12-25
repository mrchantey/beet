//! The browser extension's entry: the binary built as an extension's background
//! (`web_extension`) runs the package the extension carries.
//!
//! Its script (`beet build-extension`) calls the binary's exported
//! `run_extension` ([`ExtensionEntry::run`]) as the browser starts it, and
//! `respond_extension` ([`ExtensionEntry::respond`]) for each page its panel
//! asks for. The world is the service worker's, a [`FetchWorld`] over this
//! binary's [`CliApp`], kept running rather than handed one request at a time,
//! so no event waits behind another. The browser stops it when idle and starts
//! it again on the next event, so what must last is kept in a store.
use crate::prelude::*;
use async_lock::OnceCell;
use beet::prelude::*;

/// The router of the world running, or why there is none.
static ROUTER: OnceCell<Result<AsyncEntity, String>> = OnceCell::new();

/// The extension's half of the `beet` binary, which the binary exports as
/// `run_extension` and `respond_extension`.
pub struct ExtensionEntry;

impl ExtensionEntry {
	/// Run the package at the uri `package` for as long as the browser keeps
	/// this script, sending to `hosts` and no other but those its user signs in
	/// through ([`OutboundHosts`]). A package that does not load is logged,
	/// nothing running.
	pub async fn run(package: &str, hosts: &[String]) {
		console_error_panic_hook::set_once();
		match Self::build(package, hosts).await {
			Ok(world) => {
				let (router, running) = world.into_running();
				ROUTER.set(Ok(router)).await.ok();
				running.await
			}
			Err(err) => {
				error!("extension: {err}");
				ROUTER.set(Err(err.to_string())).await.ok();
			}
		}
	}

	/// What the running world answers `request`, waiting for it to be built.
	///
	/// ## Errors
	/// Errors where the package did not load.
	pub async fn respond(
		request: web_sys::Request,
	) -> Result<web_sys::Response> {
		let request = Request::from_web_sys(&request).await?;
		match ROUTER.wait().await {
			Ok(router) => router.exchange(request).await.into_web_sys().await,
			Err(err) => bevybail!("{err}"),
		}
	}

	/// The world of the package at `package`, built and settled.
	async fn build(package: &str, hosts: &[String]) -> Result<FetchWorld> {
		// before anything is sent, or could be
		hosts
			.iter()
			.map(|host| HostPattern::parse(host))
			.collect::<Result<Vec<_>>>()?
			.xmap(OutboundHosts::new)
			.hold()?;
		let uri = StoreUri::parse(package)?;
		let resolved =
			entry_build::resolve_entry(Some(&uri), None, None).await?;
		FetchWorld::build_for_user(CliApp::new(FetchRuntimePlugin), resolved)
			.await
	}
}
