//! [`AtprotoSignInRoutes`]: what a site serves so its user signs in from its
//! pages, and the observers that sign them in and out.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;

/// The files a site serves so its user signs in to their own atproto account
/// with no server of the site's between them and their PDS ([`UserSignIn`]),
/// declared once at a router's root:
///
/// ```bsx
/// <Entity bx:cfg="feature:atproto"><AtprotoSignInRoutes/></Entity>
/// ```
///
/// - [`OAuthPublic::METADATA_PATH`], the client's metadata: who asks, for
///   what ([`SignInScope`]) and where the answer goes, all of it public. Its
///   address at the package's homepage (`<RuntimeConfig homepage>`) is the
///   client's id, which the user's server reads as they sign in, so a
///   permission added to the package is asked for once the site serves it.
/// - [`OAuthPublic::CALLBACK_PATH`], the page the user's server returns them
///   to: it boots the package's runtime, which finishes the sign in and goes
///   back to the page it began on before it loads anything else.
///
/// - [`OAuthPublic::TERMINAL_CALLBACK_PATH`], the page the user's server
///   returns someone connected over ssh to: it shows the line they paste into
///   their terminal, and runs nothing of the package's.
///
/// None reads a request, so a host of plain files serves them all. A page of
/// a site under `http://127.0.0.1` signs in without the metadata, as a client
/// the protocol keeps for development.
///
/// The page's user then signs in with a [`SignIn`], ie a
/// `<UserAccountControl/>` or a script's `target.sign_in(account)`, or begins
/// an account at a provider with a [`CreateAccount`].
///
/// A terminal of the package, `--server=tui`, signs in whoever is at it the
/// same way and needs neither file: the consent opens in the browser beside
/// it ([`LocalUser`]). Someone connected to a server of it over ssh signs in
/// where the server lets them (`SshSignIn`), approving in their own browser and
/// pasting back what the page above shows.
///
/// `space` asks for the user's own space for the package in their account,
/// which someone signed in over ssh keeps what they save in, so a site whose
/// server lets them needs it. A package keeping its user's records there in a
/// browser too ([`PackageSpaceStore`]) asks for it already.
///
/// A browser extension of the package signs its user in as the same client, its
/// own address beside the callback's: `extensions` lists each, what a browser
/// calls `identity.getRedirectURL()`, ie
/// `https://<id>.chromiumapp.org/`.
///
/// `groups` asks for the user's own part in atmosphere groups too, what a
/// `<GroupMembership/>` or another of the group controls acts by.
///
/// `moderation` asks for what a group's moderator does as the group beside
/// that, what a `<ModerationQueue/>` acts by, of a user signing in as their
/// group: whose host grants them no more than their own roles in it do. A
/// server grants a person signing in as themselves none of it.
///
/// `members` lets a `<GroupMembers manage=true/>` act as its group for who is
/// in it and nothing else, asked for as its user goes to and never as they
/// sign in, who stays signed in as themselves.
///
/// `home` asks for the user's whole home, so what they set everywhere on this
/// device and what they allowed each package is on their every other
/// ([`AccountHomeTables`]). Declared only by a site its users trust as they
/// trust their device: its pages then hold what every package may ask them
/// for, the permissions themselves among it, where without it their home
/// stays on the device and a page reads only what it was allowed. A server
/// keeping no spaces refuses a sign in asking for it.
#[template]
pub fn AtprotoSignInRoutes(
	#[prop] groups: bool,
	#[prop] moderation: bool,
	#[prop] members: bool,
	#[prop] home: bool,
	#[prop] space: bool,
	#[prop] extensions: Vec<SmolStr>,
) -> impl Bundle {
	let asks = SignInAsks {
		groups: groups || moderation || members,
		moderation,
		members,
		home,
		space,
	};
	(asks, children![
		(
			route::exchange(
				OAuthPublic::METADATA_PATH,
				Action::<Request, Response>::new_async(
					async move |cx: ActionContext<Request>| -> Result<Response> {
						AtprotoSignInRoutes::metadata(
							&cx.caller,
							&cx.input,
							&extensions,
						)
						.await
					},
				),
			),
			HttpMethod::Get,
		),
		(
			route::new(OAuthPublic::CALLBACK_PATH, FixedPage),
			BootPolicy::Immediate,
			RouteMeta {
				visibility: RouteVisibility::Unlisted,
				..default()
			},
			children![rsx! { <p>"Signing you in…"</p> }],
		),
		(
			route::new(OAuthPublic::TERMINAL_CALLBACK_PATH, FixedPage),
			RouteMeta {
				visibility: RouteVisibility::Unlisted,
				..default()
			},
			children![AtprotoSignInRoutes::terminal_page()],
		),
	])
}

/// The package signs its user in, and what it asks them for beside its own
/// records.
#[derive(Debug, Clone, Copy, Component)]
pub(crate) struct SignInAsks {
	/// Its pages act in its user's groups.
	groups: bool,
	/// Its pages moderate a group, as it.
	moderation: bool,
	/// Its pages change who is in a group, as it.
	members: bool,
	/// It syncs its user's home, so asks for the whole of it.
	home: bool,
	/// It keeps what a connected user saves in their own space for it.
	space: bool,
}

/// Signs a page's user in and out of their own account: the
/// [`AtprotoSignInRoutes`] and the answers to a [`SignIn`], an [`OfferAccount`],
/// a [`CreateAccount`], an [`AnswerSignIn`], a [`SignOut`] and a
/// [`ManageGroup`].
#[derive(Default)]
pub struct AtprotoSignInPlugin;

impl Plugin for AtprotoSignInPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(AtprotoPlugin, AtprotoSignInRoutes)>()
			.add_observer(AtprotoSignInRoutes::sign_in)
			.add_observer(AtprotoSignInRoutes::offer_account)
			.add_observer(AtprotoSignInRoutes::create_account)
			.add_observer(AtprotoSignInRoutes::answer_sign_in)
			.add_observer(AtprotoSignInRoutes::sign_out)
			.add_observer(AtprotoSignInRoutes::manage_group);
	}
}

impl AtprotoSignInRoutes {
	/// Shows the answer the browser landed with, which is in the page's own
	/// address and sent to no server.
	const SHOW_ANSWER: &'static str = r#"
const answer = location.hash || location.search;
if (answer) {
	const line = document.getElementById("sign-in-answer");
	line.textContent = answer;
	getSelection().selectAllChildren(line);
}
"#;

	/// The page someone connected over ssh approves a sign in on their way to.
	fn terminal_page() -> impl Bundle {
		rsx! {
			<section>
				<h1>"Back to your terminal"</h1>
				<p>"Copy this line and paste it where you were asked to sign in:"</p>
				<pre><code id="sign-in-answer">"There is no answer here: begin the sign in from your terminal."</code></pre>
				<p>"If somebody sent you the link that led here, close this page and give them nothing. The line signs in as you whoever sent it."</p>
				<script {VouchedScript::new(Self::SHOW_ANSWER)}>{Self::SHOW_ANSWER}</script>
			</section>
		}
	}

	/// The client metadata of the site `route` is served by, `request` asking
	/// for that of a client whose user keeps their records with the runtimes
	/// it names ([`OAuthPublic::RUNTIME`]).
	async fn metadata(
		route: &AsyncEntity,
		request: &Request,
		extensions: &[SmolStr],
	) -> Result<Response> {
		let elsewhere = OAuthPublic::runtimes_of(request.parts())?;
		let scope = route
			.with_state::<SignInScope, _>(move |route, scope| {
				scope.declared_with(route, &elsewhere)
			})
			.await??;
		let (site, name) = route
			.with_state::<Res<RuntimeConfig>, _>(|_, config| {
				Ok::<_, BevyError>((
					config.absolute_url("/")?.to_string(),
					config.title.clone(),
				))
			})
			.await??;
		OAuthPublic::metadata(&site, &name, &scope, extensions)
			.xmap(|metadata| Response::ok_text(metadata.to_json_string()))
			.with_content_type(MediaType::Json)
			.xok()
	}

	/// Observer: sign the runtime's user in for the package a [`SignIn`]
	/// reaches, a page leaving for their server or the runtime's
	/// [`SignInWindow`] showing it.
	fn sign_in(ev: On<SignIn>, mut commands: Commands) {
		let account = ev.account.clone();
		Self::answer(
			&mut commands,
			ev.entity,
			&ev.reply,
			async move |entity, user, sign_in| {
				// one that does not resolve is refused as it begins
				let did = sign_in.account_of(&account).await.ok();
				let (scope, package) =
					Self::asked(&entity, did.as_ref()).await?;
				if sign_in.signs_in_by_paste() {
					let account = AtprotoSignIn::public(account);
					return Self::by_paste(
						&user, &sign_in, account, &scope, package,
					)
					.await;
				}
				Self::go(&entity, &user, &sign_in, &account, &scope, package)
					.await
			},
		);
	}

	/// Observer: have the page act as a group for who is in it, a session
	/// beside its user's own ([`UserSignIn::for_group`]).
	fn manage_group(
		ev: On<AskGroups<ManageGroup>>,
		asks: Query<&SignInAsks>,
		mut commands: Commands,
	) {
		let group = ev.ask.group.clone();
		let is_declared = asks.iter().any(|asks| asks.members);
		Self::answer(
			&mut commands,
			ev.entity,
			&ev.reply,
			async move |entity, user, sign_in| {
				if !is_declared {
					bevybail!(
						"this site asks for no say in who is in a group: \
						 `<AtprotoSignInRoutes members=true/>`"
					);
				}
				if sign_in.signs_in_by_paste() {
					bevybail!(
						"who is in a group is changed from the page in a \
						 browser, or a terminal of your own"
					);
				}
				let package = Self::package(&entity).await?;
				let scope = format!(
					"{} {}",
					AtprotoOAuth::ATPROTO,
					AtprotoOAuth::MANAGE_MEMBERS
				);
				let account = group.to_string();
				let sign_in = sign_in.for_group(group);
				Self::go(&entity, &user, &sign_in, &account, &scope, package)
					.await
			},
		);
	}

	/// Send `user` to `account`'s server to consent to `scope`, by whichever
	/// way their own device has.
	async fn go(
		entity: &AsyncEntity,
		user: &AsyncEntity,
		sign_in: &UserSignIn,
		account: &str,
		scope: &str,
		package: PackageAddress,
	) -> Result {
		#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
		if sign_in.is_local_terminal() {
			return sign_in.login(user, account, scope, package).await;
		}
		if sign_in.window().is_some() {
			let account = AtprotoSignIn::public(account);
			return Self::by_window(
				entity, user, sign_in, account, scope, package,
			)
			.await;
		}
		let url = sign_in
			.begin(account, scope, package, Self::here()?)
			.await?;
		Self::leave(&url)
	}

	/// Observer: ask a provider what it says of the accounts it gives.
	fn offer_account(
		ev: On<OfferAccount>,
		sign_ins: AncestorQuery<&'static UserSignIn>,
		mut commands: Commands,
	) {
		let Some(reply) = ev.reply.claim() else {
			return;
		};
		let provider = ev.provider.clone();
		let sign_in = sign_ins.get(ev.entity).ok().cloned();
		commands.queue_async_local(async move |_: AsyncWorld| -> Result {
			reply.signal(match sign_in {
				Some(sign_in) => sign_in.offer(&provider).await,
				None => AtprotoSignIn::offer(&provider).await,
			});
			OK
		});
	}

	/// Observer: send the runtime's user to a provider to begin an account,
	/// for the package a [`CreateAccount`] reaches.
	fn create_account(ev: On<CreateAccount>, mut commands: Commands) {
		let provider = ev.provider.clone();
		Self::answer(
			&mut commands,
			ev.entity,
			&ev.reply,
			async move |entity, user, sign_in| {
				let (scope, package) = Self::asked(&entity, None).await?;
				if sign_in.signs_in_by_paste() {
					let account = AtprotoSignIn::create(ProviderLack::address(
						&provider,
					)?);
					return Self::by_paste(
						&user, &sign_in, account, &scope, package,
					)
					.await;
				}
				#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
				if sign_in.is_local_terminal() {
					return sign_in
						.login_new(&user, &provider, &scope, package)
						.await;
				}
				if sign_in.window().is_some() {
					let account = AtprotoSignIn::create(ProviderLack::address(
						&provider,
					)?);
					return Self::by_window(
						&entity, &user, &sign_in, account, &scope, package,
					)
					.await;
				}
				let url = sign_in
					.begin_account(&provider, &scope, package, Self::here()?)
					.await?;
				Self::leave(&url)
			},
		);
	}

	/// Observer: finish the sign in someone connected approved in their own
	/// browser by what they paste, one that fails leaving them as they were.
	fn answer_sign_in(ev: On<AnswerSignIn>, mut commands: Commands) {
		let (answer, keep) = (ev.answer.clone(), ev.keep);
		Self::answer(
			&mut commands,
			ev.entity,
			&ev.reply,
			async move |_, user, sign_in| {
				match sign_in.finish_pasted(&answer, keep).await {
					Ok(sign_in) => {
						user.insert(sign_in.clone()).await?;
						sign_in.restore(&user).await
					}
					Err(err) => {
						// spent, so there is nothing left to paste
						if !sign_in.is_under_way().await? {
							UserSignIn::show_consent(&user, None).await;
						}
						Err(err)
					}
				}
			},
		);
	}

	/// Begin `account`'s sign in for someone connected to this server, shown
	/// where to approve it.
	async fn by_paste(
		user: &AsyncEntity,
		sign_in: &UserSignIn,
		account: AtprotoSignIn,
		scope: &str,
		package: PackageAddress,
	) -> Result {
		let url = sign_in.begin_pasted(account, scope, package).await?;
		UserSignIn::show_consent(user, Some(url.into())).await;
		OK
	}

	/// What the package `entity` is under asks of its user, `did` where they
	/// are known, and its address.
	async fn asked(
		entity: &AsyncEntity,
		did: Option<&Did>,
	) -> Result<(String, PackageAddress)> {
		(
			SignInScope::of(entity, did).await?,
			Self::package(entity).await?,
		)
			.xok()
	}

	/// The address of the package `entity` is under.
	async fn package(entity: &AsyncEntity) -> Result<PackageAddress> {
		entity
			.with_state::<LinkedPackageQuery, _>(|entity, linked| {
				linked.get(entity)?.address()
			})
			.await?
	}

	/// Finish `account`'s sign in by the runtime's [`SignInWindow`], what stops
	/// it told as the [`UserAccount::failure`].
	async fn by_window(
		entity: &AsyncEntity,
		user: &AsyncEntity,
		sign_in: &UserSignIn,
		account: AtprotoSignIn,
		scope: &str,
		package: PackageAddress,
	) -> Result {
		let site = Self::homepage(entity).await?;
		sign_in.by_window(account, &site, scope, package).await?;
		sign_in.restore(user).await
	}

	/// The address of the package's site, whose client a runtime on no page of
	/// it signs in as.
	async fn homepage(entity: &AsyncEntity) -> Result<SmolStr> {
		entity
			.with_state::<Option<Res<RuntimeConfig>>, _>(|_, config| {
				config
					.and_then(|config| config.homepage.clone())
					.map(|homepage| SmolStr::new(homepage.to_string()))
					.ok_or_else(|| {
						bevyhow!(
							"a user signs in as their site's client, and this \
							 package names none: `<RuntimeConfig homepage>`"
						)
					})
			})
			.await?
	}

	/// Observer: sign the user out, every page of the origin and every
	/// connection of their key told.
	fn sign_out(ev: On<SignOut>, mut commands: Commands) {
		Self::answer(
			&mut commands,
			ev.entity,
			&ev.reply,
			async move |_, user, sign_in| {
				sign_in.sign_out().await?;
				sign_in.restore(&user).await
			},
		);
	}

	/// Answer `reply` with the outcome of `func` over whoever `entity` is
	/// shown to and their [`UserSignIn`], refused where none is kept.
	fn answer<Func>(
		commands: &mut Commands,
		entity: Entity,
		reply: &EventReply<Result>,
		func: Func,
	) where
		Func: 'static
			+ Send
			+ AsyncFnOnce(AsyncEntity, AsyncEntity, UserSignIn) -> Result,
	{
		let Some(reply) = reply.claim() else {
			return;
		};
		commands.queue(move |world: &mut World| {
			let found = world
				.with_state::<AncestorQuery<(Entity, &UserSignIn)>, _>(
					|sign_ins| {
						sign_ins
							.get(entity)
							.ok()
							.map(|(user, sign_in)| (user, sign_in.clone()))
					},
				);
			let Some((user, sign_in)) = found else {
				return reply.signal(Err(bevyhow!(
					"this runtime signs nobody in, since it may be many \
					 people's: open the page in a browser, or the package in \
					 a terminal of your own with `--server=tui`"
				)));
			};
			let Ok(mut entity) = world.get_entity_mut(entity) else {
				return reply.signal(Err(bevyhow!(
					"{entity} was despawned before its sign in"
				)));
			};
			entity.run_async_local(async move |entity: AsyncEntity| {
				let user = entity.world().entity(user);
				reply.signal(func(entity, user, sign_in).await);
			});
		});
	}

	/// The page the user is on, within its origin.
	fn here() -> Result<String> {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				format!(
					"{}{}",
					document_ext::location_path(),
					document_ext::location_hash()
				)
				.xok()
			} else {
				"/".to_string().xok()
			}
		}
	}

	/// Leave the page for the user's server.
	fn leave(url: &str) -> Result {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				document_ext::assign_location(url)
			} else {
				bevybail!("only a browser leaves its page for {url}")
			}
		}
	}
}

/// The atproto scope a package's pages ask of the user signing in to them,
/// no more than the package uses:
///
/// - `atproto`, which every session has;
/// - each [`Permission`] a `<Collection from="public">` declares, its writes
///   to the user's public repo. A home collection's are the user's to
///   authorize on the device, where their home is read;
/// - their whole home ([`AtprotoOAuth::HOME`]), where the site's
///   `<AtprotoSignInRoutes home=true/>` says it syncs it with their account;
/// - their own part in groups ([`AtprotoOAuth::PARTICIPATE`]), where the
///   site's `<AtprotoSignInRoutes groups=true/>` says its pages act in them;
/// - moderating a group as it ([`AtprotoOAuth::MODERATE`]), where
///   `moderation=true` says a page does;
/// - their own space for the package in their account, where a
///   [`PackageSpaceStore`] keeps their records there, or the package's runtime
///   keeps them, whose copy and whereabouts are there, that copy's files
///   ([`RuntimeCopy::SCOPE`]) with it;
/// - each method of the package's records service ([`RecordsClient`]), where
///   the package serves collections of its own, at its homepage or where a
///   page on this machine was opened from, so a change there is made as the
///   user, the one its runtime keeps their own records by, where it keeps any,
///   and each action run as the user
///   ([`PartitionAction::Account`]), and a shell of its machine's where one is
///   opened to accounts ([`ShellAttach`]), which its server proves by the
///   homepage wherever its page was opened from ([`OwnRecordsService`]).
///
/// What acting as a group for who is in it takes
/// ([`AtprotoOAuth::MANAGE_MEMBERS`]) is asked for as its user goes to, where
/// `members=true` says a page does, so it is in the client's metadata and in
/// no sign in of their own.
///
/// Someone connected to a server ([`ConnectedUser`]) is on nobody's own device,
/// so they are asked for their space, the public collections and the methods of
/// the package's own alone: never their home, their groups, their moderating or
/// what a runtime keeps for them, which none reach here. They sign in as
/// the client the site's pages do, whose metadata lists what either is asked
/// ([`declared`](Self::declared)).
#[derive(SystemParam)]
pub struct SignInScope<'w, 's> {
	linked: LinkedPackageQuery<'w, 's>,
	accounts: PdsQuery<'w, 's>,
	spaces: Query<'w, 's, Entity, With<PackageSpaceStore>>,
	records: Query<'w, 's, (), With<RecordsRoute>>,
	moves: Query<'w, 's, &'static PackageMoves>,
	asks: Query<'w, 's, &'static SignInAsks>,
	actions: Query<'w, 's, (&'static PathPattern, &'static PartitionAction)>,
	#[cfg(feature = "shell")]
	shells: Query<'w, 's, &'static super::shell::ShellDecl>,
	service: OwnRecordsService<'w>,
	connected: AncestorQuery<'w, 's, (), With<ConnectedUser>>,
}

impl SignInScope<'_, '_> {
	/// The scope asked by the package `entity` is under of `did`, `None` for
	/// one yet to be known: with each runtime elsewhere this device last found
	/// keeping their records, or that they were to sign in again to reach.
	///
	/// ## Errors
	/// Errors where no package is linked above it.
	pub async fn of(entity: &AsyncEntity, did: Option<&Did>) -> Result<String> {
		let tables = match did.cloned() {
			Some(did) => {
				entity
					.with_state::<AccountTablesQuery, _>(
						move |entity, tables| tables.get(entity, &did),
					)
					.await?
			}
			None => None,
		};
		let elsewhere = match tables {
			Some(tables) => RuntimeSync::elsewhere_in(&tables, "").await?,
			None => Vec::new(),
		};
		Self::of_runtimes(entity, elsewhere).await
	}

	/// See [`get_with`](Self::get_with).
	async fn of_runtimes(
		entity: &AsyncEntity,
		elsewhere: Vec<SmolStr>,
	) -> Result<String> {
		entity
			.with_state::<SignInScope, _>(move |entity, query| {
				query.get_with(entity, &elsewhere)
			})
			.await?
	}

	/// Everything the package `entity` is under asks of anyone, which its
	/// client's metadata lists: what its pages ask, what they ask of a group
	/// whose members they change, and where
	/// `<AtprotoSignInRoutes space=true/>` says a server keeps the records of
	/// whoever is connected to it, their space.
	///
	/// ## Errors
	/// Errors as [`of`](Self::of) does.
	pub fn declared(&self, entity: Entity) -> Result<String> {
		self.declared_with(entity, &[])
	}

	/// See [`declared`](Self::declared), of a user whose records the runtimes
	/// at the records services `elsewhere` keep too.
	fn declared_with(
		&self,
		entity: Entity,
		elsewhere: &[SmolStr],
	) -> Result<String> {
		let mut scope = self.get_with(entity, elsewhere)?;
		let space = AtprotoOAuth::package_scope(
			&self.linked.get(entity)?.upstream()?.space_key()?,
		);
		if self.asks.iter().any(|asks| asks.space)
			&& !scope.split(' ').any(|asked| asked == space)
		{
			scope.push(' ');
			scope.push_str(&space);
		}
		if self.asks.iter().any(|asks| asks.members) {
			scope.push(' ');
			scope.push_str(AtprotoOAuth::MANAGE_MEMBERS);
		}
		scope.xok()
	}

	/// See [`of`](Self::of), the user's records kept with none but the
	/// package's own runtime.
	pub fn get(&self, entity: Entity) -> Result<String> {
		self.get_with(entity, &[])
	}

	/// See [`of`](Self::of), the user's records kept, or to be, by the
	/// runtimes at the records services `elsewhere` too.
	fn get_with(
		&self,
		entity: Entity,
		elsewhere: &[SmolStr],
	) -> Result<String> {
		let linked = self.linked.get(entity)?;
		let collections = linked
			.package()
			.body()
			.try_get::<Collections>()?
			.unwrap_or_default();
		let mut scopes = vec![AtprotoOAuth::ATPROTO.to_string()];
		scopes.extend(
			collections
				.0
				.iter()
				.filter(|decl| decl.from == Some(CollectionSource::Public))
				.flat_map(|decl| &decl.permissions)
				.map(ToString::to_string),
		);
		let is_connected = self.connected.contains(entity);
		let asks = |asked: fn(&SignInAsks) -> bool| {
			!is_connected && self.asks.iter().any(asked)
		};
		if asks(|asks| asks.groups) {
			scopes.push(AtprotoOAuth::PARTICIPATE.to_string());
		}
		if asks(|asks| asks.moderation) {
			scopes.push(AtprotoOAuth::MODERATE.to_string());
		}
		if asks(|asks| asks.home) {
			scopes.push(AtprotoOAuth::HOME.to_string());
		}
		// what a runtime keeps is reached from a device of theirs alone
		let is_runtime_kept =
			!is_connected && !collections.runtime_kept().0.is_empty();
		if is_connected {
			scopes.push(AtprotoOAuth::package_scope(
				&linked.upstream()?.space_key()?,
			));
		} else if is_runtime_kept
			|| self.spaces.iter().any(|store| self.accounts.is_user(store))
		{
			// where they kept it before the package moved, for it to go too
			let moved = self
				.moves
				.iter()
				.flat_map(|moves| moves.0.iter().cloned())
				.map(UpstreamRecord::new);
			for upstream in moved.chain([linked.upstream()?]) {
				scopes
					.push(AtprotoOAuth::package_scope(&upstream.space_key()?));
			}
		}
		if is_runtime_kept {
			scopes.push(RuntimeCopy::SCOPE.to_string());
		}
		let mut methods = Vec::new();
		if !self.records.is_empty() {
			if collections
				.0
				.iter()
				.any(|decl| decl.owner == Owner::Package)
			{
				methods.extend([
					RecordsClient::GET_RECORD,
					RecordsClient::LIST_RECORDS,
					RecordsClient::CHANGE_RECORD,
				]);
			}
		}
		let mut account_methods = Vec::new();
		if is_runtime_kept && !self.records.is_empty() {
			account_methods.extend([
				RecordsClient::SYNC_RECORDS,
				RecordsClient::MANAGE_RUNTIME,
			]);
		}
		account_methods.extend(
			self.actions
				.iter()
				.filter(|_| !is_connected)
				.filter(|(_, action)| **action == PartitionAction::Account)
				.filter_map(|(path, _)| {
					PartitionActionMiddleware::method_of(path)
				}),
		);
		#[cfg(feature = "shell")]
		if !is_connected
			&& self
				.shells
				.iter()
				.any(|shell| shell.opened_to.is_to_accounts())
			&& let Some(service) = self.service.proven()
		{
			scopes.push(
				AtprotoOAuth::rpc_scope(&ShellAttach::METHOD, &service)
					.to_string(),
			);
		}
		let own = self.service.called();
		if let Some(service) = &own {
			methods.extend(account_methods.iter().cloned());
			scopes.extend(methods.iter().map(|method| {
				AtprotoOAuth::rpc_scope(method, service).to_string()
			}));
		}
		let elsewhere = elsewhere
			.iter()
			.filter(|service| Some(*service) != own.as_ref());
		scopes.extend(elsewhere.flat_map(|service| {
			account_methods.iter().map(|method| {
				AtprotoOAuth::rpc_scope(method, service).to_string()
			})
		}));
		scopes.join(" ").xok()
	}
}

#[cfg(all(
	test,
	feature = "compile",
	feature = "pds_host",
	not(target_arch = "wasm32")
))]
mod test {
	use crate::launch::test_package;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;
	use beet_ui::prelude::*;

	/// A site whose page is about a group, as a package.
	async fn site(world: &mut World, group: &Did, routes: &str) -> Entity {
		let entry = format!(
			r#"<Package name="garden" version="0.1.0"/>
<Router>{routes}</Router>
<main>
	<GroupMembership group="{group}"/>
	<GroupMembers group="{group}"/>
	<GroupInvitations/>
</main>"#
		);
		let store = test_package::store(&[("main.bsx", &entry)]).await;
		test_package::load(world, &store).await
	}

	/// Press the first button saying `words`.
	async fn press(world: &mut World, words: &str) {
		let button = world
			.query_once::<(&Value, &ChildOf)>()
			.into_iter()
			.find(|(value, _)| **value == Value::str(words))
			.unwrap()
			.1
			.parent();
		world.entity_mut(button).trigger(PointerUp::new(button));
		AsyncRunner::settle_async_tasks(world).await;
	}

	/// A page's user joins the group that invited them through the group's
	/// own host, sees who is in it and leaves, on the page and in the
	/// terminal alike.
	#[beet_core::test]
	async fn a_pages_user_joins_and_leaves_a_group() {
		let did = |did: &str| Did::parse(did).unwrap();
		let garden = did("did:plc:gardengardengardengarden");
		let ada = did("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb");
		let bob = did("did:plc:cccccccccccccccccccccccc");
		let host = TestPds::spawn(bob.clone()).await;
		host.add_account(&ada).await;
		host.set_handle(&bob, "bob.pds.example").await;
		host.add_group(&garden, &ada).await.unwrap();
		let roster =
			GroupRoster::new(host.pds(&host.login_as(&garden).await).0);
		let account = host.pds(&host.login_as(&bob).await).0;
		PersonGroups::new(account.clone())
			.with_resolver(host.resolver())
			.inbox()
			.await
			.unwrap();
		roster
			.invite(&bob, InviteRecord::new().with_message("come and dig"))
			.await
			.unwrap();

		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world.insert_resource(host.resolver());
		let root = site(&mut world, &garden, "").await;
		// wide enough that no line wraps
		let request = Request::get("/").with_param("cols", "200");
		let request = request.parts().clone();
		let shown = |world: &mut World| {
			[
				HtmlRenderer::new()
					.render(&mut RenderContext::new(
						world,
						root,
						&RequestParts::default(),
					))
					.unwrap()
					.to_string(),
				CharcellRenderer
					.render(&mut RenderContext::new(world, root, &request))
					.unwrap()
					.to_string(),
			]
		};

		AsyncRunner::settle_async_tasks(&mut world).await;
		for text in shown(&mut world) {
			text.xpect_contains("Sign in to join");
		}
		world.global_mut().insert((account, UserAccount {
			did: Some(bob.clone()),
			..default()
		}));
		world
			.global_mut()
			.trigger(|entity| UserAccountChanged { entity });
		AsyncRunner::settle_async_tasks(&mut world).await;
		for text in shown(&mut world) {
			text.xpect_contains("invites you")
				.xpect_contains("come and dig");
		}
		press(&mut world, "Join").await;
		for text in shown(&mut world) {
			text.xpect_contains("You are in Garden club: member")
				.xpect_contains("bob.pds.example")
				.xpect_contains("No invitations");
		}
		press(&mut world, "Leave Garden club").await;
		for text in shown(&mut world) {
			text.xnot().xpect_contains("You are in");
		}
		roster
			.list()
			.await
			.unwrap()
			.iter()
			.any(|member| member.did == bob)
			.xpect_false();
	}

	/// A message is reported where it is read, waits for the group's
	/// moderators, whose session as the group takes it down, and is gone from
	/// the page.
	#[beet_core::test]
	async fn a_message_is_reported_and_taken_down() {
		let did = |did: &str| Did::parse(did).unwrap();
		let garden = did("did:plc:gardengardengardengarden");
		let ada = did("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb");
		let bob = did("did:plc:cccccccccccccccccccccccc");
		let host = TestPds::spawn(bob.clone()).await;
		host.add_account(&ada).await;
		host.set_handle(&bob, "bob.pds.example").await;
		host.add_group(&garden, &ada).await.unwrap();
		let group = host.pds(&host.login_as(&garden).await).0;
		let account = host.pds(&host.login_as(&bob).await).0;
		group
			.package_space("garden")
			.unwrap()
			.create_space_under(SpacePolicy::of_group(&GroupPolicy::package()))
			.await
			.unwrap();
		let persons =
			PersonGroups::new(account.clone()).with_resolver(host.resolver());
		persons.inbox().await.unwrap();
		GroupRoster::new(group.clone())
			.invite(&bob, InviteRecord::new())
			.await
			.unwrap();
		persons.join(&garden, None).await.unwrap();

		let entry = format!(
			r#"<Package name="garden" version="0.1.0"/>
<Router>
<Collection name="org.beet.beetmania.message" owner="package" key="tid"
	read="anyone" create="members">
	<StringField name="text"/>
</Collection>
<Collection name="org.beet.beetmania.messageLabel" owner="package"
	labels="org.beet.beetmania.message" create="role:admin" delete="role:admin"/>
<InMemoryTableStore {{PackageTableStore}}/>
<main>
	<ul bx:for="$collection:org.beet.beetmania.message">
		<li>{{$record:text}} <ModerationLabels group="{garden}"/> <ReportControl group="{garden}"/></li>
	</ul>
	<ModerationQueue group="{garden}"/>
</main>
</Router>"#
		);
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world.insert_resource(host.resolver());
		let root =
			test_package::load_own_files(&mut world, &[("main.bsx", &entry)])
				.await;
		AsyncRunner::settle_async_tasks(&mut world).await;
		world
			.run_async_local_then(async move |world| {
				PackageCollections::of(&world.entity(root))
					.await?
					.records
					.change_package(
						&nsid!("org.beet.beetmania.message"),
						&Rkey::parse("3lf2a7kq3xc2a")?,
						vec![RecordOp::Create {
							value: value!({ "text": "buy my beets" }),
						}],
						None,
					)
					.await?;
				world.with(SceneLayers::refresh).await;
				OK
			})
			.await
			.unwrap();
		let shown = |world: &mut World| {
			HtmlRenderer::new()
				.render(&mut RenderContext::new(
					world,
					root,
					&RequestParts::default(),
				))
				.unwrap()
				.to_string()
		};
		let sign_in = async |world: &mut World, account: &Pds| {
			world.global_mut().insert((account.clone(), UserAccount {
				did: Some(account.did().clone()),
				..default()
			}));
			world
				.global_mut()
				.trigger(|entity| UserAccountChanged { entity });
			AsyncRunner::settle_async_tasks(world).await;
		};

		sign_in(&mut world, &account).await;
		shown(&mut world)
			.xpect_contains("buy my beets")
			.xpect_contains("to moderate it");
		// a listed row's own button, its row a clone of the list's
		press(&mut world, "Report").await;
		let form = world
			.query_once::<(Entity, &Element)>()
			.into_iter()
			.find(|(_, element)| element.tag() == "form")
			.unwrap()
			.0;
		let values = value!({
			"reason": (ReportReason::Spam.as_str()),
			"note": "again",
		});
		world
			.entity_mut(form)
			.trigger(|form| Submit { form, values });
		AsyncRunner::settle_async_tasks(&mut world).await;
		shown(&mut world).xpect_contains("will look at it");

		sign_in(&mut world, &group).await;
		shown(&mut world)
			.xpect_contains("message, reported once")
			.xpect_contains("bob.pds.example: Spam: again");
		press(&mut world, "Take it down").await;
		shown(&mut world)
			.xpect_contains("Nothing waits for the moderators")
			.xnot()
			.xpect_contains("buy my beets");
	}

	/// A site asks for its user's part in groups, for moderating one and for
	/// their home, only where it says its pages use them.
	#[beet_core::test]
	async fn asks_for_what_is_declared() {
		let group = Did::parse("did:plc:gardengardengardengarden").unwrap();
		for (routes, groups, moderation, home) in [
			("<AtprotoSignInRoutes/>", false, false, false),
			("<AtprotoSignInRoutes groups=true/>", true, false, false),
			("<AtprotoSignInRoutes members=true/>", true, false, false),
			("<AtprotoSignInRoutes moderation=true/>", true, true, false),
			("<AtprotoSignInRoutes home=true/>", false, false, true),
			("<AtprotoSignInRoutes space=true/>", false, false, false),
		] {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			let root = site(&mut world, &group, routes).await;
			let space = world
				.with_state::<LinkedPackageQuery, _>(|linked| {
					linked.get(root)?.upstream()?.space_key()
				})
				.unwrap()
				.xmap(|key| AtprotoOAuth::package_scope(&key));
			let scope = world
				.with_state::<SignInScope, _>(|scope| scope.get(root))
				.unwrap();
			scope.contains(AtprotoOAuth::PARTICIPATE).xpect_eq(groups);
			scope.contains(AtprotoOAuth::MODERATE).xpect_eq(moderation);
			AtprotoOAuth::grants_home(&scope).xpect_eq(home);
			scope.contains(AtprotoOAuth::MANAGE_MEMBERS).xpect_false();
			// its pages keep nothing in it, though its client asks for it of
			// whoever is connected
			scope.contains(space.as_str()).xpect_false();
			let declared = world
				.with_state::<SignInScope, _>(|scope| scope.declared(root))
				.unwrap();
			declared
				.contains(space.as_str())
				.xpect_eq(routes.contains("space"));
			// a runtime's own sign in asks for the backups it keeps, and
			// nobody its pages are for is asked for any
			AtprotoOAuth::SCOPE.xpect_contains(SpaceRef::BACKUP.as_str());
			for asked in [&scope, &declared] {
				asked
					.as_str()
					.xnot()
					.xpect_contains(SpaceRef::BACKUP.as_str());
			}
			// asked as they go to, and of nobody signing in
			declared
				.contains(AtprotoOAuth::MANAGE_MEMBERS)
				.xpect_eq(routes.contains("members"));
			// whoever is connected is asked for their space alone
			let surface = world.spawn(ConnectedUser).id();
			let page =
				world.spawn((ScopeOf(root), UserSurfaceRef(surface))).id();
			world
				.with_state::<SignInScope, _>(|scope| scope.get(page))
				.unwrap()
				.xpect_eq(format!("{} {space}", AtprotoOAuth::ATPROTO));
		}
	}

	/// Whoever runs a group lets somebody in from the page their list is on,
	/// the page asking to act as the group where its site declares it, and
	/// saying so where it does not.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_pages_user_changes_who_is_in_their_group() {
		const SITE: &str = "https://garden.example";
		const WINDOW: &str = "https://garden.extensions.example/";
		let did = |did: &str| Did::parse(did).unwrap();
		let garden = did("did:plc:gardengardengardengarden");
		let ada = did("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb");
		let bob = did("did:plc:cccccccccccccccccccccccc");
		let host = TestPds::spawn(ada.clone()).await;
		host.add_account(&bob).await;
		host.set_handle(&ada, "ada.pds.example").await;
		host.set_handle(&bob, "bob.pds.example").await;
		host.add_group(&garden, &ada).await.unwrap();
		host.approve_as(&garden, &ada);
		for (routes, is_declared) in [
			("<AtprotoSignInRoutes groups=true/>", false),
			("<AtprotoSignInRoutes members=true/>", true),
		] {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			world.insert_resource(host.resolver());
			world.insert_resource(RuntimeConfig {
				homepage: Some(Url::coerce(SITE)),
				..default()
			});
			let entry = format!(
				r#"<Package name="garden" version="0.1.0"/>
<Router>{routes}</Router>
<main><GroupMembers group="{garden}" manage=true/></main>"#
			);
			let store = test_package::store(&[("main.bsx", &entry)]).await;
			let root = test_package::load(&mut world, &store).await;
			let scope = world
				.with_state::<SignInScope, _>(|scope| scope.declared(root))
				.unwrap();
			host.publish_client(OAuthPublic::metadata(
				SITE,
				"Garden",
				&scope,
				&[WINDOW.into()],
			));
			let sign_in = UserSignIn::new(
				SecretStore::new(MemorySecretStore::default()),
				SITE,
			)
			.with_handles(host.handles())
			.with_resolver(host.resolver())
			.with_window(Some(SignInWindow::new(WINDOW, |url| {
				Box::pin(async move {
					TestPds::approve(url).await?.unwrap().to_string().xok()
				})
			})));
			world.global_mut().insert(sign_in);
			let (event, outcome) = SignIn::new(root, "ada.pds.example");
			world.entity_mut(root).trigger(|_| event);
			world
				.run_async_local_then(async move |_| outcome.wait().await)
				.await
				.unwrap();
			AsyncRunner::settle_async_tasks(&mut world).await;
			let shown = |world: &mut World| {
				HtmlRenderer::new()
					.render(&mut RenderContext::new(
						world,
						root,
						&RequestParts::default(),
					))
					.unwrap()
					.to_string()
			};
			shown(&mut world)
				.xpect_contains("admin, member, you")
				.xpect_contains("Invite or take out");
			press(&mut world, "Invite or take out").await;
			if !is_declared {
				shown(&mut world).xpect_contains("members=true");
				continue;
			}
			let form = world
				.query_once::<(Entity, &Element)>()
				.into_iter()
				.find(|(_, element)| element.tag() == "form")
				.unwrap()
				.0;
			let values = value!({ "account": "bob.pds.example" });
			world
				.entity_mut(form)
				.trigger(|form| Submit { form, values });
			AsyncRunner::settle_async_tasks(&mut world).await;
			shown(&mut world).xpect_contains("bob.pds.example is in");
			world
				.global()
				.get::<UserAccount>()
				.unwrap()
				.did
				.clone()
				.xpect_eq(Some(ada.clone()));
		}
	}

	/// The metadata of a client whose user keeps their records elsewhere lists
	/// the methods of the runtime its address names, and no other's.
	#[beet_core::test]
	async fn a_client_names_the_runtime_elsewhere() {
		let group = Did::parse("did:plc:gardengardengardengarden").unwrap();
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world.insert_resource(RuntimeConfig {
			homepage: Some(Url::coerce("https://garden.example")),
			..default()
		});
		site(
			&mut world,
			&group,
			r#"<AtprotoSignInRoutes/><ServeRecords/><Collection name="org.beet.beetmania.note" kept="runtime" key="tid">
	<StringField name="title"/>
</Collection>"#,
		)
		.await;
		let router = world.query_filtered_once::<Entity, With<Router>>()[0];
		let ask = async |world: &mut World, query: &str| {
			world
				.entity_mut(router)
				.exchange(Request::get(format!(
					"{}{query}",
					OAuthPublic::METADATA_PATH
				)))
				.await
		};
		let own = ask(&mut world, "").await.json::<Value>().await.unwrap();
		own["scope"]
			.as_str()
			.unwrap()
			.xpect_contains("manageRuntime?aud=did:web:garden.example%23")
			.xpect_contains("space:org.beet.space.package?skey=")
			.xnot()
			.xpect_contains("shed.example");
		let elsewhere = ask(&mut world, "?runtime=shed.example")
			.await
			.json::<Value>()
			.await
			.unwrap();
		let scope = elsewhere["scope"].as_str().unwrap().to_string();
		scope
			.as_str()
			.xpect_contains("syncRecords?aud=did:web:shed.example%23")
			.xpect_contains("manageRuntime?aud=did:web:shed.example%23");
		// the very address the client signs in by
		let (client, _) =
			OAuthPublic::of_origin("https://garden.example", &scope).unwrap();
		elsewhere["client_id"]
			.as_str()
			.unwrap()
			.xpect_eq(client.client_id());
		ask(&mut world, "?runtime=shed.example/other")
			.await
			.status()
			.xpect_eq(StatusCode::BAD_REQUEST);
	}

	/// A page opened on this machine calls the runtime it was opened from, at
	/// whatever port, so that is who it asks to call as its user, not the
	/// homepage its package was compiled with.
	#[beet_core::test]
	async fn asks_for_the_runtime_a_local_page_was_opened_from() {
		let group = Did::parse("did:plc:gardengardengardengarden").unwrap();
		let note = r#"<ServeRecords/><Collection name="org.beet.beetmania.note" owner="package" read="members"><StringField name="title"/></Collection>"#;
		for (origin, asked) in [
			(None, "garden.example"),
			(Some("https://dev.garden.example"), "garden.example"),
			(Some("http://127.0.0.1:9000"), "127.0.0.1:9000"),
		] {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			world.insert_resource(RuntimeConfig {
				homepage: Some(Url::coerce("https://garden.example")),
				..default()
			});
			if let Some(origin) = origin {
				let client =
					RecordsClient::http(format!("{origin}/xrpc")).unwrap();
				let host = Url::coerce(origin);
				world.insert_resource(OriginRecords::new(client).with_service(
					RecordsClient::service(host.authority().unwrap()),
				));
			}
			let root = site(&mut world, &group, note).await;
			let reads = AtprotoOAuth::rpc_scope(
				&RecordsClient::LIST_RECORDS,
				&RecordsClient::service(asked),
			);
			world
				.with_state::<SignInScope, _>(|scope| scope.get(root))
				.unwrap()
				.split(' ')
				.any(|scope| scope == reads)
				.xpect_true();
		}
	}

	/// A shell's server proves who attaches by the package's homepage, so that
	/// is who a page opened on this machine asks to be let into it by, and by
	/// the port it was opened at where the homepage is on this machine too.
	#[cfg(feature = "shell")]
	#[beet_core::test]
	async fn asks_for_a_shell_as_its_server_proves_it() {
		const LOCAL: &str = "http://127.0.0.1:9000";
		let group = Did::parse("did:plc:gardengardengardengarden").unwrap();
		for (homepage, asked) in [
			("https://garden.example", "garden.example"),
			("http://127.0.0.1:8080", "127.0.0.1:9000"),
		] {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			world.insert_resource(RuntimeConfig {
				homepage: Some(Url::coerce(homepage)),
				..default()
			});
			world.insert_resource(
				OriginRecords::new(
					RecordsClient::http(format!("{LOCAL}/xrpc")).unwrap(),
				)
				.with_service(RecordsClient::service("127.0.0.1:9000")),
			);
			let root = site(
				&mut world,
				&group,
				r#"<Route path="shell"><Shell held="runtime" open="signed-in"/></Route>"#,
			)
			.await;
			let attaches = AtprotoOAuth::rpc_scope(
				&ShellAttach::METHOD,
				&RecordsClient::service(asked),
			);
			world
				.with_state::<SignInScope, _>(|scope| scope.get(root))
				.unwrap()
				.split(' ')
				.filter(|scope| scope.contains(ShellAttach::METHOD.as_str()))
				.collect::<Vec<_>>()
				.xpect_eq(vec![attaches.as_str()]);
		}
	}

	/// A site asks for each method of its runtime its pages call as the user,
	/// and none where nothing of theirs is kept there.
	#[beet_core::test]
	async fn asks_for_the_runtimes_methods_where_used() {
		let group = Did::parse("did:plc:gardengardengardengarden").unwrap();
		let note = r#"<Collection name="org.beet.beetmania.note" kept="runtime" key="tid">
	<StringField name="title"/>
</Collection>"#;
		let finish = r#"<Route path="xrpc/org.beet.beetmania.finish" {PartitionTestFinish}/>"#;
		for (routes, methods) in [
			("<ServeRecords/>".to_string(), vec![]),
			(format!("<ServeRecords/>{note}"), vec![
				"org.beet.records.syncRecords",
				"org.beet.records.manageRuntime",
			]),
			(format!("<ServeRecords/>{note}{finish}"), vec![
				"org.beet.records.syncRecords",
				"org.beet.records.manageRuntime",
				"org.beet.beetmania.finish",
			]),
		] {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			world.insert_resource(RuntimeConfig {
				homepage: Some(Url::coerce("https://garden.example")),
				..default()
			});
			let root = site(&mut world, &group, &routes).await;
			world
				.with_state::<SignInScope, _>(|scope| scope.get(root))
				.unwrap()
				.split(' ')
				.map(str::to_string)
				.filter(|scope| scope.starts_with("rpc:"))
				.collect::<Vec<_>>()
				.xpect_eq(
					methods
						.into_iter()
						.map(|method| {
							AtprotoOAuth::rpc_scope(
								&Nsid::parse(method).unwrap(),
								"did:web:garden.example#beet_records",
							)
							.to_string()
						})
						.collect::<Vec<_>>(),
				);
			// what it keeps is reached by none of them over a connection
			let surface = world.spawn(ConnectedUser).id();
			let page =
				world.spawn((ScopeOf(root), UserSurfaceRef(surface))).id();
			world
				.with_state::<SignInScope, _>(|scope| scope.get(page))
				.unwrap()
				.as_str()
				.xnot()
				.xpect_contains("rpc:")
				.xnot()
				.xpect_contains(RuntimeCopy::SCOPE);
		}
	}
}
