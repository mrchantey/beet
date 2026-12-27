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
/// No message is taken longer than [`SocketProof::MAX_MESSAGE`]. The third is
/// asked again every [`RECHECK`](Self::RECHECK) while the connection is open, so
/// an account that lost its standing is cut off that long after the runtime
/// knows ([`SpaceMembers`]).
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
// the handshake must never be cached
#[require(CacheHeaders = CacheHeaders::no_store())]
pub async fn ShellAttach(cx: ActionContext<Request>) -> Result<Response> {
	SameOrigin::check(cx.input.parts())?;
	cfg_if! {
		if #[cfg(not(target_arch = "wasm32"))] {
			ShellAttach::upgrade(&cx.caller, &cx.input)
		} else {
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
	/// How often a caller connected is asked for again.
	pub const RECHECK: Duration = match cfg!(test) {
		true => Duration::from_millis(100),
		false => Duration::from_secs(10),
	};
}

#[cfg(not(target_arch = "wasm32"))]
impl ShellAttach {
	fn upgrade(route: &AsyncEntity, request: &Request) -> Result<Response> {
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
				Self::serve(route.clone(), request, socket)
			})
			.with_max_message(SocketProof::MAX_MESSAGE),
		);
		response.xok()
	}

	async fn serve(
		route: AsyncEntity,
		mut request: Request,
		mut socket: Socket,
	) -> Result {
		let Some(caller) =
			SocketProof::accept(&mut socket, async |proof: SocketProof| {
				if let Some(token) = proof.token {
					let did =
						ProveCaller::account(&route, &Self::METHOD, &token)
							.await?;
					request.extensions.insert(Caller::Account(did));
				}
				let caller = ShellDecl::admit(&route, &request).await?;
				ShellDecl::ready(&route, &caller).await?;
				caller.xok()
			})
			.await?
		else {
			return OK;
		};
		let (lines, carrier) = HolderConnection::pair();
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
				carrier.carry_socket(socket, SocketEnd::Accepted),
			)
			.await;
			if let Err(err) = answered {
				// ie a tab closed as it was being told something
				debug!("a tab left its PTY session: {err}");
			}
		};
		let standing = async {
			loop {
				AsyncSpawner::idle(time_ext::sleep(Self::RECHECK)).await;
				match ShellDecl::admit(&route, &request).await {
					Ok(admitted) if admitted == caller => {}
					_ => {
						// told why as it dials again
						debug!("a tab's caller may use its shell no longer");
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
impl ShellAttach {
	/// System: a browser's tab follows its user's sessions through each route
	/// of the origin that served it, taken for its own user's here, whoever the
	/// origin proves them to be. One nobody here may use is never dialed, and
	/// whoever signs out leaves none of theirs behind.
	#[cfg(target_arch = "wasm32")]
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
				route.insert(Self::link(url, entity));
			}
			route.insert(next);
		}
		OK
	}

	/// The way to the sessions reached at `url`, proved as the shell `route` is
	/// of asks: by where the tab is where it is open to its machine, else as the
	/// user signed in.
	pub fn link(url: Url, route: Entity) -> PtySessionLink {
		let is_loopback = url.host().is_some_and(Url::is_loopback_host);
		HolderDial::web_socket(url, move |world| async move {
			let route = world.entity(route);
			let is_open = route
				.get::<ShellDecl, _>(|shell| {
					shell.opened_to.is_to_this_machine()
				})
				.await?;
			let token = match is_open && is_loopback {
				true => None,
				false => Self::token(&route).await?,
			};
			SocketProof { token }.xok()
		})
		.xmap(PtySessionLink::new)
		.with_owner(Caller::Package)
		.without_log()
	}

	/// A token proving the user signed in here, `None` where nobody is.
	async fn token(route: &AsyncEntity) -> Result<Option<String>> {
		cfg_if! {
			if #[cfg(feature = "atproto")] {
				let host = ServeRecords::host(route).await?;
				let user = route
					.with_world(|world, route| PdsQuery::resolve(world, route))
					.await?;
				match (host, user) {
					(Some(host), Ok(user)) => user
						.service_token(&RecordsClient::service(&host), &Self::METHOD)
						.await?
						.xsome(),
					_ => None,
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

		fn url(port: u16) -> Url {
			Url::parse(format!("ws://127.0.0.1:{port}/shell/attach")).unwrap()
		}

		/// The way to the server over the network, proved by `token`.
		fn dial(&self, token: Option<String>) -> HolderDial {
			HolderDial::web_socket(Self::url(self.network.port()), move |_| {
				let token = token.clone();
				async move { SocketProof { token }.xok() }
			})
		}

		/// Opens the tab at `index`, answering its way to the server.
		fn open(&mut self, index: usize) -> PtySessionLink {
			let link = PtySessionLink::new(self.dial(None))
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
		bench
			.run(0, move |world| async move {
				link.start(&world, PtySize::new(30, 5).unwrap()).await
			})
			.await
			.unwrap();
		let script = bench.scripts.try_recv().unwrap();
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
		bench
			.run(0, move |world| async move {
				link.start(&world, default()).await
			})
			.await
			.unwrap();
		let script = bench.scripts.try_recv().unwrap();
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
		let service = RecordsClient::service(
			Url::parse(HOMEPAGE).unwrap().authority().unwrap(),
		);
		let mut bench = Bench::new("signed-in").await;
		let world = bench.server.world_mut();
		world.insert_resource(host.resolver());
		world.insert_resource(RuntimeConfig {
			homepage: Url::parse(HOMEPAGE).unwrap().xsome(),
			..default()
		});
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
					.ask(&world, &HolderAsk::Attach {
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
			let mut lines =
				watch.ask(&world, &HolderAsk::Watch).await.unwrap().unwrap();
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
	/// all, and a message longer than any there is ends the connection.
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
		let url = Bench::url(bench.port);
		let (told, telling) = async_channel::bounded(1);
		bench.tabs[0].world_mut().run_async_local(async move |_| {
			let mut socket = Socket::connect(url).await.unwrap();
			let flood = "x".repeat(SocketProof::MAX_MESSAGE + 1);
			socket.send(Message::Text(flood)).await.ok();
			// nothing is said to it but the end
			let answer = StreamExt::next(&mut socket).await;
			told.try_send(matches!(answer, Some(Ok(Message::Text(_)))))
				.ok();
		});
		bench.until("ended", |_| !telling.is_empty()).await;
		telling.try_recv().unwrap().xpect_false();
	}
}
