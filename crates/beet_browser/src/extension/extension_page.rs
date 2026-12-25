use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(feature = "debugger")]
use bytes::Bytes;
use send_wrapper::SendWrapper;

/// A [`PageProvider`] over a tab of the browser this runtime is an extension
/// of, reaching only a site shared with it.
///
/// A page is asked only the functions the extension was built with
/// ([`PageFunctions`]). Of the optional abilities it has
/// [`IsolatedRealm`](PageAbility::IsolatedRealm), its input dispatched by
/// script as a [`WindowPage`]'s is. One built with the `debugger` feature, in
/// Chromium, also has [`TrustedInput`](PageAbility::TrustedInput),
/// [`RoleLocator`](PageAbility::RoleLocator),
/// [`Screenshot`](PageAbility::Screenshot) and [`Pdf`](PageAbility::Pdf), until
/// its user presses `Cancel` on the browser's bar. The page carries on without
/// them, so what may be done is asked as it is done.
#[derive(Debug, Clone)]
pub struct ExtensionPage {
	tab: i32,
	/// The one site it is of. Asked of no other, though its tab goes to one
	/// that is shared too.
	site: SitePattern,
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
			Some(site) => Self { tab, site }.xok(),
			None => bevybail!("an extension reaches no `{url}`"),
		}
	}

	/// The tab's id.
	pub(super) fn tab(&self) -> i32 { self.tab }

	/// The match pattern of the one site it is of.
	#[cfg(feature = "debugger")]
	pub(super) fn site(&self) -> &SitePattern { &self.site }

	/// Whether `tab` is on `site` and that is shared.
	#[cfg(feature = "debugger")]
	pub(super) async fn is_on(tab: i32, site: &SitePattern) -> Result<bool> {
		let here = ExtensionApi::tab(tab)
			.await
			.and_then(|tab| tab.url)
			.and_then(|url| ExtensionTabs::site(&url));
		(here.as_ref() == Some(site)
			&& ExtensionApi::is_shared(site.as_str()).await?)
			.xok()
	}

	/// Refuse a tab that has left the page's site, or whose site was taken back.
	#[cfg(feature = "debugger")]
	pub(super) async fn require_here(&self) -> Result {
		if !ExtensionApi::is_shared(self.site.as_str()).await? {
			return Err(BrowserError::TakenBack.into());
		}
		match Self::is_on(self.tab, &self.site).await? {
			true => Ok(()),
			false => {
				bevybail!("{} has left {}", self.describe(), self.site)
			}
		}
	}

	/// Whether the tab has closed, or left for another shared site.
	pub(super) async fn is_closed(&self) -> bool {
		ExtensionApi::tab(self.tab).await.is_none_or(|tab| {
			tab.url
				.and_then(|url| ExtensionTabs::site(&url))
				.is_some_and(|site| site != self.site)
		})
	}

	/// Ask the page `function` in `realm`, of `node` where there is one.
	///
	/// ## Errors
	/// Errors as [`asked`](Self::asked) does, and stale where the page left as it
	/// was asked.
	pub(super) async fn ask(
		&self,
		realm: Realm,
		function: PageFunction,
		node: Option<&NodeRef>,
		args: Vec<Value>,
	) -> Result<Value> {
		match self.asked(realm, function, node, args).await? {
			Some(answer) => answer.xok(),
			None => BrowserError::Stale("the page left as it was asked".into())
				.xinto::<BevyError>()
				.xerr(),
		}
	}

	/// Ask the page `function` as [`ask`](Self::ask) does, `None` where it left
	/// as it was asked, having run it.
	async fn asked(
		&self,
		realm: Realm,
		function: PageFunction,
		node: Option<&NodeRef>,
		args: Vec<Value>,
	) -> Result<Option<Value>> {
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
				Ok(Some(answer)) => return Self::read(&answer)?.xsome().xok(),
				Ok(None) => return None.xok(),
				Err(err) => return self.unreached(err).await.xerr(),
			}
		}
		BrowserError::Stale("the page keeps no script of ours".into())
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

	/// Why the page could not be asked: its site taken back, its tab closed or
	/// gone elsewhere, or it is between documents.
	async fn unreached(&self, err: BevyError) -> BevyError {
		if self.is_taken_back().await {
			return BrowserError::TakenBack.into();
		}
		match ExtensionApi::tab(self.tab).await {
			None => bevyhow!("{} has closed", self.describe()),
			// the browser says where no tab but one on a shared site is
			Some(tab) if tab.loaded && tab.url.is_none() => {
				bevyhow!("{} has left {}", self.describe(), self.site)
			}
			Some(_) => BrowserError::Stale(err.to_string().into()).into(),
		}
	}

	/// Whether the page's site is no longer shared.
	async fn is_taken_back(&self) -> bool {
		// not known is not taken back
		!ExtensionApi::is_shared(self.site.as_str())
			.await
			.unwrap_or(true)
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
				Err(_)
					if self.is_closed().await || self.is_taken_back().await =>
				{
					return place.map(|_| ());
				}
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
		if self.is_taken_back().await {
			return Err(BrowserError::TakenBack.into());
		}
		ExtensionTabs::require_shared(url).await?;
		let url = url.to_string();
		if ExtensionTabs::site(&url).as_ref() != Some(&self.site) {
			bevybail!(
				"{} is a page of {}: open {url} in another",
				self.describe(),
				self.site
			);
		}
		// between two documents there is none to tell the next from, but a tab its
		// user has taken elsewhere is not taken back from there
		let last = match self.place().await {
			Ok(last) => last.xsome(),
			Err(err) if BrowserError::is_stale(&err) => None,
			Err(err) => return Err(err),
		};
		ExtensionApi::navigate(self.tab, &url).await?;
		match &last {
			Some((_, here, _))
				if Url::parse(&url)?.is_within(&Url::parse(here)?) =>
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

	/// The nodes the page named.
	pub(super) fn nodes(names: &Value) -> Result<Vec<NodeRef>> {
		names
			.as_list()?
			.iter()
			.map(|node| NodeRef::new(node.as_str()?).xok())
			.collect()
	}

	/// Every node matching `locator`, each with its text.
	pub(super) async fn look(
		&self,
		locator: &Locator,
	) -> Result<Vec<(NodeRef, String)>> {
		#[cfg(feature = "debugger")]
		if let Locator::Role { role, name } = locator {
			let mut seen = Vec::new();
			for node in
				Debugger::locate_role(self, role, name.as_deref(), None, None)
					.await?
			{
				let text = self
					.ask(
						Realm::Beet,
						ExtensionPlugin::TEXT,
						Some(&node),
						default(),
					)
					.await?;
				seen.push((node, text.as_str()?.to_string()));
			}
			return seen.xok();
		}
		self.ask(Realm::Beet, ExtensionPlugin::LOOK, None, vec![
			Self::locator(locator)?,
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
		.collect()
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
		match ability {
			PageAbility::IsolatedRealm => true,
			#[cfg(feature = "debugger")]
			ability => {
				Debugger::ABILITIES.contains(&ability)
					&& ExtensionApi::debugger_allowed()
			}
			#[cfg(not(feature = "debugger"))]
			_ => false,
		}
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
		if let Locator::Role { .. } = locator
			&& !self.supports(PageAbility::RoleLocator)
		{
			return BrowserError::refuse(self, PageAbility::RoleLocator);
		}
		self.run(|page| async move {
			#[cfg(feature = "debugger")]
			if let Locator::Role { role, name } = &locator {
				return Debugger::locate_role(
					&page,
					role,
					name.as_deref(),
					within.as_ref(),
					limit,
				)
				.await;
			}
			let args = vec![
				Self::locator(&locator)?,
				within
					.map(|within| within.as_str().into())
					.unwrap_or_default(),
				limit.map(Value::from).unwrap_or_default(),
			];
			Self::nodes(
				&page
					.ask(Realm::Beet, ExtensionPlugin::LOCATE, None, args)
					.await?,
			)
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
			#[cfg(feature = "debugger")]
			if page.supports(PageAbility::TrustedInput) {
				return Debugger::input(&page, actions).await;
			}
			for action in actions {
				let is_aim = matches!(action, InputAction::MovePointer(_));
				let (name, node, key) = action.into_synthetic();
				let args =
					vec![name.into(), key.map(Value::from).unwrap_or_default()];
				let answer = page
					.asked(
						Realm::Beet,
						ExtensionPlugin::INPUT,
						node.as_ref(),
						args,
					)
					.await?;
				// a page may leave for what was pressed, and takes no more
				if answer.is_none() {
					if is_aim {
						return BrowserError::Stale(
							"the page left as it was pointed at".into(),
						)
						.xinto::<BevyError>()
						.xerr();
					}
					return Ok(());
				}
			}
			Ok(())
		})
	}

	#[cfg(feature = "debugger")]
	fn screenshot(
		&self,
		options: ScreenshotOptions,
	) -> SendBoxedFuture<Result<Bytes>> {
		if !self.supports(PageAbility::Screenshot) {
			return BrowserError::refuse(self, PageAbility::Screenshot);
		}
		self.run(
			|page| async move { Debugger::screenshot(&page, options).await },
		)
	}

	#[cfg(feature = "debugger")]
	fn export_pdf(
		&self,
		options: PdfOptions,
	) -> SendBoxedFuture<Result<Bytes>> {
		if !self.supports(PageAbility::Pdf) {
			return BrowserError::refuse(self, PageAbility::Pdf);
		}
		self.run(
			|page| async move { Debugger::export_pdf(&page, options).await },
		)
	}

	fn watch(&self, locator: Locator) -> SendBoxedFuture<Result<PageChanges>> {
		if let Locator::Role { .. } = locator
			&& !self.supports(PageAbility::RoleLocator)
		{
			return BrowserError::refuse(self, PageAbility::RoleLocator);
		}
		self.run(|page| async move {
			// a bad locator fails here rather than in the stream
			page.locate(locator.clone(), None, Some(1)).await?;
			ExtensionWatch::new(page, locator).into_changes().xok()
		})
	}
}
