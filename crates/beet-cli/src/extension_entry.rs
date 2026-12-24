//! The browser extension's entry: the binary built as an extension's background
//! (`web_extension`) runs the package the extension carries.
//!
//! Its script (`beet build-extension`) calls the binary's exported
//! `run_extension` ([`ExtensionEntry::run`]) as the browser starts it. The world
//! is the service worker's, a [`FetchWorld`] over this binary's [`CliApp`], kept
//! running rather than handed one request at a time, so no event waits behind
//! another. The browser stops it when idle and starts it again on the next
//! event, so what must last is kept in a store.
use crate::prelude::*;
use beet::prelude::*;

/// The extension's half of the `beet` binary, which the binary exports as
/// `run_extension`.
pub struct ExtensionEntry;

impl ExtensionEntry {
	/// Run the package at the uri `package` for as long as the browser keeps
	/// this script. A package that does not load is logged, nothing running.
	pub async fn run(package: &str) {
		console_error_panic_hook::set_once();
		match Self::build(package).await {
			Ok(world) => world.run().await,
			Err(err) => error!("extension: {err}"),
		}
	}

	/// The world of the package at `package`, built and settled.
	async fn build(package: &str) -> Result<FetchWorld> {
		let uri = StoreUri::parse(package)?;
		let resolved =
			entry_build::resolve_entry(Some(&uri), None, None).await?;
		FetchWorld::build(CliApp::new(FetchRuntimePlugin), resolved).await
	}
}
