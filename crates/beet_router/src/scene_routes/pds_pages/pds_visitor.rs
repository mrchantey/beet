//! [`PdsVisitor`]: one request of a person to their host's own pages.
use super::account_page::AccountPage;
use super::authorize_page::AuthorizePage;
use super::create_page::CreatePage;
use super::group_page::GroupPage;
use super::reset_page::ResetPage;
use super::widgets::*;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Which page was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PdsPageKind {
	Authorize,
	Create,
	Group,
	Reset,
	Account,
	/// None of its own: where a person's own host sends them back to.
	Returned,
}

/// Whoever is at one of the pages, and what they sent.
pub(super) struct PdsVisitor {
	pub host: PdsHost,
	pub parts: RequestParts,
	/// The form they sent, empty for one only looking.
	pub form: HashMap<String, String>,
	/// Who they are signed in as.
	pub visit: Option<HostedVisit>,
	/// Each `set-cookie` they are answered with.
	pub cookies: Vec<String>,
}

/// Someone at one of the pages, who has shown who they are.
pub(super) struct PdsPerson {
	pub did: Did,
	/// What they are called, by themself or by this host.
	pub name: SmolStr,
	/// When they showed it.
	pub proven: Timestamp,
}

/// What came of a form.
pub(super) enum PdsOutcome {
	/// They are sent on.
	Go(String),
	/// The page again, saying so.
	Show(PdsNotice),
}

/// What a page says above all else.
#[derive(Debug, Default, Clone)]
pub(super) struct PdsNotice {
	/// What happened.
	pub text: String,
	/// Whether it went wrong.
	pub failed: bool,
	/// Text shown this once, ie an app password.
	pub secret: Option<String>,
	/// What the page asks for next, ie the code just sent.
	pub next: Option<&'static str>,
}

impl PdsNotice {
	pub fn new(text: impl Into<String>) -> Self {
		Self {
			text: text.into(),
			..default()
		}
	}

	pub fn with_next(mut self, next: &'static str) -> Self {
		self.next = Some(next);
		self
	}

	pub fn with_secret(mut self, secret: String) -> Self {
		self.secret = Some(secret);
		self
	}

	/// Whether the page is to ask for `next`.
	pub fn asks(&self, next: &str) -> bool { self.next == Some(next) }
}

impl PdsVisitor {
	pub const ACCOUNT: &'static str = "/account";
	pub const CREATE: &'static str = "/account/create";
	pub const GROUP: &'static str = "/account/create-group";
	pub const RESET: &'static str = "/account/reset";
	/// What a form does that sends a person to their own host.
	pub const ELSEWHERE: &'static str = "elsewhere";

	/// The page `page`, or what comes of the form it sent.
	pub async fn answer(
		cx: ActionContext<Request>,
		page: PdsPageKind,
	) -> Result<Response> {
		let route = cx.caller.clone();
		let host = PdsService::host(&route).await?;
		let request = cx.take();
		if page == PdsPageKind::Returned {
			return Self::returned(&route, host, request).await;
		}
		let posts = request.method() == &HttpMethod::Post;
		let (parts, form) = match posts {
			true => match host.own_form(request).await {
				Ok(form) => form,
				// a page elsewhere sent it, so it is told nothing more
				Err(err) => return Self::refusal(err),
			},
			false => (request.into_parts().0, default()),
		};
		let mut visitor = Self {
			visit: host.visit(&parts).await?,
			host,
			parts,
			form,
			cookies: Vec::new(),
		};
		let mut status = StatusCode::OK;
		let notice = match posts {
			false if visitor.field("refused").is_some() => PdsNotice {
				failed: true,
				..PdsNotice::new(
					"Your own host did not say who you are, so try again.",
				)
			},
			false => PdsNotice::default(),
			true => match visitor.act(page).await {
				Ok(PdsOutcome::Go(url)) => {
					let response = Response::from_status(StatusCode::SEE_OTHER)
						.with_header("location", &url);
					return visitor.finish(&route, response).await;
				}
				Ok(PdsOutcome::Show(notice)) => notice,
				Err(err) => {
					let Some(refusal) = PdsRefusal::of(&err) else {
						return Err(err);
					};
					status = refusal.status;
					PdsNotice {
						text: refusal.message.to_string(),
						failed: true,
						// asked again for what it was asked for
						next: visitor.asked_again(),
						secret: None,
					}
				}
			},
		};
		let response = match visitor.render(&route, page, notice, status).await
		{
			Ok(response) => response,
			Err(err) => visitor.render_refusal(&route, err).await?,
		};
		visitor.finish(&route, response).await
	}

	/// Send whoever comes back from their own host on to where they were.
	async fn returned(
		route: &AsyncEntity,
		host: PdsHost,
		request: Request,
	) -> Result<Response> {
		let (parts, _) = request.into_parts();
		let (back, is_signed_in, cookies) =
			match host.return_elsewhere(&parts).await {
				Ok(returned) => returned,
				Err(err) => return Self::refusal(err),
			};
		let back = Url::parse(back)?;
		let back = match is_signed_in {
			true => back,
			false => back.with_param("refused", "1"),
		};
		let response = Response::from_status(StatusCode::SEE_OTHER)
			.with_header("location", &back.to_string());
		Self {
			visit: None,
			host,
			parts,
			form: default(),
			cookies,
		}
		.finish(route, response)
		.await
	}

	/// A page that can't be shown, ie an app's whose sign in lapsed as the
	/// person went back to it: what went wrong, and the way to their account.
	async fn render_refusal(
		&self,
		route: &AsyncEntity,
		err: BevyError,
	) -> Result<Response> {
		let Some(refusal) = PdsRefusal::of(&err) else {
			return Err(err);
		};
		let notice = PdsNotice {
			failed: true,
			..PdsNotice::new(refusal.message.clone())
		};
		let message = super::widgets::notice(&notice);
		let page = rsx! {
			<main {Classes::new([PDS_MAIN])}><div {Classes::new([PDS_PAGE])}>
				<h1>"This page can't be shown"</h1>
				{message}
				<p><a href=Self::ACCOUNT>"Your account"</a></p>
			</div></main>
		};
		self.show(route, &refusal.message, page, refusal.status)
			.await
	}

	/// `title` after what went wrong, where something did: a page's title is
	/// the first a screen reader says of it, and a page sent again with the
	/// same one sounds as though nothing happened.
	fn titled(title: &str, notice: &PdsNotice) -> String {
		match notice.failed {
			true => format!("{} · {title}", notice.text),
			false => title.into(),
		}
	}

	/// What is told of a request that is no page's, in no more than words.
	fn refusal(err: BevyError) -> Result<Response> {
		match PdsRefusal::of(&err) {
			Some(refusal) => {
				Response::ok_text(format!("{}\n", refusal.message))
					.with_status(refusal.status)
					.xok()
			}
			None => Err(err),
		}
	}

	/// Which form of a page of several was refused.
	fn asked_again(&self) -> Option<&'static str> {
		if self.field("do") == Some("remove-key") {
			return Some("key");
		}
		["begin", "choose", "confirm", "key", "delete", "address"]
			.into_iter()
			.find(|name| self.field("do") == Some(*name))
	}

	async fn act(&mut self, page: PdsPageKind) -> Result<PdsOutcome> {
		match page {
			PdsPageKind::Authorize => AuthorizePage::act(self).await,
			PdsPageKind::Create => CreatePage::act(self).await,
			PdsPageKind::Group => GroupPage::act(self).await,
			PdsPageKind::Reset => ResetPage::act(self).await,
			PdsPageKind::Account => AccountPage::act(self).await,
			PdsPageKind::Returned => {
				Err(PdsRefusal::invalid("no form is sent here").into())
			}
		}
	}

	async fn render(
		&self,
		route: &AsyncEntity,
		page: PdsPageKind,
		notice: PdsNotice,
		status: StatusCode,
	) -> Result<Response> {
		let titled = |title: &str| Self::titled(title, &notice);
		match page {
			PdsPageKind::Authorize => {
				let (title, page) =
					AuthorizePage::render(self, &notice).await?;
				self.show(route, &titled(&title), page, status).await
			}
			PdsPageKind::Create => {
				let page = CreatePage::render(self, &notice).await?;
				self.show(route, &titled("Create an account"), page, status)
					.await
			}
			PdsPageKind::Group => {
				let page = GroupPage::render(self, &notice).await?;
				self.show(route, &titled("Make a group"), page, status)
					.await
			}
			PdsPageKind::Reset => {
				let page = ResetPage::render(self, &notice)?;
				self.show(route, &titled("Choose a new password"), page, status)
					.await
			}
			PdsPageKind::Account | PdsPageKind::Returned => {
				let page = AccountPage::render(self, &notice).await?;
				self.show(route, &titled("Your account"), page, status)
					.await
			}
		}
	}

	async fn show(
		&self,
		route: &AsyncEntity,
		title: &str,
		page: impl Bundle,
		status: StatusCode,
	) -> Result<Response> {
		let meta = DocMeta {
			title: Some(format!("{title} · {}", self.host.name())),
			..default()
		};
		let page = render_action::spawn_page(
			route,
			(meta, PageStatus(status), children![page]),
		)
		.await?;
		LivePage::respond(page.0, route, self.parts.clone()).await
	}

	/// `response` as each page answers: seen by nobody but who asked, and
	/// framed by nobody.
	async fn finish(
		self,
		route: &AsyncEntity,
		response: Response,
	) -> Result<Response> {
		PdsService::settle_after(route, self.host).await;
		let response = [
			("cache-control", "no-store"),
			("content-security-policy", "frame-ancestors 'none'"),
			("x-frame-options", "DENY"),
			// a form says where it is from only where this lets it
			("referrer-policy", "same-origin"),
			("x-content-type-options", "nosniff"),
		]
		.into_iter()
		.fold(response, |response, (name, value)| {
			response.with_header(name, value)
		});
		self.cookies
			.iter()
			.fold(response, |response, cookie| {
				response.with_header("set-cookie", cookie)
			})
			.xok()
	}

	/// What the form, or the address, has at `name`.
	pub fn field(&self, name: &str) -> Option<&str> {
		self.form
			.get(name)
			.map(String::as_str)
			.or_else(|| self.parts.get_param(name))
			.map(str::trim)
			.filter(|value| !value.is_empty())
	}

	/// [`field`](Self::field), refused in words where it is empty.
	pub fn need(&self, name: &str, what: &str) -> Result<&str> {
		self.field(name)
			.ok_or_else(|| PdsRefusal::invalid(format!("type {what}")).into())
	}

	/// The password at `name`, every letter of it as it was typed.
	pub fn password(&self, name: &str) -> &str {
		self.form.get(name).map(String::as_str).unwrap_or_default()
	}

	/// The address at `email`.
	pub fn address(&self) -> Result<MailAddress> {
		MailAddress::parse(self.need("email", "your email address")?)
			.map_err(|err| PdsRefusal::invalid(err.to_string()).into())
	}

	/// The request an app sent them here with, still waiting.
	pub fn request_uri(&self) -> Option<&str> { self.field("request_uri") }

	/// The page at `path`, for the same app and the same group.
	pub fn link(&self, path: &str) -> Result<String> {
		[
			("request_uri", self.request_uri()),
			("group", self.field("group")),
		]
		.into_iter()
		.filter_map(|(name, value)| (name, value?).xsome())
		.fold(Url::parse(path)?, |url, (name, value)| {
			url.with_param(name, value)
		})
		.to_string()
		.xok()
	}

	/// The page at `path`, for the same app, to act there as `group`.
	pub fn link_as(&self, path: &str, group: &Did) -> Result<String> {
		let url = Url::parse(path)?.with_param("group", group.as_str());
		match self.request_uri() {
			Some(uri) => url.with_param("request_uri", uri),
			None => url,
		}
		.to_string()
		.xok()
	}

	/// The handle a form asks for a new account, `what` it is in words.
	pub fn new_handle(&self, what: &str) -> Result<SmolStr> {
		let label = self.need("handle", what)?.trim_start_matches('@');
		let domain = self
			.field("domain")
			.unwrap_or(&self.host.options().handle_domains[0]);
		match label.contains('.') {
			true => SmolStr::from(label),
			false => format!("{label}.{domain}").into(),
		}
		.xok()
	}

	/// Whoever is here, each way they have shown it, the latest first: signed
	/// in to an account of this host, or shown by their own.
	pub async fn people(&self) -> Result<Vec<PdsPerson>> {
		let mut people = Vec::new();
		if let Some(visit) = &self.visit {
			people.push(PdsPerson {
				did: visit.did.clone(),
				name: self.handle(&visit.did).await?,
				proven: visit.sign_in.created,
			});
		}
		if let Some(elsewhere) = self.host.elsewhere(&self.parts) {
			people.push(PdsPerson {
				did: elsewhere.did,
				name: elsewhere.name,
				proven: elsewhere.proven,
			});
		}
		people.sort_by(|first, second| second.proven.cmp(&first.proven));
		people.xok()
	}

	/// Send whoever the form's `person` is to their own host, then back to
	/// the page at `path`.
	pub async fn go_elsewhere(&mut self, path: &str) -> Result<PdsOutcome> {
		let back = self.link(path)?;
		let name = self.need("person", "your handle")?;
		let (url, cookie) = self.host.send_elsewhere(name, back).await?;
		self.cookies.push(cookie);
		PdsOutcome::Go(url).xok()
	}

	/// Where they go once signed in: on to the app, else their account.
	pub fn onward(&self) -> Result<String> {
		self.link(match self.request_uri() {
			Some(_) => PdsHost::AUTHORIZE_PATH,
			None => Self::ACCOUNT,
		})
	}

	/// Sign in with the form's `name` and `password`.
	pub async fn sign_in(&mut self) -> Result<PdsOutcome> {
		let name = self
			.need("name", "your handle or email address")?
			.to_string();
		self.sign_in_as(&name).await
	}

	/// Sign in as `name` with the form's `password`, one just chosen too.
	pub async fn sign_in_as(&mut self, name: &str) -> Result<PdsOutcome> {
		let (visit, cookies) = self
			.host
			.sign_in_visitor(
				&self.parts,
				name,
				self.password("password"),
				self.visit.as_ref(),
			)
			.await?;
		self.visit = Some(visit);
		self.cookies = cookies;
		PdsOutcome::Go(self.onward()?).xok()
	}

	/// Who they are signed in as.
	///
	/// ## Errors
	/// Errors for one who is not, or no longer.
	pub fn signed_in(&self) -> Result<HostedVisit> {
		self.visit.clone().ok_or_else(|| {
			PdsRefusal::unauthorized(
				"AuthenticationRequired",
				"you were signed out, so sign in again",
			)
			.into()
		})
	}

	/// The handle of `did`, or itself where it has none.
	pub async fn handle(&self, did: &Did) -> Result<SmolStr> {
		self.host
			.listing(did)
			.await?
			.handle
			.unwrap_or_else(|| did.as_str().into())
			.xok()
	}
}
