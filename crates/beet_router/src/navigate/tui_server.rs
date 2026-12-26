//! The live-TUI server entry: boots a navigable terminal surface on a router
//! entity.

use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// A live-TUI server adding a facet to its entity's [`RunningSet`] with its
/// router as a child: the facet whose `--server` selects `"tui"` boots the
/// navigable terminal surface. The interactive sibling of the one-shot [`CliServer`].
///
/// A long-running server: it never resolves the parked call, so the entity's
/// [`Running<Response>`](beet_action::prelude::Running) parks the process up. The
/// facet wires the live host: a [`StdioTerminal`] paired with a [`PageHost::bundle`]
/// buffer, plus an in-world [`Navigator`] pointed at this router, started at the
/// request path (`-- docs/design/form`, default home `/`). The surface is the
/// session's own layer ([`SessionTheme`]): `--color-scheme=light|dark` and the
/// keys `--theme.<key>=<color>` seed its theme, worn on every page it shows
/// and by no other session, the scope's [`Theme`] left as it is. The surface then runs
/// persistently, repainting reactively as navigation and input change the page;
/// the `CharcellTuiPlugin` loop drives it and Ctrl+c exits. On the shutdown
/// signal it despawns that host, so the terminal does not outlive the run.
///
/// Reusable: any runtime gets a live TUI by adding the live plugins
/// ([`CharcellTuiPlugin`], [`NavigatorPlugin`], [`PageHostPlugin`]) and spreading
/// this on its server root, then booting it.
#[derive(Component, Reflect)]
#[reflect(Default, Component)]
#[component(on_add = hook_ext::component_hook(TuiServer::add_facet))]
pub struct TuiServer {
	/// Whether a bare `beet` (no `--server`) boots this server. `true` by default,
	/// so an entry declaring a single [`TuiServer`] needs no flag; clear it on a
	/// server that should boot only when `--server=tui` names it explicitly.
	pub default_boot: bool,
}

impl Default for TuiServer {
	fn default() -> Self { Self { default_boot: true } }
}

impl TuiServer {
	/// This server's [`RunningSet`] facet: spawn the live host, hold it open until
	/// the shutdown signal, then despawn it.
	fn add_facet(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		// selection is read once here, when the server is declared, so the facet
		// decides without a world access.
		let default_boot = self.default_boot;
		move |entity: &mut EntityCommands| {
			RunningSet::<Request, Response>::add(
				entity,
				"tui",
				move |request: &Request| {
					ServerFilter::selects(request.params(), "tui", default_boot)
				},
				|entity, request, shutdown| {
					// the future owns what it needs, so nothing borrows the input
					// past this call; a start request is argv-shaped and carries no
					// body, so cloning the parts is the whole copy.
					let parts = request.request_parts().clone();
					Box::pin(LocalSurface::serve(
						entity,
						parts,
						shutdown,
						Self::spawn_terminal,
					))
				},
			);
		}
	}

	/// A stdio terminal paired with the buffer its page is painted in
	/// (rendered together by `render_terminal`), a child of the server so it
	/// goes with it, as an ssh session's surface goes with its connection.
	fn spawn_terminal(world: &mut World, server: Entity) -> Entity {
		world
			.spawn((
				StdioTerminal::default(),
				PageHost::bundle(DoubleBuffer::new(terminal_ext::size())),
				ChildOf(server),
			))
			.id()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A live terminal's routes take the session's theme keys beside its
	/// scheme, so `--help` lists each.
	#[beet_core::test]
	async fn help_lists_the_session_theme() {
		assert_help_lists_theme(TuiServer {
			default_boot: false,
		})
		.await;
	}

	/// An ssh server's sessions take the same keys.
	#[cfg(feature = "ssh")]
	#[beet_core::test]
	async fn ssh_help_lists_the_session_theme() {
		assert_help_lists_theme(SshTuiServer {
			default_boot: false,
			..default()
		})
		.await;
	}

	/// The help of a route `server` serves lists every session key.
	async fn assert_help_lists_theme(server: impl Bundle) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let server = world
			.spawn((server, children![(Router::with_defaults(), children![
				render_action::fixed_func_route("alpha", || {
					rsx! { <p>"Alpha page"</p> }
				})
			])]))
			.flush();
		let router = world.entity(server).get::<Children>().unwrap()[0];
		world
			.entity_mut(router)
			.exchange(
				Request::from_cli_str("alpha --help")
					.with_header::<header::Accept>(vec![MediaType::Markdown]),
			)
			.await
			.unwrap_str()
			.await
			.xpect_contains("theme.primary")
			.xpect_contains("theme.neutral-light")
			.xpect_contains("color-scheme");
	}
}
