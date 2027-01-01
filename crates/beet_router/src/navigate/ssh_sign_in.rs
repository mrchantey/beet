//! [`SshSignIn`]: people connected over ssh signing in as themselves.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Beside an [`SshTuiServer`]: whoever connects may sign in to their own
/// account, so what they save is kept in their own space for the package and
/// is there the next time they connect. Without it nobody connected signs in,
/// and what they save goes as they disconnect.
///
/// ```bsx
/// <Route path="serve" {(HttpServer, SshTuiServer, SshSignIn)}>
/// ```
///
/// A package placing it declares `<AtprotoSignInRoutes space=true/>`, the client
/// they sign in as, and places a `<UserAccountControl/>`. A run whose package
/// declares none fails, naming it.
///
/// - **They approve in their own browser** and paste back the one line it
///   shows ([`UserSignIn::finish_pasted`]), so nobody is signed in by a link
///   they were sent.
/// - **They are known again by the key they proved** ([`SshPeerInfo::key`]),
///   never by a user name or an address, so each client is asked for one
///   ([`SshServer::ask_key`]). One with none still gets in, their sign in
///   lasting the connection.
/// - **What is kept is the sign in alone**, unless they say otherwise as they
///   finish it: for their key and this package, for two weeks at most, granting their space
///   for the package and never their home. It is sealed on the server's own disk
///   ([`UserSecretStore`]) to an identity it makes as it first starts, which
///   protects a copied file and not a server someone else controls.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct SshSignIn;

impl SshSignIn {
	/// Open what `server` keeps before it takes a connection, answering
	/// whether it signs anyone in.
	///
	/// ## Errors
	/// Errors where the package asks its users for no space of theirs, and
	/// where the disk keeps nothing.
	pub(crate) async fn open(server: &AsyncEntity) -> Result<bool> {
		if !server.contains::<Self>().await {
			return Ok(false);
		}
		let space = server
			.with_state::<(Query<(), With<SignInAsks>>, LinkedPackageQuery), _>(
				|entity, (asks, linked)| {
					let space = linked.get(entity)?.upstream()?.space_key()?;
					(!asks.is_empty()).then_some(space).xok::<BevyError>()
				},
			)
			.await??;
		let scope = server
			.with_state::<SignInScope, _>(|entity, scope| {
				scope.declared(entity)
			})
			.await??;
		let Some(space) = space.filter(|space| {
			scope
				.split(' ')
				.any(|scope| scope == AtprotoOAuth::package_scope(space))
		}) else {
			bevybail!(
				"`SshSignIn` keeps what a person saves in their own space for \
				 this package, which it asks nobody for: declare \
				 `<AtprotoSignInRoutes space=true/>` in its router"
			);
		};
		if !server.contains::<SshSignInKeep>().await {
			server.insert(SshSignInKeep::open(&space)?).await?;
		}
		// for as long as the server is up, whoever comes back or none
		let server_id = server.id();
		server
			.world()
			.run_async_local(async move |world| -> Result {
				while SshSignInKeep::sweep(&world.entity(server_id)).await {
					time_ext::sleep(SshSignInKeep::SWEEP_INTERVAL).await;
				}
				OK
			})
			.await;
		Ok(true)
	}

	/// Land whoever `surface`'s connection is by the key it proved, before its
	/// first page, signed out where nothing is kept for it. What fails is told
	/// to them.
	pub(crate) async fn connect(surface: &AsyncEntity) -> Result {
		let id = surface.id();
		let world = surface.world();
		let sign_in = world
			.with(move |world: &mut World| -> Option<UserSignIn> {
				let server = world.get::<ChildOf>(id)?.parent();
				let key = world.get::<SshPeerInfo>(id)?.key.clone();
				let site = world
					.get_resource::<RuntimeConfig>()
					.and_then(|config| config.homepage.as_ref())
					.map(|homepage| SmolStr::new(homepage.to_string()))
					.filter(|homepage| homepage.starts_with("https://"));
				let resolver = world
					.get_resource::<DidResolver>()
					.cloned()
					.unwrap_or_default();
				let beside = key.as_ref().and_then(|key| {
					SshSignInKeep::connected(world, server, key)
				});
				let sign_in = world
					.get::<SshSignInKeep>(server)?
					.sign_in(site, key.as_ref(), beside.as_ref())
					.with_resolver(resolver);
				world.entity_mut(id).insert((sign_in.clone(), SignInPaste {
					key: key.map(|key| key.as_str().into()),
				}));
				Some(sign_in)
			})
			.await;
		let Some(sign_in) = sign_in else {
			return OK;
		};
		if let Err(err) = sign_in.restore(surface).await {
			UserAccount::land_failure(surface, &err).await;
		}
		OK
	}
}

/// On the server of an [`SshSignIn`]: the sign ins it keeps, one for each key.
#[derive(Debug, Clone, Component)]
pub(crate) struct SshSignInKeep {
	/// A folder of it for each key.
	store: UserSecretStore,
	/// Resolves the handle someone types.
	handles: HandleResolver,
}

impl SshSignInKeep {
	/// How often what lapsed is let go of.
	const SWEEP_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

	/// Keep each sign in in `store`, a folder for each key.
	pub(crate) fn new(store: UserSecretStore) -> Self {
		Self {
			store,
			handles: default(),
		}
	}

	/// What this machine keeps for the package whose space is `space`: in its
	/// data directory, sealed to an identity in its config directory, both
	/// made where there is none.
	fn open(space: &Rkey) -> Result<Self> {
		let identity = AgeIdentityFile::read_or_generate(
			fs_ext::config_dir()?.join("beet/age/ssh-sign-ins.txt"),
		)?;
		let dir = AbsPath::new(
			fs_ext::data_dir()?
				.join("beet/ssh-sign-ins")
				.join(space.as_str()),
		)?;
		Self::new(UserSecretStore::new(dir, identity)).xok()
	}

	/// Resolve the handles people type by `handles`.
	#[cfg(test)]
	pub(crate) fn with_handles(mut self, handles: HandleResolver) -> Self {
		self.handles = handles;
		self
	}

	/// The sign in of one connection to `site`'s client, kept for `key` where
	/// they proved one and told alike with the one `beside` it, another
	/// connection's of the key.
	fn sign_in(
		&self,
		site: Option<SmolStr>,
		key: Option<&SshKeyId>,
		beside: Option<&UserSignIn>,
	) -> UserSignIn {
		let kept = key.map(|key| {
			SecretStore::new(self.store.clone().with_folder(key.file_name()))
		});
		let sign_in = UserSignIn::connected(site, kept)
			.with_handles(self.handles.clone());
		match beside {
			Some(beside) => sign_in.sharing(beside),
			None => sign_in,
		}
	}

	/// The sign in of somebody connected to `server` by `key`, any of the
	/// key's connections telling the rest what it changes.
	fn connected(
		world: &mut World,
		server: Entity,
		key: &SshKeyId,
	) -> Option<UserSignIn> {
		world
			.query::<(&ChildOf, &SshPeerInfo, &UserSignIn)>()
			.iter(world)
			.find(|(child_of, peer, _)| {
				child_of.parent() == server && peer.key.as_ref() == Some(key)
			})
			.map(|(_, _, sign_in)| sign_in.clone())
	}

	/// Let go of each sign in kept past its two weeks, one that does not read
	/// costing no other its turn, and answer whether `server` is still up.
	async fn sweep(server: &AsyncEntity) -> bool {
		let Ok(keep) = server.get_cloned::<Self>().await else {
			return false;
		};
		let folders = match keep.store.folders() {
			Ok(folders) => folders,
			Err(err) => {
				warn!("the sign ins kept were not looked over: {err}");
				return true;
			}
		};
		for (folder, store) in folders {
			// no key's, so nothing of ours
			let Some(key) = SshKeyId::of_file_name(&folder) else {
				continue;
			};
			if let Err(err) = Self::sweep_key(server, &key, store).await {
				warn!(
					"the sign in kept for the key `{key}` was not looked \
					 over: {err}"
				);
			}
		}
		true
	}

	/// Let go of the sign in of `key`, kept in `store`, where it lapsed,
	/// telling each connection of the key, and of the folder once it holds none
	/// and nobody is connected by the key.
	async fn sweep_key(
		server: &AsyncEntity,
		key: &SshKeyId,
		store: UserSecretStore,
	) -> Result {
		let (server_id, world) = (server.id(), server.world());
		let kept = UserSignIn::terminal(SecretStore::new(store.clone()));
		let connected = {
			let key = key.clone();
			world
				.with(move |world: &mut World| {
					Self::connected(world, server_id, &key)
				})
				.await
		};
		let kept = match &connected {
			Some(connected) => kept.sharing(connected),
			None => kept,
		};
		if kept.sweep_lapsed().await? {
			return OK;
		}
		let key = key.clone();
		// asked again as it is removed, a sign in being kept only by somebody
		// connected, whom the world lands first
		world
			.with(move |world: &mut World| {
				match Self::connected(world, server_id, &key) {
					Some(_) => OK,
					None => store.remove_folder(),
				}
			})
			.await
	}
}

/// A garden served over a real socket to people each connecting with a key of
/// their own, or with none, every one of them of the same user name.
#[cfg(all(
	test,
	feature = "pds_host",
	feature = "scripting",
	feature = "ssh_stress"
))]
mod test {
	use super::*;
	use crate::launch::test_package;
	use crate::navigate::ssh_tui_server::test::*;
	use base64::Engine;
	use beet_action::prelude::*;
	use beet_ui::prelude::*;
	use bevy::math::UVec2;

	const SITE: &str = "https://garden.example";

	/// A page of one inline record, the scheme and nothing else.
	const FILES: &[(&str, &str)] = &[
		(
			"main.bsx",
			r#"<Package name="garden" version="0.1.0"/>
<Route path="serve" {(SshTuiServer, SshSignIn, Theme{scheme:"dark"})}>
	<Router {Layout(Document("Layout.bsx"))}>
		<AtprotoSignInRoutes space=true/>
		<Route path="beds" {ScenePage{document:"beds.bsx"}}/>
	</Router>
</Route>"#,
		),
		(
			"Layout.bsx",
			"<html><body><main><slot/></main></body></html>",
		),
		(
			"beds.bsx",
			r#"<article bx:scope="beds">
	<p>Watered {$record:count=0} times</p>
	<button bx:event:click="target.with_field('count', count => count + 1)">Water</button>
	<ColorSchemeToggle/>
	<UserAccountControl/>
</article>"#,
		),
	];

	/// A page of records of each kind: notes the runtime keeps, a task its
	/// package's members alone create, a plan they alone read too, and a draft
	/// held by a session layer declared above every page.
	const KEPT: &[(&str, &str)] = &[
		(
			"main.bsx",
			r#"<Package name="garden" version="0.1.0"/>
<Collection name="org.beet.beetmania.note" kept="runtime" key="tid">
	<StringField name="title"/>
</Collection>
<Collection name="org.beet.beetmania.task" owner="package" key="tid"
	read="anyone" create="members">
	<StringField name="title"/>
</Collection>
<Collection name="org.beet.beetmania.plan" owner="package" key="tid"
	read="members" create="members">
	<StringField name="title"/>
</Collection>
<InMemoryTableStore {(PackageTableStore, RuntimeTableStore)}/>
<Route path="serve" {(SshTuiServer, SshSignIn, Theme{scheme:"dark"})}>
	<Router {Layout(Document("Layout.bsx"))}>
		<AtprotoSignInRoutes space=true/>
		<Route path="beds" {ScenePage{document:"beds.bsx"}}/>
		<InMemoryTableStore {SessionTableStore}>
			<Route path="drafts" {ScenePage{document:"drafts.bsx"}}/>
		</InMemoryTableStore>
	</Router>
</Route>"#,
		),
		FILES[1],
		(
			"beds.bsx",
			r#"<article bx:scope="beds">
	<p>Watered</p>
	<ul bx:for="$collection:org.beet.beetmania.note"><li>note {$record:title}</li></ul>
	<ul bx:for="$collection:org.beet.beetmania.plan"><li>plan {$record:title}</li></ul>
	<ul bx:for="$collection:org.beet.beetmania.task"><li>task {$record:title}</li></ul>
	<button bx:event:click="target.create_record('org.beet.beetmania.note', {title: 'plant'})">Note</button>
	<button bx:event:click="target.create_record('org.beet.beetmania.task', {title: 'dig'})">Task</button>
	<button bx:event:click="target.create_record('org.beet.beetmania.plan', {title: 'harvest'})">Plan</button>
	<UserAccountControl/>
</article>"#,
		),
		(
			"drafts.bsx",
			r#"<article bx:scope="drafts">
	<p>Watered {$record:count=0} times</p>
	<button bx:event:click="target.with_field('count', count => count + 1)">Water</button>
</article>"#,
		),
	];

	fn did_of(name: &str) -> Did {
		Did::parse(&format!("did:plc:{name:a<24}")).unwrap()
	}

	struct Garden {
		app: App,
		/// The clients, in a world of their own.
		people: App,
		server: Entity,
		address: String,
		/// Whose accounts they are.
		_host: TestPds,
		kept: UserSecretStore,
		_dir: TempDir,
	}

	/// One connection: the client's end, and its surface on the server.
	#[derive(Clone, Copy)]
	struct Connection {
		client: Entity,
		surface: Entity,
		/// What the server painted on the client's terminal.
		painted: Store<Vec<Vec<u8>>>,
	}

	impl Garden {
		/// A garden whose users are the accounts `names`.
		async fn serve(names: &[&str]) -> Self {
			Self::serve_page(names, FILES, "beds").await
		}

		/// One of the package `files`, everyone connected opening its page
		/// `path`.
		async fn serve_page(
			names: &[&str],
			files: &[(&str, &str)],
			path: &str,
		) -> Self {
			let host = TestPds::spawn(did_of(names[0])).await;
			for name in names {
				let did = did_of(name);
				if did != host.did {
					host.add_account(&did).await;
				}
				host.set_handle(&did, &format!("{name}.pds.example")).await;
			}
			let mut app = ssh_tui_live_app();
			RaisedErrors::record(app.world_mut());
			app.world_mut().insert_resource(host.resolver());
			app.world_mut()
				.get_resource_or_init::<RuntimeConfig>()
				.homepage = Some(Url::coerce(SITE));
			test_package::load_own_files_as(
				app.world_mut(),
				files,
				PackageStore,
			)
			.await;
			let server =
				app.world_mut().query_once::<(Entity, &SshTuiServer)>()[0].0;
			let scope = app
				.world_mut()
				.with_state::<SignInScope, _>(|scope| scope.declared(server))
				.unwrap();
			host.publish_client(OAuthPublic::metadata(
				SITE,
				"Garden",
				&scope,
				&[],
			));
			let dir = TempDir::new_ws().unwrap();
			let mut identity = AgeIdentityFile::default();
			identity.push(AgeIdentity::generate());
			let kept = UserSecretStore::new(dir.path().clone(), identity);
			app.world_mut().entity_mut(server).insert(
				SshSignInKeep::new(kept.clone()).with_handles(host.handles()),
			);
			let serve =
				format!("/serve --path={path} --server=ssh --ssh-port=0");
			app.world_mut().entity_mut(server).run_async_local(
				async move |server: AsyncEntity| -> Result {
					server
						.call::<Request, Response>(Request::from_cli_str(
							&serve,
						))
						.await?;
					OK
				},
			);
			let mut people = App::new();
			people.add_plugins((MinimalPlugins, AsyncPlugin));
			let mut garden = Self {
				app,
				people,
				server,
				address: String::new(),
				_host: host,
				kept,
				_dir: dir,
			};
			garden.address = garden
				.until("the server to listen", |garden| {
					garden
						.app
						.world()
						.get::<SshServer>(server)
						.filter(|server| {
							server.port.is_some_and(|port| port > 0)
						})
						.map(SshServer::local_address)
				})
				.await;
			garden
		}

		/// Run both ends until `found` answers.
		async fn until<Out>(
			&mut self,
			what: &str,
			mut found: impl FnMut(&mut Self) -> Option<Out>,
		) -> Out {
			let clock = OwnClock::start();
			loop {
				self.app.update();
				self.people.update();
				if let Some(out) = found(self) {
					return out;
				}
				if clock.elapsed() > Duration::from_secs(20) {
					let world = self.app.world_mut();
					let frames = world
						.query_once::<(&DoubleBuffer, &SshPeerInfo)>()
						.into_iter()
						.map(|(buffer, _)| buffer.front_buffer().render_plain())
						.collect::<Vec<_>>()
						.join("\n---\n");
					let raised = RaisedErrors::take()
						.into_iter()
						.map(|err| err.to_string())
						.collect::<Vec<_>>()
						.join("\n");
					panic!("waited too long for {what}:\n{raised}\n{frames}");
				}
				time_ext::sleep_millis(1).await;
			}
		}

		/// Connect, holding `key` where there is one, and open the page.
		async fn connect(&mut self, key: Option<&SshHostKey>) -> Connection {
			let held = self.surfaces();
			let painted = Store::<Vec<Vec<u8>>>::default();
			let client = self
				.people
				.world_mut()
				.spawn_empty()
				.observe_any(move |ev: On<SshRecv>, mut commands: Commands| {
					match ev.event().inner() {
						SshEvent::Connect => {}
						SshEvent::Data(bytes) => {
							return painted.push(bytes.to_vec());
						}
						_ => return,
					}
					let pty = RequestPty {
						terminal: "xterm".into(),
						window: SshWindowSize {
							cells: UVec2::new(100, 60),
							pixels: UVec2::ZERO,
						},
						terminal_modes: Vec::new(),
					};
					commands
						.entity(ev.target())
						.trigger_target(SshSend(SshEvent::RequestPty(pty)))
						.trigger_target(SshSend(SshEvent::RequestShell));
				})
				.insert(match key {
					Some(key) => SshSession::insert_with_key(
						&self.address,
						"gardener",
						key.clone(),
					),
					None => SshSession::insert_anon(&self.address),
				})
				.id();
			let surface = self
				.until("a connection", |garden| {
					garden
						.surfaces()
						.into_iter()
						.find(|surface| !held.contains(surface))
				})
				.await;
			let connection = Connection {
				client,
				surface,
				painted,
			};
			self.shows(connection, "Watered").await;
			connection
		}

		fn surfaces(&mut self) -> Vec<Entity> {
			self.app
				.world_mut()
				.query_once::<(Entity, &SshPeerInfo)>()
				.into_iter()
				.map(|(surface, _)| surface)
				.collect()
		}

		/// What `connection`'s terminal shows, once it holds `needle`.
		async fn shows(&mut self, connection: Connection, needle: &str) {
			self.until(needle, |garden| {
				garden
					.app
					.world()
					.get::<DoubleBuffer>(connection.surface)
					.filter(|buffer| {
						buffer.front_buffer().render_plain().contains(needle)
					})
					.map(|_| ())
			})
			.await
		}

		/// What `connection`'s terminal shows.
		fn frame(&self, connection: Connection) -> String {
			self.app
				.world()
				.get::<DoubleBuffer>(connection.surface)
				.unwrap()
				.front_buffer()
				.render_plain()
		}

		/// The button, field or link of `words` on `connection`'s page, by its
		/// text or label.
		fn control(&mut self, connection: Connection, words: &str) -> Entity {
			self.app.world_mut().with_state::<(
				Query<(Entity, &Element)>,
				SurfaceQuery,
				RenderTreeQuery,
				ElementQuery,
				Query<&Value>,
			), _>(
				|(controls, surfaces, tree, elements, values)| {
					controls
						.iter()
						.filter(|(entity, element)| {
							["button", "input", "a"].contains(&element.tag())
								&& surfaces.surface_of(*entity)
									== Some(connection.surface)
						})
						.map(|(entity, _)| entity)
						.find(|entity| {
							let is_labelled = elements
								.get(*entity)
								.ok()
								.and_then(|element| {
									element.attribute("aria-label").map(
										|label| {
											label.value.to_string() == words
										},
									)
								})
								.unwrap_or_default();
							is_labelled
								|| tree.iter_descendants_inclusive(*entity).any(
									|child| {
										values.get(child).is_ok_and(|value| {
											*value == Value::str(words)
										})
									},
								)
						})
						.unwrap_or_else(|| panic!("no `{words}` control"))
				},
			)
		}

		/// Click `words` with the client's own mouse.
		async fn click(&mut self, connection: Connection, words: &str) {
			let control = self.control(connection, words);
			let cell = self
				.until(&format!("`{words}` to be painted"), |garden| {
					cell_of(&mut garden.app, connection.surface, control)
				})
				.await;
			let (col, row) = (cell.x as u32, cell.y as u32);
			for bytes in [
				sgr(35, col, row, true),
				sgr(0, col, row, true),
				sgr(0, col, row, false),
			] {
				self.send(connection, bytes);
			}
		}

		fn send(&mut self, connection: Connection, bytes: Vec<u8>) {
			self.people
				.world_mut()
				.entity_mut(connection.client)
				.trigger_target(SshSend(SshEvent::Data(bytes.into())));
		}

		/// Paste `text` in the field of `words`, as the client's own terminal
		/// sends what they paste.
		async fn fill(
			&mut self,
			connection: Connection,
			words: &str,
			text: &str,
		) {
			self.click(connection, words).await;
			let field = self.control(connection, words);
			self.until(&format!("`{words}` to take the focus"), |garden| {
				garden.app.world().get::<Focus>(field).map(|_| ())
			})
			.await;
			self.send(
				connection,
				format!("\x1b[200~{text}\x1b[201~").into_bytes(),
			);
			self.until(&format!("`{words}` to hold the paste"), |garden| {
				let held = garden.app.world().get::<Value>(field)?;
				(*held == Value::str(text)).then_some(())
			})
			.await;
		}

		/// What the server last put on the client's own clipboard.
		fn copied(&self, connection: Connection) -> Option<String> {
			let painted = connection.painted.get().concat();
			let painted = String::from_utf8_lossy(&painted).into_owned();
			let (_, copied) = painted.rsplit_once("\x1b]52;c;")?;
			let (copied, _) = copied.split_once('\x1b')?;
			base64::engine::general_purpose::STANDARD
				.decode(copied)
				.ok()
				.and_then(|copied| String::from_utf8(copied).ok())
		}

		/// Water the beds, the page then counting `count` times.
		async fn water(&mut self, connection: Connection, count: usize) {
			self.click(connection, "Water").await;
			self.shows(connection, &format!("Watered {count} times"))
				.await;
		}

		fn scheme(&mut self, connection: Connection) -> ColorScheme {
			let button = self.control(connection, "Water");
			self.app
				.world_mut()
				.with_state::<UserTonesQuery, _>(|tones| {
					tones.theme(button).unwrap().scheme
				})
		}

		/// Toggle the scheme, their page then wearing `scheme`.
		async fn toggle(
			&mut self,
			connection: Connection,
			scheme: ColorScheme,
		) {
			self.click(connection, "Toggle color scheme").await;
			self.until("the scheme to change", |garden| {
				(garden.scheme(connection) == scheme).then_some(())
			})
			.await;
		}

		fn user(&self, connection: Connection) -> Option<Did> {
			self.app
				.world()
				.get::<UserAccount>(connection.surface)
				.and_then(|account| account.did.clone())
		}

		/// Begin signing in as `name` by the page's own form, answering the
		/// line their browser shows once they approve at the link it gives.
		async fn approve(
			&mut self,
			connection: Connection,
			name: &str,
		) -> String {
			let handle = format!("{name}.pds.example");
			self.fill(connection, "Your atproto handle", &handle).await;
			self.click(connection, "Sign in").await;
			let consent = self
				.until("a link to approve at", |garden| {
					garden
						.app
						.world()
						.get::<UserAccount>(connection.surface)
						.and_then(|account| account.consent.clone())
				})
				.await;
			// a click hands the link to their own machine
			self.click(connection, &consent).await;
			let copied = self
				.until("the link to be copied", |garden| {
					garden.copied(connection)
				})
				.await;
			Url::parse(&copied)
				.unwrap()
				.xpect_eq(Url::parse(&consent).unwrap());
			let landed = TestPds::approve(copied).await.unwrap().unwrap();
			landed.as_str().xpect_starts_with(&format!(
				"{SITE}{}#",
				OAuthPublic::TERMINAL_CALLBACK_PATH
			));
			landed[landed.find('#').unwrap()..].to_string()
		}

		/// Paste `answer` where the page asks for it, and press enter.
		async fn paste(&mut self, connection: Connection, answer: &str) {
			self.fill(connection, "The line your browser shows", answer)
				.await;
			self.send(connection, b"\r".to_vec());
		}

		async fn sign_in(&mut self, connection: Connection, name: &str) {
			let answer = self.approve(connection, name).await;
			self.paste(connection, &answer).await;
			self.until("the sign in", |garden| garden.user(connection))
				.await;
		}

		/// Look over what is kept, as the server does each day.
		async fn sweep(&mut self) {
			let server = self.server;
			self.app
				.world_mut()
				.run_async_local_then(async move |world| {
					SshSignInKeep::sweep(&world.entity(server)).await
				})
				.await
				.xpect_true();
		}

		/// Hang up, returning once the server has let go.
		async fn hang_up(&mut self, connection: Connection) {
			self.people
				.world_mut()
				.entity_mut(connection.client)
				.trigger_target(SshSend(SshEvent::Close(None)));
			self.until("the server to let go", |garden| {
				garden
					.app
					.world()
					.get_entity(connection.surface)
					.is_err()
					.then_some(())
			})
			.await;
		}
	}

	/// People connected to one server each see what they saved and what they
	/// set of the theme, find it again by their key, and never anybody
	/// else's.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn each_person_finds_their_own() {
		let mut garden = Garden::serve(&["ada", "ben"]).await;
		let [ada_key, ben_key, other_key] =
			core::array::from_fn(|_| SshHostKey::generate().unwrap());
		let ada = garden.connect(Some(&ada_key)).await;
		let ben = garden.connect(Some(&ben_key)).await;
		let visitor = garden.connect(None).await;
		garden.sign_in(ada, "ada").await;
		garden.sign_in(ben, "ben").await;

		garden.water(ada, 1).await;
		garden.water(ada, 2).await;
		garden.water(ben, 1).await;
		// each sets the one theme, and neither sees the other's
		garden.toggle(ben, ColorScheme::Light).await;
		garden.scheme(ada).xpect_eq(ColorScheme::Dark);
		garden.toggle(ada, ColorScheme::Light).await;
		garden.toggle(ben, ColorScheme::Dark).await;
		garden.scheme(ada).xpect_eq(ColorScheme::Light);
		garden.shows(visitor, "Watered 0 times").await;
		garden.shows(ben, "Watered 1 times").await;
		for other in [ben, visitor] {
			garden.scheme(other).xpect_eq(ColorScheme::Dark);
		}
		// what nobody signed in saves is told to go with them
		garden.click(visitor, "Water").await;
		garden.shows(visitor, "until you disconnect").await;
		garden.shows(visitor, "Watered 1 times").await;
		garden.shows(ada, "Watered 2 times").await;
		for connection in [ada, ben, visitor] {
			garden.hang_up(connection).await;
		}

		let ada = garden.connect(Some(&ada_key)).await;
		garden.shows(ada, "Watered 2 times").await;
		garden.scheme(ada).xpect_eq(ColorScheme::Light);
		let ben = garden.connect(Some(&ben_key)).await;
		garden.shows(ben, "Watered 1 times").await;
		garden.scheme(ben).xpect_eq(ColorScheme::Dark);
		// the next with no key, and one of the same user name with another
		for key in [None, Some(&other_key)] {
			let next = garden.connect(key).await;
			garden.user(next).xpect_none();
			garden.shows(next, "Watered 0 times").await;
			garden.scheme(next).xpect_eq(ColorScheme::Dark);
		}
	}

	/// What somebody saved before signing in comes with them, an answer
	/// pasted anywhere but where it was begun signs nobody in, and signing
	/// out leaves the key known for nothing.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn an_answer_signs_in_where_it_was_begun() {
		let mut garden = Garden::serve(&["ada"]).await;
		let [key, other_key] =
			core::array::from_fn(|_| SshHostKey::generate().unwrap());
		let ada = garden.connect(Some(&key)).await;
		let other = garden.connect(Some(&other_key)).await;
		garden.water(ada, 1).await;
		let answer = garden.approve(ada, "ada").await;
		garden.approve(other, "ada").await;
		garden.paste(other, &answer).await;
		garden.shows(other, "that is not the answer").await;
		garden.user(other).xpect_none();
		garden.shows(other, "Watered 0 times").await;

		garden.paste(ada, &answer).await;
		garden.until("the sign in", |garden| garden.user(ada)).await;
		garden.shows(ada, "Watered 1 times").await;
		garden.hang_up(ada).await;
		garden.sweep().await;
		let ada = garden.connect(Some(&key)).await;
		garden.shows(ada, "Watered 1 times").await;

		// signed out at one connection, out at each of the key's
		let beside = garden.connect(Some(&key)).await;
		garden.user(beside).xpect_some();
		let page = garden.control(ada, "Water");
		let (event, _) = SignOut::new(page);
		garden.app.world_mut().trigger(event);
		garden
			.until("everyone of the key signed out", |garden| {
				[ada, beside]
					.into_iter()
					.all(|connection| garden.user(connection).is_none())
					.then_some(())
			})
			.await;
		garden.shows(ada, "Watered 0 times").await;
		for connection in [ada, beside] {
			garden.hang_up(connection).await;
		}
		let again = garden.connect(Some(&key)).await;
		garden.user(again).xpect_none();
		garden.shows(again, "Watered 0 times").await;
		for (_, store) in garden.kept.folders().unwrap() {
			SecretStore::new(store).list().await.unwrap().xpect_empty();
		}
		// REGRESSION: a key's folder was never removed, the sweep holding the
		// sign in it took to mean somebody was connected by it
		garden.sweep().await;
		garden.kept.folders().unwrap().len().xpect_eq(2);
		for connection in [again, other] {
			garden.hang_up(connection).await;
		}
		garden.sweep().await;
		garden.kept.folders().unwrap().is_empty().xpect_true();
	}

	/// Somebody gone the moment their sign in landed finds what they saved
	/// before it as they come back.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn what_was_saved_outlives_the_connection() {
		let mut garden = Garden::serve(&["ada"]).await;
		let key = SshHostKey::generate().unwrap();
		let ada = garden.connect(Some(&key)).await;
		garden.water(ada, 1).await;
		garden.sign_in(ada, "ada").await;
		// REGRESSION: what they saved was moved to their account by a task of
		// their surface's, so the rest of it went with them
		garden.app.world_mut().entity_mut(ada.surface).despawn();

		let ada = garden.connect(Some(&key)).await;
		garden.shows(ada, "Watered 1 times").await;
		garden.hang_up(ada).await;
	}

	/// The garden's own records service, and the one another server of its
	/// package has.
	const GARDEN: &str = "did:web:garden.example#beet_records";
	const SHED: &str = "did:web:shed.example#beet_records";

	/// The part of the garden's runtime tables that is `name`'s.
	fn runtime_partition(garden: &mut Garden, name: &str) -> TableStore {
		garden
			.app
			.world_mut()
			.with_state::<(RuntimeTableStoreQuery, LinkedPackageQuery), _>(
				|(tables, linked)| {
					let package = linked.get(garden.server).unwrap();
					tables
						.get(garden.server)
						.unwrap()
						.partition(
							RuntimeTableStore::partition_id(
								&did_of(name),
								&package.address().unwrap(),
							)
							.unwrap(),
						)
						.unwrap()
				},
			)
	}

	/// The titles of the notes `partition` holds.
	async fn notes_of(partition: &TableStore) -> Vec<String> {
		partition
			.scan_all("org.beet.beetmania.note", default())
			.await
			.unwrap()
			.into_iter()
			.map(|row| {
				row.into_row()
					.field("title")
					.unwrap()
					.as_str()
					.unwrap()
					.to_string()
			})
			.collect()
	}

	/// What the runtime keeps for `name`, by the title of each note.
	async fn runtime_notes(garden: &mut Garden, name: &str) -> Vec<String> {
		notes_of(&runtime_partition(garden, name)).await
	}

	/// The account `name` as it is signed in at the garden, and which of the
	/// garden and `shed`, that server's tables, keeps its records, asked as a
	/// device of theirs asks it.
	fn account_runtime(
		garden: &mut Garden,
		name: &str,
		shed: &TableStore,
	) -> (Pds, AccountRuntime) {
		let partition = runtime_partition(garden, name);
		let server = garden.server;
		let (package, collections) = garden
			.app
			.world_mut()
			.with_state::<LinkedPackageQuery, _>(|linked| {
				let package = linked.get(server).unwrap();
				(
					package.address().unwrap(),
					package
						.package()
						.body()
						.try_get::<Collections>()
						.unwrap()
						.unwrap(),
				)
			});
		let account = garden
			.app
			.world_mut()
			.query_once::<&Pds>()
			.into_iter()
			.find(|account| *account.did() == did_of(name))
			.unwrap()
			.clone();
		let garden = RuntimeRecords::new(partition, &collections);
		let shed = RuntimeRecords::new(shed.clone(), &collections);
		let runtime = AccountRuntime::new(account.clone(), &package, GARDEN)
			.with_reach(move |service| match service {
				GARDEN => garden.in_process(service),
				_ => shed.in_process(service),
			});
		let space = UpstreamRecord::new(package.unpinned())
			.space_of(did_of(name))
			.and_then(|space| account.space(space))
			.unwrap();
		(space, runtime)
	}

	/// Have the account whose space is `space` name what `change` makes of the
	/// runtime it names now.
	async fn name_runtime(
		space: &Pds,
		runtime: &AccountRuntime,
		change: impl FnOnce(ActiveRuntimeRecord) -> ActiveRuntimeRecord,
	) {
		space
			.put(&Rkeyed::new(
				ActiveRuntimeRecord::rkey(),
				change(runtime.active().await.unwrap()),
			))
			.await
			.unwrap();
	}

	/// Move the account's records to `service`, a device of theirs finishing
	/// what another asked for.
	async fn move_runtime(
		space: &Pds,
		runtime: &AccountRuntime,
		service: &str,
	) {
		name_runtime(space, runtime, |active| ActiveRuntimeRecord {
			next: Some(service.into()),
			..active
		})
		.await;
		runtime
			.settle()
			.await
			.unwrap()
			.active
			.service
			.xpect_eq(service);
	}

	/// Somebody whose records were moved to another server is told where they
	/// are and neither shown nor let change what was left, one moving them
	/// while connected and one while the server was away alike, until they move
	/// them back.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn what_was_moved_is_no_longer_theirs_here() {
		let mut garden =
			Garden::serve_page(&["ada", "ben"], KEPT, "beds").await;
		garden
			.app
			.world_mut()
			.get_resource_or_init::<RuntimeConfig>()
			.homepage = Some(Url::parse("https://garden.example").unwrap());
		let shed = || TableStore::new(InMemoryTableStore::new());
		let key = SshHostKey::generate().unwrap();
		let ada = garden.connect(Some(&key)).await;
		garden.sign_in(ada, "ada").await;
		garden.click(ada, "Note").await;
		garden.shows(ada, "note plant").await;
		let ada_shed = shed();
		let (space, runtime) = account_runtime(&mut garden, "ada", &ada_shed);
		move_runtime(&space, &runtime, SHED).await;
		notes_of(&ada_shed).await.xpect_eq(vec!["plant"]);
		RaisedErrors::take();
		garden.click(ada, "Note").await;
		garden
			.until("the note to be refused", |_| {
				RaisedErrors::take()
					.iter()
					.any(|err| {
						err.to_string().contains("kept by `shed.example`")
					})
					.then_some(())
			})
			.await;
		garden.hang_up(ada).await;
		let ada = garden.connect(Some(&key)).await;
		garden.shows(ada, "shed.example").await;
		garden.frame(ada).xnot().xpect_contains("note plant");
		runtime_notes(&mut garden, "ada").await.len().xpect_eq(1);
		garden.hang_up(ada).await;
		move_runtime(&space, &runtime, GARDEN).await;
		let ada = garden.connect(Some(&key)).await;
		garden.shows(ada, "note plant").await;

		// ben's account says so, and nobody told the garden
		let ben_key = SshHostKey::generate().unwrap();
		let ben = garden.connect(Some(&ben_key)).await;
		garden.sign_in(ben, "ben").await;
		garden.click(ben, "Note").await;
		garden.shows(ben, "note plant").await;
		let (space, runtime) = account_runtime(&mut garden, "ben", &shed());
		garden.hang_up(ben).await;
		name_runtime(&space, &runtime, |active| active.next(SHED)).await;
		let ben = garden.connect(Some(&ben_key)).await;
		garden.shows(ben, "shed.example").await;
		garden.frame(ben).xnot().xpect_contains("note plant");
	}

	/// A record the package's runtime keeps is in the person's own partition
	/// of the server's tables, that runtime being what they are connected to:
	/// one saved before they signed in goes there with them, one saved after
	/// lands there, and nobody else reads either.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn the_runtime_keeps_what_it_is_connected_to() {
		let mut garden =
			Garden::serve_page(&["ada", "ben"], KEPT, "beds").await;
		let key = SshHostKey::generate().unwrap();
		let ada = garden.connect(Some(&key)).await;
		garden.click(ada, "Note").await;
		garden.shows(ada, "note plant").await;
		garden.sign_in(ada, "ada").await;
		garden
			.until("the note to be taken along", |garden| {
				let held = async_ext::block_on(runtime_notes(garden, "ada"));
				(held == ["plant"]).then_some(())
			})
			.await;
		garden.shows(ada, "note plant").await;
		garden.click(ada, "Note").await;
		garden
			.until("the second note", |garden| {
				let held = async_ext::block_on(runtime_notes(garden, "ada"));
				(held == ["plant", "plant"]).then_some(())
			})
			.await;

		let ben = garden.connect(None).await;
		garden.sign_in(ben, "ben").await;
		garden.click(ben, "Note").await;
		garden.shows(ben, "note plant").await;
		runtime_notes(&mut garden, "ben").await.len().xpect_eq(1);
		runtime_notes(&mut garden, "ada").await.len().xpect_eq(2);
		garden.hang_up(ada).await;
		let ada = garden.connect(Some(&key)).await;
		garden.shows(ada, "note plant").await;
	}

	/// Where the runtime keeps records on terms, somebody connected has none
	/// kept before they agreed to them, nor a place made by looking. From then
	/// on each write counts as a call of theirs, refused past what their plan
	/// has, while what is kept is shown still.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn a_write_keeps_to_the_terms() {
		const SAYS: &str = "Free while this is tried out.";
		let (path, document) = KEPT[0];
		let document = document.replace(
			"RuntimeTableStore)",
			&format!(
				"RuntimeTableStore, HostTerms{{says:\"{SAYS}\", \
				 plans:[{{label:\"trial\", calls:2}}]}})"
			),
		);
		let mut files = KEPT.to_vec();
		files[0] = (path, &document);
		let mut garden = Garden::serve_page(&["ada"], &files, "beds").await;
		let ada = garden.connect(None).await;
		garden.sign_in(ada, "ada").await;
		garden.shows(ada, SAYS).await;
		let refused = async |garden: &mut Garden, why: &str| {
			RaisedErrors::take();
			garden.click(ada, "Note").await;
			garden
				.until("the note to be refused", |_| {
					RaisedErrors::take()
						.iter()
						.any(|err| err.to_string().contains(why))
						.then_some(())
				})
				.await;
		};
		refused(&mut garden, "once you ask it to").await;
		let partition = runtime_partition(&mut garden, "ada");
		partition.tables().await.unwrap().xpect_empty();

		let server = garden.server;
		let host =
			garden
				.app
				.world_mut()
				.with_state::<(RuntimeTableStoreQuery, Query<&HostTerms>), _>(
					|(tables, terms)| {
						let terms = terms.get(tables.marked(server).unwrap());
						AccountHost::new(
							tables.get(server).unwrap(),
							terms.unwrap().clone(),
						)
						.unwrap()
					},
				);
		host.begin(&did_of("ada"), &partition, SAYS, None)
			.await
			.unwrap();
		for held in 1..=2 {
			garden.click(ada, "Note").await;
			garden
				.until("the note to be kept", |_| {
					let notes = async_ext::block_on(notes_of(&partition));
					(notes.len() == held).then_some(())
				})
				.await;
		}
		garden.shows(ada, "note plant").await;
		refused(&mut garden, "in a month").await;
		notes_of(&partition).await.len().xpect_eq(2);
		garden.frame(ada).xpect_contains("note plant");
		let used = host
			.standing(&did_of("ada"), &partition)
			.await
			.unwrap()
			.used;
		used.calls.xpect_eq(3);
		(used.received_bytes > 0).xpect_true();
	}

	/// A save landing in the session once its user has signed in goes with
	/// them all the same, however late.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn a_save_under_way_goes_with_them() {
		let mut garden = Garden::serve(&["ada"]).await;
		let ada = garden.connect(None).await;
		// what a save begun signed out writes to, whoever they are by the time
		// it does
		let page = garden.control(ada, "Water");
		let begun = garden
			.app
			.world_mut()
			.with_state::<RecordsQuery, _>(|records| records.of(page))
			.unwrap();
		garden.sign_in(ada, "ada").await;
		garden.shows(ada, "Watered 0 times").await;
		let id = garden
			.app
			.world_mut()
			.query_once::<&Record>()
			.into_iter()
			.find_map(|record| record.id.clone())
			.unwrap();
		begun
			.put(&id, value!({ "beds": { "count": 7 } }))
			.await
			.unwrap();
		garden.shows(ada, "Watered 7 times").await;
		begun.stored(&id).await.unwrap().xpect_none();
	}

	/// A session layer declared above every page is each connected person's
	/// own, so none reads another's draft.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn a_session_layer_above_holds_no_two_peoples_drafts() {
		let mut garden = Garden::serve_page(&["ada"], KEPT, "drafts").await;
		let ada = garden.connect(None).await;
		let ben = garden.connect(None).await;
		garden.water(ada, 1).await;
		garden.water(ada, 2).await;
		garden.water(ben, 1).await;
		garden.shows(ada, "Watered 2 times").await;
		let next = garden.connect(None).await;
		garden.shows(next, "Watered 0 times").await;
	}

	/// A grant to `members` admits somebody connected who is one, as it does in
	/// a browser, and refuses everybody else, an account its package was never
	/// said to be of among them, what is theirs to read shown to no other.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn a_member_is_let_do_what_members_may() {
		let mut garden =
			Garden::serve_page(&["ada", "ben"], KEPT, "beds").await;
		// the package is the garden club's, whose members are ada alone
		let club = Pds::temp();
		let space = club.package_space("garden").unwrap();
		space.create_space().await.unwrap();
		space
			.update_space(SpacePolicy::member(false))
			.await
			.unwrap();
		space
			.put_members(vec![SpaceMember::writer(did_of("ada"))])
			.await
			.unwrap();
		let ben = garden.connect(None).await;
		garden.sign_in(ben, "ben").await;
		garden.click(ben, "Task").await;
		garden
			.until("the task to be refused", |_| {
				RaisedErrors::take()
					.iter()
					.any(|err| {
						err.to_string()
							.contains("grants that to the package's members")
					})
					.then_some(())
			})
			.await;

		let server = garden.server;
		let root = garden.app.world_mut().with_state::<AncestorQuery<
			Entity,
			With<UpstreamRecord>,
		>, _>(|roots| {
			roots.get(server).unwrap()
		});
		garden.app.world_mut().entity_mut(root).insert(club);
		let ada = garden.connect(None).await;
		garden.sign_in(ada, "ada").await;
		garden.click(ada, "Plan").await;
		garden.shows(ada, "plan harvest").await;
		garden.click(ada, "Task").await;
		garden.shows(ada, "task dig").await;
		// a page opened since reads it all again, as nobody and as no member
		let other = garden.connect(None).await;
		garden.shows(other, "task dig").await;
		garden.frame(other).xnot().xpect_contains("harvest");
		garden.sign_in(other, "ben").await;
		garden.shows(other, "task dig").await;
		garden.frame(other).xnot().xpect_contains("harvest");
	}

	/// A server whose package asks nobody for their space fails as it
	/// starts, naming what is missing.
	#[beet_core::test]
	async fn refuses_a_package_asking_for_no_space() {
		let mut app = ssh_tui_live_app();
		let entry = FILES[0].1.replace("<AtprotoSignInRoutes space=true/>", "");
		test_package::load_own_files(app.world_mut(), &[
			("main.bsx", &entry),
			FILES[1],
			FILES[2],
		])
		.await;
		let server =
			app.world_mut().query_once::<(Entity, &SshTuiServer)>()[0].0;
		app.world_mut()
			.run_async_local_then(async move |world| {
				SshSignIn::open(&world.entity(server)).await
			})
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("space=true");
	}
}
