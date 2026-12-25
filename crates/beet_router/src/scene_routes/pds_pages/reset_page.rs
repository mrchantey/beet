//! Where a person who forgot their password chooses another.
use super::pds_visitor::*;
use super::widgets::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

pub(super) struct ResetPage;

impl ResetPage {
	const PATH: &'static str = PdsVisitor::RESET;
	/// The step that takes the code and a password.
	const CHOOSE: &'static str = "choose";

	pub async fn act(visitor: &mut PdsVisitor) -> Result<PdsOutcome> {
		match visitor.field("do") {
			Some("send") => {
				let address = visitor.address()?;
				visitor.host.send_password_reset(&address).await?;
				PdsNotice::new(format!(
					"If an account here has the address {}, a code is on its \
					 way to it.",
					address.as_str()
				))
				.with_next(Self::CHOOSE)
				.xmap(PdsOutcome::Show)
				.xok()
			}
			Some(Self::CHOOSE) => {
				let did = visitor
					.host
					.reset_password(
						visitor.need("code", "the code you were sent")?,
						visitor.password("password"),
					)
					.await?;
				visitor.sign_in_as(did.as_str()).await
			}
			_ => Err(PdsRefusal::invalid("the form asks for nothing").into()),
		}
	}

	pub fn render(
		visitor: &PdsVisitor,
		message: PdsNotice,
	) -> Result<impl Bundle + use<>> {
		let hidden = [("request_uri", visitor.request_uri())];
		let form = match (visitor.host.sends_mail(), message.asks(Self::CHOOSE))
		{
			(false, _) => None,
			(true, false) => Some(form(
				Self::PATH,
				"send",
				&hidden,
				vec![PdsField::email(visitor)],
				("Send me a code", ButtonVariant::Filled),
			)),
			(true, true) => Some(form(
				Self::PATH,
				Self::CHOOSE,
				&hidden,
				vec![
					PdsField::code().with_value(visitor.field("code")),
					PdsField::new_password().with_help(
						"Everything signed in to your account is signed out, \
						 and its app passwords stop working.",
					),
				],
				("Use this password", ButtonVariant::Filled),
			)),
		};
		let host = visitor.host.name().to_string();
		let ask = form.is_none().then(|| {
			rsx! {
				<p>{host}" sends no mail. Ask whoever runs it for a code, and sign in with it in place of your password."</p>
			}
		});
		let sign_in = visitor.onward()?;
		let message = notice(&message);
		rsx! {
			<main {Classes::new([PDS_MAIN])}><div {Classes::new([PDS_PAGE])}>
				<h1>"Choose a new password"</h1>
				{message}
				{ask}
				{form}
				<p><a href=sign_in>"Back to signing in"</a></p>
			</div></main>
		}
		.xok()
	}
}
