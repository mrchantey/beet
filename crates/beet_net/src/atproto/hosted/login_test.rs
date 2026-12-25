//! How the people of a [`PdsHost`] sign up, sign in and get back in.
use super::pds_host::*;
use crate::prelude::*;
use beet_core::prelude::*;

const ADA: &str = "ada@example.com";
const PASSWORD: &str = "correct horse battery";

/// A host that keeps passwords and sends mail, each read back.
struct Mailing {
	pds: TestPds,
	plc: TestPlc,
	mail: MemoryMail,
}

impl Mailing {
	async fn new() -> Self {
		let mail = MemoryMail::default();
		let sender = MailSender::new(mail.clone());
		let plc = TestPlc::spawn().await;
		let pds = TestPds::spawn_with(
			Did::parse(EmulatorPds::TEST_DID).unwrap(),
			plc.clone(),
			move |options| {
				options.keep_passwords(
					PasswordVerifier::new(PasswordKeys::generate().unwrap())
						.with_cost(PasswordCost {
							memory: 64,
							passes: 1,
						}),
				);
				options.mail = Some(sender);
			},
		)
		.await;
		Self { pds, plc, mail }
	}

	fn host(&self) -> &PdsHost { &self.pds.host }

	/// The code of the last message sent, which was to `to`.
	fn code(&self, to: &str) -> String {
		let mail = self.mail.sent().pop().unwrap();
		mail.to.as_str().xpect_eq(to);
		mail.text
			.lines()
			.find_map(|line| line.strip_prefix("    "))
			.unwrap()
			.to_string()
	}

	/// An account begun as the sign up page begins one.
	async fn sign_up(&self, handle: &str, email: &str) -> Did {
		let address = MailAddress::parse(email).unwrap();
		self.host().send_sign_up(&address).await.unwrap();
		self.host()
			.sign_up(&SignUp {
				handle: handle.into(),
				email: Some((address, self.code(email))),
				password: Some(PASSWORD.into()),
				invite: None,
			})
			.await
			.unwrap()
	}

	/// Ask for a new password for whoever `email` is the address of.
	async fn reset(&self, email: &str) {
		let address = MailAddress::parse(email).unwrap();
		self.host().send_password_reset(&address).await.unwrap();
		self.host().settle_owed().await.unwrap();
	}

	/// Sign in to `ada.pds.example` as a browser sending `cookies` does.
	async fn visit(
		&self,
		cookies: Option<&str>,
		password: &str,
	) -> Result<(HostedVisit, Vec<String>)> {
		let request = Request::get(&self.pds.url);
		let request = match cookies {
			Some(cookies) => request.with_header_raw("cookie", cookies),
			None => request,
		};
		self.host()
			.sign_in_visitor(
				&request.into_parts().0,
				"ada.pds.example",
				password,
				None,
			)
			.await
	}

	async fn session(&self, name: &str, password: &str) -> Result<XrpcPds> {
		PdsSession::sign_in(&self.pds.url, name, password).await
	}

	/// `method` called as `pds`, or by nobody.
	async fn call(
		&self,
		pds: Option<&XrpcPds>,
		method: &str,
		body: Option<Value>,
	) -> Result<Value> {
		let anyone = XrpcPds::new(Did::parse(EmulatorPds::TEST_DID)?)
			.with_endpoint(&self.pds.url);
		pds.unwrap_or(&anyone)
			.call(method, pds.is_some(), |url| match &body {
				Some(body) => Request::post(url).with_json_body(body),
				None => Request::get(url).xok(),
			})
			.await?
			.text()
			.await?
			.xmap(|text| match text.is_empty() {
				true => Value::default().xok(),
				false => Value::parse_json(&text).map_err(Into::into),
			})
	}
}

fn refused(result: Result<impl core::fmt::Debug>, name: &str) {
	let err = result.unwrap_err();
	PdsRefusal::of(&err)
		.map(|refusal| refusal.name.as_str() == name)
		.unwrap_or_else(|| XrpcError::is(&err, name))
		.xmap(|same| match same {
			true => {}
			false => panic!("expected `{name}`, found {err}"),
		});
}

/// A person begins an account with a code sent to them, signs in by their
/// handle or address, and once they forget their password chooses another by
/// email, which ends every other way in.
#[beet_core::test(timeout_ms = 60_000)]
async fn gets_back_in_by_email() {
	let mailing = Mailing::new().await;
	let host = mailing.host();
	let did = mailing.sign_up("ada.pds.example", ADA).await;
	let first = mailing.session("ada.pds.example", PASSWORD).await.unwrap();
	mailing.session("Ada@Example.com", PASSWORD).await.unwrap();
	refused(
		mailing.session("ada.pds.example", "a wrong guess").await,
		"AuthenticationRequired",
	);
	let session = mailing
		.call(Some(&first), "com.atproto.server.getSession", None)
		.await
		.unwrap();
	session["email"].as_str().unwrap().xpect_eq(ADA);
	session["emailConfirmed"].as_bool().unwrap().xpect_true();
	let (app, _) = host
		.create_app_password(
			&ProvenSignIn::operator(did.clone()),
			"laptop",
			false,
		)
		.await
		.unwrap();
	mailing.session("ada.pds.example", &app).await.unwrap();

	let reset = async |email: &str| {
		mailing
			.call(
				None,
				"com.atproto.server.requestPasswordReset",
				Some(value!({ "email": email })),
			)
			.await
			.unwrap();
		host.settle_owed().await.unwrap();
	};
	// an address nobody here has is answered alike, and sent nothing
	let sent = mailing.mail.sent().len();
	reset("eve@example.com").await;
	mailing.mail.sent().len().xpect_eq(sent);
	reset(ADA).await;
	let code = mailing.code(ADA);
	let choose = async |password: &str| {
		mailing
			.call(
				None,
				"com.atproto.server.resetPassword",
				Some(
					value!({ "token": (code.as_str()), "password": password }),
				),
			)
			.await
	};
	// one too short is refused with the code still good
	refused(choose("short").await, "InvalidPassword");
	choose("another password").await.unwrap();
	refused(choose("a third password").await, "InvalidToken");
	mailing
		.mail
		.sent()
		.pop()
		.unwrap()
		.text
		.xpect_contains("has a new password");
	for password in [PASSWORD, &app] {
		refused(
			mailing.session("ada.pds.example", password).await,
			"AuthenticationRequired",
		);
	}
	mailing
		.call(Some(&first), "com.atproto.server.getSession", None)
		.await
		.unwrap_err();
	mailing
		.session("ada.pds.example", "another password")
		.await
		.unwrap();
}

/// Guesses run out for a name with an account and for one without alike, and
/// the person still gets in by email.
#[beet_core::test(timeout_ms = 60_000)]
async fn limits_guesses() {
	let mailing = Mailing::new().await;
	mailing.sign_up("ada.pds.example", ADA).await;
	for name in ["ada.pds.example", "nobody.pds.example"] {
		for _ in 0..10 {
			refused(
				mailing.session(name, "a wrong guess").await,
				"AuthenticationRequired",
			);
		}
		refused(mailing.session(name, PASSWORD).await, "RateLimitExceeded");
	}
	// an address runs out by itself, or it would say whose it is
	for _ in 0..10 {
		refused(
			mailing.session(ADA, "a wrong guess").await,
			"AuthenticationRequired",
		);
	}
	refused(mailing.session(ADA, PASSWORD).await, "RateLimitExceeded");
	mailing.reset(ADA).await;
	mailing
		.host()
		.reset_password(&mailing.code(ADA), "another password")
		.await
		.unwrap();
	mailing.session(ADA, "another password").await.unwrap();
}

/// An address is another's until a code sent there says otherwise, the one
/// before it standing until then and told of the change.
#[beet_core::test(timeout_ms = 60_000)]
async fn proves_an_address() {
	let mailing = Mailing::new().await;
	let ada = mailing.sign_up("ada.pds.example", ADA).await;
	// asked for again, its reader alone is told there is an account
	mailing
		.host()
		.send_sign_up(&MailAddress::parse(ADA).unwrap())
		.await
		.unwrap();
	mailing
		.mail
		.sent()
		.pop()
		.unwrap()
		.text
		.xpect_contains("ada.pds.example");

	let session = mailing.session(ADA, PASSWORD).await.unwrap();
	let call = async |method: &str, body: Value| {
		mailing
			.call(
				Some(&session),
				&format!("com.atproto.server.{method}"),
				Some(body),
			)
			.await
	};
	let asked = value!({ "email": "ada@elsewhere.example" });
	refused(call("updateEmail", asked.clone()).await, "TokenRequired");
	call("requestEmailUpdate", value!({})).await.unwrap()["tokenRequired"]
		.as_bool()
		.unwrap()
		.xpect_true();
	let mut asked = asked;
	asked.insert("token", mailing.code(ADA)).unwrap();
	call("updateEmail", asked.clone()).await.unwrap();
	let code = mailing.code("ada@elsewhere.example");
	mailing.session(ADA, PASSWORD).await.unwrap();
	asked.insert("token", code).unwrap();
	call("confirmEmail", asked).await.unwrap();
	let told = mailing.mail.sent().pop().unwrap();
	told.to.as_str().xpect_eq(ADA);
	told.text.xpect_contains("at another address");
	mailing
		.session("ada@elsewhere.example", PASSWORD)
		.await
		.unwrap();
	refused(
		mailing.session(ADA, PASSWORD).await,
		"AuthenticationRequired",
	);

	// one another account has is never a second's
	let bob = mailing.sign_up("bob.pds.example", "bob@example.com").await;
	let taken = MailAddress::parse("ada@elsewhere.example").unwrap();
	mailing.host().ask_email(&bob, &taken).await.unwrap();
	refused(
		mailing
			.host()
			.confirm_email(&bob, &mailing.code(taken.as_str()))
			.await,
		"EmailNotAvailable",
	);
	// and one an account deleted had is free again
	mailing
		.host()
		.set_standing(&ada, AccountStatus::Deleted, None)
		.await
		.unwrap();
	mailing
		.host()
		.find_person(taken.as_str())
		.await
		.unwrap_err();
}

/// A code opens an account for the address it was sent to alone, and a name
/// refused leaves it good for another.
#[beet_core::test(timeout_ms = 60_000)]
async fn begins_whole_or_not_at_all() {
	let mailing = Mailing::new().await;
	let address = MailAddress::parse(ADA).unwrap();
	mailing.host().send_sign_up(&address).await.unwrap();
	let first = mailing.code(ADA);
	mailing.host().send_sign_up(&address).await.unwrap();
	let code = mailing.code(ADA);
	let ask = async |handle: &str, email: &str, password: &str| {
		mailing
			.host()
			.sign_up(&SignUp {
				handle: handle.into(),
				email: Some((MailAddress::parse(email).unwrap(), code.clone())),
				password: Some(password.into()),
				invite: None,
			})
			.await
	};
	refused(
		ask("ada.pds.example", "eve@example.com", PASSWORD).await,
		"InvalidToken",
	);
	refused(
		ask("ada.pds.example", ADA, "short").await,
		"InvalidPassword",
	);
	refused(
		ask("admin.pds.example", ADA, PASSWORD).await,
		"InvalidHandle",
	);
	ask("ada.pds.example", ADA, PASSWORD).await.unwrap();
	refused(
		ask("another.pds.example", ADA, PASSWORD).await,
		"InvalidToken",
	);
	// a code sent before that account began begins no second
	let second = mailing
		.host()
		.sign_up(&SignUp {
			handle: "another.pds.example".into(),
			email: Some((address, first)),
			password: Some(PASSWORD.into()),
			invite: None,
		})
		.await;
	refused(second, "EmailNotAvailable");
	mailing
		.host()
		.find("another.pds.example")
		.await
		.unwrap_err();
}

/// An account no one person is behind is signed in to as another, which the
/// sign in says, and has neither a password nor an address.
#[beet_core::test(timeout_ms = 60_000)]
async fn signs_in_as_another() {
	let mailing = Mailing::new().await;
	let host = mailing.host();
	let ada = mailing.sign_up("ada.pds.example", ADA).await;
	let bob = mailing.sign_up("bob.pds.example", "bob@example.com").await;
	let club = host
		.create_account("club.pds.example", Vec::new())
		.await
		.unwrap();
	host.set_login(
		&club,
		AccountsLogin::login(core::slice::from_ref(&ada)).unwrap(),
		None,
	)
	.await
	.unwrap();
	let proven = host
		.sign_in("club.pds.example", LoginProof::Account(ada.clone()))
		.await
		.unwrap();
	proven.did.xpect_eq(club.clone());
	proven.approver.as_str().xpect_eq(ada.as_str());
	refused(
		host.sign_in("club.pds.example", LoginProof::Account(bob))
			.await,
		"AuthenticationRequired",
	);
	for _ in 0..10 {
		refused(
			mailing.session("club.pds.example", PASSWORD).await,
			"AuthenticationRequired",
		);
	}
	// however many guess at it, those it names come in
	host.sign_in("club.pds.example", LoginProof::Account(ada.clone()))
		.await
		.unwrap();
	// so none of its people takes it from the others by email
	refused(
		host.ask_email(&club, &MailAddress::parse("club@example.com").unwrap())
			.await,
		"NotAuthorized",
	);
	host.set_login(
		&ada,
		AccountsLogin::login(core::slice::from_ref(&club)).unwrap(),
		None,
	)
	.await
	.unwrap();
	let sent = mailing.mail.sent().len();
	mailing.reset(ADA).await;
	mailing.mail.sent().len().xpect_eq(sent);
}

/// Someone in to a shared account as one of its people is out of it once
/// that person chooses another password, with whatever they made there and
/// wherever it let them in to in turn, while another of its people stays.
#[beet_core::test(timeout_ms = 60_000)]
async fn a_new_password_ends_what_it_approved_elsewhere() {
	let mailing = Mailing::new().await;
	let host = mailing.host();
	let ada = mailing.sign_up("ada.pds.example", ADA).await;
	let bob = mailing.sign_up("bob.pds.example", "bob@example.com").await;
	let mut shared = Vec::new();
	for (name, people) in [
		("club.pds.example", vec![ada.clone(), bob.clone()]),
		("league.pds.example", Vec::new()),
	] {
		let did = host.create_account(name, Vec::new()).await.unwrap();
		let people = match people.is_empty() {
			// the league's one member is the club
			true => shared.clone(),
			false => people,
		};
		host.set_login(&did, AccountsLogin::login(&people).unwrap(), None)
			.await
			.unwrap();
		shared.push(did);
	}
	let [club, league] = &shared[..] else {
		unreachable!()
	};
	let parts = Request::get(host.url()).parts().clone();
	let visit = async |name: &str, password: &str, by: Option<&HostedVisit>| {
		host.sign_in_visitor(&parts, name, password, by)
			.await
			.map(|(visit, _)| visit)
	};
	let own = visit("ada.pds.example", PASSWORD, None).await.unwrap();
	let bobs = visit("bob.pds.example", PASSWORD, None).await.unwrap();
	let in_club = visit("club.pds.example", "", Some(&own)).await.unwrap();
	visit("league.pds.example", "", Some(&in_club))
		.await
		.unwrap();
	let stays = visit("club.pds.example", "", Some(&bobs)).await.unwrap();
	let (password, _) = host
		.create_app_password(&in_club.proven(), "laptop", false)
		.await
		.unwrap();
	mailing
		.session("club.pds.example", &password)
		.await
		.unwrap();

	// what it let in stands on ada's sign in still, with the club's own gone
	host.end_visit(&in_club).await.unwrap();
	host.sign_ins(league).await.unwrap().len().xpect_eq(1);
	host.set_password(&ada, "another password", Some(&own.sign_in.id))
		.await
		.unwrap();
	host.sign_ins(&ada).await.unwrap().len().xpect_eq(1);
	host.sign_ins(league).await.unwrap().len().xpect_eq(0);
	host.sign_ins(club)
		.await
		.unwrap()
		.into_iter()
		.map(|sign_in| sign_in.id)
		.collect::<Vec<_>>()
		.xpect_eq(vec![stays.sign_in.id]);
	refused(
		mailing.session("club.pds.example", &password).await,
		"AuthenticationRequired",
	);
	// nor does a sign in that has ended let anyone in anywhere
	visit("club.pds.example", "", Some(&own)).await.unwrap();
	host.end_sign_ins(&ada, None).await.unwrap();
	refused(
		visit("club.pds.example", "", Some(&own)).await,
		"AuthenticationRequired",
	);
	host.sign_ins(club).await.unwrap().len().xpect_eq(1);
	// nor does one to an account the host has closed
	let bobs = visit("bob.pds.example", PASSWORD, None).await.unwrap();
	host.close(&bob, AccountStatus::Takendown).await.unwrap();
	host.sign_ins(club).await.unwrap().len().xpect_eq(0);
	refused(
		visit("club.pds.example", "", Some(&bobs)).await,
		"AuthenticationRequired",
	);
	host.sign_ins(club).await.unwrap().len().xpect_eq(0);
}

/// Whatever rested on a password ends with it: a sign in just proven and not
/// yet kept, an app let in and not yet arrived, a code sent before.
#[beet_core::test(timeout_ms = 60_000)]
async fn a_new_password_ends_the_last() {
	let mailing = Mailing::new().await;
	let host = mailing.host();
	let did = mailing.sign_up("ada.pds.example", ADA).await;
	let proven = host
		.sign_in(ADA, LoginProof::Password(PASSWORD.into()))
		.await
		.unwrap();
	let (visit, _) = mailing.visit(None, PASSWORD).await.unwrap();
	let sign_in = |proven: &ProvenSignIn| {
		HostedSignIn::new(SignInMeans::Browser, proven, Timestamp::now())
			.unwrap()
	};
	for proven in [&proven, &visit.proven()] {
		host.keep_sign_in(&did, &sign_in(proven), &proven.proof)
			.await
			.unwrap();
	}
	mailing.reset(ADA).await;
	let late = mailing.code(ADA);
	host.set_password(&did, "another password", None)
		.await
		.unwrap();
	for proven in [&proven, &visit.proven()] {
		refused(
			host.keep_sign_in(&did, &sign_in(proven), &proven.proof)
				.await,
			"AuthenticationRequired",
		);
		refused(
			host.create_app_password(proven, "late", false).await,
			"AuthenticationRequired",
		);
	}
	host.sign_ins(&did).await.unwrap().len().xpect_eq(0);
	refused(
		host.reset_password(&late, "a third password").await,
		"InvalidToken",
	);
	// nor does one sent to an address since replaced
	mailing.reset(ADA).await;
	let late = mailing.code(ADA);
	let next = MailAddress::parse("ada@elsewhere.example").unwrap();
	host.ask_email(&did, &next).await.unwrap();
	host.confirm_email(&did, &mailing.code(next.as_str()))
		.await
		.unwrap();
	refused(
		host.reset_password(&late, "a third password").await,
		"InvalidToken",
	);
	mailing
		.session("ada.pds.example", "another password")
		.await
		.unwrap();
}

/// A stranger who runs out the guesses, or has codes sent, keeps nobody out
/// who is in already and stops no message to them.
#[beet_core::test(timeout_ms = 60_000)]
async fn a_stranger_keeps_nobody_out() {
	let mailing = Mailing::new().await;
	let host = mailing.host();
	mailing.sign_up("ada.pds.example", ADA).await;
	let (visit, cookies) = mailing.visit(None, PASSWORD).await.unwrap();
	for _ in 0..10 {
		refused(
			mailing.visit(None, "a wrong guess").await,
			"AuthenticationRequired",
		);
	}
	refused(mailing.visit(None, PASSWORD).await, "RateLimitExceeded");
	let sent_back = |cookies: &[String]| {
		cookies
			.iter()
			.map(|cookie| cookie.split(';').next().unwrap())
			.collect::<Vec<_>>()
			.join("; ")
	};
	let known = sent_back(&cookies);
	mailing.visit(Some(&known), PASSWORD).await.unwrap();
	// one made up is no browser anybody signed in from
	let made_up = known.replace("pds_known=did", "pds_known=x.did");
	refused(
		mailing.visit(Some(&made_up), PASSWORD).await,
		"RateLimitExceeded",
	);
	for _ in 0..8 {
		mailing.reset(ADA).await;
	}
	mailing.code(ADA);
	mailing.mail.sent().len().xpect_eq(3);
	let changed = host
		.change_password(&visit, PASSWORD, "another password")
		.await
		.unwrap();
	mailing
		.mail
		.sent()
		.pop()
		.unwrap()
		.text
		.xpect_contains("has a new password");
	// nor does giving the address as theirs stop what is sent to it
	let eve = mailing.sign_up("eve.pds.example", "eve@example.com").await;
	let ada = MailAddress::parse(ADA).unwrap();
	for _ in 0..6 {
		host.ask_email(&eve, &ada).await.unwrap();
	}
	refused(host.ask_email(&eve, &ada).await, "RateLimitExceeded");
	host.send_code(&visit.did, CodePurpose::Identity)
		.await
		.unwrap();
	// and a browser known by the last password is a stranger's now
	for _ in 0..10 {
		refused(
			mailing.visit(None, "a wrong guess").await,
			"AuthenticationRequired",
		);
	}
	refused(
		mailing.visit(Some(&known), "another password").await,
		"RateLimitExceeded",
	);
	mailing
		.visit(Some(&sent_back(&[changed])), "another password")
		.await
		.unwrap();
}

/// An account begun as the directory answers nothing is finished once it
/// does, its person able to enter it. Until then it is not ended either, and
/// nobody else waits on it.
#[beet_core::test(timeout_ms = 60_000)]
async fn begins_an_account_later() {
	let mailing = Mailing::new().await;
	let host = mailing.host();
	mailing.sign_up("bob.pds.example", "bob@example.com").await;
	let address = MailAddress::parse(ADA).unwrap();
	host.send_sign_up(&address).await.unwrap();
	let asked = SignUp {
		handle: "ada.pds.example".into(),
		email: Some((address, mailing.code(ADA))),
		password: Some(PASSWORD.into()),
		invite: None,
	};
	mailing.plc.set_down(true);
	refused(host.sign_up(&asked).await, "AccountPending");
	let did = host.find("ada.pds.example").await.unwrap();
	refused(
		host.set_standing(&did, AccountStatus::Takendown, None)
			.await,
		"AccountPending",
	);
	host.send_password_reset(&MailAddress::parse("bob@example.com").unwrap())
		.await
		.unwrap();
	host.settle_owed().await.unwrap_err();
	mailing.code("bob@example.com");
	mailing.plc.set_down(false);
	host.tend_by(Timestamp::now() + Duration::from_hours(1))
		.await
		.unwrap();
	mailing.session("ada.pds.example", PASSWORD).await.unwrap();
	mailing.session(ADA, PASSWORD).await.unwrap();
	// and closed, it stays so
	host.set_standing(&did, AccountStatus::Deleted, None)
		.await
		.unwrap();
	host.tend_by(Timestamp::now() + Duration::from_hours(1))
		.await
		.unwrap();
	host.listing(&did)
		.await
		.unwrap()
		.status
		.xpect_eq(AccountStatus::Deleted);
}

/// An account's rows, stolen whole, hold neither its password nor its
/// address, and no guess at either is checked against them.
#[beet_core::test(timeout_ms = 60_000)]
async fn a_stolen_partition_says_nothing() {
	let mailing = Mailing::new().await;
	let host = mailing.host();
	let did = mailing.sign_up("ada.pds.example", ADA).await;
	let rows = host.account(&did).await.unwrap().rows().clone();
	for partition in [&rows, host.rows()] {
		for table in partition.tables().await.unwrap() {
			for row in partition
				.scan(&TableSpec::new(table), default())
				.await
				.unwrap()
				.rows
			{
				let row = format!("{row:?}");
				for secret in [PASSWORD, "ada@example"] {
					row.contains(secret).xpect_false();
				}
			}
		}
	}
	let login = host.login(&did).await.unwrap().unwrap();
	// the thief knows the hash, its salt and even the password, and learns
	// nothing without the host's own key
	PasswordVerifier::new(PasswordKeys::generate().unwrap())
		.check(&login.kept.into_serde().unwrap(), PASSWORD)
		.unwrap_err();
}

/// The host's key for passwords lost, everyone is answered as for a wrong one
/// and gets back in by choosing another.
#[beet_core::test(timeout_ms = 60_000)]
async fn outlives_its_password_key() {
	let mailing = Mailing::new().await;
	let host = mailing.host();
	let did = mailing.sign_up("ada.pds.example", ADA).await;
	let lost = PasswordVerifier::new(PasswordKeys::generate().unwrap());
	let login = PasswordLogin::login(&lost, PASSWORD).unwrap();
	host.set_login(&did, login, None).await.unwrap();
	let err = mailing
		.session("ada.pds.example", PASSWORD)
		.await
		.unwrap_err();
	XrpcError::is(&err, "AuthenticationRequired").xpect_true();
	let address = MailAddress::parse(ADA).unwrap();
	host.send_password_reset(&address).await.unwrap();
	host.settle_owed().await.unwrap();
	let code = mailing.code(ADA);
	// what a person is told is words alone, never where in the code
	let short = host.reset_password(&code, "short").await.unwrap_err();
	PdsRefusal::of(&short)
		.unwrap()
		.message
		.xpect_eq("a password is at least 8 characters");
	host.reset_password(&code, PASSWORD).await.unwrap();
	mailing.session("ada.pds.example", PASSWORD).await.unwrap();
}

/// A set an app names is read from the repo of whoever its name's domain
/// says publishes it, wherever that is, and written out in full.
#[beet_core::test(timeout_ms = 60_000)]
async fn reads_a_set_where_it_is_published() {
	let plc = TestPlc::spawn().await;
	let publisher = Did::parse(EmulatorPds::TEST_DID).unwrap();
	let far = TestPds::spawn_with(publisher.clone(), plc.clone(), |_| {}).await;
	let name = nsid!("com.example.calendar.auth");
	far.repo(&publisher)
		.await
		.put_record(
			&LexiconDoc::COLLECTION,
			Rkeyed::new(
				Rkey::parse(name.as_str()).unwrap(),
				value!({
					"$type": (LexiconDoc::COLLECTION.as_str()),
					"lexicon": 1,
					"id": (name.as_str()),
					"defs": { "main": {
						"type": "permission-set",
						"title": "Your calendar",
						"permissions": [
							{ "type": "permission", "resource": "repo",
								"collection": ["com.example.calendar.event"],
								"action": ["create"] },
						],
					}},
				})
				.try_into()
				.unwrap(),
			),
		)
		.await
		.unwrap();
	let asked = SmolStr::from(name.lexicon_record());
	let dns = HttpServer::spawn_test(exchange_ext::handler_async(
		move |request: Request| {
			let (asked, publisher) = (asked.clone(), publisher.clone());
			async move {
				let answer = match request.get_param("name") == Some(&*asked) {
					true => value!([{
						"name": (asked.as_str()), "type": 16u32, "TTL": 60u32,
						"data": (format!("\"did={publisher}\"")),
					}]),
					false => value!([]),
				};
				Response::with_json(
					&value!({ "Status": 0u32, "Answer": answer }),
				)
				.unwrap()
			}
		},
	))
	.await;
	let near = TestPds::spawn_with(
		Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap(),
		plc,
		|options| options.dns = DohResolver::new(dns),
	)
	.await;
	let (scope, sets) = near
		.host
		.expand_scope("atproto include:com.example.calendar.auth")
		.await
		.unwrap();
	scope.xpect_eq(
		"atproto repo?collection=com.example.calendar.event&action=create",
	);
	sets[0].title.as_deref().xpect_eq(Some("Your calendar"));
	near.host
		.expand_scope("atproto include:com.example.nobody.auth")
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("nobody publishes");
}
