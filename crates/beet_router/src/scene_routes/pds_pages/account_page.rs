//! Where a person looks after their account.
use super::own_key_field::own_key_form;
use super::pds_visitor::*;
use super::widgets::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

pub(super) struct AccountPage;

impl AccountPage {
	const PATH: &'static str = PdsVisitor::ACCOUNT;
	const END_APPROVED: &'static str = "end-approved";

	pub async fn act(visitor: &mut PdsVisitor) -> Result<PdsOutcome> {
		let act = visitor.field("do").unwrap_or_default().to_string();
		if act == "sign-in" {
			return visitor.sign_in().await;
		}
		if act == PdsVisitor::ELSEWHERE {
			return visitor.go_elsewhere(Self::PATH).await;
		}
		if act == Self::END_APPROVED {
			return Self::end_approved(visitor)
				.await?
				.xmap(PdsOutcome::Show)
				.xok();
		}
		let visit = visitor.signed_in()?;
		let (host, did) = (visitor.host.clone(), visit.did.clone());
		let kept = Some(visit.sign_in.id.as_str());
		match act.as_str() {
			"sign-out" => {
				visitor.cookies = vec![host.end_visit(&visit).await?];
				return PdsOutcome::Go(Self::PATH.into()).xok();
			}
			"end" => {
				host.end_sign_in(&did, visitor.need("id", "which sign in")?)
					.await?;
				PdsNotice::new("That sign in has ended.")
			}
			"end-others" => {
				host.end_sign_ins(&did, kept).await?;
				PdsNotice::new("Every sign in but this one has ended.")
			}
			"app-password" => {
				let (password, _) = host
					.create_app_password(
						&visit.proven(),
						visitor.need("name", "what it is for")?,
						visitor.field("privileged").is_some(),
					)
					.await?;
				PdsNotice::new(
					"Type this into the app in place of your password. It is \
					 shown this once.",
				)
				.with_secret(password)
			}
			"end-app-password" => {
				host.remove_app_password(
					&did,
					visitor.need("name", "which app password")?,
				)
				.await?;
				PdsNotice::new("That app password works no more.")
			}
			"password" => {
				let known = host
					.change_password(
						&visit,
						visitor.password("current"),
						visitor.password("password"),
					)
					.await?;
				visitor.cookies.push(known);
				PdsNotice::new(
					"Your password is changed, and every sign in but this one \
					 has ended.",
				)
			}
			"send-address" => {
				host.send_code(&did, CodePurpose::Email).await?;
				PdsNotice::new("A code is on its way to the address you have.")
					.with_next("address")
			}
			"address" => {
				let address = visitor.address()?;
				if host.email(&did).await?.address.is_some() {
					host.take_code(
						&did,
						visitor.need("code", "the code you were sent")?,
						CodePurpose::Email,
					)
					.await?;
				}
				host.ask_email(&did, &address).await?;
				PdsNotice::new(format!(
					"A code is on its way to {}.",
					address.as_str()
				))
			}
			"confirm" => {
				host.confirm_email(
					&did,
					visitor.need("code", "the code you were sent")?,
				)
				.await?;
				PdsNotice::new("Your address is confirmed.")
			}
			"send-identity" => {
				host.send_code(&did, CodePurpose::Identity).await?;
				PdsNotice::new("A code is on its way to your address.")
					.with_next("key")
			}
			// a tool that moves the account asks for it
			"send-move" => {
				host.send_code(&did, CodePurpose::Identity).await?;
				PdsNotice::new("A code is on its way to your address.")
			}
			"key" => {
				let key = DidKey::parse(visitor.need("key", "the key")?)
					.map_err(|err| PdsRefusal::invalid(err.to_string()))?;
				host.add_own_key(
					&did,
					&key,
					visitor.need("code", "the code you were sent")?,
				)
				.await?;
				PdsNotice::new(
					"The key is yours and stands before this host's. Nobody \
					 can give you another copy of it.",
				)
			}
			"remove-key" => {
				host.remove_own_key(
					&did,
					visitor.need("key", "the key")?,
					visitor.need("code", "the code you were sent")?,
				)
				.await?;
				PdsNotice::new("That key speaks for you no more.")
			}
			"send-delete" => {
				host.send_code(&did, CodePurpose::Delete).await?;
				PdsNotice::new("A code is on its way to your address.")
					.with_next("delete")
			}
			"delete" => {
				host.delete_own_account(
					&visit,
					visitor.password("current"),
					visitor.need("code", "the code you were sent")?,
				)
				.await?;
				return PdsOutcome::Go(Self::PATH.into()).xok();
			}
			_ => {
				return Err(
					PdsRefusal::invalid("the form asks for nothing").into()
				);
			}
		}
		.xmap(PdsOutcome::Show)
		.xok()
	}

	/// End what a person here let act as a group.
	async fn end_approved(visitor: &PdsVisitor) -> Result<PdsNotice> {
		let id = visitor.need("id", "which sign in")?;
		let person = visitor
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
		visitor.host.end_approved_sign_in(&person.did, id).await?;
		PdsNotice::new("That sign in has ended.").xok()
	}

	pub async fn render(
		visitor: &PdsVisitor,
		message: PdsNotice,
	) -> Result<impl Bundle + use<>> {
		// one just ended by the form is no longer signed in
		let visit = match &visitor.visit {
			Some(visit) => visitor
				.host
				.sign_ins(&visit.did)
				.await?
				.into_iter()
				.any(|held| held.id == visit.sign_in.id)
				.then_some(visit),
			None => None,
		};
		let host = visitor.host.name().to_string();
		let (settings, sign_in) = match visit {
			Some(visit) => {
				(Some(Self::settings(visitor, visit, &message).await?), None)
			}
			None => (None, Some(sign_in_form(visitor, Self::PATH, None)?)),
		};
		// the form may have just ended the sign in of whoever is here
		let ended = match visit {
			Some(_) => None,
			None => visitor.visit.as_ref().map(|visit| &visit.did),
		};
		let mut acting = Vec::new();
		for person in visitor.people().await? {
			if Some(&person.did) != ended {
				acting.push(Self::acting(visitor, &person).await?);
			}
		}
		let elsewhere = (acting.is_empty()
			&& visitor.host.options().groups.is_some())
		.then(|| member_elsewhere(visitor, Self::PATH));
		let message = notice(&message);
		rsx! {
			<main {Classes::new([PDS_MAIN])}><div {Classes::new([PDS_PAGE])}>
				<h1>"Your account at "{host}</h1>
				{message}
				{settings}
				{acting}
				{sign_in}
				{elsewhere}
			</div></main>
		}
		.xok()
	}

	async fn settings(
		visitor: &PdsVisitor,
		visit: &HostedVisit,
		message: &PdsNotice,
	) -> Result<impl Bundle + use<>> {
		let handle = visitor.handle(&visit.did).await?.to_string();
		let did = visit.did.to_string();
		let sign_out = Self::button("sign-out", &[], "Sign out");
		let sign_ins = Self::sign_ins(visitor, visit).await?;
		let app_passwords = Self::app_passwords(visitor, &visit.did).await?;
		let email = Self::email(visitor, &visit.did, message).await?;
		let password = Self::password(visitor, &visit.did).await?;
		let keys = Self::keys(visitor, &visit.did, &handle, message).await?;
		let leaving = Self::leaving(visitor, &visit.did, message).await?;
		rsx! {
			<p>"You are "<strong>{handle}</strong>", "<code>{did}</code>"."</p>
			{sign_out}
			{sign_ins}
			{app_passwords}
			{email}
			{password}
			{keys}
			{leaving}
		}
		.xok()
	}

	/// A button that is a form of its own.
	fn button(
		act: &'static str,
		hidden: &[(&'static str, Option<&str>)],
		words: &'static str,
	) -> impl Bundle + use<> {
		form(
			Self::PATH,
			act,
			hidden,
			Vec::new(),
			(words, ButtonVariant::Outlined),
		)
	}

	async fn sign_ins(
		visitor: &PdsVisitor,
		visit: &HostedVisit,
	) -> Result<impl Bundle + use<>> {
		let held = visitor.host.sign_ins(&visit.did).await?;
		let mut rows = Vec::new();
		for sign_in in held {
			let what = match &sign_in.means {
				SignInMeans::Person => "An app you gave your password".into(),
				SignInMeans::Browser if sign_in.id == visit.sign_in.id => {
					"This browser".to_string()
				}
				SignInMeans::Browser => "A browser, on this page".into(),
				SignInMeans::AppPassword { name, .. } => {
					format!("The app password `{name}`")
				}
				SignInMeans::App { client, .. } => client.to_string(),
			};
			let who = match sign_in.approver == visit.did.as_str() {
				true => "you".to_string(),
				false => sign_in.approver.to_string(),
			};
			let when = sign_in.created.format_iso8601_mins();
			let end = Self::button(
				"end",
				&[("id", Some(sign_in.id.as_str()))],
				"End",
			);
			rows.push(rsx! {
				<li>
					<p><strong>{what}</strong>", let in by "{who}" at "{when}</p>
					{end}
				</li>
			});
		}
		let end_others =
			Self::button("end-others", &[], "End every other sign in");
		rsx! {
			<section>
				<h2>"Signed in"</h2>
				<ul>{rows}</ul>
				{end_others}
			</section>
		}
		.xok()
	}

	/// What `person` let act as another account, ie an app as a group: a sign
	/// in to that account, so on no list of their own's.
	async fn acting(
		visitor: &PdsVisitor,
		person: &PdsPerson,
	) -> Result<impl Bundle + use<>> {
		let mut rows = Vec::new();
		for (account, sign_in) in
			visitor.host.approved_sign_ins(&person.did).await?
		{
			let what = match &sign_in.means {
				SignInMeans::App { client, .. } => client.to_string(),
				_ => "A browser".into(),
			};
			let account = visitor.handle(&account).await?.to_string();
			let when = sign_in.created.format_iso8601_mins();
			let end = Self::button(
				Self::END_APPROVED,
				&[
					("id", Some(sign_in.id.as_str())),
					("member", Some(person.did.as_str())),
				],
				"End",
			);
			rows.push(rsx! {
				<li>
					<p><strong>{what}</strong>" as "<strong>{account}</strong>", since "{when}</p>
					{end}
				</li>
			});
		}
		let none = rows
			.is_empty()
			.then(|| rsx! { <p>"You have let nothing act as a group."</p> });
		let name = person.name.to_string();
		rsx! {
			<section>
				<h2>"Let in by "{name}" to act as a group"</h2>
				{none}
				<ul>{rows}</ul>
			</section>
		}
		.xok()
	}

	async fn app_passwords(
		visitor: &PdsVisitor,
		did: &Did,
	) -> Result<impl Bundle + use<>> {
		let rows = visitor
			.host
			.app_passwords(did)
			.await?
			.into_iter()
			.map(|held| {
				let end = Self::button(
					"end-app-password",
					&[("name", Some(held.name.as_str()))],
					"Remove",
				);
				let name = held.name.to_string();
				let when = held.created.format_iso8601_mins();
				rsx! { <li><p><strong>{name}</strong>", made at "{when}</p>{end}</li> }
			})
			.collect::<Vec<_>>();
		let make = form(
			Self::PATH,
			"app-password",
			&[],
			vec![PdsField::new("What it is for", "name")],
			("Make an app password", ButtonVariant::Outlined),
		);
		rsx! {
			<section>
				<h2>"App passwords"</h2>
				<p>"For an app that cannot send you here to sign in. One reads and writes what you publish, and acts as you in any app that asks who you are, but opens none of your private spaces."</p>
				<ul>{rows}</ul>
				{make}
			</section>
		}
		.xok()
	}

	async fn email(
		visitor: &PdsVisitor,
		did: &Did,
		message: &PdsNotice,
	) -> Result<Option<impl Bundle + use<>>> {
		if !visitor.host.sends_mail()
			|| visitor.host.check_personal(did).await.is_err()
		{
			return Ok(None);
		}
		let email = visitor.host.email(did).await?;
		let words = match &email.address {
			Some(address) => {
				format!("You are written to at {}.", address.as_str())
			}
			None => "You have no address here, so nobody can help you back in \
				if you forget your password."
				.into(),
		};
		let confirm = email.pending.as_ref().map(|pending| {
			let words = format!(
				"{} is yours once you type the code sent there.",
				pending.as_str()
			);
			let form = form(
				Self::PATH,
				"confirm",
				&[],
				vec![PdsField::code()],
				("Confirm", ButtonVariant::Filled),
			);
			rsx! { <p>{words}</p>{form} }
		});
		let change = match email.address.is_some() && !message.asks("address") {
			true => form(
				Self::PATH,
				"send-address",
				&[],
				Vec::new(),
				("Change it", ButtonVariant::Outlined),
			),
			false => {
				let mut fields = vec![PdsField::email(visitor)];
				if email.address.is_some() {
					fields.push(PdsField::code());
				}
				form(
					Self::PATH,
					"address",
					&[],
					fields,
					("Use this address", ButtonVariant::Outlined),
				)
			}
		};
		rsx! {
			<section>
				<h2>"Email"</h2>
				<p>{words}</p>
				{confirm}
				{change}
			</section>
		}
		.xsome()
		.xok()
	}

	async fn password(
		visitor: &PdsVisitor,
		did: &Did,
	) -> Result<Option<impl Bundle + use<>>> {
		let login = visitor.host.login(did).await?;
		// one signed in to as others has no password to change
		if login
			.as_ref()
			.is_some_and(|login| login.provider != PasswordLogin::NAME)
		{
			return Ok(None);
		}
		let mut fields = vec![PdsField::new_password()];
		if login.is_some() {
			fields.insert(
				0,
				PdsField::password(
					"Current password",
					"current",
					"current-password",
				),
			);
		}
		let form = form(
			Self::PATH,
			"password",
			&[],
			fields,
			("Change my password", ButtonVariant::Outlined),
		);
		rsx! { <section><h2>"Password"</h2>{form}</section> }
			.xsome()
			.xok()
	}

	/// Asks for a code by `act`, or says who gives one where the host sends no
	/// mail.
	fn code_from(
		visitor: &PdsVisitor,
		act: &'static str,
		words: &'static str,
	) -> impl Bundle + use<> {
		let send = visitor
			.host
			.sends_mail()
			.then(|| Self::button(act, &[], words));
		let ask = send.is_none().then(|| {
			let host = visitor.host.name().to_string();
			rsx! { <p>"Whoever runs "{host}" gives you the code this needs."</p> }
		});
		rsx! { {send}{ask} }
	}

	async fn keys(
		visitor: &PdsVisitor,
		did: &Did,
		handle: &str,
		message: &PdsNotice,
	) -> Result<Option<impl Bundle + use<>>> {
		// one that publishes its own did holds its keys where it does
		let Ok(keys) = visitor.host.own_keys(did).await else {
			return Ok(None);
		};
		let words = match keys.is_empty() {
			true => "You have none. This host can speak for you, and you \
				could not leave it if it were gone."
				.to_string(),
			false => "With it you can carry on elsewhere if this host is \
				gone, and for three days undo what it did to who you are."
				.to_string(),
		};
		// the code first: asking for one leaves the page, and a key just made
		// on it would go with it
		let has_code = !visitor.host.sends_mail() || message.asks("key");
		let rows = keys
			.iter()
			.map(|key| {
				let remove = has_code.then(|| {
					form(
						Self::PATH,
						"remove-key",
						&[("key", Some(key.as_str()))],
						vec![PdsField::code()],
						("Remove it", ButtonVariant::Outlined),
					)
				});
				let key = key.to_string();
				rsx! { <li><p><code>{key}</code></p>{remove}</li> }
			})
			.collect::<Vec<_>>();
		let code = (!message.asks("key")).then(|| {
			Self::code_from(visitor, "send-identity", "Add or remove a key")
		});
		let make = has_code
			.then(|| own_key_form(visitor, &format!("{handle} ({did})")));
		rsx! {
			<section>
				<h2>"A key of your own"</h2>
				<p>{words}</p>
				<ul>{rows}</ul>
				{code}
				{make}
			</section>
		}
		.xsome()
		.xok()
	}

	async fn leaving(
		visitor: &PdsVisitor,
		did: &Did,
		message: &PdsNotice,
	) -> Result<impl Bundle + use<>> {
		let code = Self::code_from(visitor, "send-move", "Send me a code");
		let mut fields = vec![PdsField::code()];
		if visitor.host.login(did).await?.is_some() {
			fields.insert(
				0,
				PdsField::password("Password", "current", "current-password"),
			);
		}
		let send = (!message.asks("delete"))
			.then(|| Self::code_from(visitor, "send-delete", "Send me a code"));
		let has_code = !visitor.host.sends_mail() || message.asks("delete");
		let delete = has_code.then(|| {
			form(
				Self::PATH,
				"delete",
				&[],
				fields,
				("Delete everything, for good", ButtonVariant::Error),
			)
		});
		let open = message.asks("delete").then_some("");
		rsx! {
			<section>
				<h2>"Leaving"</h2>
				<details>
					<summary>"Move to another host"</summary>
					<p>"Begin from the host you are moving to, or a tool that moves accounts. It signs in here as you, copies everything you have, and asks for a code from this host to change where you are found. You stay who you are, and so does everyone who follows you."</p>
					{code}
				</details>
				<details {Attribute::bundle_option("open", open)}>
					<summary>"Delete your account"</summary>
					<p>"Everything you have here is removed, and others are told to forget what you published. It cannot be undone."</p>
					{send}
					{delete}
				</details>
			</section>
		}
		.xok()
	}
}
