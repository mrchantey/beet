//! The multi-tenant SSH-TUI server: serves an independent, navigable terminal to
//! every SSH connection, all browsing the same router.
//!
//! The remote, multi-tenant sibling of the single-surface [`TuiServer`]. Where
//! `TuiServer` drives one local stdio terminal, this accepts many SSH connections
//! and gives each its own surface (a [`ChannelTerminal`] + [`PageHost::bundle`] buffer +
//! an in-world [`Navigator`]), so sessions render, scroll, focus and navigate
//! independently in one process, alongside the [`HttpServer`].

use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;
use bevy::ecs::schedule::common_conditions;
use bevy::math::UVec2;

/// A multi-tenant SSH-TUI server adding a facet to its entity's [`RunningSet`]
/// with its router as a child: the facet whose `--server` selects `"ssh"` boots
/// an [`SshServer`] on this entity and serves every connection its own navigable
/// terminal browsing that router.
///
/// A long-running server: it never resolves the parked call, so the entity's
/// [`Running<Response>`](beet_action::prelude::Running) parks the process up.
/// Reads `--ssh-port` / `--host` from the boot request (defaulting from
/// `BEET_SSH_PORT` / `BEET_HOST`) and the opening `--path` (default home `/`).
/// A client opens elsewhere by naming the path as its command, ie
/// `ssh -t <host> /docs/design/counter`; one without a pty is told on stderr
/// to add `-t`.
/// Presents the key an [`SshHostKeyRef`] beside it declares, failing the run
/// when that key cannot be read (see [`SshHostKey`] for the default without
/// one). Anyone may log in unless an [`SshAuthorizedKeys`] beside it names the
/// keys that may. What each person connected saves is theirs alone and goes as
/// they disconnect ([`ConnectedUser`]), unless an [`SshSignIn`] beside it lets
/// them sign in. Add [`SshTuiPlugin`] once for the per-connection behavior. Coexists with an
/// [`HttpServer`] on the same root, so one process answers http and ssh at once.
#[derive(Component, Reflect)]
#[reflect(Default, Component)]
#[component(on_add = hook_ext::component_hook(SshTuiServer::add_facet))]
pub struct SshTuiServer {
	/// Whether a bare `beet` (no `--server`) boots this server. `true` by default,
	/// so an entry declaring a single [`SshTuiServer`] needs no flag; clear it on a
	/// server that should boot only when `--server=ssh` names it explicitly.
	pub default_boot: bool,
	/// How long a connection has to request a pty before it is closed, `10s` by
	/// default and `None` to allow connections that never ask for a terminal.
	///
	/// Every session here *is* a terminal (the surface is built from the pty's
	/// size), so a connection that never requests one can only be a scanner, of
	/// which a public port 22 attracts a steady stream. Authored as a duration
	/// string, eg `<SshTuiServer pty_timeout="30s"/>`.
	pub pty_timeout: Option<Duration>,
}

impl Default for SshTuiServer {
	fn default() -> Self {
		Self {
			default_boot: true,
			pty_timeout: Some(Duration::from_secs(10)),
		}
	}
}

impl SshTuiServer {
	/// This server's [`RunningSet`] facet: boot the listener, then hold the run
	/// open until the shutdown signal. The [`SshServer`] it inserts owns its own
	/// teardown, so there is nothing left to undo.
	fn add_facet(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		// selection and the pty policy are read once here, when the server is
		// declared, so the facet decides without a world access.
		let default_boot = self.default_boot;
		let pty_timeout = self.pty_timeout;
		move |entity: &mut EntityCommands| {
			PageServers::declare(entity, "ssh");
			RunningSet::<Request, Response>::add(
				entity,
				"ssh",
				move |request: &Request| {
					BootParams::selects(request, "ssh", default_boot)
				},
				move |entity, request, shutdown| {
					// the future owns what it needs, so nothing borrows the input
					// past this call; a start request is argv-shaped and carries no
					// body, so cloning the parts is the whole copy.
					let parts = request.request_parts().clone();
					Box::pin(serve_ssh_tui(
						entity,
						parts,
						pty_timeout,
						shutdown,
					))
				},
			);
		}
	}
}

/// Build an [`SshServer`] from the start request and insert it on this entity
/// (its `on_add` starts the listener), recording the opening route alongside,
/// then hold the run open until the shutdown signal.
async fn serve_ssh_tui(
	entity: AsyncEntity,
	parts: RequestParts,
	pty_timeout: Option<Duration>,
	shutdown: OnceValueRx<()>,
) -> Result {
	// the bind config from the request, over the env-fed `SshServer::default`.
	let params = ServerParams::from_parts(&parts)?;
	let mut server = SshServer::default();
	if let Some(port) = params.ssh_port {
		server.port = Some(port);
	}
	if let Some(host) = params.host_octets()? {
		server.host = host;
	}
	// a session here is a terminal, so a connection that never asks for one
	// is dropped rather than held to the transport's idle timeout.
	server.pty_timeout = pty_timeout;
	// the key a `SshHostKeyRef` declares, read here rather than by the
	// listener so a key that cannot be read fails this facet and with it the
	// whole run: a deployed box exits and its unit restarts loudly, rather
	// than serving http beside a dead ssh listener.
	server.host_key = SshHostKey::resolve(&entity).await?;
	// likewise the keys that may log in, so a file that cannot be read never
	// leaves the server open
	server.authorized_keys = SshAuthorizedKeys::resolve(&entity).await?;
	// and what it keeps of the people it signs in, so one whose package asks
	// them for nothing fails as it starts
	#[cfg(all(
		feature = "atproto",
		feature = "native",
		feature = "vault",
		not(target_arch = "wasm32")
	))]
	{
		server.ask_key = SshSignIn::open(&entity).await?;
	}
	// the opening route each session navigates to, recorded on the server (the
	// shared mechanism the local TUI server also reads), resolved against this
	// server's own url space.
	let opening = OpeningRoute::resolve(&entity, &parts).await?;
	entity.insert((server, opening)).await?;
	shutdown.wait().await;
	Ok(())
}

/// Per-connection behavior for the [`SshTuiServer`], added once by the runtime: spins
/// up a surface per connection, drains each surface's frame to its client, and
/// closes a session on ctrl+c.
///
/// The server component boots the listener; this plugin provides
/// the connection lifecycle, mirroring how [`TuiServer`] pairs with the live
/// plugins ([`CharcellTuiPlugin`], [`NavigatorPlugin`], [`PageHostPlugin`]), which
/// an SSH-TUI runtime must also add.
#[derive(Default)]
pub struct SshTuiPlugin;

impl Plugin for SshTuiPlugin {
	fn build(&self, app: &mut App) {
		// every connection gets a page-bound surface, so the page lifecycle is not
		// optional here: without it a closed session leaves its page behind. The
		// transport plugin is likewise not optional: it enforces the pty timeout
		// this server sets on every connection.
		app.install_types::<(
			PageHostPlugin,
			SshServerPlugin,
			TerminalInterruptPlugin,
		)>()
			.register_type::<SshTuiServer>()
			.add_observer(on_ssh_recv)
			.add_observer(caller_signed_in)
			// drain each surface's painted frame to its client after the render
			// pipeline (PostParseTree, which RealtimeParsePlugin runs after Update).
			.add_systems(PostUpdate, ssh_write)
			.add_observer(close_session_on_interrupt)
			.add_observer(restore_session_on_despawn)
			// on a graceful shutdown restore every client terminal before the
			// process exits, the multi-tenant counterpart of `restore_terminals`.
			.add_systems(
				PostUpdate,
				restore_sessions_on_exit
					.after(ssh_write)
					.run_if(common_conditions::on_message::<AppExit>),
			);
	}
}

/// Observer: drive each SSH connection's surface lifecycle from its [`SshRecv`]
/// stream. Scoped to connections of an [`SshTuiServer`] router, so a plain
/// [`SshServer`] elsewhere is untouched.
fn on_ssh_recv(
	ev: On<SshRecv>,
	peers: Query<(&ChildOf, &SshPeerInfo)>,
	tui_servers: Query<&OpeningRoute, With<SshTuiServer>>,
	routes: RouteQuery,
	geoips: AncestorQuery<&GeoIp>,
	mut terminals: Query<&mut ChannelTerminal>,
	mut buffers: Query<&mut DoubleBuffer>,
	mut commands: Commands,
) -> Result {
	let connection = ev.target();
	// only handle connections (carry SshPeerInfo) whose host is an SshTuiServer.
	let Ok((child_of, peer)) = peers.get(connection) else {
		return Ok(());
	};
	let host = child_of.parent();
	let Ok(opening) = tui_servers.get(host) else {
		return Ok(());
	};
	// the navigator resolves routes against a `RouteTree`, which lives on the
	// url space's own `Router` rather than on the server that hosts it, so
	// address the router itself (the same hop `exchange_child` makes); a
	// route-less host is its own address.
	let router = routes
		.resolve_tree(host)
		.map(|(router, _)| router)
		.unwrap_or(host);
	// no proxy fronts ssh, so a session's country is its peer's lookup in the
	// `<GeoIpDb/>` on the router's ancestry, resolved once when it starts.
	let session_country = || {
		ClientOrigin::from_ip(peer.peer_addr.map(|addr| addr.ip()))
			.country(|| geoips.get(router).ok())
	};
	match ev.event().inner() {
		// a session is a pty then a shell or exec request: the pty sizes the
		// surface, the request that follows opens its first page.
		SshEvent::Connect => {}
		SshEvent::RequestPty(pty) => {
			// diagnostic: everything the pty request carries about the client
			// terminal, plus the resulting graphics detection. The `terminal` name
			// and pixel window size are the only signals a kitty/ghostty client can
			// forward over SSH, so dump them to tune `KittyGraphicsSupport`.
			let graphics = KittyGraphicsSupport::from_pty(
				&pty.terminal,
				pty.window.pixels,
			);
			info!(
				"ssh pty request: terminal={:?} cells={:?} pixels={:?} \
				 terminal_modes={:?} → kitty_graphics={}",
				pty.terminal,
				pty.window.cells,
				pty.window.pixels,
				pty.terminal_modes,
				graphics.enabled
			);
			// some clients (or a pty with no controlling terminal) report a
			// 0-sized window; fall back to a usable default that a later
			// window-change resizes, so the surface always renders.
			let size = if pty.window.cells.x == 0 || pty.window.cells.y == 0 {
				UVec2::new(80, 24)
			} else {
				pty.window.cells
			};
			// the surface: a channel terminal + the page-host buffer, co-located
			// on the connection entity. Its navigator waits for the shell or
			// exec request that follows, which names the page to open at.
			let (channel, terminal) =
				ChannelTerminal::new(TerminalConfig::default());
			// try_insert, not insert: the accept loop owns this entity's lifetime
			// and a client that vanishes between its pty request and this flush
			// (a port scanner, a ctrl-c) would otherwise raise on a surface
			// nobody is left to see.
			commands.entity(connection).try_insert((
				channel,
				terminal,
				PageHost::bundle(DoubleBuffer::new(size)),
				// graphics support is the *client's* capability: detect it from the
				// pty's forwarded terminal name, not the server's own env, so a kitty
				// client renders rasters while a plain terminal keeps the alt marker.
				graphics,
			));
		}
		// a shell is an exec naming no page
		SshEvent::RequestShell => {
			let country = session_country();
			start_session(
				&mut commands,
				connection,
				router,
				opening,
				"",
				country,
			);
		}
		SshEvent::RequestExec(command) => {
			let country = session_country();
			start_session(
				&mut commands,
				connection,
				router,
				opening,
				command,
				country,
			);
		}
		SshEvent::Data(bytes) => {
			if let Ok(mut terminal) = terminals.get_mut(connection) {
				terminal.send_input(bytes)?;
			}
		}
		SshEvent::Resize(size) => {
			// ignore a 0-sized resize (eg a detaching client) so the surface keeps
			// its last usable size rather than blanking.
			if size.cells.x > 0 && size.cells.y > 0 {
				if let Ok(mut buffer) = buffers.get_mut(connection) {
					buffer.resize(size.cells);
				}
			}
		}
		// a close needs no handling here: the accept loop despawns the connection
		// once observers have seen it, and the whole surface (terminal, buffer,
		// navigator and its page) is co-located on that entity.
		_ => {}
	}
	Ok(())
}

/// Observer: whoever is at a [`ConnectedUser`]'s surface is the account they
/// signed in as ([`SurfaceCaller`]), and nobody again once they sign out, so
/// what is the package's own is never theirs.
fn caller_signed_in(
	ev: On<UserAccountChanged>,
	users: Query<&UserAccount, With<ConnectedUser>>,
	mut commands: Commands,
) {
	let Ok(account) = users.get(ev.entity) else {
		return;
	};
	let caller = match account.did.clone() {
		Some(did) => Caller::Account(did),
		None => Caller::Anonymous,
	};
	commands.entity(ev.entity).try_insert(SurfaceCaller(caller));
}

/// Start a session once its client asks for one: a shell (`ssh -t <host>`)
/// opens at the server's opening route, an exec at the path it names
/// (`ssh -t <host> /docs/design/counter`), so an unlisted page is reachable by
/// its url here as on the web. Whoever typed it, the peer or the operator
/// starting the server, a param it misspells is refused as any command line's
/// is ([`TypedAddress`]).
///
/// A session without a pty (`ssh -T <host>`, or a path without `-t`) has no
/// terminal to draw into, so it is told on stderr to ask for one and exits 1,
/// rather than building a page nothing shows and holding the client silent
/// until the pty timeout. Decided in a queued command, behind the pty's own
/// insert: a trigger does not flush, so the surface may not have landed when
/// the request arrives. `country` is the peer's, stamped on every page view.
///
/// The surface is one person's among many ([`ConnectedUser`]), known by the
/// key it proved where the server signs people in ([`SshSignIn`]). It wears
/// what its user set of each theme, read before the first page, beneath the
/// path's `color-scheme` and `theme.<key>` params ([`SessionTheme`],
/// `ssh -t <host> '/?theme.primary=%23ff0000'`), so one session's colors are
/// no other's. A malformed key is
/// told on stderr and exits 2, as a refused request.
fn start_session(
	commands: &mut Commands,
	connection: Entity,
	router: Entity,
	opening: &OpeningRoute,
	command: &str,
	country: Option<SmolStr>,
) {
	let path = command.trim().to_owned();
	let url = match path.as_str() {
		"" => opening.0.clone(),
		path => OpeningRoute::new(path).0,
	};
	commands.entity(connection).queue_silenced(
		move |mut entity: EntityWorldMut| {
			if !entity.contains::<ChannelTerminal>() {
				let usage = format!("ssh -t <host> {path}");
				let hint = format!(
					"a terminal is required, add -t: {}\n",
					usage.trim_end()
				);
				close_with(&mut entity, hint, 1, "no pty");
				return;
			}
			let pinned = entity.world_scope(|world| {
				SessionTheme::seed(
					url.params(),
					world.resource::<AppTypeRegistry>(),
				)
			});
			let pinned = match pinned {
				Ok(pinned) => pinned,
				Err(err) => {
					close_with(
						&mut entity,
						format!("{err}\n"),
						2,
						"bad request",
					);
					return;
				}
			};
			let navigator =
				Navigator::in_world(router, SessionTheme::strip(url))
					.with_country(country)
					.with_typed_home(true)
					.with_arrived_by(ArrivedBy::Server);
			entity
				.insert((ConnectedUser, SessionTheme::surface(pinned)))
				.run_async_local(async move |entity: AsyncEntity| -> Result {
					#[cfg(all(
						feature = "atproto",
						feature = "native",
						feature = "vault",
						not(target_arch = "wasm32")
					))]
					SshSignIn::connect(&entity).await?;
					let opened = UserTheme::read(&entity).await;
					let id = entity.id();
					// a client gone while its layers were read leaves
					// nothing to open, and no error
					entity
						.world()
						.with(move |world: &mut World| {
							let Ok(mut entity) = world.get_entity_mut(id)
							else {
								return OK;
							};
							opened?;
							entity.insert(navigator);
							OK
						})
						.await
				});
		},
	);
}

/// Tell the client `message` on stderr and close its session with `code`,
/// discarding any terminal setup its pty request queued, so a refused session
/// leaves the client's screen as it was.
fn close_with(
	entity: &mut EntityWorldMut,
	message: String,
	code: u32,
	reason: &'static str,
) {
	if let Some(mut terminal) = entity.get_mut::<ChannelTerminal>() {
		terminal.drain_write();
	}
	entity
		.trigger_target(SshSend(SshEvent::stderr(message)))
		.trigger_target(SshSend(SshEvent::Close(Some(SshCloseFrame {
			code,
			reason: SmolStr::new_static(reason),
		}))));
}

/// System: drain each connection surface's painted frame and send it to the
/// client, after the render pipeline has written it to the channel.
fn ssh_write(
	mut commands: Commands,
	mut query: Query<(Entity, &mut ChannelTerminal)>,
) {
	for (entity, mut terminal) in query.iter_mut() {
		let output = terminal.drain_write();
		if !output.is_empty() {
			// this pass fans out over every live surface, and a session's recv
			// loop can despawn its connection between the query and the flush, so
			// the send is silenced: one client going is not the others' error.
			commands
				.entity(entity)
				.try_trigger_target(SshSend(SshEvent::bytes(output)));
		}
	}
}

/// Observer: ctrl+c closes only the session it was pressed in, never the
/// process. It restores the client terminal (the leave sequences) *before*
/// sending [`SshEvent::Close`], which the russh send loop forwards in that order,
/// so the client is not left in raw mouse-tracking mode; the client then goes
/// away and the accept loop despawns its surface.
fn close_session_on_interrupt(
	ev: On<TerminalInterrupt>,
	connections: Query<(), With<SshPeerInfo>>,
	mut surfaces: Query<&mut Terminal>,
	mut channels: Query<&mut ChannelTerminal>,
	mut commands: Commands,
) -> Result {
	if !connections.contains(ev.surface) {
		return OK;
	}
	restore_session(ev.surface, &mut surfaces, &mut channels, &mut commands)?;
	commands
		.entity(ev.surface)
		.try_trigger_target(SshSend(SshEvent::Close(None)));
	OK
}

/// System: on a graceful [`AppExit`] (server shutdown), restore and close every
/// SSH session, so a clean exit does not leave clients stuck in the alternate
/// screen / raw mouse-tracking mode. Best-effort: a hard kill (`SIGKILL`, or a
/// `SIGINT` that bypasses [`AppExit`]) gives the process no chance to send the
/// leave sequences, so the client must reset itself.
fn restore_sessions_on_exit(
	connections: Query<Entity, With<SshPeerInfo>>,
	mut surfaces: Query<&mut Terminal>,
	mut channels: Query<&mut ChannelTerminal>,
	mut commands: Commands,
) -> Result {
	for connection in connections.iter() {
		restore_session(
			connection,
			&mut surfaces,
			&mut channels,
			&mut commands,
		)?;
		commands
			.entity(connection)
			.try_trigger_target(SshSend(SshEvent::Close(None)));
	}
	Ok(())
}

/// Observer: restore the client terminal of a session despawned while its
/// client is still there, ie with a server whose package was edited under
/// `--watch`, where nothing after the despawn could.
fn restore_session_on_despawn(
	ev: On<Despawn<ChannelTerminal>>,
	outboxes: Query<&SshOutbox>,
	mut surfaces: Query<&mut Terminal>,
	mut channels: Query<&mut ChannelTerminal>,
) -> Result {
	if let Ok(outbox) = outboxes.get(ev.entity)
		&& let Some(output) =
			restore_sequences(ev.entity, &mut surfaces, &mut channels)?
	{
		outbox.send(output);
	}
	OK
}

/// Send a connection's terminal-restore sequences to its SSH client as a
/// [`SshSend`] data event; the caller closes the channel afterwards.
fn restore_session(
	connection: Entity,
	surfaces: &mut Query<&mut Terminal>,
	channels: &mut Query<&mut ChannelTerminal>,
	commands: &mut Commands,
) -> Result {
	if let Some(output) = restore_sequences(connection, surfaces, channels)? {
		commands
			.entity(connection)
			.try_trigger_target(SshSend(output));
	}
	OK
}

/// What puts a connection's client terminal back: exit the alternate screen,
/// disable mouse tracking, and show the cursor (the inverse of the setup
/// `ChannelTerminal::new` wrote). Raw mode is the client's to restore (its
/// `TerminalConfig` has `raw_mode: false`), so this is only the in-band escapes.
///
/// Writes the leave sequences into the surface and drains them, `None` for a
/// connection without a built surface (eg before its pty).
fn restore_sequences(
	connection: Entity,
	surfaces: &mut Query<&mut Terminal>,
	channels: &mut Query<&mut ChannelTerminal>,
) -> Result<Option<SshEvent>> {
	let Ok(mut surface) = surfaces.get_mut(connection) else {
		return Ok(None);
	};
	surface.restore_config()?;
	surface.flush()?;
	channels
		.get_mut(connection)
		.ok()
		.map(|mut channel| channel.drain_write())
		.filter(|output| !output.is_empty())
		.map(SshEvent::bytes)
		.xok()
}

#[cfg(test)]
pub(super) mod test {
	use super::*;
	use bevy::input::ButtonState;
	use bevy::input::keyboard::KeyCode;
	use bevy::input::keyboard::KeyboardInput;
	use bevy::math::UVec2;

	/// The live-navigation stack plus the SSH-TUI per-connection plugin, minus the
	/// real socket: connections are simulated by triggering [`SshRecv`] on a child
	/// of an [`SshTuiServer`], exactly as the russh accept loop would.
	fn ssh_tui_app() -> App {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			RouterPlugin,
			RealtimeParsePlugin,
			PageHostPlugin,
			NavigatorPlugin,
			SshTuiPlugin,
		));
		app
	}

	/// An [`SshTuiServer`] root with its opening home, the router serving two
	/// routes as its dispatch child. Returns the server entity, the parent of
	/// simulated connections.
	fn spawn_server(app: &mut App) -> Entity {
		app.world_mut()
			.spawn((
				SshTuiServer::default(),
				OpeningRoute(Url::coerce("alpha")),
				children![(Router, children![
					render_action::fixed_func_route("alpha", || {
						rsx! { <p>"Alpha page"</p> }
					}),
					render_action::fixed_func_route("beta", || {
						rsx! { <p>"Beta page"</p> }
					}),
				])],
			))
			.flush()
	}

	/// A session acts as the account signed in on it, and as nobody once it is
	/// signed out, another session as nobody throughout.
	#[beet_core::test]
	fn a_session_acts_as_its_account() {
		let mut app = ssh_tui_app();
		let world = app.world_mut();
		let [ada, signed_out] =
			[(); 2].map(|_| world.spawn(ConnectedUser).id());
		let did = Did::parse("did:plc:begunbegunbegunbegunbegu").unwrap();
		let caller = |world: &World, surface: Entity| {
			world
				.get::<SurfaceCaller>(surface)
				.map(|caller| caller.0.clone())
				.unwrap_or_default()
		};
		UserAccount {
			did: Some(did.clone()),
			..default()
		}
		.land(&mut world.entity_mut(ada));
		world.flush();
		caller(world, ada).xpect_eq(Caller::Account(did));
		caller(world, signed_out).xpect_eq(Caller::Anonymous);
		UserAccount::default().land(&mut world.entity_mut(ada));
		world.flush();
		caller(world, ada).xpect_eq(Caller::Anonymous);
	}

	/// Spawn a simulated SSH connection (a child of `server` with [`SshPeerInfo`])
	/// and open a shell on a plain `xterm` pty of `size`, as the russh accept loop
	/// would.
	fn open_connection(app: &mut App, server: Entity, size: UVec2) -> Entity {
		open_connection_with(app, server, size, "xterm")
	}

	/// [`open_connection`] with a chosen pty terminal name, so a test can drive the
	/// per-session client-capability detection (eg graphics support).
	fn open_connection_with(
		app: &mut App,
		server: Entity,
		size: UVec2,
		terminal: &str,
	) -> Entity {
		open_session(app, server, size, terminal, SshEvent::RequestShell)
	}

	/// Spawn a simulated SSH connection, then [`request_session`] on it.
	fn open_session(
		app: &mut App,
		server: Entity,
		size: UVec2,
		terminal: &str,
		start: SshEvent,
	) -> Entity {
		let connection = app
			.world_mut()
			.spawn((SshPeerInfo::default(), ChildOf(server)))
			.id();
		request_session(app, connection, size, terminal, start);
		connection
	}

	/// Request a pty of `size` on `terminal` followed by `start` (a shell or
	/// exec request) on `connection`, in the order a real client sends them.
	fn request_session(
		app: &mut App,
		connection: Entity,
		size: UVec2,
		terminal: &str,
		start: SshEvent,
	) {
		let pty = SshEvent::RequestPty(RequestPty {
			terminal: terminal.into(),
			window: SshWindowSize {
				cells: size,
				pixels: UVec2::ZERO,
			},
			terminal_modes: Vec::new(),
		});
		for ev in [pty, start] {
			app.world_mut()
				.entity_mut(connection)
				.trigger_target(SshRecv(ev));
		}
		app.update();
	}

	/// Record, in order, every event the session on `connection` sends its client.
	fn record_sent(
		app: &mut App,
		connection: Entity,
	) -> std::sync::Arc<std::sync::Mutex<Vec<SshEvent>>> {
		let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
		let recorder = sent.clone();
		app.world_mut().entity_mut(connection).observe_any(
			move |ev: On<SshSend>| {
				recorder.lock().unwrap().push(ev.event().inner().clone());
			},
		);
		sent
	}

	/// The frame painted into a connection surface's buffer, as plain text.
	///
	/// Reads the front buffer: a Terminal-backed surface paints into the back
	/// buffer then swaps, so after a step the rendered frame is the front one.
	/// `connection`'s frame as plain text, a heading's fullwidth glyphs
	/// folded back to ascii.
	fn frame(app: &mut App, connection: Entity) -> String {
		app.update();
		app.world()
			.get::<DoubleBuffer>(connection)
			.map(|buffer| {
				FontScale::from_fullwidth(&buffer.front_buffer().render_plain())
			})
			.unwrap_or_default()
	}

	/// Drive `app` for `frames`, yielding to the host between each.
	///
	/// The boot call a caller makes never resolves (a long-running server parks
	/// it), so a boot test drives the `App` instead of awaiting. It yields for the
	/// same reason [`drive_until`] does: a bridged request deferred by the tick
	/// depth cap only runs on a later frame.
	async fn drive_frames(app: &mut App, frames: usize) {
		for _ in 0..frames {
			app.update();
			time_ext::sleep_millis(0).await;
		}
	}

	/// Drive the `App` until `connection`'s frame contains `needle`.
	///
	/// Yields to the host between frames rather than spinning: a bridged
	/// request skipped by `tick_bridge_executor`'s depth cap (which a loaded
	/// suite reaches routinely) is requeued for a *later* frame, so a tight
	/// synchronous loop would re-poll at the same depth forever and never see
	/// the page land.
	async fn drive_until(
		app: &mut App,
		connection: Entity,
		needle: &str,
	) -> String {
		let mut last = String::new();
		for _ in 0..200 {
			last = frame(app, connection);
			if last.contains(needle) {
				return last;
			}
			time_ext::sleep_millis(0).await;
		}
		panic!("ssh surface frame never contained '{needle}', last:\n{last}");
	}

	/// Close a session exactly as the accept loop does when a client disconnects:
	/// fire [`SshEvent::Close`] for observers, then despawn the connection entity
	/// it spawned.
	fn close_connection(app: &mut App, connection: Entity) {
		app.world_mut()
			.entity_mut(connection)
			.trigger_target(SshRecv(SshEvent::Close(None)));
		app.world_mut().entity_mut(connection).despawn();
		app.update();
	}

	/// The page currently bound to a connection's surface.
	fn bound_page(app: &App, connection: Entity) -> Entity {
		app.world()
			.entity(connection)
			.get::<SurfaceRefs>()
			.expect("connection has no bound page")
			.page()
	}

	/// Open a session, wait for `needle` to paint, then close it.
	async fn open_and_close(app: &mut App, server: Entity, needle: &str) {
		let connection = open_connection(app, server, UVec2::new(40, 8));
		drive_until(app, connection, needle).await;
		close_connection(app, connection);
	}

	/// Cycle sessions against `server`, asserting the world does not grow. The
	/// first cycle is the warmup that spawns any one-off entities; the rest must
	/// leave the count exactly where they found it.
	async fn expect_no_growth(app: &mut App, server: Entity, needle: &str) {
		open_and_close(app, server, needle).await;
		let baseline = app.world().iter_entities().count();
		for _ in 0..3 {
			open_and_close(app, server, needle).await;
		}
		app.world().iter_entities().count().xpect_eq(baseline);
	}

	/// The boot hands the transport its policy: a session here is a terminal, so
	/// the [`SshServer`] it installs carries the pty timeout that reaps the
	/// connections which never ask for one.
	#[beet_core::test]
	async fn boot_installs_the_pty_timeout() {
		let mut app = ssh_tui_app();
		let server = app.world_mut().spawn(SshTuiServer::default()).flush();
		app.world_mut().entity_mut(server).run_async_local(
			|entity| async move {
				// an os-assigned port, so a concurrent run never collides
				entity
					.call::<Request, Response>(Request::from_cli_str(
						"--server=ssh --ssh-port=0",
					))
					.await?;
				Ok(())
			},
		);
		drive_frames(&mut app, 20).await;

		app.world()
			.entity(server)
			.get::<SshServer>()
			.expect("boot did not install an SshServer")
			.pty_timeout
			.xpect_eq(Some(Duration::from_secs(10)));
	}

	/// Regression: a server mounted under a command route opens at the url space
	/// its own router serves, not at the command path that addressed it.
	///
	/// This is the deployed shape (`app --package=.. --server=ssh serve`, and `beet
	/// --entry=site serve --server=ssh` locally): the site hangs off a `serve` route, so
	/// every session used to open on a "no route matched /serve" error page.
	#[beet_core::test]
	async fn boot_opens_at_the_mounted_url_space() {
		let mut app = ssh_tui_app();
		let root = app
			.world_mut()
			.spawn((Router, children![(
				route::new("serve", SshTuiServer::default()),
				children![Router],
			)]))
			.flush();
		let server = app.world().entity(root).get::<Children>().unwrap()[0];
		app.world_mut().entity_mut(server).run_async_local(
			|entity| async move {
				entity
					.call::<Request, Response>(Request::from_cli_str(
						// an OS-assigned port, so this never races a sibling case
						"serve --server=ssh --ssh-port=0",
					))
					.await?;
				Ok(())
			},
		);
		drive_frames(&mut app, 20).await;

		app.world()
			.entity(server)
			.get::<OpeningRoute>()
			.expect("boot did not record an opening route")
			.0
			.path_string()
			.xpect_eq("/");
	}

	/// Regression (the deployed ssh site's memory leak): a disconnected client
	/// leaves nothing behind. A session's live page is a *root* entity bound to its
	/// surface by [`SurfaceRef`], not a child of the connection, so despawning
	/// the connection alone left the whole page tree — layout chrome and all —
	/// alive forever, one per client that ever connected.
	#[beet_core::test]
	async fn closing_a_session_despawns_its_page() {
		let mut app = ssh_tui_app();
		let server = spawn_server(&mut app);
		let connection = open_connection(&mut app, server, UVec2::new(40, 8));
		drive_until(&mut app, connection, "Alpha page").await;
		let page = bound_page(&app, connection);

		close_connection(&mut app, connection);

		app.world().get_entity(page).is_err().xpect_true();
	}

	/// Regression: connect/disconnect cycles do not grow the world. The page
	/// despawn above is the bulk of it, but the count catches anything else a
	/// session leaves behind, which is what filled the long-running server.
	#[beet_core::test]
	async fn session_cycles_do_not_grow_the_world() {
		let mut app = ssh_tui_app();
		let server = spawn_server(&mut app);
		expect_no_growth(&mut app, server, "Alpha page").await;
	}

	/// What an ssh peer browses came through a server, not this machine.
	#[beet_core::test]
	async fn a_peers_page_arrived_by_a_server() {
		let mut app = ssh_tui_app();
		let server = app
			.world_mut()
			.spawn((
				SshTuiServer::default(),
				OpeningRoute(Url::coerce("alpha")),
				children![(Router, children![render_action::async_route(
					"alpha",
					async |cx: ActionContext<Request>| {
						let arrived_by = format!("{:?}", cx.input.arrived_by());
						rsx! { <p>{arrived_by}</p> }
					}
				)])],
			))
			.flush();
		let connection = open_connection(&mut app, server, UVec2::new(40, 8));
		drive_until(&mut app, connection, "Server").await;
	}

	/// An ssh peer whose page fails is told that it can't be shown, and never
	/// why, which may name a file on the server's disk.
	#[beet_core::test]
	async fn a_peer_is_not_told_why_a_page_failed() {
		let mut app = ssh_tui_app();
		let server = app
			.world_mut()
			.spawn((
				SshTuiServer::default(),
				OpeningRoute(Url::coerce("alpha")),
				children![(Router, children![route::exchange(
					"alpha",
					Action::<Request, PageRequest>::new_async(
						async |_cx: ActionContext<Request>| -> Result<PageRequest> {
							bevybail!("`/srv/kiln/posts/1.json` is not a row")
						}
					)
				)])],
			))
			.flush();
		let connection = open_connection(&mut app, server, UVec2::new(60, 12));
		let painted = drive_until(&mut app, connection, "failed to load").await;
		painted
			.xpect_contains("something went wrong")
			.xnot()
			.xpect_contains("/srv/kiln");
	}

	/// Regression: a client that disconnects *while its opening page is still
	/// building* leaves nothing behind either. The build finishes against a surface
	/// that is already gone, so nothing ever binds it and no teardown can find it —
	/// the bind step has to reclaim it. Common in the wild: a port scanner, or
	/// anyone who ctrl-c's a slow first paint.
	///
	/// The route is gated on a channel the test holds, so the disconnect lands
	/// while the page build is genuinely parked mid-flight.
	#[beet_core::test]
	async fn closing_a_session_mid_load_leaves_nothing() {
		use beet_core::exports::async_channel;
		let (release, gate) = async_channel::unbounded::<()>();
		let mut app = ssh_tui_app();
		let server = app
			.world_mut()
			.spawn((
				SshTuiServer::default(),
				OpeningRoute(Url::coerce("alpha")),
				children![(Router, children![render_action::async_route(
					"alpha",
					move |_cx: ActionContext<Request>| {
						let gate = gate.clone();
						async move {
							gate.recv().await.ok();
							rsx! { <p>"Alpha page"</p> }
						}
					}
				)])],
			))
			.flush();

		// a warmup cycle (released immediately), so one-off entities are spawned
		release.send(()).await.unwrap();
		open_and_close(&mut app, server, "Alpha page").await;
		let baseline = app.world().iter_entities().count();

		// open a session and let its build park in the gated handler
		let connection = open_connection(&mut app, server, UVec2::new(40, 8));
		for _ in 0..10 {
			app.update();
		}
		// the client disconnects, *then* the page it asked for finishes building
		close_connection(&mut app, connection);
		release.send(()).await.unwrap();
		for _ in 0..20 {
			app.update();
		}

		app.world().iter_entities().count().xpect_eq(baseline);
	}

	/// A pty request builds the surface (channel terminal + buffer) and an in-world
	/// navigator bound to it, and the opening route paints into the buffer.
	#[beet_core::test]
	async fn pty_request_serves_the_home_page() {
		let mut app = ssh_tui_app();
		let server = spawn_server(&mut app);
		let connection = open_connection(&mut app, server, UVec2::new(40, 8));
		// the surface components landed on the connection entity
		app.world()
			.entity(connection)
			.contains::<ChannelTerminal>()
			.xpect_true();
		app.world()
			.entity(connection)
			.contains::<DoubleBuffer>()
			.xpect_true();
		// and the home route paints into its buffer
		drive_until(&mut app, connection, "Alpha page").await;
	}

	/// Regression: a client that vanishes between its pty request and the surface
	/// landing is not an error. The accept loop owns the connection entity and
	/// despawns it the moment the client's channel closes, which a port scanner
	/// (or anyone who ctrl-c's a slow first paint) does inside one frame; the
	/// deferred surface insert then applied to a despawned entity and raised
	/// through the world's error handler, ie a panic on the server's world thread,
	/// once per vanished client. Found by the stress harness at the bottom of this
	/// file, ~500 times per 2000-session run.
	#[beet_core::test]
	async fn a_session_that_vanishes_before_its_surface_is_not_an_error() {
		let mut app = ssh_tui_app();
		let server = spawn_server(&mut app);
		let connection = app
			.world_mut()
			.spawn((SshPeerInfo::default(), ChildOf(server)))
			.id();

		// the accept loop's interleaving, as the real fault's backtrace shows it:
		// an entity world scope does not flush, so the observer's surface insert
		// is still queued when the loop reclaims the connection — and a despawn
		// flushes the queue itself, *after* removing the entity.
		app.world_mut()
			.entity_mut(connection)
			.trigger_target(SshRecv(SshEvent::RequestPty(RequestPty {
				terminal: "xterm".into(),
				window: SshWindowSize {
					cells: UVec2::new(40, 8),
					pixels: UVec2::ZERO,
				},
				terminal_modes: Vec::new(),
			})));
		app.world_mut().despawn(connection);
		app.update();

		app.world().get_entity(connection).is_err().xpect_true();
	}

	/// Each session's kitty-graphics support comes from its pty's forwarded
	/// terminal name (the client's capability), not the server's own `TERM`: a
	/// kitty client enables rasters while a plain xterm keeps the `[image]: alt`
	/// marker. The image-loading regression — over SSH the server env never names
	/// kitty, so the global-resource detection disabled graphics for every session.
	#[beet_core::test]
	async fn pty_terminal_sets_per_session_graphics_support() {
		let mut app = ssh_tui_app();
		let server = spawn_server(&mut app);
		let size = UVec2::new(40, 8);
		let kitty = open_connection_with(&mut app, server, size, "xterm-kitty");
		let plain =
			open_connection_with(&mut app, server, size, "xterm-256color");
		let enabled = |app: &App, connection: Entity| {
			app.world()
				.entity(connection)
				.get::<KittyGraphicsSupport>()
				.map(|support| support.enabled)
		};
		enabled(&app, kitty).xpect_eq(Some(true));
		enabled(&app, plain).xpect_eq(Some(false));
	}

	/// A client names its opening page as the ssh command (`ssh -t <host> /beta`)
	/// and the session opens straight there: one navigation, with no home page
	/// loaded first or left behind it in history.
	#[beet_core::test]
	async fn exec_opens_at_the_named_page() {
		let mut app = ssh_tui_app();
		let server = spawn_server(&mut app);
		let start = SshEvent::RequestExec("/beta".into());
		let connection =
			open_session(&mut app, server, UVec2::new(40, 8), "xterm", start);
		drive_until(&mut app, connection, "Beta page")
			.await
			.xnot()
			.xpect_contains("Alpha page");
		app.world()
			.entity(connection)
			.get::<Navigator>()
			.unwrap()
			.can_go_back()
			.xpect_false();
	}

	/// A client asking for a session without a pty, a shell (`ssh -T <host>`) or
	/// a page (`ssh <host> /beta`, no `-t`), has nothing to draw into: it is told
	/// on stderr to add `-t` and exits 1, and no page is built for it, rather
	/// than one nothing shows while the client hangs until the pty timeout.
	#[beet_core::test]
	async fn a_session_without_a_pty_asks_for_one() {
		for (start, usage) in [
			(SshEvent::RequestShell, "ssh -t <host>\n"),
			(
				SshEvent::RequestExec("/beta".into()),
				"ssh -t <host> /beta\n",
			),
		] {
			let mut app = ssh_tui_app();
			let server = spawn_server(&mut app);
			let connection = app
				.world_mut()
				.spawn((SshPeerInfo::default(), ChildOf(server)))
				.id();
			let sent = record_sent(&mut app, connection);
			app.world_mut()
				.entity_mut(connection)
				.trigger_target(SshRecv(start));
			app.update();

			let events = sent.lock().unwrap().clone();
			let [SshEvent::Stderr(hint), SshEvent::Close(Some(frame))] =
				&events[..]
			else {
				panic!("expected a stderr hint then a close, sent {events:?}");
			};
			String::from_utf8_lossy(hint).xpect_contains(usage);
			frame.code.xpect_eq(1);
			app.world()
				.entity(connection)
				.contains::<Navigator>()
				.xpect_false();
		}
	}

	/// Two concurrent connections each get their own surface and navigate
	/// independently: one stays on home while the other moves to a second route.
	#[beet_core::test]
	async fn two_sessions_navigate_independently() {
		let mut app = ssh_tui_app();
		let server = spawn_server(&mut app);
		let first = open_connection(&mut app, server, UVec2::new(40, 8));
		let second = open_connection(&mut app, server, UVec2::new(40, 8));
		drive_until(&mut app, first, "Alpha page").await;
		drive_until(&mut app, second, "Alpha page").await;

		// navigate only the second session to beta (its navigator is co-located on
		// the connection surface)
		let url = Url::coerce("beta");
		app.world_mut()
			.entity_mut(second)
			.run_async_local(move |entity| Navigator::navigate_to(entity, url));
		drive_until(&mut app, second, "Beta page").await;

		// the first session is unchanged: still on alpha, never beta
		frame(&mut app, first)
			.xpect_contains("Alpha page")
			.xnot()
			.xpect_contains("Beta page");
	}

	/// An exec session opening `path`, its pty plain `xterm`.
	fn exec_session(app: &mut App, server: Entity, path: &str) -> Entity {
		let start = SshEvent::RequestExec(path.into());
		open_session(app, server, UVec2::new(40, 8), "xterm", start)
	}

	/// The path an ssh client names is a command line, so what it misspells is
	/// refused where the url space is strict, while a page it moves on to, ie a
	/// link holding a param nobody reads, opens.
	#[beet_core::test]
	async fn a_misspelt_command_is_refused() {
		let mut app = ssh_tui_app();
		let server = spawn_server(&mut app);
		app.world_mut()
			.entity_mut(server)
			.insert(RejectUnknownParams);
		app.world_mut().flush();
		let mut open = |path: &str| {
			let start = SshEvent::RequestExec(path.into());
			open_session(&mut app, server, UVec2::new(80, 24), "xterm", start)
		};
		let misspelt_param = open("/beta?slid=3");
		let session = open("/bta");
		drive_until(&mut app, misspelt_param, "unknown param `--slid`").await;
		drive_until(&mut app, session, "did you mean").await;
		app.world_mut()
			.entity_mut(session)
			.run_async_local(|entity| {
				Navigator::navigate_to(entity, "/beta?utm_source=feed")
			});
		drive_until(&mut app, session, "Beta page").await;
	}

	/// The `<p>` the page bound to `connection` shows.
	fn paragraph_on(app: &mut App, connection: Entity) -> Entity {
		let page = bound_page(app, connection);
		app.world_mut()
			.with_state::<(RenderTreeQuery, ElementQuery), _>(
				|(tree, elements)| {
					tree.iter_descendants_inclusive(page)
						.find(|entity| {
							elements
								.get(*entity)
								.is_ok_and(|element| element.tag() == "p")
						})
						.expect("the page shows a paragraph")
				},
			)
	}

	/// `role` as the cascade resolves it for `entity`.
	fn resolved(
		app: &mut App,
		entity: Entity,
		role: impl Into<Token>,
	) -> Color {
		let role = role.into();
		app.world_mut()
			.with_state::<RuleSetQuery, _>(|rules| {
				rules.resolve_untyped(
					entity,
					&role,
					&mut CascadeMemo::default(),
				)
			})
			.expect("the role resolves")
			.into_serde::<Color>()
			.unwrap()
	}

	/// The primary tone 40 of the theme seeded by `key`, the global one's
	/// for `None`.
	fn primary40(key: Option<Color>) -> Color {
		ThemeTones::new(&Theme {
			primary: key,
			..default()
		})
		.tone(ThemePalette::Primary, 40)
	}

	/// Two sessions on one world each render one page in the colors their
	/// requests set, a third setting none renders the scope's, and the
	/// scope's own theme is left as it was.
	#[beet_core::test]
	async fn each_session_wears_its_own_theme() {
		let mut app = ssh_tui_app();
		let server = spawn_server(&mut app);
		let red =
			exec_session(&mut app, server, "/alpha?theme.primary=%23ff0000");
		let blue =
			exec_session(&mut app, server, "/alpha?theme.primary=%230000ff");
		let plain = exec_session(&mut app, server, "/alpha");
		for connection in [red, blue, plain] {
			drive_until(&mut app, connection, "Alpha page").await;
		}
		let primary = |app: &mut App, connection: Entity| {
			let paragraph = paragraph_on(app, connection);
			resolved(app, paragraph, material::tones::Primary40)
		};
		primary(&mut app, red)
			.xpect_eq(primary40(Some(Color::srgb_u8(0xff, 0, 0))));
		primary(&mut app, blue)
			.xpect_eq(primary40(Some(Color::srgb_u8(0, 0, 0xff))));
		primary(&mut app, plain).xpect_eq(primary40(None));
		app.world()
			.global()
			.get::<Theme>()
			.unwrap()
			.primary
			.xpect_none();
		// the page the session opens reads none of the keys its layer took
		app.world()
			.entity(red)
			.get::<Navigator>()
			.unwrap()
			.current_url()
			.params()
			.contains("theme.primary")
			.xpect_false();
	}

	/// One session's scheme pins every page it opens and leaves another
	/// session's alone, which keeps the scope's.
	#[beet_core::test]
	async fn a_sessions_scheme_leaves_anothers_alone() {
		let mut app = ssh_tui_app();
		let server = app
			.world_mut()
			.spawn((
				SshTuiServer::default(),
				OpeningRoute(Url::coerce("alpha")),
				children![(Router, Layout::of::<PageShell>(), children![
					render_action::fixed_func_route("alpha", || {
						rsx! { <p>"Alpha page"</p> }
					}),
					render_action::fixed_func_route("beta", || {
						rsx! { <p>"Beta page"</p> }
					}),
				])],
			))
			.flush();
		let light = exec_session(&mut app, server, "/alpha?color-scheme=light");
		let dark = exec_session(&mut app, server, "/alpha");
		drive_until(&mut app, light, "Alpha page").await;
		drive_until(&mut app, dark, "Alpha page").await;
		// a page opened later keeps the session's scheme, its url pinning none
		let url = Url::coerce("beta");
		app.world_mut()
			.entity_mut(light)
			.run_async_local(move |entity| Navigator::navigate_to(entity, url));
		drive_until(&mut app, light, "Beta page").await;
		let primary = |app: &mut App, connection: Entity| {
			let paragraph = paragraph_on(app, connection);
			resolved(app, paragraph, material::colors::Primary)
		};
		let tones = ThemeTones::default();
		primary(&mut app, light).xpect_eq(
			tones
				.resolve(ColorScheme::Light, material::colors::Primary)
				.unwrap(),
		);
		primary(&mut app, dark).xpect_eq(
			tones
				.resolve(ColorScheme::Dark, material::colors::Primary)
				.unwrap(),
		);
		app.world()
			.global()
			.get::<Theme>()
			.unwrap()
			.scheme
			.xpect_eq(ColorScheme::Dark);
	}

	/// A scheme a session's toggle sets after its page is built shows on
	/// the page shown, and another session's stays the scope's.
	#[beet_core::test]
	async fn a_toggled_scheme_shows_on_the_page_shown() {
		let mut app = ssh_tui_app();
		let files = [
			(
				"main.bsx",
				r#"<Package name="garden" version="0.1.0"/>
<Route path="serve" {(SshTuiServer, Theme)}>
	<Router {Layout(Template("PageShell"))}>
		<Route path="alpha" {ScenePage{document:"alpha.bsx"}}/>
	</Router>
</Route>"#,
			),
			(
				"alpha.bsx",
				"<div><p>Alpha page</p><ColorSchemeToggle/></div>",
			),
		];
		test_package::load_own_files_as(app.world_mut(), &files, PackageStore)
			.await;
		let server =
			app.world_mut().query_once::<(Entity, &SshTuiServer)>()[0].0;
		app.world_mut()
			.entity_mut(server)
			.insert(OpeningRoute::new("alpha"));
		let toggled = exec_session(&mut app, server, "/alpha");
		let other = exec_session(&mut app, server, "/alpha");
		drive_until(&mut app, toggled, "Alpha page").await;
		drive_until(&mut app, other, "Alpha page").await;
		let primary = |app: &mut App, connection: Entity| {
			let paragraph = paragraph_on(app, connection);
			resolved(app, paragraph, material::colors::Primary)
		};
		let tones = ThemeTones::default();
		let light = tones
			.resolve(ColorScheme::Light, material::colors::Primary)
			.unwrap();
		let dark = tones
			.resolve(ColorScheme::Dark, material::colors::Primary)
			.unwrap();
		primary(&mut app, toggled).xpect_eq(dark);
		// auto to light, on the page already shown
		let page = bound_page(&app, toggled);
		let toggle = app
			.world_mut()
			.with_state::<(RenderTreeQuery, Query<&Element>), _>(
				|(tree, elements)| {
					tree.iter_descendants_inclusive(page)
						.find(|entity| {
							elements
								.get(*entity)
								.is_ok_and(|element| element.tag() == "button")
						})
						.expect("the page shows the toggle")
				},
			);
		app.world_mut()
			.entity_mut(toggle)
			.trigger(PointerDown::new(toggle));
		for _ in 0..200 {
			app.update();
			if primary(&mut app, toggled) == light {
				break;
			}
			time_ext::sleep_millis(0).await;
		}
		primary(&mut app, toggled).xpect_eq(light);
		primary(&mut app, other).xpect_eq(dark);
	}

	/// A malformed key in a session's request is told on stderr and closes
	/// the session as a refused request, opening no page.
	#[beet_core::test]
	async fn refuses_a_malformed_theme_key() {
		let mut app = ssh_tui_app();
		let server = spawn_server(&mut app);
		let connection = app
			.world_mut()
			.spawn((SshPeerInfo::default(), ChildOf(server)))
			.id();
		let sent = record_sent(&mut app, connection);
		request_session(
			&mut app,
			connection,
			UVec2::new(40, 8),
			"xterm",
			SshEvent::RequestExec("/alpha?theme.primary=nope".into()),
		);
		let events = sent.lock().unwrap().clone();
		let [SshEvent::Stderr(message), SshEvent::Close(Some(frame))] =
			&events[..]
		else {
			panic!("expected a stderr message then a close, sent {events:?}");
		};
		String::from_utf8_lossy(message).xpect_contains("primary");
		frame.code.xpect_eq(2);
		app.world()
			.entity(connection)
			.contains::<Navigator>()
			.xpect_false();
	}

	/// An ssh session's page views carry its peer's country, looked up in the
	/// `<GeoIpDb/>` on the router's ancestry: the view recorded on navigating
	/// away, and the one finalized when the session closes.
	#[beet_core::test]
	async fn page_views_carry_the_peer_country() {
		let mut app = ssh_tui_app();
		let server = spawn_server(&mut app);
		// the server's router, where a `<GeoIpDb/>` lands its `GeoIp`
		let router = app.world().entity(server).get::<Children>().unwrap()[0];
		let peer: std::net::SocketAddr = "203.0.113.7:50022".parse().unwrap();
		app.world_mut()
			.entity_mut(router)
			.insert(GeoIp::from_table([(peer.ip(), "NZ")]));
		let views = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
		let recorder = views.clone();
		app.world_mut().add_observer(move |ev: On<AnalyticsEvent>| {
			recorder.lock().unwrap().push(ev.event().clone());
		});

		let connection = app
			.world_mut()
			.spawn((
				SshPeerInfo {
					username: None,
					peer_addr: Some(peer),
					..default()
				},
				ChildOf(server),
			))
			.id();
		let size = UVec2::new(40, 8);
		request_session(
			&mut app,
			connection,
			size,
			"xterm",
			SshEvent::RequestShell,
		);
		drive_until(&mut app, connection, "Alpha page").await;
		let url = Url::coerce("beta");
		app.world_mut()
			.entity_mut(connection)
			.run_async_local(move |entity| Navigator::navigate_to(entity, url));
		drive_until(&mut app, connection, "Beta page").await;
		close_connection(&mut app, connection);

		let views = views.lock().unwrap().clone();
		views
			.iter()
			.map(|view| (view.path.as_str(), view.country.as_deref()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![("/alpha", Some("NZ")), ("/beta", Some("NZ"))]);
	}

	/// Regression: the real beet-site path, a [`Layout`]-wrapped [`ScenePage`]
	/// route (a `RoutesFolder` page + `Layout(Document("Layout.bsx"))`), must render
	/// once per SSH session: each session activates its own page, transcluded
	/// into its own layout, so a second session must not double it.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	async fn bsx_layout_scene_page_renders_once_per_session() {
		let mut app = ssh_tui_app();
		let store = BlobStore::temp();
		store
			.insert(
				&fwd_path!("index.html"),
				"<div><h3>Mind your step</h3></div>".to_string(),
			)
			.await
			.unwrap();
		store
			.insert(
				&fwd_path!("Layout.bsx"),
				"<html><body><main><slot/></main></body></html>",
			)
			.await
			.unwrap();
		let linked = test_package::link(app.world_mut(), &store).await;
		let server = app
			.world_mut()
			.spawn((
				SshTuiServer::default(),
				OpeningRoute(Url::coerce("")),
				children![(
					store,
					linked,
					Router,
					Layout::document(fwd_path!("Layout.bsx")),
					children![route::new(
						"",
						ScenePage::new(fwd_path!("index.html"))
					)]
				)],
			))
			.flush();
		let first = open_connection(&mut app, server, UVec2::new(40, 8));
		drive_until(&mut app, first, "Mind your step").await;
		let second = open_connection(&mut app, server, UVec2::new(40, 8));
		drive_until(&mut app, second, "Mind your step").await;

		frame(&mut app, second)
			.matches("Mind your step")
			.count()
			.xpect_eq(1);
		frame(&mut app, first)
			.matches("Mind your step")
			.count()
			.xpect_eq(1);
	}

	/// Each read of the package's tables may cross a network, so a session's
	/// theme and its first page wait on one read of its patches.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	async fn an_opening_session_reads_the_patches_once() {
		let mut app = ssh_tui_app();
		test_package::load_own_files_as(
			app.world_mut(),
			&[
				(
					"main.bsx",
					r#"<Package name="garden" version="0.1.0"/>
<InMemoryTableStore {PackageTableStore}/>
<Route path="serve" {(SshTuiServer, Theme{scheme:"dark"})}>
	<Router {Layout(Document("Layout.bsx"))}>
		<Route path="step" {ScenePage{document:"step.bsx"}}/>
	</Router>
</Route>"#,
				),
				(
					"Layout.bsx",
					"<html><body><main><slot/></main></body></html>",
				),
				("step.bsx", "<div><h3>Mind your step</h3></div>"),
			],
			PackageStore,
		)
		.await;
		let tables = FaultyTableStore::new(InMemoryTableStore::new());
		let designated = app
			.world_mut()
			.query_filtered::<Entity, With<PackageTableStore>>()
			.single(app.world())
			.unwrap();
		app.world_mut()
			.entity_mut(designated)
			.insert(TableStore::new(tables.clone()));
		let server =
			app.world_mut().query_once::<(Entity, &SshTuiServer)>()[0].0;
		app.world_mut()
			.entity_mut(server)
			.insert(OpeningRoute(Url::coerce("step")));
		// the site's own scenes read the tables put in place of theirs
		beet_scene::prelude::SceneLayers::refresh(app.world_mut());
		AsyncRunner::settle_async_tasks(app.world_mut()).await;
		for _ in 0..2 {
			let before = tables.calls(TableOp::Scan);
			// slow to answer, so whoever asks does so before it lands
			let held = tables.hold();
			let session = open_connection(&mut app, server, UVec2::new(40, 8));
			for _ in 0..20 {
				app.update();
				time_ext::sleep_millis(0).await;
			}
			drop(held);
			drive_until(&mut app, session, "Mind your step").await;
			(tables.calls(TableOp::Scan) - before).xpect_eq(1);
		}
	}

	/// REGRESSION: a server despawned with its package's entry, ie one edited
	/// under `--watch`, left its clients in the alternate screen with the mouse
	/// still tracked.
	#[beet_core::test]
	async fn a_despawned_session_restores_client_terminal() {
		let mut app = ssh_tui_app();
		let server = spawn_server(&mut app);
		let connection = open_connection(&mut app, server, UVec2::new(40, 8));
		drive_until(&mut app, connection, "Alpha page").await;
		let (outbox, sent) = SshOutbox::channel();
		app.world_mut().entity_mut(connection).insert(outbox);
		app.world_mut().entity_mut(server).despawn();
		let Ok(SshEvent::Data(bytes)) = sent.try_recv() else {
			panic!("the despawned session said nothing")
		};
		String::from_utf8_lossy(&bytes)
			.as_ref()
			.xpect_contains("\x1b[?1003l")
			.xpect_contains("\x1b[?25h");
	}

	/// Regression: on ctrl+c the session restores the client terminal (disable mouse
	/// tracking, show the cursor, leave the alternate screen) *before* it closes, so
	/// the client is not left spewing escape sequences on mouse movement. The local
	/// `TuiServer` restores via `restore_terminals` on `AppExit`; the SSH path emits
	/// the same leave sequences in-band over the channel ahead of the close.
	#[beet_core::test]
	async fn ctrl_c_restores_client_terminal_before_close() {
		let mut app = ssh_tui_app();
		let server = spawn_server(&mut app);
		let connection = open_connection(&mut app, server, UVec2::new(40, 8));
		drive_until(&mut app, connection, "Alpha page").await;

		let sent = record_sent(&mut app, connection);

		// ctrl+c from this connection's window (ctrl and c pressed together).
		for key_code in [KeyCode::ControlLeft, KeyCode::KeyC] {
			app.world_mut().write_message(KeyboardInput {
				key_code,
				logical_key: bevy::input::keyboard::Key::Character("c".into()),
				state: ButtonState::Pressed,
				text: None,
				repeat: false,
				window: connection,
			});
		}
		app.update();

		let events = sent.lock().unwrap().clone();
		// a data event carrying the leave sequences (disable any-motion mouse + show
		// cursor) was sent ...
		let restore = events
			.iter()
			.position(|ev| match ev {
				SshEvent::Data(bytes) => {
					let text = String::from_utf8_lossy(bytes);
					text.contains("\x1b[?1003l") && text.contains("\x1b[?25h")
				}
				_ => false,
			})
			.expect("ctrl+c did not emit the terminal restore sequences");
		// ... and it preceded the channel close.
		let close = events
			.iter()
			.position(|ev| matches!(ev, SshEvent::Close(_)))
			.expect("ctrl+c did not close the session");
		(restore < close).xpect_true();
	}

	// ================================================================
	// Multi-tenant INPUT regression coverage.
	//
	// The plain `ssh_tui_app` above omits `CharcellTuiPlugin`, so it has no
	// input pipeline (no `pointer_input`, disclosure observers, or
	// `sync_sidebar_breakpoint`) and its multi-session tests drive navigation
	// directly. The harness below adds the full live-TUI stack the real `beet
	// --entry=site serve --server=ssh` runs and drives real SGR mouse bytes
	// across two concurrent sessions, so cross-session state leaks are actually
	// exercised.
	// ================================================================

	use bevy::math::IVec2;

	/// An SGR mouse sequence: button `b` at 1-indexed cell `(col+1, row+1)`,
	/// pressed (`M`) or released (`m`). Mirrors the private helper the `beet_ui`
	/// hit-test tests use.
	pub(in crate::navigate) fn sgr(
		b: u32,
		col: u32,
		row: u32,
		pressed: bool,
	) -> Vec<u8> {
		let m = if pressed { 'M' } else { 'm' };
		format!("\x1b[<{b};{};{}{m}", col + 1, row + 1).into_bytes()
	}

	/// The live-TUI stack the real `beet --entry=site serve --server=ssh` runs,
	/// including the input pipeline the plain [`ssh_tui_app`] omits:
	/// [`CharcellTuiPlugin`] brings `pointer_input`/`scroll_input`, the
	/// disclosure observers, and `sync_sidebar_breakpoint`, so concurrent SGR
	/// input is exercised.
	pub(in crate::navigate) fn ssh_tui_live_app() -> App {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			RouterPlugin,
			NavigatorPlugin,
			PageHostPlugin,
			SshTuiPlugin,
			CharcellTuiPlugin,
		));
		app
	}

	/// A per-session document layout with the responsive-drawer chrome: a menu
	/// button wired to `#sidebar` via `aria-controls`, the `<nav id="sidebar">`
	/// rail, and the route content transcluded into `<main>` — the shape every
	/// live page has once wrapped by [`Layout`].
	#[template]
	fn DrawerLayout() -> impl Bundle {
		rsx! {
			<body>
				<button aria-controls="sidebar">"M"</button>
				<nav id="sidebar">"NAV"</nav>
				<main><slot/></main>
			</body>
		}
	}

	/// An SSH-TUI server root opening on `home`, its router child carrying the
	/// drawer layout and serving that one route. Returns the server entity.
	fn spawn_drawer_router(app: &mut App) -> Entity {
		app.install_types::<DrawerLayout>();
		app.world_mut()
			.spawn((
				SshTuiServer::default(),
				OpeningRoute(Url::coerce("home")),
				children![(Router, Layout::of::<DrawerLayout>(), children![
					render_action::fixed_func_route("home", || {
						rsx! { <p>"Home page"</p> }
					})
				])],
			))
			.flush()
	}

	/// Regression: the teardown holds for the deployed page shape, a
	/// [`Layout`]-wrapped route. The layout chrome is a second ephemeral tree
	/// built per session on top of the route's own, both recorded on the page's
	/// [`DespawnAfterRender`], so a closed session must reclaim the pair. Runs on
	/// the plain harness: no input is driven, only the page lifecycle.
	#[beet_core::test]
	async fn layout_session_cycles_do_not_grow_the_world() {
		let mut app = ssh_tui_app();
		let server = spawn_drawer_router(&mut app);
		expect_no_growth(&mut app, server, "Home page").await;
	}

	/// The string value of attribute `key` on element `entity`, if present.
	fn attr(app: &mut App, entity: Entity, key: &str) -> Option<String> {
		ElementWorldMut::new(app.world_mut().entity_mut(entity))
			.attribute(key)
			.and_then(|value| value.as_str().ok())
			.map(String::from)
	}

	/// The sole element with `tag` whose owning render surface is `surface`,
	/// resolved through [`SurfaceQuery`] so it works for both per-session chrome
	/// (a `ChildOf` path to the page's [`SurfaceRef`]) and Portal-transcluded
	/// route content (which crosses the holder).
	fn element_on(app: &mut App, surface: Entity, tag: &str) -> Entity {
		let world = app.world_mut();
		let matches: Vec<Entity> = world
			.query::<(Entity, &Element)>()
			.iter(world)
			.filter(|(_, element)| element.tag() == tag)
			.map(|(entity, _)| entity)
			.collect();
		world.with_state::<SurfaceQuery, _>(move |surfaces| {
			matches
				.into_iter()
				.find(|&entity| surfaces.surface_of(entity) == Some(surface))
				.unwrap_or_else(|| panic!("no <{tag}> for surface {surface:?}"))
		})
	}

	/// The first painted cell in `surface`'s front buffer owned by `target`'s
	/// subtree, for aiming an SGR click at a rendered element.
	pub(in crate::navigate) fn cell_of(
		app: &mut App,
		surface: Entity,
		target: Entity,
	) -> Option<IVec2> {
		let painted: Vec<(IVec2, Entity)> = {
			let buffer = app.world().get::<DoubleBuffer>(surface)?;
			let front = buffer.front_buffer();
			let size = front.size();
			(0..size.y)
				.flat_map(|y| (0..size.x).map(move |x| UVec2::new(x, y)))
				.filter_map(|pos| {
					front.get(pos).and_then(|cell| cell.entity).map(|entity| {
						(IVec2::new(pos.x as i32, pos.y as i32), entity)
					})
				})
				.collect()
		};
		painted
			.into_iter()
			.find(|(_, entity)| {
				hierarchy_ext::is_within(app.world(), *entity, target)
			})
			.map(|(pos, _)| pos)
	}

	/// Drive an SGR left-click (hover, press, release) at `cell` on `surface`'s
	/// channel, stepping the `App` after each so the input pipeline consumes it.
	fn click_at(app: &mut App, surface: Entity, cell: IVec2) {
		let (col, row) = (cell.x as u32, cell.y as u32);
		for seq in [
			sgr(35, col, row, true),
			sgr(0, col, row, true),
			sgr(0, col, row, false),
		] {
			app.world_mut()
				.get_mut::<ChannelTerminal>(surface)
				.unwrap()
				.send_input(&seq)
				.unwrap();
			app.update();
		}
	}

	/// Regression (multi-tenant disclosure): clicking session A's menu button
	/// toggles only A's own sidebar; the idle session B's rail is untouched. The
	/// deploy verifier saw the opposite — A's own drawer stayed closed while the
	/// idle B's drawer opened — i.e. one session's input crossing into another's
	/// state. Driven through the full input pipeline (SGR bytes → hit-test →
	/// disclosure observer), which no prior in-process test exercised.
	#[beet_core::test]
	async fn menu_button_toggles_only_its_own_session_sidebar() {
		let mut app = ssh_tui_live_app();
		let server = spawn_drawer_router(&mut app);
		let session_a = open_connection(&mut app, server, UVec2::new(40, 8));
		let session_b = open_connection(&mut app, server, UVec2::new(40, 8));
		drive_until(&mut app, session_a, "Home page").await;
		drive_until(&mut app, session_b, "Home page").await;

		// each session's own rail + menu button (per-session layout entities)
		let nav_a = element_on(&mut app, session_a, "nav");
		let nav_b = element_on(&mut app, session_b, "nav");
		let button_a = element_on(&mut app, session_a, "button");

		let before_a = attr(&mut app, nav_a, "aria-hidden");
		let before_b = attr(&mut app, nav_b, "aria-hidden");

		// click A's menu button via real SGR bytes on A's channel only
		let cell = cell_of(&mut app, session_a, button_a)
			.expect("session A's menu button painted a cell");
		click_at(&mut app, session_a, cell);
		app.update();

		let after_a = attr(&mut app, nav_a, "aria-hidden");
		let after_b = attr(&mut app, nav_b, "aria-hidden");

		// A's own rail toggled ...
		(after_a != before_a).xpect_true();
		// ... and B's rail is exactly as it was (no cross-session leak).
		after_b.xpect_eq(before_b);
	}

	/// A server of one page holding a counter.
	#[cfg(all(feature = "scene", feature = "scripting"))]
	async fn counter_server(app: &mut App) -> Entity {
		let store = BlobStore::temp();
		store
			.insert(
				&fwd_path!("counter.bsx"),
				r#"<article bx:scope="counter"><p>You have clicked {$record:count=0} times.</p><button bx:event:click="target.with_field('count', count => count + 1)">More</button></article>"#
					.to_string(),
			)
			.await
			.unwrap();
		store
			.insert(
				&fwd_path!("Layout.bsx"),
				"<html><body><main><slot/></main></body></html>",
			)
			.await
			.unwrap();
		let linked = test_package::link(app.world_mut(), &store).await;
		app.world_mut()
			.spawn((
				SshTuiServer::default(),
				OpeningRoute(Url::coerce("counter")),
				children![(
					store,
					linked,
					Router,
					Layout::document(fwd_path!("Layout.bsx")),
					children![route::new(
						"counter",
						ScenePage::new(fwd_path!("counter.bsx"))
					)]
				)],
			))
			.flush()
	}

	/// Regression (multi-tenant reactive state): incrementing session A's counter
	/// advances only A's own count; the idle session B's count is unchanged, the
	/// deploy's multi-tenant check asserting independent per-session counts.
	/// Driven through the full input pipeline (SGR bytes, hit-test, then the
	/// `bx:event:click` script's own round trips through the world bridge) over the
	/// real shared-content Portal structure: the `bx:scope`/`$record:count` reactive
	/// document is parsed fresh per session, so each binds its own.
	#[cfg(all(feature = "scene", feature = "scripting"))]
	#[beet_core::test]
	async fn counter_increments_only_its_own_session() {
		let mut app = ssh_tui_live_app();
		let server = counter_server(&mut app).await;
		let session_a = open_connection(&mut app, server, UVec2::new(40, 8));
		let session_b = open_connection(&mut app, server, UVec2::new(40, 8));
		drive_until(&mut app, session_a, "clicked 0 times").await;
		drive_until(&mut app, session_b, "clicked 0 times").await;

		// click A's "More" button via real SGR bytes on A's channel only
		let button_a = element_on(&mut app, session_a, "button");
		let cell = cell_of(&mut app, session_a, button_a)
			.expect("session A's counter button painted a cell");
		click_at(&mut app, session_a, cell);

		// A's own count advanced to 1 ...
		drive_until(&mut app, session_a, "clicked 1 times").await;
		// ... and B's count is untouched (its reactive document is its own).
		frame(&mut app, session_b)
			.xpect_contains("clicked 0 times")
			.xnot()
			.xpect_contains("clicked 1 times");
	}

	/// A process serving people over ssh keeps nothing of theirs on its
	/// device, though it was a terminal's own before: each save lasts the
	/// session, whose page says so once.
	#[cfg(all(
		feature = "compile",
		feature = "scripting",
		feature = "native",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	async fn keeps_no_save_of_theirs_on_the_device() {
		let mut app = ssh_tui_live_app();
		let server = counter_server(&mut app).await;
		let folders = BlobStore::temp();
		app.world_mut()
			.global_mut()
			.insert(DeviceSpaces::new(folders.clone()));
		crate::launch::test_server::serve(app.world_mut(), "ssh").await;
		let session = open_connection(&mut app, server, UVec2::new(40, 8));
		drive_until(&mut app, session, "clicked 0 times").await;
		app.world()
			.global()
			.contains::<DeviceSpaces>()
			.xpect_false();

		let button = element_on(&mut app, session, "button");
		let cell = cell_of(&mut app, session, button).unwrap();
		click_at(&mut app, session, cell);
		drive_until(&mut app, session, "Saved until this session ends").await;
		close_connection(&mut app, session);
		folders.list().await.unwrap().xpect_empty();

		let next = open_connection(&mut app, server, UVec2::new(40, 8));
		drive_until(&mut app, next, "clicked 0 times").await;
	}

	// ================================================================
	// The SSH multi-tenancy stress harness (`ssh_stress` feature, `#[ignore]`d).
	//
	// Every case above simulates a connection by triggering `SshRecv` on a child
	// of the server. This one is the real transport end to end: a bound listener,
	// real russh clients, and every frame making the world/tokio hop, so a session
	// despawn (the recv loop's end in `impl_russh_server`) genuinely crosses the
	// `ssh_write` pass that fans every live surface's output out at once. That is
	// where it found the fault `a_session_that_vanishes_before_its_surface_is_not_an_error`
	// now pins, and it stands as the regression instrument for the class. Run it:
	//
	//   cargo test -p beet_router --features=ssh_stress --lib -- --ignored ssh_stress
	//
	// ================================================================

	// native-only: the harness binds a real listener and drives russh clients on
	// their own threads, none of which a wasm module has.
	#[cfg(all(feature = "ssh_stress", not(target_arch = "wasm32")))]
	mod stress {
		use super::*;

		/// Session cycles one harness run completes.
		const STRESS_SESSIONS: usize = 2000;
		/// Sessions live at once.
		const STRESS_CONCURRENCY: usize = 24;
		/// One session in this many is a [`StressKind::Flash`].
		const STRESS_FLASH_EVERY: usize = 4;
		/// The stress page's body, repeated until it wraps the whole window so a
		/// frame is the kilobytes a deployed page's is rather than a few glyphs:
		/// the wider the write, the wider the window a teardown has to race.
		const STRESS_BODY: &str = "the quick brown fox jumps over the lazy dog and keeps right on running ";
		/// The text a session must receive before it counts as served. It heads
		/// [`STRESS_BODY`], so it always opens the paragraph's first row and
		/// survives the renderer emitting one contiguous run per row.
		const STRESS_PAINT_NEEDLE: &str = "the quick brown fox";
		/// The pty every stress session asks for: wider and taller than the
		/// deployed default 80x24, so a frame is a bigger write for a teardown to
		/// race across.
		const STRESS_WINDOW: UVec2 = UVec2::new(120, 40);
		/// A session that never paints within this is a server that stopped
		/// serving, not a slow one.
		const STRESS_PAINT_TIMEOUT: Duration = Duration::from_secs(30);

		/// How long a [`StressKind::Page`] session holds its socket once served,
		/// staggered by index so teardowns land mid-frame on their neighbours
		/// rather than in lockstep.
		fn stress_hold(index: usize) -> Duration {
			Duration::from_millis(20 + (index as u64 % 11) * 13)
		}

		/// How long a [`StressKind::Flash`] session lasts once connected: short
		/// enough that it is usually gone before its own page finishes building,
		/// staggered so the teardown lands at a different point of the build every
		/// time. Measured from the connect, not the spawn: a session dropped before
		/// its handshake completes never reaches the server at all, and only raises
		/// the client's own "entity despawned" on the setup still in flight.
		fn stress_flash(index: usize) -> Duration {
			Duration::from_millis(3 + (index as u64 % 7) * 4)
		}

		/// A repaint of a whole surface, the cheapest way to put every neighbour
		/// mid-frame at the instant one session dies.
		fn stress_repaint(rows: u32) -> SshSend {
			SshSend(SshEvent::Resize(SshWindowSize {
				cells: UVec2::new(STRESS_WINDOW.x, rows),
				pixels: UVec2::ZERO,
			}))
		}

		/// Aggregate progress, published by the client thread for the test to
		/// poll. Every cycle lands in `finished` exactly once.
		#[derive(Debug, Default, Clone, Copy)]
		struct StressStats {
			/// [`StressKind::Page`] sessions that received the page.
			painted: usize,
			/// [`StressKind::Flash`] sessions, gone before it could land.
			flashed: usize,
			/// Page sessions dropped without the page, ie a server that stopped
			/// serving.
			stalled: usize,
			/// Cycles completed, whatever their shape.
			finished: usize,
		}

		/// What a stress session does with its connection: the two shapes that put
		/// a despawn somewhere different in the server's frame.
		#[derive(Clone, Copy, PartialEq)]
		enum StressKind {
			/// Wait for the page, hold it for [`stress_hold`], then vanish: a
			/// teardown against neighbours mid-frame.
			Page,
			/// Vanish after [`stress_flash`], usually before its own page has
			/// finished building: a teardown against its own in-flight build.
			Flash,
		}

		/// One client session, tracked from connect to the abrupt disconnect that
		/// ends it.
		#[derive(Component)]
		struct StressSession {
			/// Spawn order, which picks this session's teardown stagger.
			index: usize,
			/// What this session does with its connection.
			kind: StressKind,
			/// What the server has sent so far, until the page lands. Cleared on
			/// paint: a session goes on receiving frames for its whole hold.
			received: String,
			/// When it was spawned, for the never-painted timeout.
			spawned: Duration,
			/// When to drop the socket: a flash session's is set on its connect, a
			/// page session's once its page has landed.
			teardown: Option<Duration>,
		}

		/// The client half: keeps [`STRESS_CONCURRENCY`] real sessions live until
		/// [`STRESS_SESSIONS`] cycles have completed.
		#[derive(Resource)]
		struct StressDriver {
			/// `127.0.0.1:<port>` of the server under test.
			addr: String,
			/// Sessions spawned so far, the source of each session's index.
			started: usize,
			/// Sessions currently live. Despawns are deferred, so the query cannot
			/// answer this in the frame a teardown is queued.
			live: usize,
			/// Progress, published for the test thread.
			stats: Store<StressStats>,
		}

		/// One client session: the real anonymous connect plus the state the driver
		/// reads. Its terminal request and frame collection ride the global
		/// [`on_stress_recv`] observer.
		fn stress_session(
			addr: &str,
			index: usize,
			now: Duration,
		) -> impl Bundle {
			let kind = if index % STRESS_FLASH_EVERY == STRESS_FLASH_EVERY - 1 {
				StressKind::Flash
			} else {
				StressKind::Page
			};
			(
				StressSession {
					index,
					kind,
					received: String::new(),
					spawned: now,
					teardown: None,
				},
				SshSession::insert_anon(addr),
			)
		}

		/// Observer: ask for a terminal the moment a session connects, and collect
		/// the frames that come back until the page has landed.
		fn on_stress_recv(
			ev: On<SshRecv>,
			time: Res<Time>,
			mut sessions: Query<&mut StressSession>,
			mut commands: Commands,
		) {
			match ev.event().inner() {
				SshEvent::Connect => {
					// the handshake is done, so a flash session's clock starts here
					if let Ok(mut session) = sessions.get_mut(ev.target())
						&& session.kind == StressKind::Flash
					{
						session.teardown =
							Some(time.elapsed() + stress_flash(session.index));
					}
					commands
						.entity(ev.target())
						.trigger_target(SshSend(SshEvent::RequestPty(
							RequestPty {
								terminal: "xterm-256color".into(),
								window: SshWindowSize {
									cells: STRESS_WINDOW,
									pixels: UVec2::ZERO,
								},
								terminal_modes: Vec::new(),
							},
						)))
						.trigger_target(SshSend(SshEvent::RequestShell));
				}
				SshEvent::Data(bytes) => {
					if let Ok(mut session) = sessions.get_mut(ev.target())
						&& session.teardown.is_none()
					{
						session
							.received
							.push_str(&String::from_utf8_lossy(bytes));
					}
				}
				_ => {}
			}
		}

		/// System: hold the concurrency full, tear each painted session down on its
		/// own stagger, and put every survivor mid-frame as it goes.
		fn drive_stress(
			time: Res<Time>,
			mut driver: ResMut<StressDriver>,
			mut sessions: Query<(Entity, &mut StressSession)>,
			mut commands: Commands,
		) {
			let now = time.elapsed();
			let mut stats = driver.stats.get();
			let mut survivors = Vec::new();
			let mut torn_down = false;

			for (entity, mut session) in sessions.iter_mut() {
				match session.teardown {
					// its page landed: start this session's hold
					None if session.kind == StressKind::Page
						&& session.received.contains(STRESS_PAINT_NEEDLE) =>
					{
						stats.painted += 1;
						session.teardown =
							Some(now + stress_hold(session.index));
						session.received = String::new();
						survivors.push(entity);
					}
					// it connected and was never served, which is the failure this
					// harness exists to catch; reclaim the slot and keep hammering.
					None if now.saturating_sub(session.spawned)
						> STRESS_PAINT_TIMEOUT =>
					{
						stats.stalled += 1;
						stats.finished += 1;
						driver.live -= 1;
						commands.entity(entity).despawn();
					}
					// held long enough: drop the socket abruptly. The despawn drops
					// the send observer, which drops the client's last sender, which
					// ends its data loop — a client that simply vanishes.
					Some(deadline) if now >= deadline => {
						if session.kind == StressKind::Flash {
							stats.flashed += 1;
						}
						stats.finished += 1;
						driver.live -= 1;
						torn_down = true;
						commands.entity(entity).despawn();
					}
					_ => survivors.push(entity),
				}
			}

			// a teardown only races if its neighbours are mid-frame, so make them
			// so: a resize repaints a whole surface, and the server fans every
			// surface's output out in the one `ssh_write` pass the despawn crosses.
			if torn_down {
				let rows = STRESS_WINDOW.y + (now.as_millis() % 2) as u32;
				for entity in survivors {
					commands
						.entity(entity)
						.trigger_target(stress_repaint(rows))
						.trigger_target(SshSend(SshEvent::bytes(
							&b"\x1b[B"[..],
						)));
				}
			}

			let addr = driver.addr.clone();
			while driver.live < STRESS_CONCURRENCY
				&& driver.started < STRESS_SESSIONS
			{
				let index = driver.started;
				driver.started += 1;
				driver.live += 1;
				commands.spawn(stress_session(&addr, index, now));
			}

			driver.stats.set(stats);
			// the run is done, so let the client thread's `App` exit.
			if stats.finished >= STRESS_SESSIONS {
				commands.write_message(AppExit::Success);
			}
		}

		/// The page the stress sessions browse: the shared drawer chrome every
		/// deployed page has, wrapped around a body that fills the window.
		fn spawn_stress_router(app: &mut App) -> Entity {
			app.install_types::<DrawerLayout>();
			app.world_mut()
				.spawn((
					SshTuiServer::default(),
					OpeningRoute(Url::coerce("home")),
					children![(
						Router,
						Layout::of::<DrawerLayout>(),
						children![render_action::fixed_func_route(
							"home",
							|| {
								rsx! { <p>{STRESS_BODY.repeat(24)}</p> }
							}
						)]
					)],
				))
				.flush()
		}

		/// The real SSH-TUI server on its own thread: the live input stack and the
		/// same boot the deployed exec line takes.
		fn spawn_stress_server(port: u16) {
			std::thread::spawn(move || {
				let mut app = ssh_tui_live_app();
				let server = spawn_stress_router(&mut app);
				app.world_mut().entity_mut(server).run_async_local(
					move |entity| async move {
						entity
							.call::<Request, Response>(Request::from_cli_str(
								&format!(
									"--server=ssh --ssh-port={port} --path=home"
								),
							))
							.await?;
						Ok(())
					},
				);
				app.run();
			});
		}

		/// The client half on its own thread, driven by [`drive_stress`].
		fn spawn_stress_clients(addr: String, stats: Store<StressStats>) {
			std::thread::spawn(move || {
				let mut app = App::new();
				app.add_plugins((MinimalPlugins, AsyncPlugin::default()))
					.add_observer(on_stress_recv)
					.insert_resource(StressDriver {
						addr,
						started: 0,
						live: 0,
						stats,
					})
					.add_systems(Update, drive_stress);
				app.run();
			});
		}

		/// Wait for the stress server to answer on `addr`, which a fixed sleep
		/// cannot promise on a loaded machine.
		async fn await_stress_server(addr: &str) {
			poll_ext::poll_result_async_with(
				async || {
					SshSession::connect_raw(addr, None, None, None)
						.await
						.map(drop)
				},
				Duration::from_secs(10),
				Duration::from_millis(50),
			)
			.await
			.unwrap_or_else(|err| {
				panic!("stress server never answered on {addr}: {err}")
			});
		}

		/// The multi-tenancy stress harness: [`STRESS_SESSIONS`] real ssh sessions
		/// through a real listener, [`STRESS_CONCURRENCY`] at a time, each dropping
		/// its socket while its neighbours are mid-frame.
		///
		/// The assertion is twofold. The process surviving is the first half: the
		/// crash this hunts is a native `SIGSEGV`/`SIGABRT` with no rust panic, so a
		/// run that reproduces it kills the test binary outright rather than failing
		/// a matcher. The second half is that every cycle was actually *served*: a
		/// listener that dies quietly still accepts, and a session that connects and
		/// never receives its page is the visible shape of that.
		#[ignore = "stress harness: run explicitly with --ignored"]
		#[beet_core::test(timeout_ms = 900000)]
		async fn ssh_stress_multi_tenancy() {
			// an OS-assigned port, released before the server claims it, so
			// parallel cases never collide
			let port = std::net::TcpListener::bind("127.0.0.1:0")
				.unwrap()
				.local_addr()
				.unwrap()
				.port();
			let addr = format!("127.0.0.1:{port}");
			spawn_stress_server(port);
			await_stress_server(&addr).await;

			let stats = Store::<StressStats>::default();
			spawn_stress_clients(addr, stats);
			for tick in 0..9000 {
				if stats.get().finished >= STRESS_SESSIONS {
					break;
				}
				// a progress line every 5s: a run is minutes long and a test binary
				// installs no logger, so this is the only live view of one.
				if tick % 50 == 49 {
					cross_log!("ssh stress: {:?}", stats.get());
				}
				time_ext::sleep_millis(100).await;
			}

			let stats = stats.get();
			cross_log!("ssh stress complete: {stats:?}");
			stats.finished.xpect_eq(STRESS_SESSIONS);
			// a page session that never received its page is a server that stopped
			// serving, the quiet half of the failure this harness hunts.
			stats.stalled.xpect_eq(0);
			(stats.painted + stats.flashed).xpect_eq(STRESS_SESSIONS);
		}
	}
}
