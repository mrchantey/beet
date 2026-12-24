//! Plugin and utilities for running Bevy-based HTTP servers.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;

/// Plugin for running Bevy HTTP servers.
///
/// Sets up the async runtime needed for action-based exchange handling,
/// registers reflection for the server component and event types, and under
/// `std` warns of an [`HttpServer`] nothing boots. Builds on no_std, so an
/// embedded entry declares its own `<HttpServer {CallOnReady}>`. The
/// [`HttpServer`] backend is chosen at first start
/// ([`HttpServer::try_install_default_backend`]).
#[derive(Default)]
pub struct ServerPlugin;

impl Plugin for ServerPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<AsyncPlugin>()
			.register_type::<CliServer>()
			.register_type::<HttpServer>()
			.register_type::<ServerLimits>()
			.register_type::<Listening>()
			// the markup load verb, so an `<HttpServer>` entry, a `{CallOnReady}`
			// script or behavior scene resolves it.
			.register_type::<CallOnReady>()
			.register_type::<OutcomeOverload>()
			// the markup start verb: it observes its own entity's
			// `StartRunning<Request>`, delivered when a run root declares the
			// start sweep. That declaration is registered here, instantiated for
			// the start verb's event, so a root authors `{SweepDescendants}`.
			.register_type::<CallOnStart>()
			.register_type::<SweepDescendants<StartRunning<Request>>>()
			// the strict url space every `CliServer` requires
			.register_type::<RejectUnknownParams>()
			// what each server reads off its start request, inherited by every
			// route beneath it
			.install((
				SubtreeParams::declare_on::<CliServer, (CliParams, BootParams)>(
				),
				SubtreeParams::declare_on::<
					HttpServer,
					(BootParams, ServerParams),
				>(),
			));

		// a scene's `$param:` binding lists its param where the launch request
		// arrives, for `--help` and `RejectUnknownParams`
		app.add_observer(declare_launch_param);

		// the listener's certificate, std's alone like its tls module
		#[cfg(feature = "std")]
		app.register_type::<Tls>();

		// the repl reads a real stdin on a background thread, so it exists only
		// where there is one.
		#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
		app.register_type::<ReplServer>();

		// a start whose `--server` selected no facet fails the call in the
		// `RunningSet` itself, so there is no server-layer check to register here.

		// the process exits when `CallOnReady` writes `AppExit` for the one-shot
		// it resolves; a long-running server never resolves its boot call, so its
		// parked `Running<Response>` holds the run open with no refcount.

		// per-request logging: log each exchange's method/path/status/duration on
		// completion. std-only, since [`ExchangeStats`] (the request counter the
		// observer increments) backs the std [`HttpServer`] requirement.
		#[cfg(feature = "std")]
		app.add_observer(exchange_stats);

		// a server spawned with nothing to call it says so, rather than
		// staying silent, where a clock times its grace
		#[cfg(feature = "std")]
		app.init_resource::<BootWatch>().add_systems(
			PostUpdate,
			BootWatch::watch.run_if(resource_exists::<Time<Real>>),
		);
	}
}

#[cfg(test)]
mod boot_check_test {
	use crate::prelude::*;
	use crate::server::http_server::tests::call_and_park;
	use crate::server::http_server::tests::stub_server;
	use beet_core::prelude::*;

	/// A `--server` naming nothing this entry declares must exit, not park the
	/// process on a `Running` no server will ever resolve. The set itself fails
	/// the call, naming every declared facet.
	#[beet_core::test]
	async fn unselected_boot_exits() {
		let log = Store::<Vec<&'static str>>::default();
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ServerPlugin));
		let entity = app.world_mut().spawn(stub_server(0, log)).id();
		app.world_mut().entity_mut(entity).run_async_local(
			|server| async move {
				CallOnReady::call(
					server,
					Request::from_cli_str("--server=nonexistent"),
				)
				.await
			},
		);
		app.run_async().await.xpect_eq(AppExit::error());
		log.get().xpect_eq(Vec::<&'static str>::new());
	}

	/// Two servers spread on one entity add to the one [`RunningSet`], so a single
	/// call starts both rather than either clobbering the other's slot.
	#[beet_core::test]
	async fn starts_every_declared_server() {
		let log = Store::<Vec<&'static str>>::default();
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ServerPlugin));
		let (channel_server, client) = ChannelHttpServer::new();
		let entity = app
			.world_mut()
			.spawn((stub_server(0, log), channel_server, children![
				exchange_ext::handler(|cx| {
					Response::ok().with_body(cx.take().body)
				})
			]))
			.id();
		call_and_park(&mut app, entity, Request::get("/"));
		// the http facet started ..
		app_ext::update_until(&mut app, |_| log.len() >= 1)
			.await
			.xpect_true();
		// .. and so did the channel facet, which now serves a round trip
		let response = AsyncRunner::poll_and_update(
			app.world().resource::<AsyncSpawner>().clone(),
			|| {
				app.update();
			},
			client.request(Request::post("/echo").with_body("hello")),
		)
		.await
		.unwrap();
		response.text().await.unwrap().xpect_eq("hello");
	}
}

#[cfg(test)]
#[cfg(all(
	feature = "server",
	feature = "ureq",
	not(feature = "lambda"),
	not(target_arch = "wasm32")
))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	// #[ignore = "flaky with all features?"]
	async fn http_server() {
		let server = HttpServer::bind_loopback(HttpServer::start_mini_on);
		let url = server.0.local_url();
		let _handle = std::thread::spawn(|| {
			let mut app = App::new();
			app.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin));
			// the server owns the boot, its dispatch host is the child
			app.world_mut()
				.spawn((server, children![exchange_ext::handler(|_| {
					Response::ok().with_body("hello")
				})]));
			app.run();
		});
		time_ext::sleep_millis(200).await;
		for _ in 0..10 {
			Request::post(&url)
				.send()
				.await
				.unwrap()
				.into_result()
				.await
				.unwrap()
				.text()
				.await
				.unwrap()
				.xpect_eq("hello");
		}
	}
}
