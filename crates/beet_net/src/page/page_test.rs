//! The conformance suite every page and browser provider runs, [`run`], in each
//! browser it drives. What a provider lacks is asked as any caller asks it,
//! [`Page::supports`], and held to its refusal.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::input::keyboard::Key;

/// Run the suite on `browser`, each case in a tab of its own. `serve` answers
/// the url of a page holding the html it is given.
pub async fn run(browser: Browser, serve: impl Fn(&str) -> Url) {
	let mut suite = PageSuite::new(browser, serve);
	suite.reads_and_writes_elements().await;
	suite.calls_functions().await;
	suite.evaluates().await;
	suite.locates().await;
	suite.keeps_beets_realm_apart().await;
	suite.outlines().await;
	suite.clicks_and_navigates().await;
	suite.types_text().await;
	suite.typing_appends().await;
	suite.picks_an_option().await;
	#[cfg(feature = "vault")]
	suite.types_a_secret().await;
	suite.watches_across_a_navigation().await;
	suite.has_or_refuses_each_ability().await;
	suite.keeps_tabs_as_children().await;
}

/// What the suite asks of a page, declared for a provider holding its functions.
pub(super) const FUNCTIONS: [PageFunction; 17] = [
	SuiteFunctions::PLAIN,
	SuiteFunctions::NOTHING,
	SuiteFunctions::LATER,
	SuiteFunctions::ECHO,
	SuiteFunctions::TAG,
	SuiteFunctions::THROW,
	SuiteFunctions::REJECT,
	SuiteFunctions::APPEND,
	SuiteFunctions::HIDE,
	SuiteFunctions::ATTRIBUTE,
	SuiteFunctions::GLOBAL,
	SuiteFunctions::SET_GLOBAL,
	SuiteFunctions::MARKED_BY,
	SuiteFunctions::CARET_TO_START,
	SuiteFunctions::CARET,
	SuiteFunctions::EDIT_TEXT,
	SuiteFunctions::VIEWPORT,
];

/// The browser under test on an entity, and where its pages come from.
struct PageSuite<Serve> {
	app: App,
	entity: Entity,
	browser: Browser,
	serve: Serve,
}

impl<Serve: Fn(&str) -> Url> PageSuite<Serve> {
	/// How long the suite waits for what a browser does by itself.
	const DEADLINE: Duration = Duration::from_secs(10);

	fn new(browser: Browser, serve: Serve) -> Self {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin));
		let entity = app.world_mut().spawn(browser.clone()).id();
		Self {
			app,
			entity,
			browser,
			serve,
		}
	}

	/// The url of a page whose body is `body`.
	fn page_url(&self, title: &str, body: &str) -> Url {
		(self.serve)(&format!(
			"<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
			 <title>{title}</title></head><body>{body}</body></html>"
		))
	}

	/// The browser's tabs, as the children of its entity.
	fn tabs(&mut self) -> Vec<(Tab, Page)> {
		let entity = self.entity;
		self.app
			.world_mut()
			.with_state::<(Query<&Children>, Query<(&Tab, &Page)>), _>(
				|(children, tabs)| {
					children
						.get(entity)
						.into_iter()
						.flatten()
						.filter_map(|child| tabs.get(*child).ok())
						.map(|(tab, page)| (tab.clone(), page.clone()))
						.collect()
				},
			)
	}

	/// Step the app until `predicate` finds what it wants of the tabs.
	async fn until_tabs<T>(
		&mut self,
		wanted: &str,
		predicate: impl Fn(&[(Tab, Page)]) -> Option<T>,
	) -> T {
		let start = Instant::now();
		loop {
			let tabs = self.tabs();
			if let Some(found) = predicate(&tabs) {
				return found;
			}
			if start.elapsed() > Self::DEADLINE {
				panic!("no {wanted} among the tabs {tabs:?}");
			}
			AsyncRunner::step(&mut self.app).await;
			time_ext::sleep(Duration::from_millis(5)).await;
		}
	}

	/// Open a tab at `url`.
	async fn open_url(&mut self, url: Url) -> (TabId, Page) {
		let id = self.browser.open(url, true).await.unwrap();
		let page = self
			.until_tabs("opened tab", |tabs| {
				tabs.iter()
					.find(|(tab, _)| tab.id == id)
					.map(|(_, page)| page.clone())
			})
			.await;
		(id, page)
	}

	/// Open a tab on a page whose body is `body`.
	async fn open(&mut self, body: &str) -> (TabId, Page) {
		let url = self.page_url("Suite", body);
		self.open_url(url).await
	}

	async fn close(&self, tab: TabId) {
		self.browser.close(&tab).await.unwrap();
	}

	async fn reads_and_writes_elements(&mut self) {
		let url = self.page_url(
			"Garden",
			r##"<h1>Example Domain</h1>
			<p id="lead" class="big"><a href="#more">More <b>information</b></a></p>
			<p id="hidden" style="display:none">unseen</p>
			<div id="box" style="position:absolute;left:10px;top:20px;width:30px;height:40px"></div>"##,
		);
		let (tab, page) = self.open_url(url.clone()).await;
		page.current_url().await.unwrap().xpect_eq(url.to_string());
		page.xpect_url(&url.to_string()).await;
		page.xpect_title("Garden").await;

		let heading = page.find("h1").await;
		heading
			.xpect_text("Example Domain")
			.await
			.xpect_not_text("foobar")
			.await;
		let lead = page.find("#lead").await;
		lead.xpect_contains_text("information")
			.await
			.xpect_not_contains_text("foobar")
			.await
			.xpect_attr("class", "big")
			.await;
		lead.find("a").await.xpect_attr("href", "#more").await;
		lead.get_attribute("absent").await.unwrap().xpect_none();
		lead.find("b").await.xpect_html("information").await;
		lead.xpect_no_selector("i").await;
		page.xpect_no_selector("#missing").await;
		page.find("#hidden").await.xpect_text("unseen").await;
		page.find("#box")
			.await
			.bounding_rect()
			.await
			.unwrap()
			.xpect_eq(bevy::math::Rect::new(10., 20., 40., 60.));

		lead.set_attribute("class", "small").await.unwrap();
		lead.xpect_attr("class", "small").await;
		lead.remove_attribute("class").await.unwrap();
		lead.get_attribute("class").await.unwrap().xpect_none();
		heading.set_inner_text("Changed").await.unwrap();
		heading.inner_text().await.unwrap().xpect_eq("Changed");
		heading.set_inner_html("<i>in</i>").await.unwrap();
		heading.inner_html().await.unwrap().xpect_eq("<i>in</i>");
		heading
			.set_property("beet", value!({"held": [1, 2]}))
			.await
			.unwrap();
		heading
			.get_property("beet")
			.await
			.unwrap()
			.xpect_eq(value!({"held": [1, 2]}));
		self.close(tab).await;
	}

	async fn calls_functions(&mut self) {
		let (tab, page) = self.open("<h1>Example Domain</h1>").await;
		let call = |function| page.call(Realm::Page, function, default());
		// objects are plain data
		call(SuiteFunctions::PLAIN).await.unwrap().xpect_eq(value!({
			"count": 1, "items": [1, 2], "nested": {"flag": true}, "gone": null
		}));
		call(SuiteFunctions::NOTHING)
			.await
			.unwrap()
			.xpect_eq(Value::Null);
		// a promise is awaited
		call(SuiteFunctions::LATER)
			.await
			.unwrap()
			.xpect_eq(value!("later"));
		// an argument arrives as it was given
		let args =
			value!({"text": "a \"quote\"", "list": [1, 2.5, null, true]});
		page.call(Realm::Page, SuiteFunctions::ECHO, vec![
			args.clone(),
			"two".into(),
		])
		.await
		.unwrap()
		.xpect_eq(Value::List(vec![args, "two".into()]));
		page.find("h1")
			.await
			.call(Realm::Page, SuiteFunctions::TAG, vec!["!".into()])
			.await
			.unwrap()
			.xpect_eq(value!("H1!"));
		// what one throws is an error
		call(SuiteFunctions::THROW)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("boom");
		call(SuiteFunctions::REJECT)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("bang");
		self.close(tab).await;
	}

	async fn evaluates(&mut self) {
		let (tab, page) = self.open("<h1>Example Domain</h1>").await;
		if !page.supports(PageAbility::Evaluate) {
			Self::refuses(page.evaluate("1").await, PageAbility::Evaluate);
			return self.close(tab).await;
		}
		page.evaluate("document.querySelector('h1')?.textContent")
			.await
			.unwrap()
			.xpect_eq(value!("Example Domain"));
		// a script's last statement is its answer
		page.evaluate(
			"globalThis.count = 1; ({count, items: [1, 2], nested: {flag: true}, gone: null})",
		)
		.await
		.unwrap()
		.xpect_eq(value!({
			"count": 1, "items": [1, 2], "nested": {"flag": true}, "gone": null
		}));
		page.evaluate("undefined")
			.await
			.unwrap()
			.xpect_eq(Value::Null);
		// a promise is awaited
		page.evaluate(
			"new Promise(done => setTimeout(() => done('later'), 5))",
		)
		.await
		.unwrap()
		.xpect_eq(value!("later"));
		// what a script throws is an error
		page.evaluate("(() => { throw new Error('boom') })()")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("boom");
		self.close(tab).await;
	}

	async fn locates(&mut self) {
		let (tab, page) = self
			.open(
				r#"<ul><li>one</li><li>two</li><li>three</li></ul>
				<section><button>Send</button><button>Cancel</button></section>
				<p><span>nested text</span></p>"#,
			)
			.await;
		let mut texts = Vec::new();
		for item in page.find_all("li").await {
			texts.push(item.text_content().await.unwrap().unwrap());
		}
		texts.xpect_eq(vec!["one", "two", "three"]);
		// one node is one id
		let first = page.find("li").await;
		page.find_all("li").await[0]
			.node()
			.xpect_eq(first.node().clone());
		page.provider()
			.locate("li".into(), None, Some(2))
			.await
			.unwrap()
			.len()
			.xpect_eq(2);
		page.find("ul")
			.await
			.find_all("button")
			.await
			.len()
			.xpect_eq(0);
		page.locate("#absent").await.unwrap().len().xpect_eq(0);

		// text names the innermost element whose whole text it is
		page.find_text("nested text")
			.await
			.get_property("tagName")
			.await
			.unwrap()
			.xpect_eq(value!("SPAN"));
		page.locate(Locator::text("nested"))
			.await
			.unwrap()
			.len()
			.xpect_eq(0);

		// a find waits for what is yet to come
		page.call(Realm::Page, SuiteFunctions::APPEND, vec![
			"body".into(),
			"em".into(),
			"late".into(),
			100.into(),
		])
		.await
		.unwrap();
		page.find("em").await.xpect_text("late").await;

		// and names what never does, a bad selector failing at once
		let hasty = page.clone().with_timeout(Duration::from_millis(200));
		hasty
			.try_find("#never")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("#never");
		// an element waits as long as the page it was found from
		let start = Instant::now();
		hasty.find("em").await.try_find("#never").await.unwrap_err();
		(start.elapsed() < page.timeout()).xpect_true();
		let start = Instant::now();
		page.try_find("li[").await.unwrap_err();
		(start.elapsed() < page.timeout()).xpect_true();

		let send = Locator::role("button").named("Send");
		match page.supports(PageAbility::RoleLocator) {
			true => {
				page.find(&send).await.xpect_text("Send").await;
				page.find_all(Locator::role("button"))
					.await
					.len()
					.xpect_eq(2);
				page.locate(Locator::role("button").named("Absent"))
					.await
					.unwrap()
					.len()
					.xpect_eq(0);
			}
			false => Self::refuses(
				page.locate(&send).await,
				PageAbility::RoleLocator,
			),
		}

		// text hidden is no text rendered
		page.find("span")
			.await
			.call(Realm::Page, SuiteFunctions::HIDE, default())
			.await
			.unwrap();
		page.locate(Locator::text("nested text"))
			.await
			.unwrap()
			.len()
			.xpect_eq(0);

		// an element says so once its document has gone
		let next = self.page_url("Next", "<h1>Next</h1>").to_string();
		page.navigate(&next).await.unwrap();
		BrowserError::is_stale(&first.text_content().await.unwrap_err())
			.xpect_true();
		self.close(tab).await;
	}

	async fn keeps_beets_realm_apart(&mut self) {
		let (tab, page) = self
			.open(
				r#"<p id="price" title="$10">ten dollars</p>
				<script>
				globalThis.theirs = 'the page';
				const lie = { get: () => 'a lie', configurable: true };
				Object.defineProperty(document, 'title', lie);
				Object.defineProperty(Node.prototype, 'textContent', lie);
				Element.prototype.getAttribute = () => 'a lie';
				</script>"#,
			)
			.await;
		// the page's own scripts are lied to
		page.find("p")
			.await
			.call(Realm::Page, SuiteFunctions::ATTRIBUTE, vec!["title".into()])
			.await
			.unwrap()
			.xpect_eq(value!("a lie"));
		if !page.supports(PageAbility::IsolatedRealm) {
			Self::refuses(
				page.call(Realm::Beet, SuiteFunctions::NOTHING, default())
					.await,
				PageAbility::IsolatedRealm,
			);
			Self::refuses(
				page.provider().evaluate(Realm::Beet, "1".into()).await,
				PageAbility::IsolatedRealm,
			);
			return self.close(tab).await;
		}
		// the handles are not
		let price = page.find("#price").await;
		price.xpect_attr("title", "$10").await;
		price.xpect_text("ten dollars").await;
		page.title().await.unwrap().xpect_eq("Suite");
		// neither world holds the other's globals, over one document
		page.call(Realm::Beet, SuiteFunctions::SET_GLOBAL, vec![
			"beets".into(),
			"beet".into(),
		])
		.await
		.unwrap();
		for (realm, name) in [(Realm::Beet, "theirs"), (Realm::Page, "beets")] {
			page.call(realm, SuiteFunctions::GLOBAL, vec![name.into()])
				.await
				.unwrap()
				.xpect_eq(Value::Null);
		}
		page.call(Realm::Beet, SuiteFunctions::GLOBAL, vec!["beets".into()])
			.await
			.unwrap()
			.xpect_eq(value!("beet"));
		// and each writes where the other reads
		page.find("body")
			.await
			.set_attribute("data-by", "beet")
			.await
			.unwrap();
		page.call(Realm::Page, SuiteFunctions::MARKED_BY, default())
			.await
			.unwrap()
			.xpect_eq(value!("beet"));
		self.close(tab).await;
	}

	async fn outlines(&mut self) {
		let (tab, page) = self
			.open(
				r#"<h1>Guest <em>book</em></h1>
				<p>Is there <b>parking</b>?</p><p style="display:none">Unseen</p>
				<div style="visibility:hidden">Hidden<i style="visibility:visible">Shown</i></div>
				<a href="/rules">The rules</a>
				<form><label>Reply <textarea id="reply">Yes</textarea></label>
				<input type="password" value="hunter2" aria-label="Password">
				<input autocomplete="one-time-code" value="123456" placeholder="Code">
				<input name="otpCode" value="654321" aria-label="Six digits">
				<input name="opinion" value="Fine" aria-label="Opinion">
				<label><input type="checkbox" checked> Tell me</label>
				<select aria-label="Room"><option>One</option><option selected>Two</option></select>
				<button disabled>Send</button></form>
				<iframe title="Another page" srcdoc="Within"></iframe>
				<script>const unread = "script";</script>"#,
			)
			.await;
		let outline = page.outline().await.unwrap();
		outline
			.iter()
			.map(|item| {
				(
					item.role.as_str(),
					item.name.as_str(),
					item.value.as_deref(),
					item.secret,
					item.node.is_some(),
				)
			})
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("heading", "Guest book", None, false, false),
				("text", "Is there parking?", None, false, false),
				("text", "Shown", None, false, false),
				("link", "The rules", None, false, true),
				("textbox", "Reply", Some("Yes"), false, true),
				("textbox", "Password", None, true, true),
				("textbox", "Code", None, true, true),
				("textbox", "Six digits", None, true, true),
				("textbox", "Opinion", Some("Fine"), false, true),
				("checkbox", "Tell me", Some("checked"), false, true),
				("combobox", "Room", Some("Two"), false, true),
				("button", "Send", None, false, true),
				("frame", "Another page", None, false, false),
			]);
		outline
			.iter()
			.filter(|item| item.disabled)
			.count()
			.xpect_eq(1);
		// each names the element it is of, whose line is the same asked alone
		for item in outline.iter().filter(|item| item.node.is_some()) {
			page.element(item.node.clone().unwrap())
				.outline()
				.await
				.unwrap()
				.xpect_eq(item.clone());
		}
		self.close(tab).await;
	}

	async fn clicks_and_navigates(&mut self) {
		let landing = self.page_url("Landing", "<h1>Landing</h1>").to_string();
		let (tab, page) = self
			.open(&format!(
				r#"<p id="count">0</p>
				<div style="height:3000px"></div>
				<button id="inc">+</button>
				<div id="trusted"></div>
				<a id="go" href="{landing}">onward</a>
				<script>
				document.querySelector('#inc').addEventListener('click', (ev) => {{
					const count = document.querySelector('#count');
					count.textContent = Number(count.textContent) + 1;
					document.querySelector('#trusted').textContent = ev.isTrusted;
				}});
				</script>"#
			))
			.await;
		let count = page.find("#count").await;
		// out of view, so scrolled to
		page.find("#inc").await.click().await.unwrap();
		count.xpect_text("1").await;
		page.click("#inc").await.unwrap();
		count.xpect_text("2").await;
		page.find("#trusted")
			.await
			.xpect_text(&page.supports(PageAbility::TrustedInput).to_string())
			.await;

		page.click_text("onward").await.unwrap();
		// a url read straight after a click that navigates never errors on the
		// torn down document
		page.current_url().await.unwrap();
		page.wait_for_url(Self::DEADLINE, |url| url == landing)
			.await
			.unwrap()
			.xpect_eq(landing.clone());
		page.find("h1").await.xpect_text("Landing").await;
		// a predicate that never holds names where it got stuck
		page.wait_for_url(Duration::from_millis(200), |url| {
			url.ends_with("never.html")
		})
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains(&format!("still at {landing}"));

		let next = self.page_url("Next", "<h1>Next</h1>").to_string();
		page.navigate(&next).await.unwrap();
		page.xpect_url(&next).await.xpect_not_url(&landing).await;
		page.find("h1").await.xpect_text("Next").await;
		self.close(tab).await;
	}

	async fn types_text(&mut self) {
		let (tab, page) = self
			.open(
				r#"<input id="name"/><div id="out"></div><div id="trusted"></div>
				<script>
				const input = document.querySelector('#name');
				input.addEventListener('keydown', (ev) => {
					if (ev.key === 'Enter') {
						document.querySelector('#out').textContent = input.value;
						document.querySelector('#trusted').textContent = ev.isTrusted;
					}
				});
				</script>"#,
			)
			.await;
		let input = page.find("#name").await;
		input.type_text("hello beet").await.unwrap();
		input.xpect_value("hello beet").await;
		page.press(Key::Enter).await.unwrap();
		page.find("#out").await.xpect_text("hello beet").await;
		page.find("#trusted")
			.await
			.xpect_text(&page.supports(PageAbility::TrustedInput).to_string())
			.await;
		input.press(Key::Backspace).await.unwrap();
		input.xpect_value("hello bee").await;
		self.close(tab).await;
	}

	/// Typing appends: the click lands where it lands and the caret is moved
	/// to the end before the keys, so the text typed follows the text held,
	/// and the caret stays at the end of what was typed.
	async fn typing_appends(&mut self) {
		let (tab, page) = self
			.open(r#"<input id="name" value="Garden" style="width: 40em"/>"#)
			.await;
		let input = page.find("#name").await;
		// the caret at the start, where the click would otherwise leave it in a
		// wide field
		input
			.call(Realm::Page, SuiteFunctions::CARET_TO_START, default())
			.await
			.unwrap();
		input.type_text(" Party").await.unwrap();
		input.xpect_value("Garden Party").await;
		page.call(Realm::Page, SuiteFunctions::CARET, default())
			.await
			.unwrap()
			.as_u64()
			.unwrap()
			.xpect_eq("Garden Party".len() as u64);
		self.close(tab).await;
	}

	/// Type-ahead on a focused, closed select chooses the first option whose
	/// label starts with what was typed, and `change` fires for it as it does
	/// for a keyboard user.
	async fn picks_an_option(&mut self) {
		let (tab, page) = self
			.open(
				r#"<select id="pick">
					<option value="0">#0 main</option>
					<option value="1">#1 h1</option>
					<option value="10">#10 li</option>
					<option value="name">Name</option>
					<option value="nav">Navigator</option>
				</select>
				<div id="out"></div>
				<script>
				const pick = document.querySelector('#pick');
				pick.addEventListener('change', () => {
					document.querySelector('#out').textContent = pick.value;
				});
				</script>"#,
			)
			.await;
		let pick = page.find("#pick").await;
		pick.type_ahead("Na").await.unwrap();
		pick.xpect_value("name").await;
		page.find("#out").await.xpect_text("name").await;
		// a prefix shared by several options picks the first in order, from a
		// fresh session: the browser appends keys typed within a second of the
		// last to the same prefix
		time_ext::sleep(Duration::from_millis(1100)).await;
		pick.type_ahead("#1").await.unwrap();
		pick.xpect_value("1").await;
		page.find("#out").await.xpect_text("1").await;
		self.close(tab).await;
	}

	/// A secret types like text; what it typed is what the field holds.
	#[cfg(feature = "vault")]
	async fn types_a_secret(&mut self) {
		let (tab, page) =
			self.open(r#"<input id="pw" type="password"/>"#).await;
		let secret = Secret {
			name: "DEMO".into(),
			group: "default".into(),
			value: "hunter2".into(),
			record: default(),
		};
		let field = page.find("#pw").await;
		field.type_secret(&secret).await.unwrap();
		field.xpect_value("hunter2").await;
		self.close(tab).await;
	}

	async fn watches_across_a_navigation(&mut self) {
		let (tab, page) = self
			.open(r#"<ul id="posts"><li>one</li></ul><p>not a post</p>"#)
			.await;
		// a locator that cannot be is refused before anything is watched
		page.watch("li[").await.map(|_| ()).unwrap_err();

		let append = |text: &str| {
			let args =
				vec!["#posts".into(), "li".into(), text.into(), Value::Null];
			page.call(Realm::Page, SuiteFunctions::APPEND, args)
		};
		let mut changes = page.watch("#posts li").await.unwrap();
		let first = Self::next(&mut changes).await;
		Self::reads(&page, &first, "one").await;
		page.find("p")
			.await
			.set_inner_text("still not a post")
			.await
			.unwrap();
		append("two").await.unwrap();
		let second = Self::next(&mut changes).await;
		matches!(second, PageChange::Added(_)).xpect_true();
		Self::reads(&page, &second, "two").await;
		page.element(first.node().clone())
			.call(Realm::Page, SuiteFunctions::EDIT_TEXT, vec![
				"one, edited".into(),
			])
			.await
			.unwrap();
		Self::next(&mut changes)
			.await
			.xpect_eq(PageChange::TextChanged(first.node().clone()));
		Self::reads(&page, &first, "one, edited").await;

		// the page's next document is watched too
		let next = self.page_url("Next", r#"<ul id="posts"></ul>"#);
		page.navigate(&next.to_string()).await.unwrap();
		append("three").await.unwrap();
		let third = Self::next(&mut changes).await;
		matches!(third, PageChange::Added(_)).xpect_true();
		Self::reads(&page, &third, "three").await;

		// and the watch ends with the page
		self.close(tab).await;
		Self::within(changes.next()).await.xpect_none();
	}

	/// The node of `change` is an element holding `text`.
	async fn reads(page: &Page, change: &PageChange, text: &str) {
		page.element(change.node().clone()).xpect_text(text).await;
	}

	/// The next change, which must come.
	async fn next(changes: &mut PageChanges) -> PageChange {
		Self::within(changes.next()).await.unwrap().unwrap()
	}

	/// What `fut` answers within the deadline.
	async fn within<T>(fut: impl Future<Output = T>) -> T {
		beet_core::exports::futures_lite::future::or(fut, async {
			time_ext::sleep(Self::DEADLINE).await;
			panic!("nothing came within {:?}", Self::DEADLINE)
		})
		.await
	}

	async fn has_or_refuses_each_ability(&mut self) {
		let (tab, page) = self
			.open(
				r#"<h1 id="title" style="display:inline-block">Shot</h1>
				<script>document.cookie = 'beet_suite=kept'</script>"#,
			)
			.await;
		let png = |shot: &bytes::Bytes| {
			shot.starts_with(&[0x89, b'P', b'N', b'G']).xpect_true();
		};
		match page.supports(PageAbility::Viewport) {
			true => {
				page.set_viewport(640, 480).await.unwrap();
				page.call(Realm::Page, SuiteFunctions::VIEWPORT, default())
					.await
					.unwrap()
					.xpect_eq(value!([640, 480]));
			}
			false => Self::refuses(
				page.set_viewport(640, 480).await,
				PageAbility::Viewport,
			),
		}
		match page.supports(PageAbility::Screenshot) {
			true => {
				let viewport = page.screenshot().await.unwrap();
				png(&viewport);
				png(&page
					.screenshot_with_options(&ScreenshotOptions::full_page())
					.await
					.unwrap());
				let element =
					page.find("#title").await.screenshot().await.unwrap();
				png(&element);
				// the heading crops smaller than the whole viewport
				(element.len() < viewport.len()).xpect_true();
			}
			false => {
				Self::refuses(page.screenshot().await, PageAbility::Screenshot)
			}
		}
		match page.supports(PageAbility::Pdf) {
			true => {
				page.export_pdf()
					.await
					.unwrap()
					.starts_with(b"%PDF")
					.xpect_true();
				page.export_pdf_with_options(&PdfOptions {
					background: false,
					margin: PdfMargin {
						top: 2.0,
						bottom: 2.0,
						left: 1.5,
						right: 1.5,
					},
					orientation: PdfOrientation::Landscape,
					page_size: PdfPageSize::letter(),
					scale: 0.8,
					shrink_to_fit: false,
					page_ranges: vec!["1".to_string()],
				})
				.await
				.unwrap()
				.starts_with(b"%PDF")
				.xpect_true();
			}
			false => Self::refuses(page.export_pdf().await, PageAbility::Pdf),
		}
		match page.supports(PageAbility::Cookies) {
			true => {
				page.cookies()
					.await
					.unwrap()
					.get("beet_suite")
					.unwrap()
					.value()
					.xpect_eq("kept");
			}
			false => Self::refuses(page.cookies().await, PageAbility::Cookies),
		}
		self.close(tab).await;
	}

	/// `answer` is the refusal of a provider without `ability`.
	fn refuses<T>(answer: Result<T>, ability: PageAbility) {
		match answer
			.err()
			.and_then(|err| err.downcast_ref::<BrowserError>().cloned())
		{
			Some(BrowserError::Unsupported {
				ability: lacked, ..
			}) => {
				lacked.xpect_eq(ability);
			}
			other => panic!("expected {ability:?} refused, got {other:?}"),
		}
	}

	async fn keeps_tabs_as_children(&mut self) {
		let url = self.page_url("First", "<h1>First</h1>");
		let (first, page) = self.open_url(url.clone()).await;
		let (second, _) = self.open("<h1>Second</h1>").await;
		let at = |id: &TabId, url: &Url, title: &str| {
			let wanted = Tab {
				id: id.clone(),
				url: url.clone(),
				title: title.into(),
			};
			move |tabs: &[(Tab, Page)]| {
				tabs.iter().any(|(tab, _)| *tab == wanted).then_some(())
			}
		};
		self.until_tabs("First", at(&first, &url, "First")).await;

		// moved, the tab is the same entity elsewhere
		let moved = self.page_url("Moved", "<h1>Moved</h1>");
		page.navigate(&moved.to_string()).await.unwrap();
		self.until_tabs("Moved", at(&first, &moved, "Moved")).await;
		let has = |tabs: &[(Tab, Page)], id: &TabId| {
			tabs.iter().filter(|(tab, _)| tab.id == *id).count()
		};
		has(&self.tabs(), &first).xpect_eq(1);
		has(&self.tabs(), &second).xpect_eq(1);

		// closed, it goes and the other stays
		self.close(first.clone()).await;
		self.until_tabs("closed tab", |tabs| {
			(has(tabs, &first) == 0).then_some(())
		})
		.await;
		has(&self.tabs(), &second).xpect_eq(1);
		self.close(second.clone()).await;
		self.until_tabs("second closed tab", |tabs| {
			(has(tabs, &second) == 0).then_some(())
		})
		.await;
		// its page has nothing left to answer with
		page.title().await.unwrap_err();
	}
}

/// The [`FUNCTIONS`] the suite asks of a page.
struct SuiteFunctions;

impl SuiteFunctions {
	const PLAIN: PageFunction = PageFunction::new(
		"suite/plain",
		"function(){ return {count: 1, items: [1, 2], nested: {flag: true}, gone: null}; }",
	);
	const NOTHING: PageFunction =
		PageFunction::new("suite/nothing", "function(){}");
	const LATER: PageFunction = PageFunction::new(
		"suite/later",
		"function(){ return new Promise(done => setTimeout(() => done('later'), 5)); }",
	);
	const ECHO: PageFunction =
		PageFunction::new("suite/echo", "function(...args){ return args; }");
	const TAG: PageFunction = PageFunction::new(
		"suite/tag",
		"async function(suffix){ return this.tagName + suffix; }",
	);
	const THROW: PageFunction = PageFunction::new(
		"suite/throw",
		"function(){ throw new Error('boom'); }",
	);
	const REJECT: PageFunction = PageFunction::new(
		"suite/reject",
		"function(){ return Promise.reject(new Error('bang')); }",
	);
	const APPEND: PageFunction = PageFunction::new(
		"suite/append",
		"function(parent, tag, textContent, delay){
			const add = () => document.querySelector(parent)
				.append(Object.assign(document.createElement(tag), {textContent}));
			if (delay) setTimeout(add, delay); else add();
		}",
	);
	const HIDE: PageFunction = PageFunction::new(
		"suite/hide",
		"function(){ this.style.display = 'none'; }",
	);
	const ATTRIBUTE: PageFunction = PageFunction::new(
		"suite/attribute",
		"function(name){ return this.getAttribute(name); }",
	);
	const GLOBAL: PageFunction = PageFunction::new(
		"suite/global",
		"function(name){ return globalThis[name]; }",
	);
	const SET_GLOBAL: PageFunction = PageFunction::new(
		"suite/set-global",
		"function(name, value){ globalThis[name] = value; }",
	);
	const MARKED_BY: PageFunction = PageFunction::new(
		"suite/marked-by",
		"function(){ return document.body.dataset.by; }",
	);
	const CARET_TO_START: PageFunction = PageFunction::new(
		"suite/caret-to-start",
		"function(){ this.setSelectionRange(0, 0); }",
	);
	const CARET: PageFunction = PageFunction::new(
		"suite/caret",
		"function(){ return document.activeElement.selectionStart; }",
	);
	const EDIT_TEXT: PageFunction = PageFunction::new(
		"suite/edit-text",
		"function(text){ this.firstChild.data = text; }",
	);
	const VIEWPORT: PageFunction = PageFunction::new(
		"suite/viewport",
		"function(){ return [innerWidth, innerHeight]; }",
	);
}
