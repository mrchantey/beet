//! Where a person begins an account.
use super::pds_visitor::*;
use super::widgets::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

pub(super) struct CreatePage;

impl CreatePage {
	const PATH: &'static str = PdsVisitor::CREATE;
	/// The step that takes the code, a name and a password.
	const BEGIN: &'static str = "begin";

	pub async fn act(visitor: &mut PdsVisitor) -> Result<PdsOutcome> {
		match visitor.field("do") {
			Some("send") => {
				let address = visitor.address()?;
				visitor.host.send_sign_up(&address).await?;
				PdsNotice::new(format!(
					"A message is on its way to {}. Its code is good for 15 \
					 minutes.",
					address.as_str()
				))
				.with_next(Self::BEGIN)
				.xmap(PdsOutcome::Show)
				.xok()
			}
			Some(Self::BEGIN) => {
				let email = match visitor.host.sends_mail() {
					true => Some((
						visitor.address()?,
						visitor
							.need("code", "the code you were sent")?
							.to_string(),
					)),
					false => None,
				};
				let label = visitor
					.need("handle", "the name you want")?
					.trim_start_matches('@');
				let domain = visitor
					.field("domain")
					.unwrap_or(&visitor.host.options().handle_domains[0]);
				let handle = match label.contains('.') {
					true => label.to_string(),
					false => format!("{label}.{domain}"),
				};
				let did = visitor
					.host
					.sign_up(&SignUp {
						handle: handle.into(),
						email,
						password: Some(visitor.password("password").into()),
						invite: visitor.field("invite").map(str::to_string),
					})
					.await?;
				visitor.sign_in_as(did.as_str()).await
			}
			_ => Err(PdsRefusal::invalid("the form asks for nothing").into()),
		}
	}

	pub async fn render(
		visitor: &PdsVisitor,
		message: PdsNotice,
	) -> Result<impl Bundle + use<>> {
		if let Some(uri) = visitor.request_uri() {
			visitor.host.meet_app(uri, None).await?;
		}
		let host = visitor.host.name().to_string();
		let mails = visitor.host.sends_mail();
		let options = visitor.host.options();
		let asks_begin = !mails || message.asks(Self::BEGIN);
		let mut hidden = vec![("request_uri", visitor.request_uri())];
		let form = match asks_begin {
			false => form(
				Self::PATH,
				"send",
				&hidden,
				vec![PdsField::email(visitor).with_help(
					"A code is sent here to begin with, and later if you \
					 forget your password. Nobody else is told it.",
				)],
				("Send me a code", ButtonVariant::Filled),
			),
			true => {
				let domains = &options.handle_domains;
				let mut fields = Vec::new();
				if mails {
					hidden.push(("email", visitor.field("email")));
					fields.push(
						PdsField::code().with_value(visitor.field("code")),
					);
				}
				if options.invite_only {
					fields.push(
						PdsField::new("Invitation", "invite")
							.with_value(visitor.field("invite"))
							.with_help(format!(
								"Whoever runs {host} gives these out."
							)),
					);
				}
				fields.push(
					PdsField::new("Handle", "handle")
						.with_value(visitor.field("handle"))
						.with_autocomplete("username")
						.with_help(format!(
							"The name people know you by, 3 to 30 letters, \
							 digits or dashes. It ends in {}, and you may \
							 change it, even to a domain of your own.",
							domains
								.iter()
								.map(|domain| format!(".{domain}"))
								.collect::<Vec<_>>()
								.join(" or ")
						)),
				);
				fields.push(PdsField::new_password());
				form(
					Self::PATH,
					Self::BEGIN,
					&hidden,
					fields,
					("Create my account", ButtonVariant::Filled),
				)
			}
		};
		let sign_in = visitor.onward()?;
		let message = notice(&message);
		rsx! {
			<main {Classes::new([PDS_MAIN])}><div {Classes::new([PDS_PAGE])}>
				<h1>"Create an account"</h1>
				<p>"Your account will be kept by "<strong>{host}</strong>
					". It works with every app of the same open network, not only the one you came from."</p>
				<ul>
					<li>"What you publish, anyone can read and copy."</li>
					<li>"What you keep private is read by those you share it with, and could be by whoever runs this host."</li>
					<li>"You can move to another host at any time from your account page, and stay who you are with everything you have."</li>
				</ul>
				{message}
				{form}
				<p><a href=sign_in>"I have an account"</a></p>
			</div></main>
		}
		.xok()
	}
}
