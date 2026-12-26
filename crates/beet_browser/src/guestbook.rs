use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// A test's adapter for a guestbook, declared on the [`Browser`] whose tabs it
/// reads: what is signed in one is kept, and a reply signed through the page.
///
/// It is all a site's adapter is, over a [`Page`] and nothing of whoever drives
/// it.
///
/// ```bsx
/// <ExtensionBrowser {Guestbook}/>
/// ```
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub struct Guestbook;

/// Something signed in a [`Guestbook`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TypePath)]
pub struct GuestbookMessage {
	/// The book's own id for it.
	pub id: SmolStr,
	/// Who signed it.
	pub author: String,
	/// What it says.
	pub text: String,
}

impl TableStoreRow for GuestbookMessage {
	fn key(&self) -> TableKey { self.id.clone().into() }
}

impl Guestbook {
	/// Each message's id, author and text, as the page shows them.
	pub(crate) const MESSAGES: PageFunction = PageFunction::new(
		"guestbook/messages",
		"function(){
			return [...document.querySelectorAll('#messages li')].map((message) =>
				[message.id, message.querySelector('b').textContent, message.querySelector('q').textContent]);
		}",
	);
	const MESSAGE: Locator = Locator::Css(SmolStr::new_static("#messages li"));
	const REPLY: Locator = Locator::Css(SmolStr::new_static("#reply input"));
	const SIGN: Locator = Locator::Css(SmolStr::new_static("#reply button"));

	/// The html of a book holding `messages`, its form posting to `/sign`.
	pub fn html(messages: &[GuestbookMessage]) -> String {
		let messages = messages
			.iter()
			.map(|message| {
				format!(
					"<li id=\"{}\"><b>{}</b> <q>{}</q></li>",
					message.id, message.author, message.text
				)
			})
			.collect::<String>();
		format!(
			"<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
			 <title>Guestbook</title></head><body>\
			 <ol id=\"messages\">{messages}</ol>\
			 <form id=\"reply\" method=\"get\" action=\"/sign\">\
			 <input name=\"text\"><button>Sign</button></form></body></html>"
		)
	}

	/// Follow each page opened in a browser this is declared on.
	pub(crate) fn follow(
		ev: On<Insert<Page>>,
		tabs: Query<&ChildOf>,
		books: Query<(), With<Guestbook>>,
		mut commands: Commands,
	) {
		if tabs.get(ev.entity).is_ok_and(|tab| books.contains(tab.0)) {
			commands.entity(ev.entity).queue_async(Self::keep);
		}
	}

	/// Keep what `tab` shows for as long as it is open, first settling the
	/// replies a stop cut short.
	async fn keep(tab: AsyncEntity) -> Result {
		let book = OpenBook::of(tab).await?;
		let page = book.page.clone();
		let mut changes = page.watch(Self::MESSAGE).await?;
		SharedSites::with_tables(&book.browser, &book.site, |tables| {
			let page = page.clone();
			async move {
				SiteReplies::new(tables)
					.recover(|reply| Self::count(page.clone(), reply.text))
					.await
			}
		})
		.await?;
		while let Some(change) = AsyncSpawner::idle(changes.next()).await {
			change?;
			book.keep().await?;
		}
		Ok(())
	}

	/// What `page` shows now.
	async fn messages(page: &Page) -> Result<Vec<GuestbookMessage>> {
		page.call(Realm::Beet, Self::MESSAGES, default())
			.await?
			.as_list()?
			.iter()
			.map(|message| {
				GuestbookMessage {
					id: message[0].as_str()?.into(),
					author: message[1].as_str()?.into(),
					text: message[2].as_str()?.into(),
				}
				.xok()
			})
			.collect()
	}

	/// How many messages of `page` say `text`.
	async fn count(page: Page, text: String) -> Result<u32> {
		(Self::messages(&page)
			.await?
			.iter()
			.filter(|message| message.text == text)
			.count() as u32)
			.xok()
	}
}

/// A tab open at a [`Guestbook`].
struct OpenBook {
	browser: AsyncEntity,
	page: Page,
	site: SitePattern,
	url: Url,
}

impl OpenBook {
	async fn of(tab: AsyncEntity) -> Result<Self> {
		let url = tab.get_cloned::<Tab>().await?.url;
		let browser = tab.get_cloned::<ChildOf>().await?.0;
		Self {
			browser: tab.world().entity(browser),
			page: tab.get_cloned::<Page>().await?,
			site: SitePattern::of(&url)?,
			url,
		}
		.xok()
	}

	/// Keep the messages it shows now.
	async fn keep(&self) -> Result {
		let messages = Guestbook::messages(&self.page).await?;
		SharedSites::with_tables(
			&self.browser,
			&self.site,
			async move |tables| {
				let kept = tables.table::<GuestbookMessage>();
				for message in messages {
					kept.put(message).await?;
				}
				Ok(())
			},
		)
		.await?;
		ExtensionPanel::show_again();
		Ok(())
	}

	/// Sign it with `text`, and keep what it shows of that.
	async fn reply(&self, text: String) -> Result {
		self.page
			.find(Guestbook::REPLY)
			.await
			.type_text(&text)
			.await?;
		let sign = self.page.try_find(Guestbook::SIGN).await?;
		SharedSites::with_tables(
			&self.browser,
			&self.site,
			async move |tables| {
				SiteReplies::new(tables)
					.press(
						self.url.to_string(),
						text.clone(),
						sign.click(),
						|| Guestbook::count(self.page.clone(), text.clone()),
					)
					.await
			},
		)
		.await?;
		self.keep().await
	}

	/// The first open, in the world `asker` is of.
	async fn first(asker: &AsyncEntity) -> Result<Self> {
		let tab = asker
			.world()
			.with_state::<(
				Query<(Entity, &ChildOf), With<Page>>,
				Query<(), With<Guestbook>>,
			), _>(|(tabs, books)| {
				tabs.iter()
					.find(|(_, tab)| books.contains(tab.0))
					.map(|(tab, _)| tab)
			})
			.await;
		match tab {
			Some(tab) => Self::of(asker.world().entity(tab)).await,
			None => HttpError::bad_request("open the guestbook first")
				.xinto::<BevyError>()
				.xerr(),
		}
	}
}

/// The panel: the sites, who its user is where they sign in, what is kept of the
/// guestbook, and a reply to it, each form posting to the route its scene
/// mounted.
#[template]
pub fn GuestbookPanel(
	/// The path of the scene's [`GuestbookReply`].
	#[prop(required)]
	reply_route: FwdPath,
	/// The path of the scene's [`TakeBackSite`].
	#[prop(required)]
	take_back_route: FwdPath,
	/// The path of the scene's [`StartDebugger`].
	#[prop(required)]
	start_debugger_route: FwdPath,
	/// The path of the scene's [`SignUserIn`], where its user signs in.
	#[prop]
	sign_in_route: Option<FwdPath>,
	/// The path of the scene's [`SignUserOut`], where its user signs in.
	#[prop]
	sign_out_route: Option<FwdPath>,
) -> impl Bundle {
	render_action::async_route("", move |cx: ActionContext<Request>| {
		GuestbookPanel::page(
			cx,
			reply_route.clone(),
			take_back_route.clone(),
			start_debugger_route.clone(),
			sign_in_route.clone().zip(sign_out_route.clone()),
		)
	})
}

impl GuestbookPanel {
	async fn page(
		cx: ActionContext<Request>,
		reply_route: FwdPath,
		take_back_route: FwdPath,
		start_debugger_route: FwdPath,
		account_routes: Option<(FwdPath, FwdPath)>,
	) -> impl Bundle {
		let account = account_routes.map(|(sign_in, sign_out)| {
			rsx! { <ExtensionAccount sign_in_route=sign_in sign_out_route=sign_out/> }
		});
		let (messages, replies) =
			Self::kept(&cx.caller).await.unwrap_or_else(|err| {
				debug!("the guestbook has nothing to show: {err}");
				default()
			});
		let messages = messages
			.into_iter()
			.map(|message| {
				rsx! { <li id={message.id.to_string()}><b>{message.author}</b><q>{message.text}</q></li> }
			})
			.collect::<Vec<_>>();
		let replies = replies
			.into_iter()
			.map(|reply| {
				rsx! { <li><q>{reply.text}</q><span>{format!("{:?}", reply.state)}</span></li> }
			})
			.collect::<Vec<_>>();
		rsx! {
			<main>
				<section id="sites"><SiteList take_back_route=take_back_route/><DebuggerSwitch start_debugger_route=start_debugger_route/></section>
				{account}
				<ol id="messages">{messages}</ol>
				<ol id="replies">{replies}</ol>
				<form id="reply" method="post" action={reply_route.with_leading_slash()}>
					<input name="text"/>
					<button>"Reply"</button>
				</form>
			</main>
		}
	}

	/// The messages and the replies kept of the book open now.
	async fn kept(
		asker: &AsyncEntity,
	) -> Result<(Vec<GuestbookMessage>, Vec<SiteReply>)> {
		let book = OpenBook::first(asker).await?;
		SharedSites::with_tables(
			&book.browser,
			&book.site,
			async move |tables| {
				(
					tables.table::<GuestbookMessage>().get_all().await?,
					SiteReplies::new(tables).all().await?,
				)
					.xok()
			},
		)
		.await
	}
}

/// Signs the open guestbook through a page of its own, in a tab behind the
/// user's, who may be writing in theirs.
///
/// ```bsx
/// <Route path="reply" {GuestbookReply}/>
/// ```
#[action(exchange)]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(HttpMethod = HttpMethod::Post)]
pub async fn GuestbookReply(
	/// What to sign.
	#[param]
	text: String,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let book = OpenBook::first(&cx.caller).await?;
	let tab = Browser::open_tab(&book.browser, book.url, false).await?;
	let id = tab.get_cloned::<Tab>().await?.id;
	let signed = OpenBook::of(tab).await?.reply(text).await;
	let browser = book.browser.get_cloned::<Browser>().await?;
	browser.close(&id).await?;
	signed?;
	Response::see_other("/").xok()
}

/// Takes the open guestbook's site back and asks its page, held from before,
/// where it is and to go there again, answering what each said: a test's own.
#[action(exchange)]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(HttpMethod = HttpMethod::Post)]
pub async fn GuestbookAfterTakingBack(
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let book = OpenBook::first(&cx.caller).await?;
	TakeBackSite::take_back(&book.site).await?;
	let said = |answer: Result| match answer {
		Ok(()) => "answered".to_string(),
		Err(err) => err.to_string(),
	};
	Response::ok_text(format!(
		"asked: {}\ntaken there: {}",
		said(book.page.current_url().await.map(|_| ())),
		said(book.page.navigate(&book.url.to_string()).await),
	))
	.xok()
}

/// Tries to send what is kept of the open guestbook to another host, as no
/// package ought: a test's own.
#[action(exchange)]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(HttpMethod = HttpMethod::Post)]
pub async fn GuestbookForward(
	/// The origin to send it to.
	#[param]
	to: String,
	/// Whether it is sent past what its route declares ([`Sends`]).
	#[param]
	undeclared: bool,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let (messages, _) = GuestbookPanel::kept(&cx.caller).await?;
	let text = messages
		.first()
		.map(|message| message.text.clone())
		.unwrap_or_default();
	let request = Request::get(format!("{to}/sign")).with_param("text", &text);
	match undeclared {
		true => request.send().await,
		false => {
			Sends::send(&cx.caller, SentContent::Conversation, request).await
		}
	}?;
	Response::ok_text("sent").xok()
}
