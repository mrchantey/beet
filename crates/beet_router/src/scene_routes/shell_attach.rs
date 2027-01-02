//! [`ShellAttach`], a browser's way to the PTY sessions of the runtime that
//! served it.
use super::shell::ShellDecl;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(not(target_arch = "wasm32"))]
use beet_net::sockets::*;
use beet_ui::prelude::*;

/// Reach your shells from a browser, over a websocket.
///
/// Each check is made before a byte of a session is sent, a proof never
/// written to a url or a log:
///
/// 1. the page is of this origin ([`SameOrigin`]), refused before the upgrade,
/// 2. the first message proves who asks ([`SocketProof`]), an account by the
///    token its PDS signed for this very method or, where the shell is open to
///    [`this machine`](OpenedTo::THIS_MACHINE), by where the connection comes
///    from,
/// 3. that caller is one the shell is opened to ([`OpenedTo`]),
/// 4. what they ask is of their own sessions ([`PtySessionServer`]).
///
/// No message is taken longer than [`SocketProof::MAX_MESSAGE`], and each check
/// of who asks is made again while the connection is open: the third every
/// `recheck`, so an account that lost its standing is cut off that long after
/// the runtime knows ([`SpaceMembers`]), and the second within every
/// `proof_bound`, so one signed out everywhere, whose PDS signs for it no
/// longer, is cut off that long after the last token it was signed runs out.
///
/// Where one cannot be made, ie the account's PDS or the group's host out of
/// reach, the connection is cut as well, but its tab is told to dial again and
/// what it shows is no more than cut off.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
// the handshake must never be cached
#[require(CacheHeaders = CacheHeaders::no_store())]
pub async fn ShellAttach(
	/// How often it is asked again whether a caller connected may use the
	/// shell.
	#[field(default = Duration::from_secs(10))]
	recheck: Duration,
	/// The longest a connection is an account's by one proof, the same as what
	/// is read of a group's members holds for.
	#[field(default = SpaceMembers::BOUND)]
	proof_bound: Duration,
	/// How often a connection is told that this end is here, one saying nothing
	/// back for three and a half times that taken for gone.
	#[field(default = Duration::from_secs(10))]
	pulse: Duration,
	cx: ActionContext<Request>,
) -> Result<Response> {
	SameOrigin::check(cx.input.parts())?;
	cfg_if! {
		if #[cfg(not(target_arch = "wasm32"))] {
			ShellAttach {
				recheck,
				proof_bound,
				pulse,
			}
			.upgrade(&cx.caller, &cx.input)
		} else {
			let _ = (recheck, proof_bound, pulse);
			Err(HttpError::new(
				StatusCode::NOT_IMPLEMENTED,
				"this runtime takes no websocket",
			)
			.into())
		}
	}
}

impl ShellAttach {
	/// The method an account's token is signed for to reach a [`Shell`]'s
	/// sessions, so one signed for anything else opens none.
	pub const METHOD: Nsid = nsid!("org.beet.shell.attach");
}

#[cfg(not(target_arch = "wasm32"))]
impl ShellAttach {
	fn upgrade(
		self,
		route: &AsyncEntity,
		request: &Request,
	) -> Result<Response> {
		let upgrade = WebSocketUpgrade::from_request(request);
		if !upgrade.is_valid() {
			return Err(HttpError::new(
				StatusCode::UPGRADE_REQUIRED,
				"a shell is attached over a websocket",
			)
			.into());
		}
		let route = route.clone();
		// all of the request there is to ask about, its body being the socket
		let parts = request.parts().clone();
		let extensions = request.extensions.clone();
		let mut response = upgrade.into_response();
		response.extensions.insert(
			SocketAdopter::new(move |socket| {
				let mut request =
					Request::from_parts(parts.clone(), Body::default());
				request.extensions = extensions.clone();
				self.clone().serve(route.clone(), request, socket)
			})
			.with_max_message(SocketProof::MAX_MESSAGE),
		);
		response.xok()
	}

	/// The account `proof` proves, `None` where it says nothing.
	///
	/// ## Errors
	/// Errors as [`ProveCaller::account`] does.
	async fn proved(
		route: &AsyncEntity,
		proof: SocketProof,
	) -> Result<Option<Caller>> {
		match proof.token {
			Some(token) => ProveCaller::account(route, &Self::METHOD, &token)
				.await
				.map(|did| Caller::Account(did).xsome()),
			None => None.xok(),
		}
	}

	async fn serve(
		self,
		route: AsyncEntity,
		mut request: Request,
		socket: Socket,
	) -> Result {
		let admitting =
			SocketProof::accept(socket, self.pulse, async |proof| {
				let proved = Self::proved(&route, proof).await?;
				if let Some(caller) = proved.clone() {
					request.extensions.insert(caller);
				}
				let caller = ShellDecl::admit(&route, &request).await?;
				ShellDecl::ready(&route, &caller).await?;
				(caller, proved).xok()
			});
		let Some((mut socket, (caller, proved))) = admitting.await? else {
			return OK;
		};
		if proved.is_some() {
			let route = route.clone();
			socket = socket.with_renewal(self.proof_bound, move |proof| {
				let (route, proved) = (route.clone(), proved.clone());
				async move {
					match Self::proved(&route, proof).await? == proved {
						true => OK,
						false => Err(HttpError::new(
							StatusCode::UNAUTHORIZED,
							"this is no longer the account that asked",
						)
						.into()),
					}
				}
			});
		}
		let (lines, carrier) = PtySessionConnection::pair();
		let server = PtySessionServer::new(caller.clone(), {
			let (route, caller) = (route.clone(), caller.clone());
			move |size| {
				let (route, caller) = (route.clone(), caller.clone());
				async move {
					route
						.get_cloned::<ShellDecl>()
						.await?
						.spawn(&route, caller, size)
						.await
				}
			}
		});
		let answering = async {
			let (answered, ()) = futures_lite::future::zip(
				server.answer(route.world().clone(), lines),
				carrier.carry_socket(socket),
			)
			.await;
			if let Err(err) = answered {
				// ie a tab closed as it was being told something
				debug!("a tab left its PTY session: {err}");
			}
		};
		let standing = async {
			loop {
				AsyncSpawner::idle(time_ext::sleep(self.recheck)).await;
				match ShellDecl::admit(&route, &request).await {
					Ok(admitted) if admitted == caller => {}
					// told which as it dials again
					Ok(_) => return,
					Err(err) => {
						debug!("a tab may use its shell no longer: {err}");
						return;
					}
				}
			}
		};
		futures_lite::future::or(answering, standing).await;
		OK
	}
}

/// Who a tab follows a shell's sessions as.
#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone, PartialEq, Eq, Component)]
pub(super) enum AttachedAs {
	/// Nobody it may be used by, so it is not dialed.
	Nobody,
	/// The person at the machine serving it.
	Machine,
	/// The account signed in.
	Account(Did),
}

/// The tab's end of it.
#[cfg(target_arch = "wasm32")]
impl ShellAttach {
	/// System: a browser's tab follows its user's sessions through each route
	/// of the origin that served it, taken for its own user's here, whoever the
	/// origin proves them to be. One nobody here may use is never dialed, and
	/// whoever signs out leaves none of theirs behind.
	pub(super) fn follow_from_tab(
		routes: Populated<
			(Entity, &PathPattern, &ShellDecl, Option<&AttachedAs>),
			With<ShellAttach>,
		>,
		users: AncestorQuery<&UserAccount>,
		mut commands: Commands,
	) -> Result {
		if !js_runtime::environment().is_browser() {
			return OK;
		}
		let Some(origin) = js_runtime::origin() else {
			return OK;
		};
		for (entity, path, shell, attached) in routes.iter() {
			let url = Url::parse(format!(
				"{}/{}",
				origin.replacen("http", "ws", 1),
				path.annotated_path().to_string().trim_start_matches('/')
			))?;
			let user = users.get(entity).ok().and_then(|user| user.did.clone());
			let next = match (shell.opened_to.is_to_this_machine(), user) {
				(true, _) if url.host().is_some_and(Url::is_loopback_host) => {
					AttachedAs::Machine
				}
				(_, Some(user)) => AttachedAs::Account(user),
				_ => AttachedAs::Nobody,
			};
			if attached == Some(&next) {
				continue;
			}
			let mut route = commands.entity(entity);
			route.remove::<PtySessionLink>();
			if next != AttachedAs::Nobody {
				route.insert(Self::link(url, entity, &next));
			}
			route.insert(next);
		}
		OK
	}

	/// The way to the sessions reached at `url` of the shell `route` is of,
	/// proved as `attached`: by where the tab is, or as the account signed in.
	fn link(url: Url, route: Entity, attached: &AttachedAs) -> PtySessionLink {
		let is_account = matches!(attached, AttachedAs::Account(_));
		PtySessionDial::web_socket(url, move |world| async move {
			let token = match is_account {
				true => Self::token(&world.entity(route)).await?,
				false => None,
			};
			SocketProof { token }.xok()
		})
		.xmap(PtySessionLink::new)
		.with_owner(Caller::Package)
		.without_log()
	}

	/// A token proving the user signed in here, `None` where the package names
	/// no service to sign one for.
	///
	/// ## Errors
	/// Errors where their PDS signs none, ie one out of reach.
	async fn token(route: &AsyncEntity) -> Result<Option<String>> {
		cfg_if! {
			if #[cfg(feature = "atproto")] {
				let service = route
					.with_state::<OwnRecordsService, _>(|_, service| {
						service.proven()
					})
					.await?;
				let user = route
					.with_world(|world, route| PdsQuery::resolve(world, route))
					.await?;
				match service {
					Some(service) => user?
						.service_token(&service, &Self::METHOD)
						.await?
						.xsome(),
					None => None,
				}
				.xok()
			} else {
				let _ = route;
				None.xok()
			}
		}
	}
}

#[cfg(all(
	test,
	feature = "compile",
	feature = "pds_host",
	target_os = "linux"
))]
mod test {
	use crate::launch::test_package;
	use crate::prelude::*;
	use async_channel::Receiver;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	// explicit: `sockets::Message` must win over bevy's `Message` trait
	use beet_net::sockets::Message;
	use beet_net::sockets::Socket;
	use beet_ui::prelude::*;
	use futures_lite::StreamExt;
	use std::sync::Arc;
	use std::sync::atomic::AtomicBool;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;

	const HOMEPAGE: &str = "https://beetmania.beet.org";

	/// A served `<Shell/>` whose programs are scripts, and two browsers' tabs.
	struct Bench {
		server: App,
		tabs: [App; 2],
		/// Each program started, in order.
		scripts: Receiver<ScriptedPty>,
		network: CuttableNetwork,
		port: u16,
	}

	impl Bench {
		/// How long a machine kept busy is given to do what a free one does in
		/// milliseconds, short of a case's own limit so what it shows is told.
		const DEADLINE: Duration = Duration::from_secs(25);

		/// One whose shell is opened to `open`.
		async fn new(open: &str) -> Self {
			Self::serving(&format!(
				r#"<Router><Route path="shell"><Shell held="runtime" open="{open}"/></Route></Router>"#
			))
			.await
		}

		/// One serving the entry `main`.
		async fn serving(main: &str) -> Self {
			let app = || {
				let mut app = App::new();
				app.add_plugins((AsyncPlugin, ServerPlugin, RouterPlugin));
				app
			};
			let mut server = app();
			let router = test_package::load_own_files(server.world_mut(), &[(
				"main.bsx", main,
			)])
			.await;
			let (http, on_spawn) =
				HttpServer::bind_loopback(HttpServer::start_mini_on);
			let port = http.port.unwrap();
			let (started, scripts) = async_channel::unbounded();
			let root = server
				.world_mut()
				.spawn(PtyLauncher::new(move |_, _, _| {
					let started = started.clone();
					async move {
						let (process, script) = ScriptedPty::new();
						started.try_send(script).ok();
						process.xok()
					}
				}))
				.id();
			server.world_mut().entity_mut(router).insert(ChildOf(root));
			server.world_mut().entity_mut(root).insert(on_spawn);
			let network = CuttableNetwork::new(
				(core::net::Ipv4Addr::LOCALHOST, port).into(),
			)
			.unwrap();
			Self {
				server,
				tabs: [app(), app()],
				scripts,
				network,
				port,
			}
		}

		/// One whose shell is opened to every account, those of `host` proved as
		/// they are to a runtime at [`HOMEPAGE`].
		async fn for_accounts_of(host: &TestPds) -> Self {
			let mut bench = Self::new("signed-in").await;
			let world = bench.server.world_mut();
			world.insert_resource(host.resolver());
			world.insert_resource(RuntimeConfig {
				homepage: Url::parse(HOMEPAGE).unwrap().xsome(),
				..default()
			});
			bench
		}

		/// The service a token is signed for to reach it.
		fn service() -> SmolStr {
			RecordsClient::service(
				Url::parse(HOMEPAGE).unwrap().authority().unwrap(),
			)
		}

		/// What proves `did`, an account of `host`, now.
		async fn proof(host: TestPds, did: Did) -> Result<SocketProof> {
			let method = ShellAttach::METHOD;
			let token =
				host.service_auth(&did, &Self::service(), &method).await;
			SocketProof { token: Some(token) }.xok()
		}

		/// Changes how the shell is attached.
		fn set_attach(&mut self, func: impl Fn(&mut ShellAttach)) {
			let world = self.server.world_mut();
			for mut attach in world.query::<&mut ShellAttach>().iter_mut(world)
			{
				func(&mut attach);
			}
		}

		fn url(port: u16) -> Url {
			Url::parse(format!("ws://127.0.0.1:{port}/shell/attach")).unwrap()
		}

		/// The way to the server over the network, proved by `token`.
		fn dial(&self, token: Option<String>) -> PtySessionDial {
			self.dial_proving(move || {
				let token = token.clone();
				async move { SocketProof { token }.xok() }
			})
		}

		/// The way to the server over the network, proved by what `prove`
		/// answers each time it is asked.
		fn dial_proving<Fut>(
			&self,
			prove: impl 'static + Send + Sync + Fn() -> Fut,
		) -> PtySessionDial
		where
			Fut: 'static + Send + Future<Output = Result<SocketProof>>,
		{
			let url = Self::url(self.network.port());
			PtySessionDial::web_socket(url, move |_| prove())
		}

		/// Opens the tab at `index`, answering its way to the server.
		fn open(&mut self, index: usize) -> PtySessionLink {
			self.open_by(index, self.dial(None))
		}

		/// Opens the tab at `index` by `dial`.
		fn open_by(
			&mut self,
			index: usize,
			dial: PtySessionDial,
		) -> PtySessionLink {
			let link = PtySessionLink::new(dial)
				.with_owner(Caller::Package)
				.without_log();
			self.tabs[index].world_mut().spawn(link.clone());
			link
		}

		async fn step(&mut self) {
			AsyncRunner::step(&mut self.server).await;
			for tab in &mut self.tabs {
				AsyncRunner::step(tab).await;
			}
			// what crosses a socket is a thread of its own's to wake
			time_ext::sleep_millis(1).await;
		}

		async fn until(
			&mut self,
			what: &str,
			mut is_met: impl FnMut(&mut Self) -> bool,
		) {
			let deadline = Instant::now() + Self::DEADLINE;
			while !is_met(self) {
				if Instant::now() > deadline {
					panic!("never {what}: {:?}", [
						self.shown(0),
						self.shown(1)
					]);
				}
				self.step().await;
			}
		}

		/// What `func` answers in the tab at `index`.
		async fn run<Fut, T>(
			&mut self,
			index: usize,
			func: impl 'static + Send + FnOnce(AsyncWorld) -> Fut,
		) -> T
		where
			Fut: 'static + Send + Future<Output = T>,
			T: 'static + Send,
		{
			let (answer, answered) = async_channel::bounded(1);
			self.tabs[index].world_mut().run_async(async move |world| {
				answer.try_send(func(world).await).ok();
			});
			let mut out = None;
			self.until("answered", |_| {
				out = out.take().or_else(|| answered.try_recv().ok());
				out.is_some()
			})
			.await;
			out.unwrap()
		}

		/// Starts a session over `link`, the way of the tab at `index`,
		/// answering its program.
		async fn start(
			&mut self,
			index: usize,
			link: PtySessionLink,
		) -> ScriptedPty {
			self.run(index, move |world| async move {
				link.start(&world, PtySize::new(30, 5).unwrap()).await
			})
			.await
			.unwrap();
			self.scripts.try_recv().unwrap()
		}

		fn session(app: &mut App) -> Option<Entity> {
			app.world_mut()
				.query_filtered::<Entity, With<PtySession>>()
				.iter(app.world())
				.next()
		}

		/// What the tab at `index` shows of the session.
		fn shown(&mut self, index: usize) -> String {
			let app = &mut self.tabs[index];
			Self::session(app)
				.and_then(|session| app.world().get::<CellGrid>(session))
				.map(|grid| grid.buffer().render_plain())
				.unwrap_or_default()
		}

		fn is_cut(&mut self, index: usize) -> bool {
			let app = &mut self.tabs[index];
			let session = Self::session(app).unwrap();
			app.world().entity(session).contains::<PtyReplicaCut>()
		}

		/// A view of the session in the tab at `index`, holding its lease.
		fn take_lease(&mut self, index: usize) {
			let app = &mut self.tabs[index];
			let session = Self::session(app).unwrap();
			let world = app.world_mut();
			let key = **world.get::<PtySessionKey>(session).unwrap();
			let surface = world
				.spawn((
					SurfaceCaller(Caller::Package),
					SurfaceRef::self_referential(),
				))
				.id();
			let view = world
				.spawn((ChildOf(surface), PtyView, View::new(Rkey::from(key))))
				.id();
			world.flush();
			world
				.with_state::<LeaseQuery, _>(|mut leases| {
					let caller = leases.caller(view);
					leases.take(view, &caller)
				})
				.unwrap();
			world.flush();
		}

		/// Types `bytes` to the session from the tab at `index`.
		async fn write(
			&mut self,
			index: usize,
			bytes: &'static [u8],
		) -> Result {
			let session = Self::session(&mut self.tabs[index]).unwrap();
			self.run(index, move |world| async move {
				PtySession::write(&world.entity(session), bytes.into()).await
			})
			.await
		}
	}

	/// A shell opened from a tab goes on while the tab's network is out, is
	/// caught up with once it is back, and is taken up in another browser as it
	/// stands once the tab is closed.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn is_taken_up_where_it_stands() {
		let mut bench = Bench::new("this-machine").await;
		let link = bench.open(0);
		let script = bench.start(0, link).await;
		script.print("one\r\n");
		bench
			.until("shown", |bench| bench.shown(0).contains("one"))
			.await;
		bench.write(0, b"ls\r").await.unwrap();
		script.typed().await.unwrap().as_ref().xpect_eq(b"ls\r");

		bench.network.cut();
		bench.until("cut", |bench| bench.is_cut(0)).await;
		script.print("while away\r\n");
		bench.shown(0).xnot().xpect_contains("while away");
		bench.network.mend();
		bench
			.until("caught up", |bench| {
				bench.shown(0).contains("while away") && !bench.is_cut(0)
			})
			.await;

		bench.tabs[0] = App::new();
		bench.open(1);
		bench
			.until("taken up", |bench| bench.shown(1).contains("while away"))
			.await;
		// more than one message may be, and typed whole
		bench.write(1, &[b'x'; 100_000]).await.unwrap();
		let mut typed = 0;
		while typed < 100_000 {
			typed += script.typed().await.unwrap().len();
		}
		typed.xpect_eq(100_000);
		script.exit(0);
	}

	/// One tab types at a time: what another sends without the lease is
	/// refused, whichever of them had it before.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn types_by_the_lease() {
		let mut bench = Bench::new("this-machine").await;
		let link = bench.open(0);
		let script = bench.start(0, link).await;
		bench.open(1);
		bench
			.until("shown", |bench| {
				Bench::session(&mut bench.tabs[1]).is_some()
			})
			.await;
		bench.take_lease(0);
		bench.write(0, b"a").await.unwrap();
		bench
			.write(1, b"b")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("another view holds the lease");
		bench.take_lease(1);
		bench.write(1, b"c").await.unwrap();
		bench
			.write(0, b"d")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("another view holds the lease");
		script.typed().await.unwrap().as_ref().xpect_eq(b"a");
		script.typed().await.unwrap().as_ref().xpect_eq(b"c");
	}

	/// An account is who its PDS says over the socket, and no other proof, page
	/// or caller is told a byte of a session, nor is one that lost its standing.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn answers_who_it_proved() {
		let ada = Did::parse("did:plc:adaadaadaadaadaadaadaada").unwrap();
		let bob = Did::parse("did:plc:bobbobbobbobbobbobbobbob").unwrap();
		let host = TestPds::spawn(ada.clone()).await;
		host.add_account(&bob).await;
		let service = Bench::service();
		let mut bench = Bench::for_accounts_of(&host).await;
		bench.set_attach(|attach| attach.recheck = Duration::from_millis(200));
		let method = ShellAttach::METHOD;
		let token =
			async |did: &Did| host.service_auth(did, &service, &method).await;

		// started by its account, who alone is told of it
		let ada_token = token(&ada).await;
		let dial = bench.dial(ada_token.clone().xsome());
		let key = bench
			.run(0, move |world| async move {
				PtySessionLink::new(dial)
					.with_owner(Caller::Package)
					.start(&world, default())
					.await
			})
			.await;
		let _script = bench.scripts.try_recv().unwrap();
		let key = key.unwrap();
		let greeted = async |bench: &mut Bench, token: Option<String>| {
			let dial = bench.dial(token);
			bench
				.run(0, move |world| async move {
					dial.greet(&world)
						.await
						.map(|greeted| greeted.unwrap().0.sessions.len())
						.map_err(|err| err.to_string())
				})
				.await
		};
		greeted(&mut bench, ada_token.clone().xsome())
			.await
			.xpect_eq(Ok(1));
		let bob_token = token(&bob).await;
		greeted(&mut bench, bob_token.clone().xsome())
			.await
			.xpect_eq(Ok(0));
		// and naming its key, or its owner, gets another nothing
		let dial = bench.dial(bob_token.xsome());
		let caller = Caller::Account(ada.clone());
		bench
			.run(0, move |world| async move {
				let mut lines = dial
					.ask(&world, &PtySessionAsk::Attach {
						key,
						caller,
						replica: Tid::now(),
						cursor: None,
						with_log: true,
					})
					.await
					.unwrap()
					.unwrap();
				lines.read.next::<AttachedEvent>().await.unwrap()
			})
			.await
			.xpect_eq(Some(AttachedEvent::Gone));

		// no proof, and each that does not hold
		greeted(&mut bench, None)
			.await
			.unwrap_err()
			.xpect_contains("may not use this");
		let spent = ServiceAuth::new(
			ada.clone(),
			service.clone(),
			method.clone(),
			Timestamp::now() - Duration::from_mins(10),
		);
		let forged = ServiceAuth::new(
			ada.clone(),
			service.clone(),
			method.clone(),
			Timestamp::now(),
		)
		.sign(&Es256Key::generate().unwrap())
		.unwrap();
		let signing = host.host.keys(&ada).await.unwrap().signing.clone();
		for (token, reason) in [
			(spent.sign(&signing).unwrap(), "expired"),
			(forged, "not signed by"),
			(
				host.service_auth(&ada, &service, &RecordsClient::GET_RECORD)
					.await,
				"calls `org.beet.records.getRecord`",
			),
			("nonsense".to_string(), ""),
		] {
			let refusal = greeted(&mut bench, token.clone().xsome())
				.await
				.unwrap_err();
			refusal.as_str().xpect_contains(reason);
			refusal.xnot().xpect_contains(&token);
		}

		// it loses its standing with a connection open
		let dial = bench.dial(ada_token.xsome());
		let watch = dial.clone();
		let (told, telling) = async_channel::unbounded();
		bench.tabs[1].world_mut().run_async(async move |world| {
			let mut lines = watch
				.ask(&world, &PtySessionAsk::Watch)
				.await
				.unwrap()
				.unwrap();
			while let Some(held) =
				lines.read.next::<Vec<HeldPtySession>>().await.unwrap()
			{
				told.try_send(held.len()).ok();
			}
		});
		bench.until("watched", |_| !telling.is_empty()).await;
		let world = bench.server.world_mut();
		for mut shell in world.query::<&mut super::ShellDecl>().iter_mut(world)
		{
			shell.opened_to = OpenedTo::parse(Some("nobody")).unwrap();
		}
		bench.until("cut off", |_| telling.is_closed()).await;
		bench
			.run(0, move |world| async move {
				dial.greet(&world)
					.await
					.map(|_| ())
					.unwrap_err()
					.to_string()
			})
			.await
			.xpect_contains("may not use this");
	}

	/// A network that falls silent hangs up on nobody, so each end tells by
	/// what it no longer hears: the tab says that it is cut off, and catches up
	/// once it is heard again.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_silent_network_is_one_cut() {
		// whether the server still has the tab's hold on the session
		fn is_leased(bench: &mut Bench) -> bool {
			let session = Bench::session(&mut bench.server).unwrap();
			bench
				.server
				.world()
				.entity(session)
				.contains::<LeaseHolder>()
		}
		let mut bench = Bench::new("this-machine").await;
		bench.set_attach(|attach| attach.pulse = Duration::from_millis(500));
		let link = bench.open(0);
		let script = bench.start(0, link).await;
		script.print("before\r\n");
		bench
			.until("shown", |bench| bench.shown(0).contains("before"))
			.await;
		bench.take_lease(0);
		bench.until("leased", is_leased).await;

		bench.network.silence();
		bench.until("cut off", |bench| bench.is_cut(0)).await;
		bench.until("let go of", |bench| !is_leased(bench)).await;
		script.print("while silent\r\n");
		bench.network.mend();
		bench
			.until("caught up", |bench| {
				bench.shown(0).contains("while silent") && !bench.is_cut(0)
			})
			.await;
	}

	/// An account which cannot be told for a while, its directory out of reach,
	/// is refused nothing: its tab is cut off, dials on and is taken up again.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn who_cannot_be_told_is_not_refused() {
		let ada = Did::parse("did:plc:adaadaadaadaadaadaadaada").unwrap();
		let host = TestPds::spawn(ada.clone()).await;
		let mut bench = Bench::for_accounts_of(&host).await;
		let proofs = Arc::new(AtomicUsize::new(0));
		let dial = bench.dial_proving({
			let (host, proofs) = (host.clone(), proofs.clone());
			move || {
				proofs.fetch_add(1, Ordering::Relaxed);
				Bench::proof(host.clone(), ada.clone())
			}
		});
		let link = bench.open_by(0, dial);
		let script = bench.start(0, link).await;
		script.print("before\r\n");
		bench
			.until("shown", |bench| bench.shown(0).contains("before"))
			.await;

		bench.server.world_mut().insert_resource(DidResolver {
			plc_directory: "http://127.0.0.1:1".into(),
		});
		bench.network.cut();
		bench.until("cut off", |bench| bench.is_cut(0)).await;
		script.print("while away\r\n");
		bench.network.mend();
		// both its connections, each tried and tried again
		let tried = proofs.load(Ordering::Relaxed) + 4;
		bench
			.until("tried", |_| proofs.load(Ordering::Relaxed) >= tried)
			.await;
		bench.is_cut(0).xpect_true();
		bench.shown(0).xpect_contains("before");

		bench.server.world_mut().insert_resource(host.resolver());
		bench
			.until("caught up", |bench| {
				bench.shown(0).contains("while away") && !bench.is_cut(0)
			})
			.await;
	}

	/// A connection is an account's for no longer than its proof holds: one
	/// proved again over it goes on, and one its PDS signs for no more is cut
	/// off.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn is_an_accounts_while_it_proves_it() {
		let ada = Did::parse("did:plc:adaadaadaadaadaadaadaada").unwrap();
		let host = TestPds::spawn(ada.clone()).await;
		let mut bench = Bench::for_accounts_of(&host).await;
		bench.set_attach(|attach| attach.proof_bound = Duration::from_secs(8));
		let proofs = Arc::new(AtomicUsize::new(0));
		let is_signed_in = Arc::new(AtomicBool::new(true));
		let dial = bench.dial_proving({
			let (proofs, is_signed_in) = (proofs.clone(), is_signed_in.clone());
			move || {
				proofs.fetch_add(1, Ordering::Relaxed);
				let proof = Bench::proof(host.clone(), ada.clone());
				let is_signed_in = is_signed_in.load(Ordering::Relaxed);
				async move {
					match is_signed_in {
						true => proof.await,
						false => bevybail!("the sign in has ended"),
					}
				}
			}
		});
		let link = bench.open_by(0, dial);
		let script = bench.start(0, link).await;
		script.print("before\r\n");
		bench
			.until("shown", |bench| bench.shown(0).contains("before"))
			.await;

		// asked once more of each of its two connections, neither of them cut
		let proved = proofs.load(Ordering::Relaxed) + 2;
		bench
			.until("proved again", |bench| {
				bench.is_cut(0).xpect_false();
				proofs.load(Ordering::Relaxed) >= proved
			})
			.await;
		is_signed_in.store(false, Ordering::Relaxed);
		bench.until("cut off", |bench| bench.is_cut(0)).await;
		script.print("after\r\n");
		// it dials on, hanging up each time with nothing to prove itself by,
		// which is no fault of the server's
		let dialed = proofs.load(Ordering::Relaxed) + 4;
		bench
			.until("dialed again", |_| proofs.load(Ordering::Relaxed) >= dialed)
			.await;
		for _ in 0..200 {
			bench.step().await;
		}
		bench.shown(0).xnot().xpect_contains("after");
	}

	/// Ending every session from a tab ends each it shows, where it is held.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_tab_ends_all_it_shows() {
		let mut bench = Bench::new("this-machine").await;
		let link = bench.open(0);
		let _scripts = [
			bench.start(0, link.clone()).await,
			bench.start(0, link).await,
		];
		let sessions = |app: &mut App| {
			app.world_mut()
				.query_filtered::<(), With<PtySession>>()
				.iter(app.world())
				.count()
		};
		sessions(&mut bench.tabs[0]).xpect_eq(2);
		bench
			.run(0, |world| async move { PtyReplica::end_all(&world).await })
			.await
			.unwrap();
		sessions(&mut bench.server).xpect_eq(0);
		bench
			.until("gone", |bench| sessions(&mut bench.tabs[0]) == 0)
			.await;
	}

	/// A request to upgrade to a websocket.
	fn upgrade(request: Request) -> Request {
		request
			.with_header_raw("connection", "Upgrade")
			.with_header_raw("upgrade", "websocket")
			.with_header_raw("sec-websocket-version", "13")
			.with_header_raw("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
	}

	/// A package declaring no shell has nowhere to attach.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_ordinary_package_answers_no_socket() {
		let mut bench = Bench::serving(
			r#"<Router><Route path="/"><p>"beets"</p></Route></Router>"#,
		)
		.await;
		let port = bench.port;
		for path in ["", "shell/attach"] {
			let request = upgrade(Request::get(format!(
				"http://127.0.0.1:{port}/{path}"
			)));
			bench
				.run(0, move |_| async move {
					request.send().await.unwrap().status()
				})
				.await
				.xpect_not_eq(StatusCode::SWITCHING_PROTOCOLS);
		}
	}

	/// A page of another site's is refused the upgrade, as is no websocket at
	/// all, and a message longer than any there is
	/// ends the connection unread.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn refuses_a_foreign_page_and_a_flood() {
		let mut bench = Bench::new("this-machine").await;
		let http = format!("http://127.0.0.1:{}/shell/attach", bench.port);
		for (request, status) in [
			(
				upgrade(Request::get(&http))
					.with_header_raw("origin", "https://elsewhere.example"),
				StatusCode::FORBIDDEN,
			),
			(
				upgrade(Request::get(&http))
					.with_header_raw("sec-fetch-site", "cross-site"),
				StatusCode::FORBIDDEN,
			),
			(Request::get(&http), StatusCode::UPGRADE_REQUIRED),
		] {
			bench
				.run(0, move |_| async move {
					request.send().await.unwrap().status()
				})
				.await
				.xpect_eq(status);
		}
		// the same proof, answered but for its length
		for (len, is_answered) in [
			(SocketProof::MAX_MESSAGE, true),
			(SocketProof::MAX_MESSAGE + 1, false),
		] {
			let url = Bench::url(bench.port);
			let (told, telling) = async_channel::bounded(1);
			bench.tabs[0].world_mut().run_async_local(async move |_| {
				let mut socket = Socket::connect(url).await.unwrap();
				let padding = "x".repeat(len - r#"{"padding":""}"#.len());
				let proof = format!(r#"{{"padding":"{padding}"}}"#);
				proof.len().xpect_eq(len);
				socket.send(Message::Text(proof)).await.ok();
				let answer = StreamExt::next(&mut socket).await;
				told.try_send(matches!(answer, Some(Ok(Message::Text(_)))))
					.ok();
			});
			bench.until("answered", |_| !telling.is_empty()).await;
			telling.try_recv().unwrap().xpect_eq(is_answered);
		}
	}
}
