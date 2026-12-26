//! [`SshSignIn`]: people connected over ssh signing in as themselves.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Beside an [`SshTuiServer`]: whoever connects may sign in to their own
/// account, so what they save is kept in their own space for the package and
/// is there the next time they connect. Without it everyone connected is a
/// visitor, whose saves go as they disconnect.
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
/// - **What is kept is the sign in alone**, where they ask for it to be: for
///   their key and this package, for two weeks at most, granting their space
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
		let scope = SignInScope::of(server).await?;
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
	/// first page, a visitor where nothing is kept for it. What fails is told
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
				let sign_in = world
					.get_mut::<SshSignInKeep>(server)?
					.sign_in(site, key.as_ref())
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
			warn!("a connected user's account did not open: {err}");
			let failure = SmolStr::new(err.to_string()).xsome();
			surface
				.with(move |mut surface: EntityWorldMut| {
					UserAccount {
						failure,
						..default()
					}
					.land(&mut surface);
				})
				.await
				// they left
				.ok();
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
	/// The sign in the connections of each key share, by its folder.
	shared: HashMap<SmolStr, UserSignIn>,
}

impl SshSignInKeep {
	/// How often what lapsed is let go of.
	const SWEEP_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

	/// Keep each sign in in `store`, a folder for each key.
	pub(crate) fn new(store: UserSecretStore) -> Self {
		Self {
			store,
			handles: default(),
			shared: default(),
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
	/// they proved one and shared with its every other connection.
	fn sign_in(
		&mut self,
		site: Option<SmolStr>,
		key: Option<&SshKeyId>,
	) -> UserSignIn {
		self.shared.retain(|_, sign_in| !sign_in.is_unshared());
		let folder = key.map(|key| SmolStr::from(key.file_name()));
		let kept = folder.clone().map(|folder| {
			SecretStore::new(self.store.clone().with_folder(folder))
		});
		let sign_in = UserSignIn::connected(site, kept)
			.with_handles(self.handles.clone());
		let Some(folder) = folder else {
			return sign_in;
		};
		let sign_in = match self.shared.get(&folder) {
			Some(shared) => sign_in.sharing(shared),
			None => sign_in,
		};
		self.shared.insert(folder, sign_in.clone());
		sign_in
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
		for (key, store) in folders {
			if let Err(err) = keep.sweep_folder(&key, store).await {
				warn!(
					"the sign in kept for the key `{key}` does not read: {err}"
				);
			}
		}
		true
	}

	/// Let go of the sign in of `key`, kept in `store`, where it lapsed,
	/// telling each connection of the key.
	async fn sweep_folder(
		&self,
		key: &SmolStr,
		store: UserSecretStore,
	) -> Result {
		match self.shared.get(key).filter(|shared| !shared.is_unshared()) {
			Some(shared) => shared.sweep_lapsed().await.map(drop),
			None => {
				let kept = SecretStore::new(store.clone());
				match UserSignIn::terminal(kept).sweep_lapsed().await? {
					true => OK,
					false => store.remove_folder(),
				}
			}
		}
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

	struct Garden {
		app: App,
		/// The clients, in a world of their own.
		people: App,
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
	}

	impl Garden {
		/// A garden whose users are the accounts `names`.
		async fn serve(names: &[&str]) -> Self {
			let did = |name: &str| {
				Did::parse(&format!("did:plc:{name:a<24}")).unwrap()
			};
			let host = TestPds::spawn(did(names[0])).await;
			for name in names {
				let did = did(name);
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
				FILES,
				PackageStore,
			)
			.await;
			let server =
				app.world_mut().query_once::<(Entity, &SshTuiServer)>()[0].0;
			let scope = app
				.world_mut()
				.with_state::<SignInScope, _>(|scope| scope.get(server))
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
			app.world_mut().entity_mut(server).run_async_local(
				async |server: AsyncEntity| -> Result {
					server
						.call::<Request, Response>(Request::from_cli_str(
							"/serve --path=beds --server=ssh --ssh-port=0",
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
			let began = Instant::now();
			loop {
				self.app.update();
				self.people.update();
				if let Some(out) = found(self) {
					return out;
				}
				if began.elapsed() > Duration::from_secs(20) {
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
			let client = self
				.people
				.world_mut()
				.spawn_empty()
				.observe_any(|ev: On<SshRecv>, mut commands: Commands| {
					if !matches!(ev.event().inner(), SshEvent::Connect) {
						return;
					}
					let pty = RequestPty {
						terminal: "xterm".into(),
						window: SshWindowSize {
							cells: UVec2::new(100, 30),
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
			let connection = Connection { client, surface };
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

		/// The button of `words` on `connection`'s page, by its text or label.
		fn button(&mut self, connection: Connection, words: &str) -> Entity {
			self.app.world_mut().with_state::<(
				Query<(Entity, &Element)>,
				SurfaceQuery,
				RenderTreeQuery,
				ElementQuery,
				Query<&Value>,
			), _>(
				|(buttons, surfaces, tree, elements, values)| {
					buttons
						.iter()
						.filter(|(entity, element)| {
							element.tag() == "button"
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
						.unwrap_or_else(|| panic!("no `{words}` button"))
				},
			)
		}

		/// Click `words` with the client's own mouse.
		async fn click(&mut self, connection: Connection, words: &str) {
			let button = self.button(connection, words);
			let cell = cell_of(&mut self.app, connection.surface, button)
				.expect("the button is painted");
			let (col, row) = (cell.x as u32, cell.y as u32);
			for bytes in [
				sgr(35, col, row, true),
				sgr(0, col, row, true),
				sgr(0, col, row, false),
			] {
				self.people
					.world_mut()
					.entity_mut(connection.client)
					.trigger_target(SshSend(SshEvent::Data(bytes.into())));
			}
		}

		/// Water the beds, the page then counting `count` times.
		async fn water(&mut self, connection: Connection, count: usize) {
			self.click(connection, "Water").await;
			self.shows(connection, &format!("Watered {count} times"))
				.await;
		}

		fn scheme(&mut self, connection: Connection) -> ColorScheme {
			let button = self.button(connection, "Water");
			self.app
				.world_mut()
				.with_state::<UserTonesQuery, _>(|tones| {
					tones.theme(button).unwrap().scheme
				})
		}

		fn user(&self, connection: Connection) -> Option<Did> {
			self.app
				.world()
				.get::<UserAccount>(connection.surface)
				.and_then(|account| account.did.clone())
		}

		/// Begin signing in as `name`, answering the line their browser shows
		/// once they approve.
		async fn approve(
			&mut self,
			connection: Connection,
			name: &str,
		) -> String {
			let page = self.button(connection, "Water");
			let (event, _) = SignIn::new(page, format!("{name}.pds.example"));
			self.app.world_mut().trigger(event);
			let consent = self
				.until("a link to approve at", |garden| {
					garden
						.app
						.world()
						.get::<UserAccount>(connection.surface)
						.and_then(|account| account.consent.clone())
				})
				.await;
			let landed = TestPds::approve(consent.to_string())
				.await
				.unwrap()
				.unwrap();
			landed.as_str().xpect_starts_with(&format!(
				"{SITE}{}#",
				OAuthPublic::TERMINAL_CALLBACK_PATH
			));
			landed[landed.find('#').unwrap()..].to_string()
		}

		/// Paste `answer` on `connection`'s page.
		async fn paste(
			&mut self,
			connection: Connection,
			answer: &str,
			keep: bool,
		) -> Result {
			let page = self.button(connection, "Water");
			let (event, outcome) = AnswerSignIn::new(page, answer, keep);
			let world = self.app.world_mut();
			world.trigger(event);
			let told: Store<Vec<Result<(), String>>> = default();
			world
				.commands()
				.queue_async_local(async move |_: AsyncWorld| {
					told.push(
						outcome.wait().await.map_err(|err| err.to_string()),
					);
					OK
				});
			self.until("the answer to be taken", |_| told.get().pop())
				.await
				.map_err(|err| bevyhow!("{err}"))
		}

		async fn sign_in(&mut self, connection: Connection, name: &str) {
			let answer = self.approve(connection, name).await;
			self.paste(connection, &answer, true).await.unwrap();
			self.user(connection).xpect_some();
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
		garden.click(ada, "Toggle color scheme").await;
		garden
			.until("the scheme to change", |garden| {
				(garden.scheme(ada) == ColorScheme::Light).then_some(())
			})
			.await;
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
		garden
			.paste(other, &answer, true)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("not the answer");
		garden.user(other).xpect_none();
		garden.shows(other, "Watered 0 times").await;

		garden.paste(ada, &answer, true).await.unwrap();
		garden.user(ada).xpect_some();
		garden.shows(ada, "Watered 1 times").await;
		garden.hang_up(ada).await;
		let ada = garden.connect(Some(&key)).await;
		garden.shows(ada, "Watered 1 times").await;

		// signed out at one connection, out at each of the key's
		let beside = garden.connect(Some(&key)).await;
		garden.user(beside).xpect_some();
		let page = garden.button(ada, "Water");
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
