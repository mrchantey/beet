//! [`Status`], the runtime's own state at `/status`.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(feature = "tui")]
use beet_ui::prelude::*;

/// The runtime's state at `/status`, answered as the request accepts: a page
/// of its package fields, stage, uptime and request count for a person
/// (HTML, markdown, ANSI), and the same as data for a tool (`application/json`).
/// A load balancer's health check probes it, a `200` meaning the process
/// serves, and autoscaling may track its `active_sessions`.
///
/// Opted into where it is declared, like any other route, so a runtime
/// serves only what its entry names. Reads the [`RuntimeConfig`] resource.
///
/// ```bsx
/// <Route path="status" {Status}/>
/// ```
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component, Default)]
#[require(CacheHeaders = CacheHeaders::no_store())]
pub async fn Status(
	cx: ActionContext<Request>,
) -> Result<DataPage<StatusReport>> {
	let report = cx
		.caller
		.world()
		.with_state::<StatusReportParams, _>(|params| params.report())
		.await?;
	DataPage::new(&cx.caller, report.clone().page(), report).await
}

/// What [`Status`] answers: the package, the launch and the process, read
/// from the world as the request lands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusReport {
	/// `ok` while the process serves.
	pub status: SmolStr,
	/// The package's title.
	pub title: SmolStr,
	/// The package's description.
	pub description: SmolStr,
	/// The package's version, where it declares one.
	pub version: Option<SmolStr>,
	/// The launch's stage, ie `dev` or `prod`.
	pub stage: String,
	/// Seconds since the process started, `0` without a clock.
	pub uptime_secs: u64,
	/// Requests served, summed across every server.
	pub requests: u64,
	/// The live remote terminal sessions, one per SSH session.
	pub active_sessions: usize,
}

impl StatusReport {
	/// The report as a page.
	fn page(self) -> impl Bundle {
		let Self {
			title,
			description,
			version,
			stage,
			uptime_secs,
			requests,
			active_sessions,
			..
		} = self;
		let uptime = time_ext::pretty_print_duration(
			core::time::Duration::from_secs(uptime_secs),
		);
		rsx! {
			<article>
				<h1>"Status"</h1>
				<p>"Title: "{title}</p>
				<p>"Description: "{description}</p>
				{version.map(|version| rsx! { <p>"Version: "{version}</p> })}
				<p>"Stage: "{stage}</p>
				<p>"Uptime: "{uptime}</p>
				<p>"Requests: "{requests.to_string()}</p>
				<p>"Active sessions: "{active_sessions.to_string()}</p>
			</article>
		}
	}
}

/// The world a [`StatusReport`] reads: every input optional but the package,
/// so a bare world (no `TimePlugin`, nothing served yet) still answers.
#[derive(bevy::ecs::system::SystemParam)]
struct StatusReportParams<'w, 's> {
	config: Option<Res<'w, RuntimeConfig>>,
	time: Option<Res<'w, Time>>,
	servers: Query<'w, 's, &'static ExchangeStats>,
	#[cfg(feature = "tui")]
	sessions: Query<'w, 's, (), With<ChannelTerminal>>,
}

impl StatusReportParams<'_, '_> {
	fn report(&self) -> Result<StatusReport> {
		let RuntimeConfig {
			title,
			description,
			version,
			..
		} = self
			.config
			.as_deref()
			.cloned()
			.ok_or_else(|| bevyhow!("`Status` reads a `RuntimeConfig`"))?;
		#[cfg(feature = "tui")]
		let active_sessions = self.sessions.iter().count();
		#[cfg(not(feature = "tui"))]
		let active_sessions = 0;
		StatusReport {
			status: "ok".into(),
			title,
			description,
			version,
			stage: BootstrapConfig::get().stage.to_string(),
			uptime_secs: self
				.time
				.as_ref()
				.map(|time| time.elapsed().as_secs())
				.unwrap_or_default(),
			requests: self
				.servers
				.iter()
				.map(|stats| stats.request_count() as u64)
				.sum(),
			active_sessions,
		}
		.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use bevy::time::TimePlugin;

	fn world() -> World {
		let mut world = (AsyncPlugin, RouterPlugin, TimePlugin).into_world();
		world.insert_resource(pkg_config!());
		// a server that has already served two requests, summed into the count
		world.spawn(ExchangeStats::new(2));
		world
	}

	/// A person reads the runtime's state as a page.
	#[beet_core::test]
	async fn answers_a_page() {
		world()
			.spawn((Router, children![route::new("status", Status)]))
			.exchange(Request::get("status").with_accept(MediaType::Html))
			.await
			.unwrap_str()
			.await
			.xpect_contains("Status")
			.xpect_contains("beet_router")
			.xpect_contains("Uptime: ")
			.xpect_contains("Requests: 2");
	}

	/// A probe reads the same state as json, its status `ok`.
	#[beet_core::test]
	async fn answers_json() {
		world()
			.spawn((Router, children![route::new("status", Status)]))
			.exchange(Request::get("status").with_accept(MediaType::Json))
			.await
			.unwrap_str()
			.await
			.xpect_contains("\"status\": \"ok\"")
			.xpect_contains("\"requests\": 2")
			.xpect_contains("\"active_sessions\": 0");
	}

	/// Three [`ChannelTerminal`](beet_ui::prelude::ChannelTerminal)s stand in
	/// for three SSH sessions.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	async fn counts_active_sessions() {
		use beet_ui::prelude::*;
		let mut world = world();
		for _ in 0..3 {
			world.spawn(ChannelTerminal::new(TerminalConfig::default()).0);
		}
		world
			.spawn((Router, children![route::new("status", Status)]))
			.exchange(Request::get("status").with_accept(MediaType::Json))
			.await
			.unwrap_str()
			.await
			.xpect_contains("\"active_sessions\": 3");
	}

	/// A router serves only what it declares: no status, analytics or client
	/// channel route unless named.
	#[beet_core::test]
	async fn nothing_is_implicit() {
		let mut world = world();
		let root = world.spawn(Router::with_defaults()).flush();
		for path in ["status", "analytics", "__client_io"] {
			world
				.entity_mut(root)
				.exchange(Request::get(path))
				.await
				.status()
				.xpect_eq(StatusCode::NOT_FOUND);
		}
	}
}
