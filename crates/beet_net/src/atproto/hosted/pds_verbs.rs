//! What the operator of a PDS does to it, each a command and each recorded.
use crate::prelude::*;
use beet_core::prelude::*;

/// `<PdsVerbs/>`: the commands of the operator of the [`PdsService`] above
/// it, or the only one, authored beneath `<Route path="pds">` in the entry's
/// own commands and never in a url space it serves.
///
/// ```bsx
/// <Route path="pds"><PdsVerbs/></Route>
/// ```
///
/// ```sh
/// beet pds/account/create ada.pds.example
/// beet pds/account/app-password ada.pds.example --name=laptop
/// beet pds/account/standing ada.pds.example --to=takendown --reason="a court order"
/// ```
///
/// An account is named by its handle or its did. A code or password is told
/// this once, its keyed hash alone being kept.
#[template]
pub fn PdsVerbs() -> impl Bundle {
	children![
		(PathPartial::new("account/list"), PdsAccounts),
		(PathPartial::new("account/create"), PdsCreateAccount),
		(PathPartial::new("group/create"), PdsCreateGroup),
		(PathPartial::new("account/app-password"), PdsAppPassword),
		(
			PathPartial::new("account/remove-app-password"),
			PdsRemoveAppPassword
		),
		(PathPartial::new("account/code"), PdsCode),
		(PathPartial::new("account/standing"), PdsStanding),
		(PathPartial::new("account/limits"), PdsAccountLimits),
		(PathPartial::new("acts"), PdsActs),
		(PathPartial::new("invite"), PdsInvite),
		(PathPartial::new("app/approve"), PdsApproveApp),
		(PathPartial::new("tend"), PdsTend),
	]
}

/// Every account and its standing.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsAccounts(cx: ActionContext<Request>) -> Result<Response> {
	let host = PdsService::host(&cx.caller).await?;
	let mut lines = String::new();
	for listing in host.rows().table::<HostedListing>().get_all().await? {
		lines.push_str(&format!(
			"{}  {}  {}\n",
			listing.did,
			listing.handle.as_deref().unwrap_or("-"),
			listing.status
		));
	}
	Response::ok_text(lines).xok()
}

/// Begin an account, its did issued by this host.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsCreateAccount(
	/// Its handle, beneath one of the host's domains.
	#[param(path)]
	handle: SmolStr,
	/// The person's own key, a `did:key`, ahead of the host's: with it they
	/// can undo whatever the host does to their did.
	#[param]
	rotation_key: Option<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let host = PdsService::host(&cx.caller).await?;
	let did = host
		.create_account(&handle, rotation_key.into_iter().collect())
		.await?;
	host.settle_owed().await?;
	Response::ok_text(did.to_string()).xok()
}

/// Found an atmosphere group, its did issued by this host, which hosts them
/// ([`GroupHost`]). It has no password: its members sign in to it as
/// themselves.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsCreateGroup(
	/// Its handle, beneath one of the host's domains.
	#[param(path)]
	handle: SmolStr,
	/// Its first admin, a handle or a did on any host.
	#[param]
	founder: SmolStr,
	/// Its name, as people read it, its handle unless given.
	#[param]
	name: Option<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let host = PdsService::host(&cx.caller).await?;
	let founder = host.find_anywhere(&founder).await?;
	let name = name.unwrap_or_else(|| handle.clone());
	let did = host
		.create_group(&handle, NewGroup { founder, name })
		.await?;
	host.settle_owed().await?;
	Response::ok_text(did.to_string()).xok()
}

/// Make a password for one older program signing in as an account.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsAppPassword(
	/// The account, by handle or did.
	#[param(path)]
	account: SmolStr,
	/// What it is for, ie `laptop`.
	#[param]
	name: SmolStr,
	/// Whether it reaches the person's private messages too.
	#[param]
	privileged: bool,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let host = PdsService::host(&cx.caller).await?;
	let did = host.find(&account).await?;
	let (password, _) = host
		.create_app_password(&ProvenSignIn::operator(did), &name, privileged)
		.await?;
	Response::ok_text(password).xok()
}

/// Remove an app password, ending each sign in made with it.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsRemoveAppPassword(
	/// The account, by handle or did.
	#[param(path)]
	account: SmolStr,
	/// What it was for.
	#[param]
	name: SmolStr,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let host = PdsService::host(&cx.caller).await?;
	let did = host.find(&account).await?;
	host.remove_app_password(&did, &name).await?;
	Response::ok_text(format!("removed `{name}` of {did}")).xok()
}

/// Make a code letting whoever is given it do one thing once, soon.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsCode(
	/// The account, by handle or did.
	#[param(path)]
	account: SmolStr,
	/// What it lets them do, sign in unless given.
	#[param]
	r#for: Option<CodePurpose>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let host = PdsService::host(&cx.caller).await?;
	let did = host.find(&account).await?;
	Response::ok_text(host.create_code(&did, r#for.unwrap_or_default()).await?)
		.xok()
}

/// Give an account another standing, telling the network and recording it.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsStanding(
	/// The account, by handle or did.
	#[param(path)]
	account: SmolStr,
	/// The standing it is given.
	#[param]
	to: AccountStatus,
	/// Why, in your own words, kept beside it.
	#[param]
	reason: Option<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let host = PdsService::host(&cx.caller).await?;
	let did = host.find(&account).await?;
	host.set_standing(&did, to, reason.as_deref()).await?;
	host.settle_owed().await?;
	Response::ok_text(format!("{did} is {to}")).xok()
}

/// Hold one account to limits of its own, those of the host where none is
/// given.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsAccountLimits(
	/// The account, by handle or did.
	#[param(path)]
	account: SmolStr,
	/// Points an hour, a record created costing three.
	#[param]
	hourly_points: Option<u64>,
	/// Points a day.
	#[param]
	daily_points: Option<u64>,
	/// Uploads a day.
	#[param]
	daily_uploads: Option<u64>,
	/// The bytes of one file.
	#[param]
	file_bytes: Option<u64>,
	/// The bytes of every file together.
	#[param]
	total_bytes: Option<u64>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let host = PdsService::host(&cx.caller).await?;
	let did = host.find(&account).await?;
	let base = &host.options().limits;
	let limits = PdsLimits {
		hourly_points: hourly_points.unwrap_or(base.hourly_points),
		daily_points: daily_points.unwrap_or(base.daily_points),
		daily_uploads: daily_uploads.unwrap_or(base.daily_uploads),
		file_bytes: file_bytes.unwrap_or(base.file_bytes),
		total_bytes: total_bytes.unwrap_or(base.total_bytes),
	};
	let own = (&limits != base).then_some(limits);
	host.set_limits(&did, own).await?;
	Response::ok_text(format!("limits of {did} set")).xok()
}

/// What the host did to its accounts, and why.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsActs(cx: ActionContext<Request>) -> Result<Response> {
	let host = PdsService::host(&cx.caller).await?;
	let mut lines = String::new();
	for act in host.rows().table::<HostedAct>().get_all().await? {
		lines.push_str(&format!(
			"{}  {}  {}  {}\n",
			act.id.timestamp().format_iso8601(),
			act.did,
			act.act,
			act.reason.as_deref().unwrap_or("-")
		));
	}
	Response::ok_text(lines).xok()
}

/// Make an invitation to begin an account here.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsInvite(
	/// How many accounts it lets begin, one unless given.
	#[param]
	uses: Option<u32>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let host = PdsService::host(&cx.caller).await?;
	Response::ok_text(host.create_invite(uses.unwrap_or(1)).await?).xok()
}

/// Let an app in as an account, answering where to send the person's browser.
/// One of a group acts within the roles of the member named.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsApproveApp(
	/// The account, by handle or did.
	#[param]
	account: SmolStr,
	/// What the app asked, the `request_uri` it sends the browser with.
	#[param]
	request: SmolStr,
	/// The member acting, where the account is a group, by handle or did.
	#[param]
	member: Option<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let host = PdsService::host(&cx.caller).await?;
	let did = host.find(&account).await?;
	let is_group = Pds::new(host.account(&did).await?).is_group().await?;
	let proven = match (member, is_group) {
		(Some(member), true) => {
			let member = host.find_anywhere(&member).await?;
			ProvenSignIn::new(did, member, SignInProof::Operator)
		}
		(None, false) => ProvenSignIn {
			approver: "operator".into(),
			..ProvenSignIn::operator(did)
		},
		(None, true) => {
			return Err(HttpError::bad_request(format!(
				"{account} is a group: name the member acting as it with \
				 `--member`"
			))
			.into());
		}
		(Some(_), false) => {
			return Err(HttpError::bad_request(format!(
				"{account} is a person's account, which has no member"
			))
			.into());
		}
	};
	Response::ok_text(host.approve_app(&request, &proven).await?).xok()
}

/// Hand on whatever the accounts still owe and remove what has lapsed, what
/// a serving process does each minute and a schedule does for a Worker.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsTend(cx: ActionContext<Request>) -> Result<Response> {
	let host = PdsService::host(&cx.caller).await?;
	host.tend().await?;
	Response::ok_text("tended").xok()
}
