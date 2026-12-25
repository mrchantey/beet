//! Where an app sends a person to be let in.
use super::pds_visitor::*;
use super::widgets::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

pub(super) struct AuthorizePage;

impl AuthorizePage {
	const PATH: &'static str = PdsHost::AUTHORIZE_PATH;

	async fn request(visitor: &PdsVisitor) -> Result<AppRequest> {
		let uri =
			visitor.need("request_uri", "nothing here: begin from the app")?;
		visitor
			.host
			.meet_app(uri, visitor.parts.get_param("client_id"))
			.await
	}

	/// Whoever is signed in, where they are who the app asks for: one it
	/// expects, and one signed in since it asked where it asks for that.
	fn ready<'a>(
		visitor: &'a PdsVisitor,
		request: &AppRequest,
		expected: Option<&Did>,
	) -> Option<&'a HostedVisit> {
		visitor.visit.as_ref().filter(|visit| {
			let anew = matches!(
				request.prompt,
				Some(
					AppPrompt::Login
						| AppPrompt::SelectAccount
						| AppPrompt::Create
				)
			);
			expected.is_none_or(|expected| *expected == visit.did)
				&& (!anew || visit.sign_in.created >= request.created)
				&& visitor.field("other").is_none()
		})
	}

	/// The account the app expects, where it is one here.
	async fn expected(
		visitor: &PdsVisitor,
		request: &AppRequest,
	) -> Option<Did> {
		visitor.host.find(request.hint.as_deref()?).await.ok()
	}

	pub async fn act(visitor: &mut PdsVisitor) -> Result<PdsOutcome> {
		let request = Self::request(visitor).await?;
		match visitor.field("do") {
			Some("sign-in") => visitor.sign_in().await,
			Some("refuse") => {
				PdsOutcome::Go(visitor.host.refuse_app(&request.uri).await?)
					.xok()
			}
			Some("allow") => {
				let visit = visitor.signed_in()?;
				let expected = Self::expected(visitor, &request).await;
				// who the page named, and not whoever another tab signed in
				// as since
				if Self::ready(visitor, &request, expected.as_ref()).is_none()
					|| visitor.field("account") != Some(visit.did.as_str())
				{
					return Err(PdsRefusal::invalid(
						"you are signed in as someone else now, so look again",
					)
					.into());
				}
				visitor
					.host
					.approve_app(
						&request.uri,
						&visit.did,
						&visit.sign_in.approver,
					)
					.await?
					.xmap(PdsOutcome::Go)
					.xok()
			}
			_ => Err(PdsRefusal::invalid("the form asks for nothing").into()),
		}
	}

	pub async fn render(
		visitor: &PdsVisitor,
		message: PdsNotice,
	) -> Result<impl Bundle + use<>> {
		let request = Self::request(visitor).await?;
		let expected = Self::expected(visitor, &request).await;
		let (name, place) = request.describe();
		let (consent, sign_in) =
			match Self::ready(visitor, &request, expected.as_ref()) {
				Some(visit) => {
					(Some(Self::consent(visitor, &request, visit).await?), None)
				}
				None => {
					let host = visitor.host.name().to_string();
					// a person who came to begin an account is shown how first
					let create = (request.prompt == Some(AppPrompt::Create)
						&& visitor.form.is_empty())
					.then(|| visitor.link(PdsVisitor::CREATE))
					.transpose()?
					.map(|link| {
						rsx! {
							<p>
								<Link href=link variant=ButtonVariant::Filled>
									"Create an account"
								</Link>
							</p>
							<p>"Or sign in to one you have:"</p>
						}
					});
					let form = sign_in_form(
						visitor,
						Self::PATH,
						request.hint.as_deref(),
					)?;
					(
						None,
						Some(rsx! {
							<p>"Your account is kept by "<strong>{host}</strong>
								". Only type its password on this page."</p>
							{create}
							{form}
						}),
					)
				}
			};
		let message = notice(&message);
		rsx! {
			<main {Classes::new([PDS_MAIN])}><div {Classes::new([PDS_PAGE])}>
				<h1>"Sign in to "{name.to_string()}</h1>
				<p>"The app is at "<strong>{place.to_string()}</strong>"."</p>
				{message}
				{consent}
				{sign_in}
			</div></main>
		}
		.xok()
	}

	async fn consent(
		visitor: &PdsVisitor,
		request: &AppRequest,
		visit: &HostedVisit,
	) -> Result<impl Bundle + use<>> {
		let handle = visitor.handle(&visit.did).await?.to_string();
		let mut words = ScopeGrants::parse(&request.scope, &visit.did)?.words();
		words.insert(0, "know who you are".into());
		let words = words
			.into_iter()
			.map(|words| rsx! { <li>{words}</li> })
			.collect::<Vec<_>>();
		let sets = request
			.sets
			.iter()
			.map(|set| {
				let title = set
					.title
					.clone()
					.unwrap_or_else(|| set.name.clone())
					.to_string();
				let detail = set
					.detail
					.as_ref()
					.map(|detail| format!(": {detail}"))
					.unwrap_or_default();
				let name = set.name.to_string();
				rsx! {
					<p><strong>{title}</strong>{detail}" ("<code>{name}</code>")"</p>
				}
			})
			.collect::<Vec<_>>();
		let hidden = [
			("request_uri", Some(request.uri.as_str())),
			("account", Some(visit.did.as_str())),
		];
		let allow = form(
			Self::PATH,
			"allow",
			&hidden,
			Vec::new(),
			("Allow", ButtonVariant::Filled),
		);
		let refuse = form(
			Self::PATH,
			"refuse",
			&hidden,
			Vec::new(),
			("Refuse", ButtonVariant::Outlined),
		);
		let other = format!("{}&other=1", visitor.link(Self::PATH)?);
		rsx! {
			<p>"You are "<strong>{handle}</strong>". "
				<a href=other>"Sign in as someone else"</a></p>
			{sets}
			<p>"It asks to:"</p>
			<ul>{words}</ul>
			{allow}
			{refuse}
			<p><small>"You can end this at any time from your account page."</small></p>
		}
		.xok()
	}
}
