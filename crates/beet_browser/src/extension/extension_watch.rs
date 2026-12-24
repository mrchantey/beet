use super::*;
use crate::prelude::*;
use beet_core::exports::async_channel;
use beet_core::exports::futures_lite::stream;
use beet_core::prelude::*;
use beet_net::prelude::*;
use send_wrapper::SendWrapper;
use std::collections::VecDeque;

/// One [`PageProvider::watch`] of an [`ExtensionPage`]: a port the page's
/// script tells of each change over, and a look at the page for each.
pub(super) struct ExtensionWatch {
	page: ExtensionPage,
	locator: Locator,
	/// Tells that the page may have changed, many times told once.
	ticker: async_channel::Sender<()>,
	ticks: async_channel::Receiver<()>,
	/// To the document there now, another opened as it goes.
	port: Option<ApiPort>,
	watched: WatchedNodes,
	pending: VecDeque<PageChange>,
}

impl ExtensionWatch {
	/// Between two tries at a page on its way elsewhere.
	const INTERVAL: Duration = Duration::from_millis(20);

	pub fn new(page: ExtensionPage, locator: Locator) -> Self {
		let (ticker, ticks) = async_channel::bounded(1);
		// the first look is owed at once
		ticker.try_send(()).ok();
		Self {
			page,
			locator,
			ticker,
			ticks,
			port: None,
			watched: default(),
			pending: default(),
		}
	}

	/// Look at the document there now, listening to it from here on.
	async fn look(&mut self) -> Result {
		if self.port.as_ref().is_none_or(ApiPort::is_closed) {
			// a port needs the page's script there to take it
			self.page.place().await?;
			self.port =
				ApiPort::connect(self.page.tab(), self.ticker.clone())?.xsome();
		}
		let seen = self
			.page
			.ask(Realm::Beet, ExtensionPlugin::LOOK, None, vec![
				ExtensionPage::locator(&self.locator)?,
			])
			.await?
			.as_list()?
			.iter()
			.map(|seen| {
				(
					NodeRef::new(seen[0].as_str()?),
					seen[1].as_str()?.to_string(),
				)
					.xok()
			})
			.collect::<Result<Vec<_>>>()?;
		self.pending = self.watched.look(seen).into();
		Ok(())
	}

	/// The changes, ending with the tab.
	pub fn into_changes(self) -> PageChanges {
		Box::pin(SendWrapper::new(Box::pin(stream::unfold(
			Some(self),
			|watch| async move {
				let mut watch = watch?;
				loop {
					if let Some(change) = watch.pending.pop_front() {
						return Some((Ok(change), Some(watch)));
					}
					watch.ticks.recv().await.ok()?;
					while let Err(err) = watch.look().await {
						if watch.page.is_closed().await {
							return None;
						}
						if !BrowserError::is_stale(&err) {
							return Some((Err(err), None));
						}
						time_ext::sleep(Self::INTERVAL).await;
					}
				}
			},
		))))
	}
}
