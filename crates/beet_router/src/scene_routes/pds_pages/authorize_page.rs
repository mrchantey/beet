//! Where an app sends a person to be let in.
use super::pds_visitor::*;
use super::widgets::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

pub(super) struct AuthorizePage;

/// Who the app is to act as.
struct Acting<'a> {
	/// The account it signs in to.
	account: &'a Did,
	/// The one behind it, where the account is a group.
	member: Option<&'a PdsPerson>,
}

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

	/// Whether someone who showed who they are at `proven` did so as lately
	/// as `request` asks.
	fn is_fresh(request: &AppRequest, proven: Timestamp) -> bool {
		!matches!(
			request.prompt,
			Some(AppPrompt::Login | AppPrompt::SelectAccount)
		) || proven >= request.created
	}

	/// The group to be acted as: who the app expects, or where it expects no
	/// one the one chosen here.
	async fn group(
		visitor: &PdsVisitor,
		expected: Option<&Did>,
	) -> Result<Option<Did>> {
		let group = match (expected, visitor.field("group")) {
			(Some(expected), _) => expected.clone(),
			(None, Some(group)) => visitor.host.find(group).await?,
			(None, None) => return Ok(None),
		};
		visitor.host.is_group(&group).await?.then_some(group).xok()
	}

	/// Whoever is here that may act as `group`, and what shows it.
	async fn member(
		visitor: &PdsVisitor,
		request: &AppRequest,
		group: &Did,
	) -> Result<Option<(PdsPerson, ProvenSignIn)>> {
		if visitor.field("other").is_some() {
			return Ok(None);
		}
		for person in visitor.people().await? {
			if Self::is_fresh(request, person.proven)
				&& let Some(proven) =
					visitor.host.act_as_group(group, &person.did).await?
			{
				return (person, proven).xsome().xok();
			}
		}
		Ok(None)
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
		let expected = Self::expected(visitor, &request).await;
		let group = Self::group(visitor, expected.as_ref()).await?;
		let someone_else = || {
			PdsRefusal::invalid(
				"you are signed in as someone else now, so look again",
			)
		};
		match visitor.field("do") {
			Some("sign-in") => {
				// one who names a group is asked who they are themself
				if let Some(name) = visitor.field("name")
					&& let Ok(named) = visitor.host.find(name).await
					&& visitor.host.is_group(&named).await?
				{
					return PdsOutcome::Go(
						visitor.link_as(Self::PATH, &named)?,
					)
					.xok();
				}
				visitor.sign_in().await
			}
			Some(PdsVisitor::ELSEWHERE) => {
				visitor.go_elsewhere(Self::PATH).await
			}
			Some("refuse") => {
				PdsOutcome::Go(visitor.host.refuse_app(&request.uri).await?)
					.xok()
			}
			Some("allow") if let Some(group) = &group => {
				let (person, proven) = Self::member(visitor, &request, group)
					.await?
					.ok_or_else(someone_else)?;
				if visitor.field("account") != Some(group.as_str())
					|| visitor.field("member") != Some(person.did.as_str())
				{
					return Err(someone_else().into());
				}
				visitor
					.host
					.approve_app(&request.uri, &proven)
					.await?
					.xmap(PdsOutcome::Go)
					.xok()
			}
			Some("allow") => {
				let visit = visitor.signed_in()?;
				// who the page named, and not whoever another tab signed in
				// as since
				if Self::ready(visitor, &request, expected.as_ref()).is_none()
					|| visitor.field("account") != Some(visit.did.as_str())
				{
					return Err(someone_else().into());
				}
				visitor
					.host
					.approve_app(&request.uri, &visit.proven())
					.await?
					.xmap(PdsOutcome::Go)
					.xok()
			}
			_ => Err(PdsRefusal::invalid("the form asks for nothing").into()),
		}
	}

	/// The page and its title, which tells the one asking who somebody is from
	/// the one asking whether the app may be let in.
	pub async fn render(
		visitor: &PdsVisitor,
		message: &PdsNotice,
	) -> Result<(String, impl Bundle + use<>)> {
		let request = Self::request(visitor).await?;
		let expected = Self::expected(visitor, &request).await;
		let (name, place) = request.describe();
		let (is_member, group) =
			match Self::group(visitor, expected.as_ref()).await? {
				Some(group) => Self::render_group(visitor, &request, &group)
					.await?
					.xmap(|(is_member, group)| (is_member, Some(group))),
				None => (false, None),
			};
		let ready = Self::ready(visitor, &request, expected.as_ref());
		let (consent, sign_in) = match ready {
			_ if group.is_some() => (None, None),
			Some(visit) => {
				let acting = Acting {
					account: &visit.did,
					member: None,
				};
				(Some(Self::consent(visitor, &request, acting).await?), None)
			}
			None => {
				let host = visitor.host.name().to_string();
				// a person who came to begin an account is shown how first
				let create = (request.prompt == Some(AppPrompt::Create)
					&& visitor.form.is_empty())
				.then(|| visitor.link(PdsVisitor::CREATE))
				.transpose()?
				.map(|link| -> Result<_> {
					let group = group_link(visitor)?;
					rsx! {
						<p>
							<Link href=link variant=ButtonVariant::Filled>
								"Create an account"
							</Link>
						</p>
						{group}
						<p>"Or sign in to one you have:"</p>
					}
					.xok()
				})
				.transpose()?;
				let other = Self::other(visitor, expected.as_ref()).await?;
				let form =
					sign_in_form(visitor, Self::PATH, request.hint.as_deref())?;
				(
					None,
					Some(rsx! {
						<p>"Your account is kept by "<strong>{host}</strong>
							". Only type its password on this page."</p>
						{other}
						{create}
						{form}
					}),
				)
			}
		};
		let message = notice(message);
		let title = match is_member || consent.is_some() {
			true => format!("Allow {name}?"),
			false => "Sign in".into(),
		};
		let page = rsx! {
			<main {Classes::new([PDS_MAIN])}><div {Classes::new([PDS_PAGE])}>
				<h1>"Sign in to "{name.to_string()}</h1>
				<p>"The app is at "<strong>{place.to_string()}</strong>"."</p>
				{message}
				{group}
				{consent}
				{sign_in}
			</div></main>
		};
		(title, page).xok()
	}

	/// Who is signed in here, where the app asked for someone else, ie one who
	/// began an account on the way.
	async fn other(
		visitor: &PdsVisitor,
		expected: Option<&Did>,
	) -> Result<Option<impl Bundle + use<>>> {
		let (Some(visit), Some(expected)) = (
			visitor
				.visit
				.as_ref()
				.filter(|_| visitor.field("other").is_none()),
			expected,
		) else {
			return Ok(None);
		};
		if visit.did == *expected {
			return Ok(None);
		}
		let name = visitor.handle(&visit.did).await?.to_string();
		let asked = visitor.handle(expected).await?.to_string();
		let begin = name.clone();
		rsx! {
			<p role="status">"You are signed in here as "<strong>{name}</strong>
				", and the app asks for "<strong>{asked}</strong>
				". To go on as "{begin}", go back to the app and sign in with that name."</p>
		}
		.xsome()
		.xok()
	}

	/// The page where the app is to act as `group`: what it asks, for a
	/// member who is here, else how to show that one is, and whether one is.
	async fn render_group(
		visitor: &PdsVisitor,
		request: &AppRequest,
		group: &Did,
	) -> Result<(bool, impl Bundle + use<>)> {
		let member = Self::member(visitor, request, group).await?;
		let (consent, sign_in) = match &member {
			Some((person, _)) => {
				let acting = Acting {
					account: group,
					member: Some(person),
				};
				(Some(Self::consent(visitor, request, acting).await?), None)
			}
			None => {
				let handle = visitor.handle(group).await?.to_string();
				let stranger = visitor
					.people()
					.await?
					.into_iter()
					.next()
					.filter(|person| {
						visitor.field("other").is_none()
							&& Self::is_fresh(request, person.proven)
					})
					.map(|person| {
						let name = person.name.to_string();
						rsx! {
							<p>"You are "<strong>{name}</strong>
								", who is not one of them."</p>
						}
					});
				let forms = member_forms(visitor, Self::PATH);
				let words = rsx! {
					<p>"It asks to act as "<strong>{handle}</strong>
						", a group. Nobody signs in to a group: sign in as yourself, one of its members."</p>
					{stranger}
					{forms}
				};
				(None, Some(words))
			}
		};
		(member.is_some(), rsx! {
			{consent}
			{sign_in}
		})
			.xok()
	}

	async fn consent(
		visitor: &PdsVisitor,
		request: &AppRequest,
		acting: Acting<'_>,
	) -> Result<impl Bundle + use<>> {
		let Acting { account, member } = acting;
		let handle = visitor.handle(account).await?.to_string();
		let approver = member.map(|person| &person.did).unwrap_or(account);
		let asked = visitor
			.host
			.asked_of(request, account, approver.as_str())
			.await?;
		let identity = match member {
			Some(_) => "know which group it acts as",
			None => "know who you are",
		};
		let lines = ScopeGrants::parse(&asked, account)?
			.lines(account, &request.address()?)
			.into_iter()
			.map(|line| {
				let exact = (!line.exact.is_empty()).then(|| {
					let calls = line
						.exact
						.into_iter()
						.map(|call| rsx! { <li>{call}</li> })
						.collect::<Vec<_>>();
					rsx! {
						<details>
							<summary>"Details"</summary>
							<ul>{calls}</ul>
						</details>
					}
				});
				rsx! { <li>{line.words}{exact}</li> }
			})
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
			("account", Some(account.as_str())),
			("group", visitor.field("group")),
			("member", member.map(|person| person.did.as_str())),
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
		let (who, ending) = match member {
			Some(person) => (
				format!("{handle}, a group, as its member {}", person.name),
				"Whatever it asks, it does no more as the group than your roles there allow, and nothing once you leave.",
			),
			None => (
				handle,
				"You can end this at any time from your account page.",
			),
		};
		rsx! {
			<p>"You are "<strong>{who}</strong>". "
				<a href=other>"Sign in as someone else"</a></p>
			{sets}
			<p>"It asks to:"</p>
			<ul>
				<li>{identity}</li>
				{lines}
			</ul>
			{allow}
			{refuse}
			<p><small>{ending}</small></p>
		}
		.xok()
	}
}
