//! Where a person founds a group.
use super::pds_visitor::*;
use super::widgets::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

pub(super) struct GroupPage;

impl GroupPage {
	const PATH: &'static str = PdsVisitor::GROUP;
	const FOUND: &'static str = "found";

	/// Refuse a host that founds groups for nobody who asks.
	fn check(visitor: &PdsVisitor) -> Result<&GroupHost> {
		visitor.host.options().groups.as_ref().ok_or_else(|| {
			PdsRefusal::invalid(format!(
				"{} hosts no groups",
				visitor.host.name()
			))
			.with_status(StatusCode::NOT_FOUND)
			.into()
		})
	}

	pub async fn act(visitor: &mut PdsVisitor) -> Result<PdsOutcome> {
		Self::check(visitor)?;
		match visitor.field("do") {
			Some("sign-in") => {
				visitor.sign_in().await?;
				PdsOutcome::Go(visitor.link(Self::PATH)?).xok()
			}
			Some(PdsVisitor::ELSEWHERE) => {
				visitor.go_elsewhere(Self::PATH).await
			}
			Some(Self::FOUND) => Self::found(visitor).await,
			_ => Err(PdsRefusal::invalid("the form asks for nothing").into()),
		}
	}

	async fn found(visitor: &PdsVisitor) -> Result<PdsOutcome> {
		let founder = visitor
			.people()
			.await?
			.into_iter()
			// who the page named, whoever another tab signed in as since
			.find(|person| visitor.field("member") == Some(person.did.as_str()))
			.ok_or_else(|| {
				PdsRefusal::unauthorized(
					"AuthenticationRequired",
					"you were signed out, so sign in again",
				)
			})?;
		if !Self::check(visitor)?.is_founder(&founder.did) {
			return Err(PdsRefusal::forbidden(
				"NotAuthorized",
				Self::not_founder(visitor, &founder),
			)
			.into());
		}
		let handle = visitor.new_handle("the name its address begins with")?;
		let name = visitor.need("title", "what the group is called")?;
		let group = visitor
			.host
			.create_group(&handle, NewGroup {
				founder: founder.did,
				name: name.into(),
			})
			.await?;
		match visitor.request_uri() {
			Some(_) => {
				PdsOutcome::Go(visitor.link_as(PdsHost::AUTHORIZE_PATH, &group)?)
			}
			None => PdsOutcome::Show(PdsNotice::new(format!(
				"{name} is made, and {handle} is its handle. Sign in to an app \
				 with that to act as it."
			))),
		}
		.xok()
	}

	fn not_founder(visitor: &PdsVisitor, person: &PdsPerson) -> String {
		format!(
			"Whoever runs {} says who founds groups here, and {} is not among \
			 them. Ask to be, or for the group to be made for you.",
			visitor.host.name(),
			person.name
		)
	}

	pub async fn render(
		visitor: &PdsVisitor,
		message: PdsNotice,
	) -> Result<impl Bundle + use<>> {
		let groups = Self::check(visitor)?;
		if let Some(uri) = visitor.request_uri() {
			visitor.host.meet_app(uri, None).await?;
		}
		let person = visitor
			.people()
			.await?
			.into_iter()
			.next()
			.filter(|_| visitor.field("other").is_none());
		let sign_in = match &person {
			Some(_) => None,
			None => Some(member_forms(visitor, Self::PATH)),
		};
		let person = person
			.map(|person| -> Result<_> {
				let other =
					format!("{}?other=1", Self::PATH).xmap(|path| {
						visitor.link(&path)
					})?;
				let (form, refusal) = match groups.is_founder(&person.did) {
					true => (Some(Self::form(visitor, &person)), None),
					false => (None, Some(Self::not_founder(visitor, &person))),
				};
				let name = person.name.to_string();
				let refusal = refusal.map(|text| rsx! { <p>{text}</p> });
				rsx! {
					<p>"You are "<strong>{name}</strong>", and will be its first admin. "
						<a href=other>"Sign in as someone else"</a></p>
					{refusal}
					{form}
				}
				.xok()
			})
			.transpose()?;
		let host = visitor.host.name().to_string();
		let message = notice(&message);
		rsx! {
			<main {Classes::new([PDS_MAIN])}><div {Classes::new([PDS_PAGE])}>
				<h1>"Make a group"</h1>
				<p>"A group is an account its members share, kept by "
					<strong>{host}</strong>
					". Each acts as it by signing in as themself, wherever their own account is kept, and does what their roles there allow."</p>
				{message}
				{person}
				{sign_in}
			</div></main>
		}
		.xok()
	}

	fn form(
		visitor: &PdsVisitor,
		person: &PdsPerson,
	) -> impl Bundle + use<> {
		form(
			Self::PATH,
			Self::FOUND,
			&[
				("request_uri", visitor.request_uri()),
				("member", Some(person.did.as_str())),
			],
			vec![
				PdsField::new("Name", "title")
					.with_value(visitor.field("title"))
					.with_help("What people call it, ie Garden club."),
				PdsField::new_handle(
					visitor,
					"What it is found by, 3 to 30 letters, digits or dashes.",
				),
			],
			("Make the group", ButtonVariant::Filled),
		)
	}
}
