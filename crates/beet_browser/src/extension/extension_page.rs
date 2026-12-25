use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use send_wrapper::SendWrapper;

/// A [`PageProvider`] over a tab of the browser this runtime is an extension
/// of, reaching only a site shared with it.
///
/// A page is asked only the functions the extension was built with
/// ([`PageFunctions`]). Of the optional abilities it has
/// [`IsolatedRealm`](PageAbility::IsolatedRealm) alone, its input dispatched by
/// script as a [`WindowPage`]'s is.
#[derive(Debug, Clone)]
pub struct ExtensionPage {
	tab: i32,
	/// The one site it is of. Asked of no other, though its tab goes to one
	/// that is shared too.
	site: SmolStr,
}

impl ExtensionPage {
	/// How long a navigation may take.
	const NAVIGATION: Duration = Duration::from_secs(30);
	/// Between two looks at a page on its way elsewhere.
	const INTERVAL: Duration = Duration::from_millis(10);
	/// What a page answers before `page.js` is in it.
	const UNPREPARED: &'static str = "unprepared";
	/// What a page of another site answers.
	const ELSEWHERE: &'static str = "elsewhere";

	/// The page of the tab the browser calls `tab`, on the site `url` is of.
	///
	/// ## Errors
	/// Errors where no extension reaches such a url.
	pub(crate) fn new(tab: i32, url: &str) -> Result<Self> {
		match ExtensionTabs::site(url) {
			Some(site) => Self {
				tab,
				site: site.into(),
			}
			.xok(),
			None => bevybail!("an extension reaches no `{url}`"),
		}
	}

	/// The tab's id.
	pub(super) fn tab(&self) -> i32 { self.tab }

	/// Whether the tab has closed, or left for another shared site.
	pub(super) async fn is_closed(&self) -> bool {
		ExtensionApi::tab(self.tab).await.is_none_or(|tab| {
			tab.url
				.and_then(|url| ExtensionTabs::site(&url))
				.is_some_and(|site| site != self.site.as_str())
		})
	}

	/// Ask the page `function` in `realm`, of `node` where there is one.
	pub(super) async fn ask(
		&self,
		realm: Realm,
		function: PageFunction,
		node: Option<&NodeRef>,
		args: Vec<Value>,
	) -> Result<Value> {
		let (main, name) = match realm {
			Realm::Page => (true, "page"),
			Realm::Beet => (false, "beet"),
		};
		let Some(func) = ExtensionApi::function(function.name(), name) else {
			bevybail!(
				"the extension was built with no page function `{function}`"
			);
		};
		let node = match node {
			None => Value::Null,
			// a node is the isolated world's to hold, so the page's own is
			// handed it by an event of a name only the two know
			Some(node) if main => {
				let token = format!("beet-{}", js_sys::Math::random());
				Box::pin(self.ask(
					Realm::Beet,
					ExtensionPlugin::PASS_NODE,
					Some(node),
					vec![token.as_str().into()],
				))
				.await?;
				token.into()
			}
			Some(node) => node.as_str().into(),
		};
		let args = Value::List(vec![
			node,
			Value::List(args),
			self.site.as_str().into(),
		]);
		// asked again once, a document new to the extension given its script
		for _ in 0..2 {
			let answer =
				ExtensionApi::execute(self.tab, main, &func, args.clone())
					.await;
			match answer {
				Ok(Some(answer)) if answer == Self::UNPREPARED => {
					if let Err(err) =
						ExtensionApi::execute_file(self.tab, "page.js").await
					{
						return self.unreached(err).await.xerr();
					}
				}
				Ok(Some(answer)) if answer == Self::ELSEWHERE => {
					bevybail!("{} has left {}", self.describe(), self.site)
				}
				Ok(Some(answer)) => return Self::read(&answer),
				Ok(None) => break,
				Err(err) => return self.unreached(err).await.xerr(),
			}
		}
		BrowserError::Stale("the page left as it was asked".into())
			.xinto::<BevyError>()
			.xerr()
	}

	/// What a page's function answered.
	fn read(answer: &str) -> Result<Value> {
		let answer = Value::parse_json(answer)?;
		match answer.get("err") {
			None => answer["ok"].clone().xok(),
			Some(err) => {
				let err = err.as_str()?;
				match answer["stale"].as_bool() {
					Ok(true) => BrowserError::Stale(err.into())
						.xinto::<BevyError>()
						.xerr(),
					_ => bevybail!("script threw: {err}"),
				}
			}
		}
	}

	/// Why the page could not be asked: its tab closed, its site taken back, or
	/// it is between documents.
	async fn unreached(&self, err: BevyError) -> BevyError {
		match ExtensionApi::tab(self.tab).await {
			None => bevyhow!("{} has closed", self.describe()),
			Some(tab) if tab.loaded && tab.url.is_none() => {
				BrowserError::TakenBack.into()
			}
			Some(_) => BrowserError::Stale(err.to_string().into()).into(),
		}
	}

	/// The document there now: its key, where it is, whether it has loaded.
	pub(super) async fn place(&self) -> Result<(SmolStr, SmolStr, bool)> {
		let place = self
			.ask(Realm::Beet, ExtensionPlugin::PLACE, None, default())
			.await?;
		(
			place[0].as_str()?.into(),
			place[1].as_str()?.into(),
			place[2].as_str()? == "complete",
		)
			.xok()
	}

	/// Wait for a document other than `last` to load.
	pub(super) async fn loaded(&self, last: Option<&str>) -> Result {
		let start = Instant::now();
		loop {
			let place = self.place().await;
			match &place {
				Ok((document, _, true)) if Some(document.as_str()) != last => {
					return Ok(());
				}
				Err(_) if self.is_closed().await => return place.map(|_| ()),
				// the blank page a tab opens on is nobody's site
				_ if start.elapsed() > Self::NAVIGATION => {
					place?;
					bevybail!("{} never loaded", self.describe());
				}
				_ => time_ext::sleep(Self::INTERVAL).await,
			}
		}
	}

	async fn go(&self, url: &Url) -> Result {
		ExtensionTabs::require_shared(url).await?;
		let url = url.to_string();
		if ExtensionTabs::site(&url).as_deref() != Some(self.site.as_str()) {
			bevybail!(
				"{} is a page of {}: open {url} in another",
				self.describe(),
				self.site
			);
		}
		let last = self.place().await.ok();
		ExtensionApi::navigate(self.tab, &url).await?;
		let page = |url: &str| url.split('#').next().map(str::to_string);
		match &last {
			// a fragment moves within the document, which loads nothing
			Some((_, here, _))
				if url.contains('#') && page(here) == page(&url) =>
			{
				let start = Instant::now();
				while self.place().await?.1 != url {
					if start.elapsed() > Self::NAVIGATION {
						bevybail!("{} never reached {url}", self.describe());
					}
					time_ext::sleep(Self::INTERVAL).await;
				}
				Ok(())
			}
			last => {
				self.loaded(last.as_ref().map(|last| last.0.as_str())).await
			}
		}
	}

	/// `locator` as `page.js` takes one.
	pub(super) fn locator(locator: &Locator) -> Result<Value> {
		match locator {
			Locator::Css(css) => value!({ "css": css.as_str() }).xok(),
			Locator::Text(text) => value!({ "text": text.as_str() }).xok(),
			Locator::Role { .. } => {
				bevybail!("an extension cannot ask for a role")
			}
		}
	}

	/// Run `func` on the page as a future that is [`Send`], as every future in
	/// the one thread of a browser may claim to be.
	fn run<T: 'static, Fut: 'static + Future<Output = Result<T>>>(
		&self,
		func: impl FnOnce(Self) -> Fut,
	) -> SendBoxedFuture<Result<T>> {
		Box::pin(SendWrapper::new(func(self.clone())))
	}
}

impl PageProvider for ExtensionPage {
	fn box_clone(&self) -> Box<dyn PageProvider> { Box::new(self.clone()) }

	fn id(&self) -> SmolStr { "extension".into() }

	fn describe(&self) -> String {
		format!("tab {} of this extension's browser", self.tab)
	}

	fn supports(&self, ability: PageAbility) -> bool {
		ability == PageAbility::IsolatedRealm
	}

	fn navigate(&self, url: &Url) -> SendBoxedFuture<Result> {
		let url = url.clone();
		self.run(|page| async move { page.go(&url).await })
	}

	fn locate(
		&self,
		locator: Locator,
		within: Option<NodeRef>,
		limit: Option<u32>,
	) -> SendBoxedFuture<Result<Vec<NodeRef>>> {
		if let Locator::Role { .. } = locator {
			return BrowserError::refuse(self, PageAbility::RoleLocator);
		}
		self.run(|page| async move {
			let args = vec![
				Self::locator(&locator)?,
				within
					.map(|within| within.as_str().into())
					.unwrap_or_default(),
				limit.map(Value::from).unwrap_or_default(),
			];
			page.ask(Realm::Beet, ExtensionPlugin::LOCATE, None, args)
				.await?
				.as_list()?
				.iter()
				.map(|node| NodeRef::new(node.as_str()?).xok())
				.collect()
		})
	}

	fn call(
		&self,
		realm: Realm,
		function: PageFunction,
		this: Option<NodeRef>,
		args: Vec<Value>,
	) -> SendBoxedFuture<Result<Value>> {
		self.run(|page| async move {
			page.ask(realm, function, this.as_ref(), args).await
		})
	}

	fn input(&self, actions: Vec<InputAction>) -> SendBoxedFuture<Result> {
		self.run(|page| async move {
			for action in actions {
				let (name, node, key) = action.into_synthetic();
				let args =
					vec![name.into(), key.map(Value::from).unwrap_or_default()];
				page.ask(
					Realm::Beet,
					ExtensionPlugin::INPUT,
					node.as_ref(),
					args,
				)
				.await?;
			}
			Ok(())
		})
	}

	fn watch(&self, locator: Locator) -> SendBoxedFuture<Result<PageChanges>> {
		if let Locator::Role { .. } = locator {
			return BrowserError::refuse(self, PageAbility::RoleLocator);
		}
		self.run(|page| async move {
			// a bad locator fails here rather than in the stream
			page.locate(locator.clone(), None, Some(1)).await?;
			ExtensionWatch::new(page, locator).into_changes().xok()
		})
	}
}
