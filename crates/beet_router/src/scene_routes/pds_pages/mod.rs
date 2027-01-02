//! [`PdsPages`]: where a person signs in to a PDS, begins an account and
//! looks after it.
mod account_page;
mod authorize_page;
mod create_page;
mod group_page;
mod own_key_field;
mod pds_visitor;
mod reset_page;
mod widgets;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;
use pds_visitor::*;
pub(crate) use widgets::pds_page_rules;

/// `<PdsPages/>`: the pages of the [`PdsService`] above it, or the only one,
/// beside its `<ServePds/>`:
///
/// ```bsx
/// <Router {Layout(Template("PageShell"))}>
/// 	<ServePds/>
/// 	<PdsPages/>
/// </Router>
/// ```
///
/// - `/oauth/authorize`, where an app sends a person to be let in
/// - `/account/create`, where they begin an account
/// - `/account/create-group`, where they found a group, on a host of groups
///   ([`GroupHost`])
/// - `/account/reset`, where they choose a new password by email
/// - `/account`, where they see and end each sign in, their own account's and
///   any they let act as a group, make app passwords, change their password
///   and address, hold a key of their own, move out and delete it all
///
/// Nobody signs in to a group: where an app asks to act as one, a member
/// signs in as themself, at their own host where that is another
/// ([`PdsHost::send_elsewhere`]).
///
/// Each is a plain form that works without a script but for making a key,
/// which a person's own browser does. Styled as the router's layout has it,
/// so a host looks as its operator likes.
#[template]
pub fn PdsPages() -> impl Bundle {
	let page = |path: &str, page: PdsPageKind| {
		(
			route::exchange(
				path,
				Action::<Request, Response>::new_async(
					async move |cx: ActionContext<Request>| {
						PdsVisitor::answer(cx, page).await
					},
				),
			),
			RouteMeta {
				visibility: RouteVisibility::Unlisted,
				..default()
			},
		)
	};
	children![
		page(PdsHost::AUTHORIZE_PATH, PdsPageKind::Authorize),
		page(PdsVisitor::CREATE, PdsPageKind::Create),
		page(PdsVisitor::GROUP, PdsPageKind::Group),
		page(PdsHost::ELSEWHERE_CALLBACK_PATH, PdsPageKind::Returned),
		route::exchange(
			PdsHost::ELSEWHERE_METADATA_PATH,
			Action::<Request, Response>::new_async(
				async move |cx: ActionContext<Request>| {
					let host = PdsService::host(&cx.caller).await?;
					Response::with_json(&host.elsewhere_metadata())
				},
			),
		),
		page(PdsVisitor::RESET, PdsPageKind::Reset),
		page(PdsVisitor::ACCOUNT, PdsPageKind::Account),
	]
}

#[cfg(all(
	test,
	feature = "testing",
	feature = "http",
	feature = "sqlite",
	not(target_arch = "wasm32")
))]
mod test {
	use super::pds_visitor::PdsVisitor;
	use crate::testing::ServedPds;
	use alloc::sync::Arc;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A browser at a host, holding the cookies it is given and following
	/// nothing by itself.
	#[derive(Clone)]
	struct Browser {
		host: String,
		cookies: Arc<std::sync::Mutex<HashMap<String, String>>>,
	}

	/// What a page answered.
	struct Page {
		status: StatusCode,
		/// Where it sends the browser.
		location: String,
		text: String,
		headers: HeaderMap,
	}

	impl Browser {
		fn new(served: &ServedPds) -> Self {
			Self {
				host: served.url.clone(),
				cookies: default(),
			}
		}

		async fn send(&self, mut request: Request) -> Page {
			let headers = request.request_parts_mut().headers_mut();
			headers.set_raw("accept", "text/html");
			let cookies = self
				.cookies
				.lock()
				.unwrap()
				.iter()
				.map(|(name, text)| format!("{name}={text}"))
				.collect::<Vec<_>>();
			if !cookies.is_empty() {
				headers.set_raw("cookie", cookies.join("; "));
			}
			let response = request
				.with_redirects(Redirects::None)
				.send()
				.await
				.unwrap();
			let status = response.status();
			let headers = response.response_parts().headers.clone();
			for cookie in headers.get_raw("set-cookie").into_iter().flatten() {
				let held = cookie.split(';').next().unwrap();
				let (name, text) = held.split_once('=').unwrap();
				self.cookies
					.lock()
					.unwrap()
					.insert(name.into(), text.into());
			}
			Page {
				status,
				location: headers
					.first_raw("location")
					.unwrap_or_default()
					.to_string(),
				text: response.text().await.unwrap(),
				headers,
			}
		}

		fn url(&self, path: &str) -> String {
			match path.starts_with("http") {
				true => path.to_string(),
				false => format!("{}{path}", self.host),
			}
		}

		async fn open(&self, path: &str) -> Page {
			self.send(Request::get(self.url(path))).await
		}

		/// Fill the form at `path` that does `act`, sent from `origin`.
		async fn post_from(
			&self,
			origin: &str,
			path: &str,
			act: &str,
			fields: &[(&str, &str)],
		) -> Page {
			let body = fields
				.iter()
				.chain([&("do", act)])
				.map(|(name, value)| {
					format!("{name}={}", percent_ext::encode(value, ""))
				})
				.collect::<Vec<_>>()
				.join("&");
			let mut request = Request::post(self.url(path)).with_body(body);
			let headers = request.request_parts_mut().headers_mut();
			headers
				.set_raw("content-type", "application/x-www-form-urlencoded");
			headers.set_raw("origin", origin);
			self.send(request).await
		}

		async fn post(
			&self,
			path: &str,
			act: &str,
			fields: &[(&str, &str)],
		) -> Page {
			self.post_from(&self.host, path, act, fields).await
		}

		/// Begin `handle` as `email`, answering where they are sent.
		async fn sign_up(
			&self,
			served: &ServedPds,
			email: &str,
			handle: &str,
			password: &str,
		) -> Page {
			self.post(PdsVisitor::CREATE, "send", &[("email", email)])
				.await
				.text
				.xpect_contains("A message is on its way");
			let begun = self
				.post(PdsVisitor::CREATE, "begin", &[
					("email", email),
					("code", &served.code_for(email).await),
					("handle", handle),
					("password", password),
				])
				.await;
			if begun.status.is_client_error() || begun.status.is_server_error()
			{
				panic!("{} refused: {}", begun.status, begun.text);
			}
			begun
		}
	}

	const EMAIL: &str = "ada@example.com";
	const PASSWORD: &str = "seven quiet lanterns";

	/// A person begins an account, forgets their password and gets back in,
	/// which ends every other sign in.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn signs_up_and_gets_back_in() {
		let served = ServedPds::spawn().await;
		let browser = Browser::new(&served);
		let page = browser.open(PdsVisitor::ACCOUNT).await;
		page.status.xpect_eq(StatusCode::OK);
		page.text
			.xpect_contains("Handle or email address")
			.xpect_contains(PdsVisitor::CREATE);
		page.headers
			.first_raw("cache-control")
			.unwrap()
			.xpect_contains("no-store");
		page.headers
			.first_raw("x-frame-options")
			.unwrap()
			.xpect_eq("DENY");

		browser
			.open(PdsVisitor::CREATE)
			.await
			.text
			.xpect_contains("Your account will be kept by")
			.xpect_contains("You can move to another host");
		let page = browser.sign_up(&served, EMAIL, "ada", PASSWORD).await;
		page.status.xpect_eq(StatusCode::SEE_OTHER);
		page.location.xpect_eq(PdsVisitor::ACCOUNT);
		browser
			.open(PdsVisitor::ACCOUNT)
			.await
			.text
			.xpect_contains("ada.pds.example")
			.xpect_contains("This browser")
			.xpect_contains(EMAIL);

		// from another browser, having forgotten it
		let other = Browser::new(&served);
		let page = other
			.post(PdsVisitor::ACCOUNT, "sign-in", &[
				("name", EMAIL),
				("password", "seven quiet candles"),
			])
			.await;
		page.status.xpect_eq(StatusCode::UNAUTHORIZED);
		// a page's title is the first a screen reader says of it
		page.text
			.xpect_contains(r#"role="alert""#)
			.xpect_contains("<title>no account here signs in");
		served.mail.sent().len().xpect_eq(1);
		other
			.post(PdsVisitor::RESET, "send", &[("email", EMAIL)])
			.await
			.text
			.xpect_contains("If an account here has the address");
		while served.mail.sent().len() < 2 {
			time_ext::sleep_millis(20).await;
		}
		other
			.post(PdsVisitor::RESET, "choose", &[
				("code", &served.code_for(EMAIL).await),
				("password", "nine loud lanterns"),
			])
			.await
			.location
			.xpect_eq(PdsVisitor::ACCOUNT);
		other
			.open(PdsVisitor::ACCOUNT)
			.await
			.text
			.xpect_contains("ada.pds.example");
		// and the first is signed out
		browser
			.open(PdsVisitor::ACCOUNT)
			.await
			.text
			.xpect_contains("Handle or email address");
	}

	/// A form counts only from the host's own page, and only for whoever is
	/// signed in.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn refuses_a_stray_form() {
		let served = ServedPds::spawn().await;
		let browser = Browser::new(&served);
		browser.sign_up(&served, EMAIL, "ada", PASSWORD).await;
		for origin in ["https://elsewhere.example", "null"] {
			browser
				.post_from(origin, PdsVisitor::ACCOUNT, "app-password", &[(
					"name", "stolen",
				)])
				.await
				.status
				.xpect_eq(StatusCode::FORBIDDEN);
		}
		let page = Browser::new(&served)
			.post(PdsVisitor::ACCOUNT, "app-password", &[("name", "stolen")])
			.await;
		page.status.xpect_eq(StatusCode::UNAUTHORIZED);
		// theirs is shown the once
		browser
			.post(PdsVisitor::ACCOUNT, "app-password", &[("name", "phone")])
			.await
			.text
			.xpect_contains("shown this once")
			.xpect_contains("phone")
			.contains("stolen")
			.xpect_false();
		let sign_out = browser.post(PdsVisitor::ACCOUNT, "sign-out", &[]).await;
		sign_out.status.xpect_eq(StatusCode::SEE_OTHER);
		browser
			.open(PdsVisitor::ACCOUNT)
			.await
			.text
			.contains("ada.pds.example")
			.xpect_false();
	}

	/// An app sends a person here, who sees what it asks and lets it in, then
	/// ends it.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn lets_an_app_in() {
		let served = ServedPds::spawn().await;
		let browser = Browser::new(&served);
		browser.sign_up(&served, EMAIL, "ada", PASSWORD).await;
		let did = Did::parse(
			&Request::get(format!(
				"{}/xrpc/com.atproto.identity.resolveHandle?handle=ada.pds.example",
				served.url
			))
			.send()
			.await
			.unwrap()
			.json::<Value>()
			.await
			.unwrap()["did"]
				.as_str()
				.unwrap(),
		)
		.unwrap();
		// one who began an account of their own on the way, still asked for
		// ada's
		let other = Browser::new(&served);
		other
			.sign_up(&served, "ben@example.com", "ben", PASSWORD)
			.await;
		let (visitor, account) = (Browser::new(&served), did.clone());
		let pds = served
			.sign_in_by(&did, move |page| {
				let (visitor, account) = (visitor.clone(), account.clone());
				let other = other.clone();
				Box::pin(async move {
					let url = Url::parse(&page)?;
					let uri = url.get_param("request_uri").unwrap().to_string();
					other
						.open(&page)
						.await
						.text
						.xpect_contains("You are signed in here as")
						.xpect_contains("ben.pds.example")
						.xpect_contains("go back to the app");
					visitor
						.open(&page)
						.await
						.text
						.xpect_contains("Only type its password on this page")
						.xpect_contains("<title>Sign in")
						.xnot()
						.xpect_contains("You are signed in here as");
					let next = visitor
						.post(PdsHost::AUTHORIZE_PATH, "sign-in", &[
							("request_uri", &uri),
							("name", "ada.pds.example"),
							("password", PASSWORD),
						])
						.await
						.location;
					visitor
						.open(&next)
						.await
						.text
						.xpect_contains("<title>Allow ")
						.xpect_contains("It asks to:")
						.xpect_contains("know who you are")
						.xpect_contains("ada.pds.example");
					// what another account said yes to is not this one's
					visitor
						.post(PdsHost::AUTHORIZE_PATH, "allow", &[
							("request_uri", &uri),
							("account", "did:plc:someoneelse"),
						])
						.await
						.status
						.xpect_eq(StatusCode::BAD_REQUEST);
					let allowed = visitor
						.post(PdsHost::AUTHORIZE_PATH, "allow", &[
							("request_uri", &uri),
							("account", account.as_str()),
						])
						.await;
					allowed.status.xpect_eq(StatusCode::SEE_OTHER);
					// gone back to, the page says what to do as a page does
					let lapsed = visitor.open(&page).await;
					lapsed.status.xpect_eq(StatusCode::BAD_REQUEST);
					lapsed
						.text
						.xpect_contains(
							"<title>the app&apos;s request has lapsed",
						)
						.xpect_contains(
							"<h1>This page can&apos;t be shown</h1>",
						)
						.xpect_contains(PdsVisitor::ACCOUNT);
					allowed.location.xok()
				})
			})
			.await;
		let write = async || {
			pds.put_record(
				&nsid!("com.example.note"),
				Rkeyed::new(
					Rkey::parse("one").unwrap(),
					value!({ "text": "hello" }).try_into().unwrap(),
				),
			)
			.await
		};
		write().await.unwrap();
		browser
			.post(PdsVisitor::ACCOUNT, "end-others", &[])
			.await
			.text
			.xpect_contains("Every sign in but this one has ended");
		write().await.unwrap_err();
	}

	/// The records an app keeps itself are asked for in plain words, each
	/// call behind `Details`, and one of another's is a line of its own.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn asks_for_kept_records_plainly() {
		let served = ServedPds::spawn().await;
		let browser = Browser::new(&served);
		browser.sign_up(&served, EMAIL, "ada", PASSWORD).await;
		let encode = |text: &str| percent_ext::encode(text, "");
		let call = |method: Nsid, host: &str| {
			format!(
				" rpc:{method}?aud={}",
				encode(&RecordsClient::service(host))
			)
		};
		let app = "127.0.0.1:8340";
		let redirect = format!("http://{app}/callback");
		let scope = format!(
			"atproto{}{}{}",
			call(RecordsClient::GET_RECORD, app),
			call(RecordsClient::CHANGE_RECORD, app),
			call(RecordsClient::GET_RECORD, "garden.example"),
		);
		let client = format!(
			"{}?redirect_uri={}&scope={}",
			OAuthPublic::ORIGIN,
			encode(&redirect),
			encode(&scope)
		);
		let body = [
			("client_id", client.as_str()),
			("redirect_uri", &redirect),
			("scope", &scope),
			("response_type", "code"),
			("code_challenge", "a-challenge"),
			("code_challenge_method", "S256"),
		]
		.map(|(name, value)| format!("{name}={}", encode(value)))
		.join("&");
		let answer = Request::post(browser.url("/oauth/par"))
			.with_body(body)
			.send()
			.await
			.unwrap()
			.into_result()
			.await
			.unwrap()
			.json::<Value>()
			.await
			.unwrap();
		let page = browser
			.open(&format!(
				"{}?request_uri={}&client_id={}",
				PdsHost::AUTHORIZE_PATH,
				encode(answer["request_uri"].as_str().unwrap()),
				encode(&client)
			))
			.await
			.text;
		let (plain, exact) = page.split_once("<details").unwrap();
		plain
			.xpect_contains(
				"read and change what it keeps for you at 127.0.0.1",
			)
			.contains("org.beet.records")
			.xpect_false();
		let (exact, others) = exact.split_once("</details>").unwrap();
		exact
			.xpect_contains("call org.beet.records.getRecord of")
			.xpect_contains("call org.beet.records.changeRecord of");
		others.xpect_contains(
			"call org.beet.records.getRecord of \
			 did:web:garden.example#beet_records as you",
		);
	}

	/// A key of the person's own is added by the code they are sent, and then
	/// removed by another.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn holds_a_key_of_their_own() {
		let served = ServedPds::spawn().await;
		let browser = Browser::new(&served);
		browser.sign_up(&served, EMAIL, "ada", PASSWORD).await;
		let key = OwnKey::generate().unwrap().did_key().to_string();
		for (act, held) in [("key", true), ("remove-key", false)] {
			let sent = served.mail.sent().len();
			browser
				.post(PdsVisitor::ACCOUNT, "send-identity", &[])
				.await
				.text
				.xpect_contains("Make a key on this device");
			served.mail.sent().len().xpect_eq(sent + 1);
			let fields = |code: &'static str| {
				[("key", key.clone()), ("code", code.to_string())]
			};
			let post = async |fields: [(&str, String); 2]| {
				let fields =
					fields.each_ref().map(|(name, value)| (*name, &**value));
				browser.post(PdsVisitor::ACCOUNT, act, &fields).await
			};
			let wrong = post(fields("0000-0000-0000")).await;
			wrong.status.xpect_eq(StatusCode::BAD_REQUEST);
			let mut right = fields("");
			right[1].1 = served.code_for(EMAIL).await;
			post(right).await.status.xpect_eq(StatusCode::OK);
			browser
				.open(PdsVisitor::ACCOUNT)
				.await
				.text
				.contains(&key)
				.xpect_eq(held);
		}
	}

	const GARDEN: &str = "garden.pds.example";

	/// The did of an account the operator begins, or a group they found, by
	/// `verb`.
	async fn made(served: &ServedPds, verb: &str) -> Did {
		Did::parse(&served.verb(verb).await).unwrap()
	}

	/// An app asking to act as a group is let in by one of its members, signed
	/// in as themself, and by nobody else.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_member_lets_an_app_act_as_a_group() {
		let served = ServedPds::spawn().await;
		for name in ["ada", "bob"] {
			Browser::new(&served)
				.sign_up(
					&served,
					&format!("{name}@example.com"),
					name,
					PASSWORD,
				)
				.await;
		}
		let group = made(
			&served,
			&format!(
				"group/create/{GARDEN}?founder=ada.pds.example&name=Garden"
			),
		)
		.await;
		// nobody is ever signed in as the group itself
		let browser = Browser::new(&served);
		let sign_in = async |path: &str, uri: &str, name: &str| {
			browser
				.post(path, "sign-in", &[
					("request_uri", uri),
					("name", name),
					("password", PASSWORD),
				])
				.await
		};
		let page = sign_in(PdsVisitor::ACCOUNT, "", GARDEN).await;
		page.status.xpect_eq(StatusCode::FORBIDDEN);
		page.text
			.xpect_contains("is a group, which nobody signs in to");

		let (visitor, asked) = (browser.clone(), group.clone());
		let garden = served
			.sign_in_by(&group, move |page| {
				let (visitor, group) = (visitor.clone(), asked.clone());
				Box::pin(async move {
					let uri = Url::parse(&page)?
						.get_param("request_uri")
						.unwrap()
						.to_string();
					let member = async |name: &str| {
						let next = visitor
							.post(PdsHost::AUTHORIZE_PATH, "sign-in", &[
								("request_uri", &uri),
								("name", name),
								("password", PASSWORD),
							])
							.await
							.location;
						visitor.open(&next).await.text
					};
					let allow = async |did: &str| {
						visitor
							.post(PdsHost::AUTHORIZE_PATH, "allow", &[
								("request_uri", &uri),
								("account", group.as_str()),
								("member", did),
							])
							.await
					};
					visitor
						.open(&page)
						.await
						.text
						.xpect_contains("It asks to act as")
						.xpect_contains(GARDEN)
						.xpect_contains("kept by another host");
					// one who is no member is told so, and lets nothing in
					member("bob.pds.example")
						.await
						.xpect_contains("who is not one of them")
						.contains("It asks to:")
						.xpect_false();
					let page = allow("did:plc:someoneelse").await;
					page.status.xpect_eq(StatusCode::BAD_REQUEST);
					let page = member("ada.pds.example").await;
					page.as_str()
						.xpect_contains(
							"a group, as its member ada.pds.example",
						)
						.xpect_contains("It asks to:");
					let ada = page
						.split(r#"name="member" value=""#)
						.nth(1)
						.and_then(|text| text.split('"').next())
						.unwrap();
					let allowed = allow(ada).await;
					allowed.status.xpect_eq(StatusCode::SEE_OTHER);
					allowed.location.xok()
				})
			})
			.await;
		let roster = GroupRoster::new(garden);
		roster.list().await.unwrap().len().xpect_eq(1);
		// the browser is still ada's own, whose page says what acts as the
		// group for her
		let page = browser.open(PdsVisitor::ACCOUNT).await.text;
		page.as_str()
			.xpect_contains("You are <strong>ada.pds.example")
			.xpect_contains("ada.pds.example to act as a group")
			.xpect_contains(GARDEN);
		let hidden = |name: &str| {
			page.split("ada.pds.example to act as a group")
				.nth(1)
				.and_then(|text| {
					text.split(&format!(r#"name="{name}" value=""#)).nth(1)
				})
				.and_then(|text| text.split('"').next())
				.unwrap()
				.to_string()
		};
		let (id, ada) = (hidden("id"), hidden("member"));
		let end = [("id", id.as_str()), ("member", ada.as_str())];
		// nobody else ends it, by her name or their own
		let bob = Browser::new(&served);
		bob.post(PdsVisitor::ACCOUNT, "sign-in", &[
			("name", "bob.pds.example"),
			("password", PASSWORD),
		])
		.await;
		bob.post(PdsVisitor::ACCOUNT, "end-approved", &end)
			.await
			.status
			.xpect_eq(StatusCode::UNAUTHORIZED);
		let page = bob.open(PdsVisitor::ACCOUNT).await.text;
		let did = page
			.split("<code>")
			.nth(1)
			.and_then(|text| text.split('<').next())
			.unwrap();
		let refused = bob
			.post(PdsVisitor::ACCOUNT, "end-approved", &[
				("id", &id),
				("member", did),
			])
			.await;
		refused.status.xpect_eq(StatusCode::BAD_REQUEST);
		refused.text.xpect_contains("you let in no such sign in");
		roster.list().await.unwrap().len().xpect_eq(1);
		// she does, at once
		browser
			.post(PdsVisitor::ACCOUNT, "end-approved", &end)
			.await
			.text
			.xpect_contains("That sign in has ended.")
			.xpect_contains("You have let nothing act as a group.");
		roster.list().await.unwrap_err();
	}

	/// A member whose account another host keeps signs in there, and is back
	/// where they were with the host told who they are.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_member_signs_in_at_their_own_host() {
		let home = ServedPds::spawn().await;
		let club = ServedPds::spawn_with(home.plc.clone(), |service, _| {
			service.handle_domains = vec!["club.example".into()];
		})
		.await;
		let at_home = Browser::new(&home);
		at_home.sign_up(&home, EMAIL, "ada", PASSWORD).await;
		let ada = home
			.verb("account/list")
			.await
			.split_whitespace()
			.find(|word| word.starts_with("did:"))
			.map(|did| Did::parse(did).unwrap())
			.unwrap();
		let group = made(
			&club,
			&format!(
				"group/create/garden.club.example?founder={ada}&name=Garden"
			),
		)
		.await;
		let visitor = Browser::new(&club);
		let browser_of_club = visitor.clone();
		let (asked, member) = (group.clone(), ada.clone());
		let garden = club
			.sign_in_by(&group, move |page| {
				let (visitor, at_home) = (visitor.clone(), at_home.clone());
				let (group, ada) = (asked.clone(), member.clone());
				Box::pin(async move {
					let uri = Url::parse(&page)?
						.get_param("request_uri")
						.unwrap()
						.to_string();
					let sent = visitor
						.post(PdsHost::AUTHORIZE_PATH, "elsewhere", &[
							("request_uri", &uri),
							("person", ada.as_str()),
						])
						.await;
					sent.status.xpect_eq(StatusCode::SEE_OTHER);
					sent.location.as_str().xpect_starts_with(&at_home.host);
					// their own host asks them for who they are alone
					let asks = at_home.open(&sent.location).await.text;
					asks.as_str().xpect_contains("know who you are");
					let own = Url::parse(&sent.location)?
						.get_param("request_uri")
						.unwrap()
						.to_string();
					let answer = async |act: &str| {
						at_home
							.post(PdsHost::AUTHORIZE_PATH, act, &[
								("request_uri", &own),
								("account", ada.as_str()),
							])
							.await
							.location
					};
					let back = answer("allow").await;
					back.as_str().xpect_starts_with(&visitor.host);
					// no other browser comes back in their place
					Browser {
						cookies: default(),
						..visitor.clone()
					}
					.open(&back)
					.await
					.status
					.xpect_eq(StatusCode::BAD_REQUEST);
					let returned = visitor.open(&back).await;
					returned.status.xpect_eq(StatusCode::SEE_OTHER);
					visitor
						.open(&returned.location)
						.await
						.text
						.xpect_contains("a group, as its member")
						.xpect_contains(ada.as_str());
					visitor
						.post(PdsHost::AUTHORIZE_PATH, "allow", &[
							("request_uri", &uri),
							("account", group.as_str()),
							("member", ada.as_str()),
						])
						.await
						.location
						.xok()
				})
			})
			.await;
		GroupRoster::new(garden)
			.list()
			.await
			.unwrap()
			.into_iter()
			.map(|member| member.did)
			.collect::<Vec<_>>()
			.xpect_eq(vec![ada.clone()]);
		// what they let in is listed for them here, where they have no account
		browser_of_club
			.open(PdsVisitor::ACCOUNT)
			.await
			.text
			.xpect_contains("to act as a group")
			.xpect_contains("garden.club.example");
		// the sign in there was only to say who they are
		home.sign_in(&ada).await;
	}

	/// Whoever the host lets founds a group on the way in to an app, and acts
	/// as it from the first.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn founds_a_group_for_an_app() {
		let served =
			ServedPds::spawn_with(TestPlc::spawn().await, |_, groups| {
				groups.open = true;
			})
			.await;
		let browser = Browser::new(&served);
		browser
			.open(PdsVisitor::GROUP)
			.await
			.text
			.xpect_contains("Make a group")
			.xpect_contains("kept by another host");
		browser.sign_up(&served, EMAIL, "ada", PASSWORD).await;
		let pending = AtprotoSignIn::create(served.url.as_str())
			.with_resolver(served.plc.resolver())
			.begin(
				AtprotoClient::OauthPublic(OAuthPublic::new(
					AtprotoOAuth::SCOPE,
				)),
				OAuthPublic::REDIRECT,
			)
			.await
			.unwrap();
		let page = browser.open(&pending.url()).await.text;
		let link = page
			.split('"')
			.find(|text| text.starts_with(PdsVisitor::GROUP))
			.unwrap()
			.replace("&amp;", "&");
		let page = browser.open(&link).await.text;
		page.as_str().xpect_contains("will be its first admin");
		let hidden = |page: &str, name: &str| {
			page.split(&format!(r#"name="{name}" value=""#))
				.nth(1)
				.and_then(|text| text.split('"').next())
				.unwrap()
				.to_string()
		};
		let found = browser
			.post(PdsVisitor::GROUP, "found", &[
				("request_uri", &hidden(&page, "request_uri")),
				("member", &hidden(&page, "member")),
				("title", "Garden club"),
				("handle", "garden"),
			])
			.await;
		found.status.xpect_eq(StatusCode::SEE_OTHER);
		let page = browser.open(&found.location).await.text;
		page.as_str()
			.xpect_contains("garden.pds.example, a group, as its member");
		let fields = ["request_uri", "account", "group", "member"]
			.map(|name| (name, hidden(&page, name)));
		let allowed = browser
			.post(
				PdsHost::AUTHORIZE_PATH,
				"allow",
				&fields.each_ref().map(|(name, value)| (*name, &**value)),
			)
			.await;
		let session = pending
			.finish(&allowed.location, Timestamp::now())
			.await
			.unwrap();
		session.handle.unwrap().as_str().xpect_eq(GARDEN);
	}

	/// A host founds groups for those it names, and says so to anyone else.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn founds_no_group_for_a_stranger() {
		let served = ServedPds::spawn().await;
		let browser = Browser::new(&served);
		browser.sign_up(&served, EMAIL, "ada", PASSWORD).await;
		browser
			.open(PdsVisitor::GROUP)
			.await
			.text
			.xpect_contains("is not among them")
			.contains("Make the group")
			.xpect_false();
	}
}
