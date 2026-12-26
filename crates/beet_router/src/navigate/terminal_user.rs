//! [`TerminalUser`]: the account of whoever is at a terminal, or at a window.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Whether this process is one person's, whoever is at its terminal or its
/// window, whose
/// account ([`UserSignIn`]) and home ([`HomeTableStore`]) it then holds as a
/// browser holds its user's.
///
/// Both are on the global entity, where every page the process renders reads
/// them, so they are opened only where:
///
/// - the package signs its user in, declaring an `<AtprotoSignInRoutes/>`;
/// - every server running is the operator's own ([`OWN`](Self::OWN)). One
///   that serves anybody else, ie `--server=http,tui`, shows its pages to
///   them too, so the terminal beside it stays a visitor's.
///
/// A server started later closes them again.
#[derive(SystemParam)]
pub(crate) struct TerminalUser<'w, 's> {
	asks: Query<'w, 's, (), With<SignInAsks>>,
	servers: Query<'w, 's, &'static RunningSet<Request, Response>>,
}

impl TerminalUser<'_, '_> {
	/// The label of each server only the operator of the process reaches.
	const OWN: [&'static str; 4] = ["tui", "window", "cli", "repl"];

	/// Whether the package signs its user in and nobody else is served.
	fn is_one_person(&self) -> bool { !self.asks.is_empty() && self.is_own() }

	/// Whether every server running is the operator's own.
	fn is_own(&self) -> bool {
		self.servers
			.iter()
			.flat_map(RunningSet::running)
			.all(|label| Self::OWN.contains(&label.as_str()))
	}

	/// Open the account and home of whoever is at the terminal, before its
	/// first page, where the process is theirs alone. What fails is told to
	/// them ([`UserAccount::failure`]), a visitor from then on.
	pub(crate) async fn open(world: &AsyncWorld) -> Result {
		let is_theirs = world
			.with_state::<TerminalUser, _>(|user| user.is_one_person())
			.await;
		if !is_theirs {
			return OK;
		}
		Self::open_with(
			world,
			UserSignIn::terminal(UserSignIn::terminal_store()),
			HomeTableStore::terminal()?,
		)
		.await;
		OK
	}

	/// See [`open`](Self::open).
	async fn open_with(
		world: &AsyncWorld,
		sign_in: UserSignIn,
		home: (TableStore, HomeTableStore),
	) {
		let opened = sign_in.clone();
		world
			.with(move |world: &mut World| {
				world.global_mut().insert(home);
				world.insert_resource(opened);
			})
			.await;
		if let Err(err) = sign_in.restore(world).await {
			warn!("the user's account did not open: {err}");
			let failure = SmolStr::new(err.to_string()).xsome();
			world
				.with(move |world: &mut World| {
					UserAccount {
						failure,
						..default()
					}
					.land(world);
				})
				.await;
		}
	}

	/// System: close the account and home of a terminal once the process
	/// serves anybody else, before that server answers its first request.
	pub(crate) fn close(
		user: TerminalUser,
		sign_in: Res<UserSignIn>,
		mut commands: Commands,
	) {
		if user.is_own() || !sign_in.is_terminal() {
			return;
		}
		warn!(
			"this process now serves others, so its terminal's user is \
			 signed in to it no longer: open a terminal of their own with \
			 `--server=tui`"
		);
		commands.queue(|world: &mut World| {
			world.remove_resource::<UserSignIn>();
			UserSignIn::forget(world);
			world.global_mut().remove::<(HomeTableStore, TableStore)>();
		});
	}
}

#[cfg(all(test, feature = "compile", feature = "pds_host"))]
mod test {
	use super::*;
	use crate::launch::test_package;

	/// A package's terminal, its user kept in `store` and their home in
	/// memory.
	async fn terminal(
		host: &TestPds,
		store: &SecretStore,
		routes: &str,
	) -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world.insert_resource(host.resolver());
		let entry = format!(
			r#"<Package name="garden" version="0.1.0"/>
<Router>{routes}</Router>
<UserAccountControl/>"#
		);
		let files = test_package::store(&[("main.bsx", &entry)]).await;
		let root = test_package::load(&mut world, &files).await;
		let is_theirs =
			world.with_state::<TerminalUser, _>(|user| user.is_one_person());
		if is_theirs {
			let sign_in = UserSignIn::terminal(store.clone())
				.with_handles(host.handles())
				.with_resolver(host.resolver())
				.with_browser(|url| Box::pin(TestPds::approve(url)));
			let home =
				(TableStore::new(InMemoryTableStore::new()), HomeTableStore);
			world
				.run_async_local_then(async move |world| {
					TerminalUser::open_with(&world, sign_in, home).await
				})
				.await;
		}
		AsyncRunner::settle_async_tasks(&mut world).await;
		(world, root)
	}

	fn user(world: &World) -> Option<Did> {
		world
			.global()
			.get::<UserAccount>()
			.and_then(|account| account.did.clone())
	}

	/// Whoever is at a terminal signs in from its page, is signed in at
	/// their next one, and is let go once the process serves anybody else.
	#[beet_core::test]
	async fn signs_in_whoever_is_there() {
		let did = Did::parse("did:plc:cccccccccccccccccccccccc").unwrap();
		let host = TestPds::spawn(did.clone()).await;
		host.set_handle(&did, "bob.pds.example").await;
		let store = SecretStore::new(MemorySecretStore::default());
		let routes = "<AtprotoSignInRoutes home=true/>";

		let (mut world, root) = terminal(&host, &store, routes).await;
		user(&world).xpect_none();
		let (event, outcome) = SignIn::new(root, "bob.pds.example");
		world.entity_mut(root).trigger(|_| event);
		world
			.run_async_local_then(async move |_| outcome.wait().await)
			.await
			.unwrap();
		user(&world).xpect_eq(Some(did.clone()));
		world.global().contains::<AccountHomeTables>().xpect_true();

		let (mut world, _) = terminal(&host, &store, routes).await;
		user(&world).xpect_eq(Some(did));
		let server = world.spawn_empty().id();
		RunningSet::<Request, Response>::add(
			&mut world.commands().entity(server),
			"http",
			|_| true,
			|_, _, shutdown| {
				Box::pin(async move {
					shutdown.wait().await;
					OK
				})
			},
		);
		world.flush();
		world.entity_mut(server).run_async_local(
			async move |server: AsyncEntity| {
				server
					.call::<Request, Response>(Request::get("/"))
					.await
					.ok();
			},
		);
		// the server parks its task, so there is no settling to wait for
		world
			.run_async_local_then(async move |world| {
				poll_ext::poll_async(async || {
					let is_open = world
						.with(|world: &mut World| {
							world.contains_resource::<UserSignIn>()
						})
						.await;
					Ok(match is_open {
						true => ControlFlow::Continue(()),
						false => ControlFlow::Break(()),
					})
				})
				.await
			})
			.await
			.unwrap();
		user(&world).xpect_none();
		world.global().contains::<HomeTableStore>().xpect_false();
	}

	/// A package that signs nobody in opens nobody's account.
	#[beet_core::test]
	async fn opens_nothing_unasked() {
		let host = TestPds::spawn(
			Did::parse("did:plc:cccccccccccccccccccccccc").unwrap(),
		)
		.await;
		let store = SecretStore::new(MemorySecretStore::default());
		let (world, _) = terminal(&host, &store, "").await;
		world.contains_resource::<UserSignIn>().xpect_false();
	}
}
