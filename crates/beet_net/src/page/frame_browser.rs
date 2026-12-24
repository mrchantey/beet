use crate::prelude::*;
use beet_core::exports::async_channel;
use beet_core::exports::futures_lite::stream;
use beet_core::prelude::*;
use send_wrapper::SendWrapper;
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Arc;
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;
use web_sys::HtmlIFrameElement;

/// A [`BrowserProvider`] within a page, its tabs frames of one element, each
/// worked as a [`WindowPage`].
///
/// A tab [moves](TabChange::Moved) as a document loads and as its fragment
/// changes, a script's `pushState` telling nobody. One at another origin opens,
/// but its page answers nothing.
#[derive(Clone)]
pub struct FrameBrowser(Arc<SendWrapper<Frames>>);

/// The frames of a [`FrameBrowser`].
struct Frames {
	/// The element they are children of.
	parent: HtmlElement,
	tabs: RefCell<Vec<FrameTab>>,
	last_id: Cell<u64>,
}

/// One tab.
#[derive(Clone)]
struct FrameTab {
	id: TabId,
	frame: HtmlIFrameElement,
	page: WindowPage,
}

impl FrameBrowser {
	/// A browser opening its tabs in `parent`.
	pub fn new(parent: HtmlElement) -> Self {
		Self(Arc::new(SendWrapper::new(Frames {
			parent,
			tabs: default(),
			last_id: default(),
		})))
	}

	/// The tabs open now, forgetting any whose frame was taken away.
	fn tabs(&self) -> Vec<FrameTab> {
		let mut tabs = self.0.tabs.borrow_mut();
		tabs.retain(|tab| tab.frame.is_connected());
		tabs.clone()
	}
}

impl BrowserProvider for FrameBrowser {
	fn box_clone(&self) -> Box<dyn BrowserProvider> { Box::new(self.clone()) }

	fn id(&self) -> SmolStr { "frame".into() }

	fn describe(&self) -> String {
		format!("the frames of a <{}>", self.0.parent.local_name())
	}

	fn open(&self, url: &Url, focus: bool) -> SendBoxedFuture<Result<TabId>> {
		let (this, url) = (self.clone(), url.clone());
		Box::pin(SendWrapper::new(async move {
			if !this.0.parent.is_connected() {
				bevybail!("{} is in no document", this.describe());
			}
			let frame = document_ext::create_element("iframe")
				.unchecked_into::<HtmlIFrameElement>();
			this.0.last_id.set(this.0.last_id.get() + 1);
			let tab = FrameTab {
				id: TabId::new(this.0.last_id.get().to_string()),
				page: WindowPage::frame(frame.clone()),
				frame,
			};
			// known before it is in the document, which is what tells of it
			this.0.tabs.borrow_mut().push(tab.clone());
			this.0.parent.append_child(&tab.frame).map_jserr()?;
			tab.page.navigate(&url).await?;
			if focus {
				tab.frame.scroll_into_view();
				tab.frame.focus().map_jserr()?;
			}
			tab.id.xok()
		}))
	}

	fn close(&self, tab: &TabId) -> SendBoxedFuture<Result> {
		let (this, id) = (self.clone(), tab.clone());
		Box::pin(SendWrapper::new(async move {
			this.tabs()
				.into_iter()
				.find(|tab| tab.id == id)
				.ok_or_else(|| bevyhow!("no tab `{}` is open", id.as_str()))?
				.frame
				.remove();
			Ok(())
		}))
	}

	fn changes(&self) -> SendBoxedFuture<Result<TabChanges>> {
		let this = self.clone();
		Box::pin(SendWrapper::new(async move {
			FrameTabs::start(this)?.into_changes().xok()
		}))
	}
}

/// One [`BrowserProvider::changes`].
struct FrameTabs {
	browser: FrameBrowser,
	/// Tells that a tab may have changed, many times told once.
	ticker: async_channel::Sender<()>,
	ticks: async_channel::Receiver<()>,
	/// Tells of frames coming and going.
	_frames: MutationListener,
	/// The tabs told of.
	known: Vec<KnownTab>,
	pending: VecDeque<TabChange>,
}

/// A tab as it was last told of.
struct KnownTab {
	tab: Tab,
	/// Tells of the frame's next document.
	_loads: HtmlEventHandler,
	/// Tells of the document's next fragment.
	_fragments: Option<HtmlEventHandler>,
}

impl FrameTabs {
	fn start(browser: FrameBrowser) -> Result<Self> {
		let Some(document) = browser.0.parent.owner_document() else {
			bevybail!("{} is in no document", browser.describe());
		};
		let (ticker, ticks) = async_channel::bounded(1);
		// the first look is owed at once
		ticker.try_send(()).ok();
		Self {
			_frames: MutationListener::nodes(&document, {
				let ticker = ticker.clone();
				move || {
					ticker.try_send(()).ok();
				}
			})?,
			browser,
			ticker,
			ticks,
			known: default(),
			pending: default(),
		}
		.xok()
	}

	/// Tell on `name` events of `target`.
	fn tick_on(
		&self,
		name: &'static str,
		target: impl Into<web_sys::EventTarget>,
	) -> HtmlEventHandler {
		let ticker = self.ticker.clone();
		HtmlEventHandler::new(name, target, move |_| {
			ticker.try_send(()).ok();
		})
	}

	/// Tell what changed since the last look.
	fn look(&mut self) {
		let mut last = core::mem::take(&mut self.known);
		for open in self.browser.tabs() {
			// another origin's page says nothing of itself
			let (url, title) = open
				.page
				.place()
				.unwrap_or_else(|_| (Url::coerce(open.frame.src()), default()));
			let tab = Tab {
				id: open.id,
				url,
				title,
			};
			let known = last
				.iter()
				.position(|known| known.tab.id == tab.id)
				.map(|index| last.remove(index));
			match &known {
				None => self.pending.push_back(TabChange::Opened {
					tab: tab.clone(),
					page: Page::new(open.page.clone()),
				}),
				Some(known) if known.tab != tab => {
					self.pending.push_back(TabChange::Moved(tab.clone()));
				}
				Some(_) => {}
			}
			self.known.push(KnownTab {
				tab,
				_loads: self.tick_on("load", open.frame.clone()),
				_fragments: open.page.place().ok().and_then(|_| {
					open.frame
						.content_window()
						.map(|window| self.tick_on("hashchange", window))
				}),
			});
		}
		self.pending.extend(
			last.into_iter()
				.map(|known| TabChange::Closed(known.tab.id)),
		);
	}

	/// The changes, ending as the element holding the frames leaves its document.
	fn into_changes(self) -> TabChanges {
		Box::pin(SendWrapper::new(Box::pin(stream::unfold(
			self,
			|mut tabs| async move {
				loop {
					if let Some(change) = tabs.pending.pop_front() {
						return Some((Ok(change), tabs));
					}
					if !tabs.browser.0.parent.is_connected() {
						return None;
					}
					tabs.ticks.recv().await.ok()?;
					tabs.look();
				}
			},
		))))
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Pages held in memory, each at a url of this document's own origin.
	fn blob_page(html: &str) -> Url {
		let parts = js_sys::Array::of1(&html.into());
		let options = web_sys::BlobPropertyBag::new();
		options.set_type("text/html");
		let blob =
			web_sys::Blob::new_with_str_sequence_and_options(&parts, &options)
				.unwrap();
		Url::coerce(web_sys::Url::create_object_url_with_blob(&blob).unwrap())
	}

	#[beet_core::test(browser, timeout_ms = 120_000)]
	async fn passes_the_page_suite() {
		let parent = document_ext::create_div();
		document_ext::append_child(&parent);
		page_test::run(
			Browser::new(FrameBrowser::new(parent.into())),
			blob_page,
		)
		.await;
	}

	/// The window a runtime runs in is worked as a frame is, but never leaves.
	#[beet_core::test(browser)]
	async fn works_its_own_window() {
		let mark = document_ext::create_div();
		mark.set_id("own-window");
		mark.set_inner_text("its own text");
		document_ext::append_child(&mark);
		let page = Page::new(WindowPage::window());
		page.find("#own-window")
			.await
			.xpect_text("its own text")
			.await;
		page.navigate("https://example.com")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("would end the runtime");
		mark.remove();
	}
}
