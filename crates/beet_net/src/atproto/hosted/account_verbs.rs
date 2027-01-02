//! What a person does to their own account from their own machine, whoever
//! hosts it.
use crate::prelude::*;
use beet_core::prelude::*;

/// `<AccountVerbs/>`: a person's commands over their own account, at any host
/// that speaks the protocol, authored beneath a route of an entry on their own
/// machine and never in a url space it serves:
///
/// ```bsx
/// <FsStore bx:ref="copy" path="my-account"/>
/// <Route path="account"><AccountVerbs copy=$entity:copy/></Route>
/// ```
///
/// ```sh
/// beet account/key ada.pds.example       # make a key of my own
/// beet account/copy ada.pds.example      # copy all of it here
/// beet account/held                      # what the copy has
/// beet account/undo ada.pds.example      # undo the last change to my did
/// beet account/move ada.pds.example --pds=https://pds.example.com --handle=ada.pds.example.com
/// beet account/restore --pds=https://pds.example.com --handle=ada.pds.example.com
/// ```
///
/// Each asks at the terminal for whatever is secret, a password, a code or a
/// key, and takes none as a param, where a shell would keep it. The copy alone
/// may be taken with nobody there, by a `password` kept as a secret:
///
/// ```bsx
/// <AccountVerbs copy=$entity:copy password="ACCOUNT_PASSWORD"/>
/// ```
#[template]
pub fn AccountVerbs(
	/// The store the copy is kept in, a folder or a bucket of their own.
	#[prop(default)]
	copy: Option<Entity>,
	/// The secret holding their password, which the copy is taken by with
	/// nobody asked.
	#[prop(default)]
	password: Option<SmolStr>,
	/// The directory their did is in, the public one unless given.
	#[prop(default)]
	plc_directory: Option<Url>,
) -> impl Bundle {
	let person = PersonAccount {
		copy,
		password,
		plc_directory,
	};
	children![
		(PathPartial::new("key"), AccountKeyVerb, person.clone()),
		(PathPartial::new("undo"), AccountUndoVerb, person.clone()),
		(PathPartial::new("move"), AccountMoveVerb, person.clone()),
		(PathPartial::new("copy"), AccountCopyVerb, person.clone()),
		(PathPartial::new("held"), AccountHeldVerb, person.clone()),
		(PathPartial::new("restore"), AccountRestoreVerb, person),
	]
}

/// On each of the [`AccountVerbs`]: what they were declared with.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub struct PersonAccount {
	/// The declaration of the store the copy is kept in.
	#[entities]
	#[reflect(default)]
	pub copy: Option<Entity>,
	/// The secret holding the password the copy is taken by.
	#[reflect(default)]
	pub password: Option<SmolStr>,
	/// The directory their did is in, the public one where none is named.
	#[reflect(default)]
	pub plc_directory: Option<Url>,
}

impl PersonAccount {
	/// The copy.
	async fn copy(verb: &AsyncEntity) -> Result<AccountCopy> {
		let Some(copy) = verb.get::<Self, _>(|this| this.copy).await? else {
			bevybail!(
				"no store is named to keep the copy in, ie \
				 `<AccountVerbs copy=$entity:copy/>` beside a \
				 `<FsStore bx:ref=\"copy\" path=\"my-account\"/>`"
			);
		};
		StoreRef::resolve::<BlobStore>(verb.world(), copy)
			.await?
			.xmap(AccountCopy::new)
			.xok()
	}

	/// The password the copy is taken by, `None` where the person is asked.
	async fn password(verb: &AsyncEntity) -> Result<Option<SecretValue>> {
		let Some(label) =
			verb.get::<Self, _>(|this| this.password.clone()).await?
		else {
			return Ok(None);
		};
		verb.with_world(move |world, entity| {
			StoredSecret::nearest(world, entity, &label)
				.required(format!("`beet secrets/set {label} --role=env_var`"))
		})
		.await?
		.get()
		.await
	}

	/// The resolver of dids.
	async fn resolver(verb: &AsyncEntity) -> Result<DidResolver> {
		verb.get::<Self, _>(|this| this.plc_directory.clone())
			.await?
			.map(|directory| DidResolver {
				plc_directory: directory
					.to_string()
					.trim_end_matches('/')
					.into(),
			})
			.unwrap_or_default()
			.xok()
	}
}

/// A person at their terminal.
struct Person;

impl Person {
	/// What the person types, `subject` being what it is.
	async fn ask(subject: &str, message: String) -> Result<String> {
		OperatorPrompt::ask(OperatorAsk::secret_line(subject, message))
			.await?
			.trim()
			.to_string()
			.xok()
	}

	/// The did of `account`, a handle or a did.
	async fn did(account: &str) -> Result<Did> {
		HandleResolver::default().account(account).await?.0.xok()
	}

	/// `account` signed in to at its host as its person, by `password`, else
	/// the one they type, which no app is given.
	async fn sign_in(
		verb: &AsyncEntity,
		account: &str,
		password: Option<SecretValue>,
	) -> Result<XrpcPds> {
		let resolver = PersonAccount::resolver(verb).await?;
		let did = Self::did(account).await?;
		let host = resolver.resolve(&did).await?.pds_endpoint()?;
		let password = match password {
			Some(password) => password.expose().to_string(),
			None => {
				OperatorPrompt::ask(
					OperatorAsk::secret_line(
						"the account's password",
						format!("the password of {account} at {host}: "),
					)
					.with_instead(
						"name the secret holding it, ie `<AccountVerbs \
						 password=\"ACCOUNT_PASSWORD\"/>`, which \
						 `account/copy` reads",
					),
				)
				.await?
			}
		};
		let session =
			match PdsSession::sign_in(&host, did.as_str(), &password).await {
				Err(err) if XrpcError::is(&err, PdsSession::ASKS_CODE) => {
					let code = Self::ask(
						"the code your host sent",
						"the code your host just sent you: ".into(),
					)
					.await?;
					PdsSession::sign_in_with(
						&host,
						did.as_str(),
						&password,
						Some(&code),
					)
					.await?
				}
				session => session?,
			};
		session.with_resolver(resolver).xok()
	}

	/// The code the host `session` is of changes the account's did for,
	/// `then` being what typing it does.
	async fn code(session: &XrpcPds, then: &str) -> Result<String> {
		let from = match AccountMove::ask_code(session).await {
			Ok(()) => "the code your host sent you".to_string(),
			// one that sends no mail says so, and there is a code all the same
			Err(err) => match err.downcast_ref::<XrpcError>() {
				Some(refused) => format!(
					"your host sent no code, saying \"{}\", so ask whoever \
					 runs it for one. The code",
					refused.message
				),
				None => return Err(err),
			},
		};
		Self::ask("the code your host sent", format!("{from}{then}: ")).await
	}

	/// The key of their own the person kept.
	async fn key() -> Result<OwnKey> {
		Self::ask("your own key", "your own key, `z42t..`: ".into())
			.await?
			.xmap(|key| OwnKey::parse(&key))
	}

	/// How the account is known at the host at `host`, which is asked for a
	/// password only where it keeps them.
	async fn arrival(
		host: &str,
		handle: SmolStr,
		email: Option<SmolStr>,
		invite_code: Option<SmolStr>,
	) -> Result<MoveArrival> {
		let password = OperatorPrompt::ask(OperatorAsk::secret_line(
			"the password there",
			format!(
				"a password for {host}, or yours where you left it before: "
			),
		))
		.await?;
		MoveArrival {
			handle,
			email,
			password: (!password.is_empty()).then(|| password.into()),
			invite_code,
		}
		.xok()
	}
}

/// Make a key of your own and put it first in your did's list, so you can
/// leave a host that is gone and undo what it does to who you are.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn AccountKeyVerb(
	/// The account, by handle or did.
	#[param(path)]
	account: SmolStr,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let session = Person::sign_in(&cx.caller, &account, None).await?;
	let key = OwnKey::generate()?;
	// kept before anything names it, so none is named that nobody holds
	let typed = Person::ask(
		"your own key",
		format!(
			"your own key, told this once and kept by nobody else:\n\n    {}\n\n\
			 keep it somewhere that is neither this machine alone nor your \
			 host, then type it back: ",
			key.expose()?
		),
	)
	.await?;
	if OwnKey::parse(&typed)? != key {
		bevybail!("that is another key, so nothing was changed");
	}
	let code = Person::code(&session, "").await?;
	key.add_to(&session, &code).await?;
	Response::ok_text(format!(
		"{} is first in the list of {account}",
		key.did_key()
	))
	.xok()
}

/// Undo the last change made to your did by your host or anyone else whose
/// key is after yours, within three days of it.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn AccountUndoVerb(
	/// The account, by did, or by handle where that still finds it.
	#[param(path)]
	account: SmolStr,
	/// The change to go back to, by its cid in the did's log, the one before
	/// the last unless given.
	#[param]
	to: Option<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let resolver = PersonAccount::resolver(&cx.caller).await?;
	let did = Person::did(&account).await?;
	let to = to.map(|cid| Cid::parse(&cid)).transpose()?;
	let back = Person::key()
		.await?
		.undo(
			&PlcDirectory::new(&resolver.plc_directory),
			&did,
			to.as_ref(),
		)
		.await?;
	Response::ok_text(format!(
		"{did} is again as it was made at {}",
		back.created.format_iso8601_mins()
	))
	.xok()
}

/// Copy everything your account is to a store of your own: what is public,
/// each private space and every file. Run it again to add what is new.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn AccountCopyVerb(
	/// The account, by handle or did.
	#[param(path)]
	account: SmolStr,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let copy = PersonAccount::copy(&cx.caller).await?;
	let password = PersonAccount::password(&cx.caller).await?;
	let session = Person::sign_in(&cx.caller, &account, password).await?;
	Response::ok_text(copy.take(&session).await?.describe()).xok()
}

/// What the copy has of your records, your private spaces and your files.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn AccountHeldVerb(cx: ActionContext<Request>) -> Result<Response> {
	match PersonAccount::copy(&cx.caller).await?.held().await? {
		Some(held) => held.describe(),
		None => "no copy was taken here yet".into(),
	}
	.xmap(Response::ok_text)
	.xok()
}

/// Move your account to another host with everything in it, your did and who
/// follows you as they were. One interrupted is finished by running it again.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn AccountMoveVerb(
	/// The account, by handle or did.
	#[param(path)]
	account: SmolStr,
	/// The address of the host it moves to.
	#[param]
	pds: SmolStr,
	/// The handle it has there: one that host gives, or a domain of your own.
	#[param]
	handle: SmolStr,
	/// Your email address, for a host that asks.
	#[param]
	email: Option<SmolStr>,
	/// Your invitation, for a host that asks.
	#[param]
	invite: Option<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let old = Person::sign_in(&cx.caller, &account, None).await?;
	let left = old.endpoint().await?;
	if left.trim_end_matches('/') == pds.trim_end_matches('/') {
		// it was stopped once the did was changed, so only this remains
		AccountMove::activate(&old).await?;
		return Response::ok_text(format!("{account} is at {pds}")).xok();
	}
	let arrival = Person::arrival(&pds, handle, email, invite).await?;
	let moving = AccountMove::begin(&old, &pds, &arrival).await?;
	let counts = moving.carry().await?;
	let lost = MoveCounts::describe_missing(&counts.missing, &left);
	OperatorPrompt::ask(OperatorAsk::notice(
		"where the move is",
		format!(
			"all {} records are at {pds}, and nothing the network sees has \
			 changed yet{lost}",
			counts.records
		),
	))
	.await?;
	let code = Person::code(&old, ", which moves you there").await?;
	moving.switch(&code).await?;
	Response::ok_text(format!("{account} is at {pds}{lost}")).xok()
}

/// Carry on at another host from the copy, with a key of your own, the host
/// you had being gone.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn AccountRestoreVerb(
	/// The address of the host it goes to.
	#[param]
	pds: SmolStr,
	/// The handle it has there: one that host gives, or a domain of your own.
	#[param]
	handle: SmolStr,
	/// Your email address, for a host that asks.
	#[param]
	email: Option<SmolStr>,
	/// Your invitation, for a host that asks.
	#[param]
	invite: Option<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let copy = PersonAccount::copy(&cx.caller).await?;
	let key = Person::key().await?;
	let arrival = Person::arrival(&pds, handle, email, invite).await?;
	let resolver = PersonAccount::resolver(&cx.caller).await?;
	let restored = copy.restore(&resolver, &key, &pds, &arrival).await?;
	Response::ok_text(
		match restored.is_later {
			true => format!(
				"your account is at {pds}, with what it had there, which is later \
			 than your copy"
			),
			false => format!("your account is at {pds}"),
		} + &MoveCounts::describe_missing(
			&restored.missing,
			"the host you had",
		),
	)
	.xok()
}
