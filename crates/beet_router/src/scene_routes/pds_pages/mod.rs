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
/// - `/account`, where they see and end each sign in, make app passwords,
///   change their password and address, hold a key of their own, move out
///   and delete it all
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
		page(PdsHost::MEMBER_CALLBACK_PATH, PdsPageKind::Returned),
		route::exchange(
			PdsHost::MEMBER_METADATA_PATH,
			Action::<Request, Response>::new_async(
				async move |cx: ActionContext<Request>| {
					let host = PdsService::host(&cx.caller).await?;
					Response::ok_json(&host.member_metadata())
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
	feature = "sqlite",
	not(target_arch = "wasm32")
))]
mod test {
	use super::pds_visitor::PdsVisitor;
	use crate::testing::ServedPds;
	use alloc::sync::Arc;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A browser at a host, holding the cookie it is given and following
	/// nothing by itself.
	#[derive(Clone)]
	struct Browser {
		host: String,
		cookie: Arc<std::sync::Mutex<Option<String>>>,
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
				cookie: default(),
			}
		}

		async fn send(&self, mut request: Request) -> Page {
			let headers = request.request_parts_mut().headers_mut();
			headers.set_raw("accept", "text/html");
			if let Some(cookie) = self.cookie.lock().unwrap().as_ref() {
				headers.set_raw("cookie", cookie);
			}
			let response = request
				.with_redirects(Redirects::None)
				.send()
				.await
				.unwrap();
			let status = response.status();
			let headers = response.response_parts().headers.clone();
			if let Some(cookie) = headers.first_raw("set-cookie") {
				*self.cookie.lock().unwrap() =
					cookie.split(';').next().map(str::to_string);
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
		page.text.xpect_contains(r#"role="alert""#);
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
		let (visitor, account) = (Browser::new(&served), did.clone());
		let pds = served
			.sign_in_by(&did, move |page| {
				let (visitor, account) = (visitor.clone(), account.clone());
				Box::pin(async move {
					let url = Url::parse(&page)?;
					let uri = url.get_param("request_uri").unwrap().to_string();
					visitor
						.open(&page)
						.await
						.text
						.xpect_contains("Only type its password on this page");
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
}
