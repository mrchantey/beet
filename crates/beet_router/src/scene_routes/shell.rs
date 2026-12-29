//! [`Shell`]: the PTY sessions a caller opens, reads and works over routes.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// The runtime's own shell (`<Shell/>`), what its programs run in and are shown
/// by (`<PtyView/>`), and in a browser's tab those of the runtime that served it.
#[derive(Default)]
pub struct ShellPlugin;

impl Plugin for ShellPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(PtyReplicaPlugin, Shell)>();
		// a tab works those of the runtime that served it
		#[cfg(target_arch = "wasm32")]
		app.add_systems(Update, ShellAttach::follow_from_tab);
		// held by a runtime of their own, which outlives those showing it
		#[cfg(unix)]
		app.install_types::<PtyHolderPlugin>();
	}
}

/// A shell of the runtime's machine, or of the environment it is declared
/// beneath, as routes: the one way a runtime has one, declared by its entry
/// and never implied.
///
/// ```bsx
/// <Route path="shell"><Shell/></Route>
/// <Environment name="lab"><Route path="lab"><Shell open="role:admin"/></Route></Environment>
/// ```
///
/// | Route | Does |
/// | --- | --- |
/// | `shell/open?cols=80&rows=24` | starts one, answering its [`PtySessionInfo`] |
/// | `shell/list` | each the caller owns |
/// | `shell/read/<key>?cursor=<seq>` | its log from there on, a [`PtyRead`] a line, until it ends |
/// | `shell/write/<key>` | types the body to its program |
/// | `shell/resize/<key>?cols=100&rows=30` | gives its terminal a size |
/// | `shell/end/<key>` | ends its program and every job it started |
/// | `shell/end-all` | ends every one whoever's it is, for the process's own person alone, and in a browser's tab each of its user's |
/// | `shell/attach` | a browser's websockets to those the caller owns, one for each thing it asks ([`ShellAttach`]) |
///
/// Each opened is a [`PtySession`], which leaving a `read` never ends, nor
/// does the runtime stopping: what holds it is a runtime of its own, one for
/// all of a person's ([`PtyHolder`]), started by the first `open` and gone once
/// it holds none. Every runtime of that person declaring a shell shows the
/// same ones. `held="runtime"` keeps them in this one instead, ended as it
/// stops, which is the way of a target with no unix sockets. A holder a systemd
/// service starts is stopped with it, being of its unit, which it warns of: a
/// runtime that is one says `held="service"` and leaves the holder to a unit of
/// its own.
///
/// A page shows one with [`PtyView`], and with `page` naming that
/// page's route `open` sends its caller there, the key at its end:
///
/// ```bsx
/// <Route path="shell"><Shell page="/terminal"/></Route>
/// <Route path="terminal/:key" {ScenePage{document:"Terminal.bsx"}}/>
/// ```
///
/// One with a `page` is what a workspace opens in a pane ([`PaneOpener`]).
///
/// In a browser's tab the same page and the same routes work the shells of the
/// runtime that served it, each a replica there ([`PtyReplica`]) told over
/// `shell/attach`: closing the tab ends none, and another browser takes it up
/// where it stands. A tab whose network went says so and dials again.
///
/// ```bsx
/// <Route path="shell"><Shell open="this-machine" page="/terminal"/></Route>
/// ```
///
/// **Whoever has a shell has all its machine's user does**,
/// so who may is refused by default:
///
/// - `open` says who, in the words a collection grants a verb, ie
///   `role:admin` or `members`, an account proving itself by a token its PDS
///   signs. With none said it is the [`SoleUser`] of the process, and nobody
///   where it serves anyone else ([`OpenedTo::admit`]).
/// - `this-machine` among them is a browser on the machine itself, at
///   `localhost`, taken for the process's own person. It is for a machine of
///   one person's with nothing forwarding to it, since another's program on it
///   passes for them ([`OpenedTo::THIS_MACHINE`]).
/// - A session answers its owner alone, whoever opened it. Another's key is
///   a `404`, the same as one that never was.
/// - Every route asks who the caller is as `open` does, so one whose role was
///   taken works a session of theirs no longer. One attached is asked for
///   again every ten seconds, and what is read of a group's members is kept
///   for up to five minutes where its host tells nothing of a change
///   ([`SpaceMembers::BOUND`]). An account attached proves itself again as
///   often, so one signed out everywhere is cut off that long after the last
///   token its PDS signed it runs out, itself good for five minutes at most.
///
/// A caller is who an in-world exchange carries in its extensions
/// ([`Caller`]), else the sole user, else anonymous, who owns no session. A
/// request of another site's page is a `403` ([`SameOrigin`]).
#[template]
pub fn Shell(
	/// Who may open one, comma separated: `signed-in`, `members`,
	/// `role:<name>`, `action:<path>`, `this-machine` or `nobody`.
	#[prop(default)]
	open: Option<SmolStr>,
	/// The program, the user's own shell (`$SHELL`) unless given.
	#[prop(default)]
	command: Option<SmolStr>,
	/// What the program is given.
	#[prop(default)]
	args: Vec<SmolStr>,
	/// Where it starts, the runtime's own directory unless given.
	#[prop(default)]
	cwd: Option<SmolStr>,
	/// The most bytes kept of what each printed for `read` to answer, at
	/// least 64 KiB. The rows a view scrolls back through are its terminal's,
	/// apart.
	#[prop(default = PtyLog::DEFAULT_BOUND)]
	log_bytes: usize,
	/// The url `open` sends its caller to, the key of what it opened after
	/// it, in place of answering with it.
	#[prop(default)]
	page: Option<SmolStr>,
	/// What a workspace calls it.
	#[prop(default = SmolStr::new_static("Shell"))]
	label: SmolStr,
	/// Whether a workspace's menu offers it, rather than a page listing many.
	#[prop(default = true)]
	listed: bool,
	/// What keeps each running: `holder`, beyond this runtime, `service`, the
	/// same but one this machine keeps, or `runtime`, only as long as this one
	/// runs.
	#[prop(default)]
	held: ShellHeld,
) -> Result<impl Bundle> {
	let page = page.map(KeyedPage::new);
	let opener = page.as_ref().map(|page| page.opener(label, listed));
	let shell = ShellDecl {
		opened_to: OpenedTo::parse(open.as_deref())?,
		command,
		args,
		cwd: cwd.as_deref().map(AbsPath::new).transpose()?,
		log_bytes: ShellDecl::log_bytes(log_bytes)?,
		page,
		held,
	};
	children![
		(
			PathPartial::new("open"),
			ShellOpen,
			shell.clone(),
			OnSpawn::insert_option(opener)
		),
		(PathPartial::new("list"), ShellList, shell.clone()),
		(PathPartial::new("read"), ShellRead, shell.clone()),
		(PathPartial::new("write"), ShellWrite, shell.clone()),
		(PathPartial::new("resize"), ShellResize, shell.clone()),
		(PathPartial::new("end"), ShellEnd, shell.clone()),
		(PathPartial::new("end-all"), ShellEndAll, shell.clone()),
		(PathPartial::new("attach"), ShellAttach::default(), shell),
	]
	.xok()
}

/// What keeps the sessions of a [`Shell`] running.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum ShellHeld {
	/// A runtime of their own, so each outlives the one that opened it
	/// ([`PtyHolder`]), started by the first opened where there is none.
	#[cfg_attr(unix, default)]
	Holder,
	/// As [`Holder`](Self::Holder), one kept by a service of the machine's:
	/// waited for as it starts, and never started by the runtime opening one.
	Service,
	/// The runtime declaring the shell, each ended as it stops.
	#[cfg_attr(not(unix), default)]
	Runtime,
}

/// On each route of a [`Shell`]: what it was declared with.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = follow_holder)]
pub(super) struct ShellDecl {
	/// Who may open one beside the process's own person.
	pub(super) opened_to: OpenedTo,
	command: Option<SmolStr>,
	args: Vec<SmolStr>,
	cwd: Option<AbsPath>,
	log_bytes: usize,
	page: Option<KeyedPage>,
	held: ShellHeld,
}

/// Shows what the holder has from the moment a shell held there is declared,
/// so a page of one opened before this runtime started finds it.
fn follow_holder(mut world: DeferredWorld, cx: HookContext) {
	#[cfg(unix)]
	if world
		.get::<ShellDecl>(cx.entity)
		.is_some_and(|shell| shell.held != ShellHeld::Runtime)
	{
		world.commands().queue(|world: &mut World| {
			// one that can have no holder says so where it opens a shell
			PtyHolderLink::connect(world).ok();
		});
	}
	#[cfg(not(unix))]
	let _ = (&mut world, cx);
}

impl ShellDecl {
	/// The most bytes typed at once.
	const MAX_WRITE: usize = 64 * 1024;

	/// `log_bytes` as a bound on what is kept, refusing one so small that it
	/// may keep only the newest of what is printed.
	fn log_bytes(log_bytes: usize) -> Result<usize> {
		if log_bytes < PtyLog::MIN_BOUND {
			bevybail!(
				"a shell's `log_bytes` is at least {} bytes, and {log_bytes} may \
				 keep only the last it printed",
				PtyLog::MIN_BOUND
			);
		}
		log_bytes.xok()
	}

	/// Whoever sends `request` to `route`, as [`OpenedTo::admit`] says.
	pub(super) async fn admit(
		route: &AsyncEntity,
		request: &Request,
	) -> Result<Caller> {
		route
			.get::<Self, _>(|shell| shell.opened_to.clone())
			.await?
			.admit(route, request)
			.await
	}

	/// The session at `key` where it is `request`'s caller's.
	///
	/// ## Errors
	/// Errors as [`admit`](Self::admit) and [`ready`](Self::ready) do, and with
	/// a `404` where the caller owns none at `key`.
	async fn session(
		route: &AsyncEntity,
		request: &Request,
		key: &str,
	) -> Result<AsyncEntity> {
		let caller = Self::admit(route, request).await?;
		Self::ready(route, &caller).await?;
		let key = PtySessionKey::parse(key)
			.map_err(|err| HttpError::bad_request(err.to_string()))?;
		route
			.with_state::<PtySessionQuery, _>(move |_, sessions| {
				sessions.owned(&caller, key)
			})
			.await??
			.xmap(|session| route.world().entity(session))
			.xok()
	}

	/// Resolves once the sessions there are, are here for `caller` to ask of.
	///
	/// ## Errors
	/// Errors with a `503` where what holds them does not answer, or is of
	/// another version, naming those of `caller`'s it keeps.
	pub(super) async fn ready(route: &AsyncEntity, caller: &Caller) -> Result {
		if let Some(link) = Self::link(route).await? {
			return link
				.ready(route.world(), caller)
				.await
				.map_err(Self::unavailable);
		}
		#[cfg(unix)]
		if route.get::<Self, _>(|shell| shell.held).await? != ShellHeld::Runtime
		{
			PtyHolderLink::ready(route.world(), caller)
				.await
				.map_err(Self::unavailable)?;
		}
		OK
	}

	/// The `503` of sessions whose holder cannot be asked.
	fn unavailable(err: BevyError) -> BevyError {
		HttpError::new(StatusCode::SERVICE_UNAVAILABLE, err.to_string().trim())
			.into()
	}

	/// The way to the runtime that has the sessions of the shell `route` is of,
	/// where this is a tab it served ([`ShellAttach`]).
	async fn link(route: &AsyncEntity) -> Result<Option<PtySessionLink>> {
		route
			.with_state::<(Query<&ChildOf>, Query<&Children>, Query<&PtySessionLink>), _>(
				|route, (parents, children, links)| {
					let shell = parents.get(route).ok()?.parent();
					children
						.get(shell)
						.ok()?
						.iter()
						.find_map(|route| links.get(route).ok())
						.cloned()
				},
			)
			.await
	}

	/// Starts a session of `caller`'s on a terminal of `size` where this keeps
	/// them, in what `route` is declared beneath.
	///
	/// ## Errors
	/// Errors where its program does not start.
	pub(super) async fn spawn(
		self,
		route: &AsyncEntity,
		caller: Caller,
		size: PtySize,
	) -> Result<PtySessionKey> {
		if let Some(link) = Self::link(route).await? {
			return link.start(route.world(), size).await;
		}
		// a tab runs none of its own
		#[cfg(target_arch = "wasm32")]
		if js_runtime::environment().is_browser() {
			return Err(HttpError::new(
				StatusCode::UNAUTHORIZED,
				"nobody who may use this shell is signed in here",
			)
			.into());
		}
		let process = self.process();
		let command = process.command().clone();
		match self.held {
			ShellHeld::Holder | ShellHeld::Service => {
				cfg_if! {
					if #[cfg(unix)] {
						route
							.world()
							.with(PtyHolderLink::connect)
							.await?;
						let launch = HeldLaunch {
							owner: caller,
							command,
							log_bytes: self.log_bytes,
							launch: PtyLaunch::describe(route, &process, size)
								.await?,
						};
						let world = route.world();
						match self.held {
							ShellHeld::Service => {
								PtyHolderLink::open_in_service(world, launch)
									.await
							}
							_ => PtyHolderLink::open(world, launch).await,
						}
					} else {
						bevybail!(
							"nothing on this target holds a shell beyond its \
							 runtime: declare it `held=\"runtime\"`"
						)
					}
				}
			}
			ShellHeld::Runtime => {
				let process = PtyLauncher::launch(route, process, size).await?;
				route
					.world()
					.with(move |world: &mut World| {
						PtySession::spawn(
							world,
							caller,
							command,
							size,
							self.log_bytes,
							process,
						)
						.1
					})
					.await
					.xok()
			}
		}
	}

	/// The program this declares, sharing nothing of the runtime's own
	/// launch.
	fn process(&self) -> ChildProcess {
		let command = self
			.command
			.clone()
			.or_else(|| env_ext::var("SHELL").ok().map(SmolStr::from))
			.unwrap_or_else(|| "sh".into());
		let process = ChildProcess::new(command)
			.with_args(self.args.iter().cloned())
			.without_launch_env()
			.with_env("TERM", TerminalEmulator::TERM)
			.with_env("COLORTERM", TerminalEmulator::COLORTERM);
		match &self.cwd {
			Some(cwd) => process.with_cwd(cwd.clone()),
			None => process,
		}
	}
}

/// Start a shell, answering what names it or sending you to its page.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn ShellOpen(
	/// The columns of its terminal, 80 unless given.
	#[param]
	cols: Option<u16>,
	/// The rows of its terminal, 24 unless given.
	#[param]
	rows: Option<u16>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let caller = ShellDecl::admit(&cx.caller, &cx.input).await?;
	let size = PtySize::default();
	let size =
		PtySize::new(cols.unwrap_or(size.cols()), rows.unwrap_or(size.rows()))
			.map_err(|err| HttpError::bad_request(err.to_string()))?;
	let shell = cx.caller.get_cloned::<ShellDecl>().await?;
	let page = shell.page.clone();
	let key = shell.spawn(&cx.caller, caller.clone(), size).await?;
	let info = cx
		.caller
		.with_state::<PtySessionQuery, _>(move |_, sessions| {
			sessions
				.list(&caller)
				.into_iter()
				.find(|session| session.key == *key)
		})
		.await?
		.ok_or_else(|| gone(bevyhow!("the shell was ended as it opened")))?;
	match page {
		Some(page) => page.see_other(&info.key),
		None => Response::with_json(&info)?,
	}
	.xmap(CacheHeaders::never)
	.xok()
}

/// Every shell you own, oldest first.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn ShellList(cx: ActionContext<Request>) -> Result<Response> {
	let caller = ShellDecl::admit(&cx.caller, &cx.input).await?;
	ShellDecl::ready(&cx.caller, &caller).await?;
	let sessions = cx
		.caller
		.with_state::<PtySessionQuery, _>(move |_, sessions| {
			sessions.list(&caller)
		})
		.await?;
	Response::with_json(&sessions)?
		.xmap(CacheHeaders::never)
		.xok()
}

/// What a shell printed and the sizes it was given, from a cursor and on
/// as it happens, a line to each.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn ShellRead(
	/// What names the shell.
	#[param(path)]
	key: SmolStr,
	/// The number of the last entry you were given, the first kept unless
	/// given.
	#[param]
	cursor: Option<u64>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let session = ShellDecl::session(&cx.caller, &cx.input, &key).await?;
	let log = session.get_cloned::<PtyLog>().await?;
	Response::ok_body(
		Body::stream(PtyRead::stream(
			log.subscribe(cursor.unwrap_or(0).into()),
		)),
		MediaType::Jsonl,
	)
	.xmap(CacheHeaders::never)
	.xok()
}

/// Type the body to a shell, each byte as it is.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn ShellWrite(
	/// What names the shell.
	#[param(path)]
	key: SmolStr,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let session = ShellDecl::session(&cx.caller, &cx.input, &key).await?;
	let bytes = cx
		.take()
		.into_parts()
		.1
		.into_bytes_within(ShellDecl::MAX_WRITE)
		.await?;
	PtySession::write(&session, bytes).await.map_err(gone)?;
	Response::ok().xok()
}

/// Give a shell's terminal a size.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn ShellResize(
	/// What names the shell.
	#[param(path)]
	key: SmolStr,
	/// Its columns.
	#[param]
	cols: u16,
	/// Its rows.
	#[param]
	rows: u16,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let session = ShellDecl::session(&cx.caller, &cx.input, &key).await?;
	let size = PtySize::new(cols, rows)
		.map_err(|err| HttpError::bad_request(err.to_string()))?;
	PtySession::resize(&session, size).await.map_err(gone)?;
	Response::ok().xok()
}

/// End a shell and every job it started.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn ShellEnd(
	/// What names the shell.
	#[param(path)]
	key: SmolStr,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let session = ShellDecl::session(&cx.caller, &cx.input, &key).await?;
	PtySession::end(&session).await?;
	Response::ok().xok()
}

/// End every shell with every job it started, whoever opened it, and what
/// holds them unless a service keeps it. In a browser's tab, every one of its
/// user's.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn ShellEndAll(cx: ActionContext<Request>) -> Result<Response> {
	// whose process it is, whoever else may open one
	OpenedTo::default().admit(&cx.caller, &cx.input).await?;
	let held = cx.caller.get::<ShellDecl, _>(|shell| shell.held).await?;
	let world = cx.caller.world();
	if ShellDecl::link(&cx.caller).await?.is_some() {
		// every one a tab has is a replica, and its user's
		PtyReplica::end_all(world).await?;
		return Response::ok().xok();
	}
	match held {
		ShellHeld::Runtime => PtySession::end_all(world).await?,
		_ => {
			#[cfg(unix)]
			PtyHolderLink::end_all(world).await?;
		}
	}
	Response::ok().xok()
}

/// The `410` of a session whose program has ended.
fn gone(err: BevyError) -> HttpError {
	HttpError::new(StatusCode::GONE, err.to_string().trim())
}

#[cfg(all(test, feature = "compile", target_os = "linux"))]
mod test {
	use crate::launch::test_package;
	use crate::launch::test_server;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	#[cfg(all(feature = "testing", feature = "tui", feature = "window"))]
	use bevy::input::keyboard::Key;
	#[cfg(all(feature = "testing", feature = "tui", feature = "window"))]
	use bevy::math::UVec2;
	use std::collections::VecDeque;

	/// Drives `func` over the router serving a `<Shell/>` declared with
	/// `attributes` at `/shell`.
	async fn with_shell(
		attributes: &str,
		func: impl 'static + AsyncFnOnce(AsyncEntity),
	) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let main = format!(
			r#"<Router><Route path="shell"><Shell held="runtime" {attributes}/></Route></Router>"#
		);
		let router =
			test_package::load_own_files(&mut world, &[("main.bsx", &main)])
				.await;
		world
			.run_async_local_then(async move |world| {
				func(world.entity(router)).await
			})
			.await;
	}

	/// A runtime whose features are read off its documents is built with the
	/// shell they declare and the view they show it by.
	#[beet_core::test]
	fn is_needed_by_what_names_it() {
		let world = RouterPlugin::world();
		let registry = world.resource::<AppTypeRegistry>().read();
		for type_id in [
			core::any::TypeId::of::<Shell>(),
			core::any::TypeId::of::<beet_ui::prelude::PtyView>(),
		] {
			ReflectCargoFeature::feature_of(&registry, type_id)
				.xpect_eq(Some("shell"));
		}
	}

	/// The answer of `path` to `caller`, who sends `body`.
	async fn call(
		router: &AsyncEntity,
		caller: Option<&Caller>,
		path: &str,
		body: impl AsRef<[u8]>,
	) -> Response {
		let mut request = Request::post(&format!("/shell/{path}"))
			.with_body(body.as_ref().to_vec());
		if let Some(caller) = caller {
			request.extensions.insert(caller.clone());
		}
		router.exchange(request).await
	}

	async fn open(router: &AsyncEntity, path: &str) -> PtySessionInfo {
		call(router, None, path, "")
			.await
			.into_result()
			.await
			.unwrap()
			.json()
			.await
			.unwrap()
	}

	async fn list(
		router: &AsyncEntity,
		caller: Option<&Caller>,
	) -> Vec<PtySessionInfo> {
		call(router, caller, "list", "").await.json().await.unwrap()
	}

	/// A reader of a shell through its route.
	struct Reading {
		body: Body,
		/// What has arrived of the next line.
		part: String,
		read: VecDeque<PtyRead>,
		/// Every entry it was given.
		entries: Vec<PtyEntry>,
		/// What was printed since [`until`](Self::until) last answered.
		printed: String,
	}

	impl Reading {
		async fn open(router: &AsyncEntity, key: Tid, cursor: u64) -> Self {
			let response =
				call(router, None, &format!("read/{key}?cursor={cursor}"), "")
					.await;
			response.status().xpect_eq(StatusCode::OK);
			Self {
				body: response.body,
				part: default(),
				read: default(),
				entries: default(),
				printed: default(),
			}
		}

		/// The next line, `None` at the end.
		async fn next(&mut self) -> Option<PtyRead> {
			while self.read.is_empty() {
				let chunk = self.body.next().await.unwrap()?;
				self.part.push_str(core::str::from_utf8(&chunk).unwrap());
				while let Some((line, rest)) = self.part.split_once('\n') {
					self.read.push_back(PtyRead::parse_line(line).unwrap());
					self.part = rest.to_string();
				}
			}
			let read = self.read.pop_front();
			if let Some(PtyRead::Entry(entry)) = &read {
				if let PtyEvent::Output(bytes) = &entry.event {
					self.printed.push_str(&String::from_utf8_lossy(bytes));
				}
				self.entries.push(entry.clone());
			}
			read
		}

		/// Reads until what was printed holds `text`, answering that much.
		async fn until(&mut self, text: &str) -> String {
			loop {
				if let Some(start) = self.printed.find(text) {
					let rest = self.printed.split_off(start + text.len());
					return core::mem::replace(&mut self.printed, rest);
				}
				if self.next().await.is_none() {
					panic!("ended before {text:?}: {:?}", self.printed);
				}
			}
		}

		fn cursor(&self) -> u64 {
			self.entries.last().map_or(0, |entry| entry.seq)
		}
	}

	/// A shell and the one reading it, its prompt and echo turned off.
	struct Working {
		router: AsyncEntity,
		info: PtySessionInfo,
		reading: Reading,
	}

	impl Working {
		async fn open(router: &AsyncEntity) -> Self {
			let info = open(router, "open?cols=90&rows=20").await;
			let reading = Reading::open(router, info.key, 0).await;
			let mut shell = Self {
				router: router.clone(),
				info,
				reading,
			};
			shell.write(TestShell::QUIET).await;
			shell.reading.until(TestShell::READY).await;
			shell
		}

		async fn write(&self, bytes: impl AsRef<[u8]>) {
			call(
				&self.router,
				None,
				&format!("write/{}", self.info.key),
				bytes,
			)
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		}

		async fn resize(&self, cols: u16, rows: u16) {
			let path =
				format!("resize/{}?cols={cols}&rows={rows}", self.info.key);
			call(&self.router, None, &path, "")
				.await
				.status()
				.xpect_eq(StatusCode::OK);
		}

		/// Runs `command`, answering what it prints.
		async fn run(&mut self, command: &str) -> String {
			self.write(TestShell::run(command)).await;
			self.reading
				.until(TestShell::DONE)
				.await
				.xmap(|printed| TestShell::answer(&printed))
		}
	}

	/// A shell works as at any terminal: its size and a new one, a job
	/// interrupted, every byte typed as it is, and its last words read.
	#[beet_core::test]
	async fn works_a_shell() {
		with_shell(&TestShell::attributes(), async |router| {
			let mut shell = Working::open(&router).await;
			shell
				.run(
					"test -t 0 && test -t 1 && stty size && echo $TERM $COLORTERM",
				)
				.await
				.xpect_eq("20 90\r\nxterm-256color truecolor");
			shell.resize(132, 43).await;
			shell.run("stty size").await.xpect_eq("43 132");

			shell
				.write("sh -c 'echo star''ted; exec sleep 1011'\n")
				.await;
			shell.reading.until("started\r\n").await;
			shell.write([3]).await;
			shell.run("echo $?").await.xpect_eq("130");

			shell
				.write(
					"stty raw; echo ra''w; head -c 6 | od -An -tx1; stty -raw\n",
				)
				.await;
			shell.reading.until("raw").await;
			shell.write([0, 3, 4, 13, 128, 255]).await;
			shell.reading.until("00 03 04 0d 80 ff").await;

			shell.write("echo last; exit 7\n").await;
			while shell.reading.next().await.is_some() {}
			shell.reading.printed.as_str().xpect_contains("last");
			let ended = PtyExit {
				code: Some(7),
				failure: None,
			};
			shell
				.reading
				.entries
				.last()
				.unwrap()
				.event
				.clone()
				.xpect_eq(PtyEvent::Ended(ended.clone()));
			call(&router, None, &format!("write/{}", shell.info.key), "x")
				.await
				.status()
				.xpect_eq(StatusCode::GONE);
			list(&router, None).await[0]
				.ended
				.clone()
				.xpect_eq(Some(ended));
		})
		.await;
	}

	/// A reader that leaves while a command runs comes back to the same
	/// shell with every line it printed told once, as another beside it was,
	/// a size given between them in its place.
	#[beet_core::test]
	async fn returns_to_a_running_shell() {
		with_shell(&TestShell::attributes(), async |router| {
			let mut shell = Working::open(&router).await;
			shell.run("cd /tmp").await;
			let start = shell.reading.cursor();
			let mut beside =
				Reading::open(&router, shell.info.key, start).await;
			shell
				.write(
					"for i in {1..60}; do echo line$i; \
					 test $i = 20 && read; done; echo finis''hed\n",
				)
				.await;
			shell.reading.until("line20\r\n").await;
			let left = shell.reading.cursor();
			let before = shell.reading.entries.clone();
			shell.reading = Reading::open(&router, shell.info.key, left).await;
			shell.resize(70, 10).await;
			// the rest is printed only now, so none of it was read before
			shell.write("\n").await;
			shell.reading.until("finished\r\n").await;

			let returned = before
				.into_iter()
				.chain(shell.reading.entries.clone())
				.filter(|entry| entry.seq > start)
				.collect::<Vec<_>>();
			beside.until("finished\r\n").await;
			beside.entries.clone().xpect_eq(returned);
			beside
				.entries
				.iter()
				.map(|entry| entry.seq)
				.collect::<Vec<_>>()
				.xpect_eq((start + 1..=beside.cursor()).collect::<Vec<_>>());
			beside
				.entries
				.iter()
				.filter(|entry| matches!(entry.event, PtyEvent::Resized(_)))
				.count()
				.xpect_eq(1);
			let lines = beside
				.entries
				.iter()
				.filter_map(|entry| match &entry.event {
					PtyEvent::Output(bytes) => {
						Some(String::from_utf8_lossy(bytes).to_string())
					}
					_ => None,
				})
				.collect::<String>();
			lines
				.lines()
				.filter(|line| line.starts_with("line"))
				.count()
				.xpect_eq(60);

			let pid = shell.info.pid.unwrap();
			shell
				.run("echo $$ $PWD")
				.await
				.xpect_eq(format!("{pid} /tmp"));
		})
		.await;
	}

	/// A cursor the shell has printed past is told what is left.
	#[beet_core::test]
	async fn tells_an_overflowed_cursor() {
		// what is let go of goes a whole read at a time, up to 16 KiB, so this
		// holds the last of them and never all 128 KB printed
		let attributes = TestShell::attributes() + " log_bytes=65536";
		with_shell(&attributes, async |router| {
			let mut shell = Working::open(&router).await;
			// far past what is kept, told or not as it is printed
			shell.write("seq 1 20000; exit\n").await;
			while shell.reading.next().await.is_some() {}
			list(&router, None).await[0].ended.is_some().xpect_true();
			shell.reading = Reading::open(&router, shell.info.key, 2).await;
			let Some(PtyRead::Outdated { oldest }) = shell.reading.next().await
			else {
				panic!("the cursor is outdated");
			};
			while shell.reading.next().await.is_some() {}
			shell.reading.entries[0].seq.xpect_eq(oldest);
			shell.reading.printed.as_str().xpect_contains("20000");
		})
		.await;
	}

	/// Ending a shell ends its background jobs, tells its reader, and leaves
	/// its key naming nothing; one that never started leaves no session.
	#[beet_core::test]
	async fn ends_with_its_jobs() {
		with_shell(&TestShell::attributes(), async |router| {
			let mut shell = Working::open(&router).await;
			let job = shell.run("(trap '' HUP; sleep 1012) & echo $!").await;
			let job = job.lines().last().unwrap().parse::<u32>().unwrap();
			process_ext::is_running(job).xpect_true();
			let end = format!("end/{}", shell.info.key);
			call(&router, None, &end, "")
				.await
				.status()
				.xpect_eq(StatusCode::OK);
			process_ext::is_running(job).xpect_false();
			while shell.reading.next().await.is_some() {}
			let last = shell.reading.entries.last().unwrap();
			matches!(last.event, PtyEvent::Ended(_)).xpect_true();
			call(&router, None, &end, "")
				.await
				.status()
				.xpect_eq(StatusCode::NOT_FOUND);
			let next = open(&router, "open").await;
			next.key.xpect_not_eq(shell.info.key);
		})
		.await;
		with_shell(r#"command="beet-no-such-executable""#, async |router| {
			call(&router, None, "open", "")
				.await
				.status()
				.is_ok()
				.xpect_false();
			list(&router, None).await.xpect_empty();
		})
		.await;
	}

	/// Every verb of a shell is refused to all but its owner, and every one
	/// to whoever may open none, a page of another site among them.
	#[beet_core::test]
	async fn answers_its_owner_alone() {
		let attributes = TestShell::attributes() + r#" open="signed-in""#;
		with_shell(&attributes, async |router| {
			let account = |name: &str| {
				Did::parse(&format!("did:web:{name}.example"))
					.unwrap()
					.xmap(Caller::Account)
			};
			let ada = account("ada");
			let bob = account("bob");
			let opened: PtySessionInfo = call(&router, Some(&ada), "open", "")
				.await
				.json()
				.await
				.unwrap();
			let key = opened.key;
			let verbs = [
				format!("read/{key}"),
				format!("write/{key}"),
				format!("resize/{key}?cols=9&rows=9"),
				format!("end/{key}"),
			];
			for verb in &verbs {
				// the process's own person owns no shell of another's
				for caller in [Some(&bob), None] {
					call(&router, caller, verb, "x")
						.await
						.status()
						.xpect_eq(StatusCode::NOT_FOUND);
				}
			}
			list(&router, Some(&bob)).await.xpect_empty();
			for verb in verbs.iter().map(String::as_str).chain(["open", "list"])
			{
				call(&router, Some(&Caller::Anonymous), verb, "x")
					.await
					.status()
					.xpect_eq(StatusCode::FORBIDDEN);
			}
			let mut foreign = Request::post("/shell/open")
				.with_header_raw("sec-fetch-site", "cross-site");
			foreign.extensions.insert(ada.clone());
			router
				.exchange(foreign)
				.await
				.status()
				.xpect_eq(StatusCode::FORBIDDEN);
			let held = list(&router, Some(&ada)).await;
			held.len().xpect_eq(1);
			held[0].size.xpect_eq(default());
		})
		.await;
	}

	/// With nobody named a shell is the process's own person's, and nobody's
	/// once the process serves anyone else.
	#[beet_core::test]
	async fn is_nobodys_where_others_are_served() {
		with_shell(&TestShell::attributes(), async |router| {
			let opened = open(&router, "open").await;
			let account =
				Caller::Account(Did::parse("did:web:ada.example").unwrap());
			call(&router, Some(&account), "open", "")
				.await
				.status()
				.xpect_eq(StatusCode::FORBIDDEN);
			router
				.world()
				.with(|world: &mut World| test_server::start(world, "http"))
				.await;
			// refused from the moment the server runs, its own shell too
			poll_ext::poll_async(async || {
				let answer = call(&router, None, "list", "").await;
				match answer.status() == StatusCode::FORBIDDEN {
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				}
				.xok()
			})
			.await
			.unwrap();
			for verb in ["open".into(), format!("write/{}", opened.key)] {
				call(&router, None, &verb, "x")
					.await
					.status()
					.xpect_eq(StatusCode::FORBIDDEN);
			}
		})
		.await;
	}

	/// `open` sends a caller to the page showing what it opened, where the
	/// shell is typed into and sized by the page's box, runs on with the page
	/// left, and is found again as it is then.
	#[cfg(all(feature = "testing", feature = "tui", feature = "window"))]
	async fn is_shown_on_a_page<Surface: PaintedSurface>(size: UVec2) {
		let bash = TestShell::attributes();
		let store = test_package::store(&[
			(
				"main.bsx",
				&format!(
					r#"<Router>
	<Route path="shell"><Shell held="runtime" {bash} page="/terminal"/></Route>
	<Route path="terminal/:key" {{ScenePage{{document:"Terminal.bsx"}}}}/>
	<Route path="/" {{ScenePage{{document:"Home.bsx"}}}}/>
</Router>"#
				),
			),
			("Home.bsx", r#"<a href="/shell/open">Open a shell</a>"#),
			(
				"Terminal.bsx",
				r#"<Instance document="TerminalOf.bsx" {RequestProps}/>"#,
			),
			(
				"TerminalOf.bsx",
				r#"<StringField name="key"/>
<PtyView aria-label="a shell" bx:token:height=ViewportHeight(100) {View{subject:$prop:key}}>No such shell</PtyView>"#,
			),
		])
		.await;
		let mut host =
			EntryHost::<Surface>::boot(store, "main.bsx", size).await;
		host.wait_for("Open a shell").await;
		host.click_text("Open a shell").await;
		host.wait_for_location("/terminal/").await;
		let page = host.location().await;

		host.wait_for("bash").await;
		host.click_text("bash").await;
		host.settle_tasks().await;
		// a job that goes on once told to, which is with nothing showing it
		let told = TempDir::new().unwrap();
		let told = told.path().join("told");
		host.type_text(&format!(
			"PS1=; clear; echo is $(stty size); mkfifo {told}; \
			 (read line < {told}; echo $line la''ter) &"
		))
		.await;
		host.press(Key::Enter).await;
		host.wait_for("is 12 60").await;
		host.goto("/").await;
		host.wait_for("Open a shell").await;
		ChildProcess::new("sh")
			.with_args(["-c", &format!("echo much > {told}")])
			.run_async()
			.await
			.unwrap();
		host.goto(&page).await;
		host.wait_for("much later").await;
		host.goto("/terminal/3kzzzzzzzzz22").await;
		host.wait_for("No such shell").await;
	}

	#[cfg(all(feature = "testing", feature = "tui", feature = "window"))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn is_shown_on_a_page_of_cells() {
		is_shown_on_a_page::<TerminalSurface>(UVec2::new(60, 12)).await;
	}

	#[cfg(all(feature = "testing", feature = "tui", feature = "window"))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn is_shown_on_a_page_of_pixels() {
		is_shown_on_a_page::<PixelSurface>(UVec2::new(600, 240)).await;
	}

	#[beet_core::test]
	fn refuses_a_log_of_too_little() {
		super::ShellDecl::log_bytes(PtyLog::MIN_BOUND).unwrap();
		super::ShellDecl::log_bytes(1024)
			.unwrap_err()
			.to_string()
			.xpect_contains("at least 65536 bytes");
	}
}
