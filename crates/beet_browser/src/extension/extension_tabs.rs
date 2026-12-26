use super::*;
use crate::prelude::*;
use beet_core::exports::async_channel;
use beet_core::exports::async_channel::TrySendError;
use beet_core::exports::futures_lite::stream;
use beet_core::prelude::*;
use beet_net::prelude::*;
use send_wrapper::SendWrapper;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;

/// A [`BrowserProvider`] over the browser this runtime is an extension of, its
/// tabs the ones on a site shared with it: any other is not told of, and one
/// that leaves for another site is told of as closed.
///
/// A tab [moves](TabChange::Moved) as a document loads and as a script or a
/// fragment changes its url. The browser outlives its extension, so its changes
/// never end.
#[derive(Debug, Default, Clone)]
pub struct ExtensionTabs {
	/// The sites whose tabs are told of, every one shared where `None`.
	known: Option<KnownSites>,
}

/// The shared sites the extension's world knows of ([`SharedSites`]). A browser
/// tells of a site and of the tabs on it at once, so a tab is told of only once
/// its site is one of these, and whoever reads it finds that shared.
#[derive(Debug, Default, Clone)]
pub(crate) struct KnownSites(Arc<Mutex<KnownSitesState>>);

#[derive(Debug, Default)]
struct KnownSitesState {
	sites: SharedSites,
	/// Looks again as the sites change.
	tickers: Vec<async_channel::Sender<()>>,
}

impl KnownSites {
	/// Have these be `sites`, the tabs on each told of from here on.
	pub fn set(&self, sites: SharedSites) {
		let mut state = self.0.lock().unwrap();
		state.sites = sites;
		state.tickers.retain(|ticker| {
			!matches!(ticker.try_send(()), Err(TrySendError::Closed(())))
		});
	}

	fn holds(&self, site: &SitePattern) -> bool {
		self.0.lock().unwrap().sites.holds(site)
	}
}

impl ExtensionTabs {
	/// Telling only of the tabs on the sites `known`.
	pub(crate) fn new(known: KnownSites) -> Self { Self { known: Some(known) } }

	/// Whether this runtime is an extension's.
	pub fn is_available() -> bool { ExtensionApi::is_available() }

	/// The site `url` is on, [`SitePattern::of`] as the browser's own parser
	/// reads it, so what is asked of is where it goes.
	pub(super) fn site(url: &str) -> Option<SitePattern> {
		let url = web_sys::Url::new(url).ok()?;
		let scheme = url.protocol();
		if !matches!(scheme.as_str(), "http:" | "https:") {
			return None;
		}
		SitePattern::parse(&format!("{scheme}//{}/*", url.hostname())).ok()
	}

	/// Refuse a url on a site not shared with the extension.
	pub(super) async fn require_shared(url: &Url) -> Result {
		let url = url.to_string();
		let Some(site) = Self::site(&url) else {
			bevybail!("an extension reaches no `{url}`");
		};
		match ExtensionApi::is_shared(site.as_str()).await? {
			true => Ok(()),
			false => bevybail!("{site} is not shared with this extension"),
		}
	}

	fn parse(tab: &TabId) -> Result<i32> { tab.as_str().parse::<i32>()?.xok() }
}

impl BrowserProvider for ExtensionTabs {
	fn box_clone(&self) -> Box<dyn BrowserProvider> { Box::new(self.clone()) }

	fn id(&self) -> SmolStr { "extension".into() }

	fn describe(&self) -> String { "this extension's browser".into() }

	fn open(&self, url: &Url, focus: bool) -> SendBoxedFuture<Result<TabId>> {
		let url = url.clone();
		Box::pin(SendWrapper::new(async move {
			Self::require_shared(&url).await?;
			let tab = ExtensionApi::create(&url.to_string(), focus).await?;
			ExtensionPage::new(tab, &url.to_string())?
				.loaded(None)
				.await?;
			TabId::new(tab.to_string()).xok()
		}))
	}

	fn close(&self, tab: &TabId) -> SendBoxedFuture<Result> {
		let tab = Self::parse(tab);
		Box::pin(SendWrapper::new(
			async move { ExtensionApi::close(tab?).await },
		))
	}

	fn changes(&self) -> SendBoxedFuture<Result<TabChanges>> {
		let known = self.known.clone();
		Box::pin(SendWrapper::new(async move {
			let (ticker, ticks) = async_channel::bounded(1);
			if let Some(known) = &known {
				known.0.lock().unwrap().tickers.push(ticker.clone());
			}
			// the first look is owed at once
			ticker.try_send(()).ok();
			let _listeners = ExtensionApi::on_tabs(move || {
				ticker.try_send(()).ok();
			});
			TabWatch {
				known,
				ticks,
				_listeners,
				open: default(),
				pending: default(),
			}
			.into_changes()
			.xok()
		}))
	}
}

/// One [`BrowserProvider::changes`]: a look at every tab as any may have
/// changed.
struct TabWatch {
	known: Option<KnownSites>,
	/// Tells that a tab may have changed, many times told once.
	ticks: async_channel::Receiver<()>,
	_listeners: Vec<ApiListener>,
	/// The tabs told of and not yet closed, each as it was told.
	open: HashMap<i32, OpenTab>,
	pending: VecDeque<TabChange>,
}

/// A tab as it was last told of.
struct OpenTab {
	url: SmolStr,
	/// Whether it was told of since its document loaded, its title with it.
	loaded: bool,
}

impl TabWatch {
	async fn look(&mut self) -> Result {
		// what is no site, ie the extension's own page, is out of sight, as is one
		// not known yet
		let is_seen = |url: &SmolStr| {
			ExtensionTabs::site(url).is_some_and(|site| {
				self.known.as_ref().is_none_or(|known| known.holds(&site))
			})
		};
		let tabs = ExtensionApi::tabs()
			.await?
			.into_iter()
			.map(|tab| ApiTab {
				url: tab.url.filter(is_seen),
				..tab
			})
			.collect::<Vec<_>>();
		for (id, last) in core::mem::take(&mut self.open) {
			let Some(tab) = tabs.iter().find(|tab| tab.id == id) else {
				self.pending
					.push_back(TabChange::Closed(TabId::new(id.to_string())));
				continue;
			};
			if let Some(url) = &tab.url {
				match ExtensionTabs::site(url) == ExtensionTabs::site(&last.url)
				{
					true => {
						self.open.insert(id, last);
					}
					// a page is of one site, so the next is another's
					false => self.pending.push_back(TabChange::Closed(
						TabId::new(id.to_string()),
					)),
				}
				continue;
			}
			// out of sight: its site taken back, or the tab gone from it
			let shared = match ExtensionTabs::site(&last.url) {
				Some(site) => ExtensionApi::is_shared(site.as_str()).await?,
				None => false,
			};
			let id = TabId::new(id.to_string());
			self.pending.push_back(match shared {
				true => TabChange::Closed(id),
				false => TabChange::TakenBack(id),
			});
		}
		for tab in tabs {
			self.tell(tab)?;
		}
		Ok(())
	}

	/// Tell of `tab` where it opened or moved.
	fn tell(&mut self, tab: ApiTab) -> Result {
		let Some(url) = tab.url else {
			return Ok(());
		};
		let told = Tab {
			id: TabId::new(tab.id.to_string()),
			url: Url::coerce(url.as_str()),
			title: tab.title,
		};
		let change = match self.open.get(&tab.id) {
			None => TabChange::Opened {
				tab: told,
				page: Page::new(ExtensionPage::new(tab.id, &url)?),
			},
			// moved, or loaded since and so titled
			Some(last) if tab.loaded && (last.url != url || !last.loaded) => {
				TabChange::Moved(told)
			}
			Some(last) => {
				let last_url = last.url.clone();
				self.open.insert(tab.id, OpenTab {
					url: last_url,
					loaded: last.loaded && tab.loaded,
				});
				return Ok(());
			}
		};
		self.open.insert(tab.id, OpenTab {
			url,
			loaded: tab.loaded,
		});
		self.pending.push_back(change);
		Ok(())
	}

	fn into_changes(self) -> TabChanges {
		Box::pin(SendWrapper::new(Box::pin(stream::unfold(
			Some(self),
			|watch| async move {
				let mut watch = watch?;
				loop {
					if let Some(change) = watch.pending.pop_front() {
						return Some((Ok(change), Some(watch)));
					}
					watch.ticks.recv().await.ok()?;
					if let Err(err) = watch.look().await {
						return Some((Err(err), None));
					}
				}
			},
		))))
	}
}
