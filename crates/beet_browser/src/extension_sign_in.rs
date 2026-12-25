use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// Lets this extension's user sign in to the atproto account they already have,
/// declared beside its [`BrowserExtension`](crate::prelude::BrowserExtension) on
/// a runtime of the `atproto` feature.
///
/// The extension then asks their own server for what the package's collections
/// ask, as the client of the package's site (`<RuntimeConfig homepage>`), whose
/// `<AtprotoSignInRoutes extensions=[..]/>` lists the extension's address. There
/// is no server of the site's between them.
///
/// ```bsx
/// <ExtensionSignIn any_provider=true/>
/// ```
///
/// A browser holds an extension to the hosts named as it was built, while a
/// person's server is at an address only they know, so this says what may be
/// reached.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ExtensionSignIn {
	/// The servers an account may be on, each host an account's PDS, its
	/// authorization server or its handle resolves through. One at any other is
	/// refused by the browser.
	pub providers: Vec<HostPattern>,
	/// Whether an account may be on any server. The browser then lets the
	/// extension reach every `https` host, so what keeps what it reads to the
	/// hosts declared ([`Sends`](crate::prelude::Sends)) is the runtime's check
	/// alone.
	pub any_provider: bool,
}

impl ExtensionSignIn {
	/// What every sign in asks who an account is: the directory of dids and the
	/// resolver of handles' records.
	pub const DIRECTORIES: [&'static str; 2] =
		["plc.directory", "cloudflare-dns.com"];
}

/// Who this extension's user is signed in as, with the form that signs them in
/// or out, beside a [`StartSignIn`] and an [`EndSignIn`] in the same router.
///
/// A refusal is shown beside either, ie a handle naming nobody or a session that
/// ended ([`UserAccount::failure`]).
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::entity_hook(ExtensionAccount::show))]
pub struct ExtensionAccount;

impl ExtensionAccount {
	/// Fill it with the account as it is now, on add since each request adds
	/// its own.
	fn show(entity: &mut EntityCommands) {
		entity.queue(|mut entity: EntityWorldMut| {
			let account = entity.world_scope(|world| {
				world
					.global_mut()
					.get::<UserAccount>()
					.cloned()
					.unwrap_or_default()
			});
			entity.with_child(Self::view(account));
		});
	}

	fn view(account: UserAccount) -> impl Bundle {
		let name = account
			.handle
			.clone()
			.or(account.did.map(|did| did.as_str().into()));
		let visitor = name.is_none().then(|| {
			rsx! {
				<form method="post" action=StartSignIn::PATH>
					<input
						name="account"
						placeholder="you.example.com"
						aria-label="Your atproto handle"
						autocomplete="username"
					/>
					<button {Classes::new([classes::BTN, classes::BTN_FILLED])}>"Sign in"</button>
				</form>
			}
		});
		let user = name.map(|name| {
			let name = name.to_string();
			rsx! {
				<form method="post" action=EndSignIn::PATH>
					<span>"Signed in as "<strong>{name}</strong></span>
					<button {Classes::new([classes::BTN, classes::BTN_OUTLINED])}>"Sign out"</button>
				</form>
			}
		});
		let failure = account.failure.map(|failure| {
			let failure = failure.to_string();
			rsx! { <p role="alert">{failure}</p> }
		});
		rsx! { <div>{visitor}{user}{failure}</div> }
	}
}

/// Signs this extension's user in to the account they name, in a window of the
/// browser's showing their own server, and answers the panel's first page once
/// that has closed. What went wrong is told there.
///
/// Its path is its own rather than its scene's, since the form of an
/// [`ExtensionAccount`] posts to it.
#[action(exchange)]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(
	HttpMethod = HttpMethod::Post,
	PathPartial = PathPartial::new(StartSignIn::PATH)
)]
pub async fn StartSignIn(
	/// The account's handle or did, ie `beetlover.example.org`.
	#[param]
	account: String,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let (event, outcome) = SignIn::new(cx.caller.id(), account.trim());
	let reply = event.reply.clone();
	StartSignIn::ask(&cx.caller, event, reply, outcome).await
}

impl StartSignIn {
	/// Where it is asked.
	pub const PATH: &'static str = "/account/sign-in";

	/// Trigger `event`, telling the user why where it is refused, and answer the
	/// panel's first page.
	async fn ask<E: for<'a> EntityEvent<Trigger<'a>: Default>>(
		caller: &AsyncEntity,
		event: E,
		reply: EventReply<Result>,
		outcome: OnceValueRx<Result>,
	) -> Result<Response> {
		caller
			.world()
			.with(move |world: &mut World| {
				world.trigger(event);
				world.flush();
				if let Some(reply) = reply.claim() {
					reply.signal(Err(bevyhow!(
						"this extension signs nobody in: its runtime has no \
						 `atproto`"
					)));
				}
			})
			.await;
		if let Err(err) = outcome.wait().await {
			caller
				.world()
				.with(move |world: &mut World| {
					let mut global = world.global_mut();
					let account = global
						.get::<UserAccount>()
						.cloned()
						.unwrap_or_default();
					global.insert(UserAccount {
						failure: SmolStr::new(err.to_string()).xsome(),
						..account
					});
				})
				.await;
		}
		Response::see_other("/").xok()
	}
}

/// Signs this extension's user out, their session gone from this browser at
/// once, and answers the panel's first page.
///
/// Its path is its own rather than its scene's, since the form of an
/// [`ExtensionAccount`] posts to it.
#[action(exchange)]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(
	HttpMethod = HttpMethod::Post,
	PathPartial = PathPartial::new(EndSignIn::PATH)
)]
pub async fn EndSignIn(cx: ActionContext<RequestParts>) -> Result<Response> {
	let (event, outcome) = SignOut::new(cx.caller.id());
	let reply = event.reply.clone();
	StartSignIn::ask(&cx.caller, event, reply, outcome).await
}

impl EndSignIn {
	/// Where it is asked.
	pub const PATH: &'static str = "/account/sign-out";
}
