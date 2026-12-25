use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// Says that the user has stopped this extension's debugger, `Cancel` on the
/// bar its browser shows, with a button that starts it again, beside a
/// [`StartDebugger`] in the same router. Nothing where it runs, or where the
/// extension has none.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::entity_hook(DebuggerSwitch::show))]
pub struct DebuggerSwitch;

impl DebuggerSwitch {
	/// Fill it as the debugger is now, on add since each request adds its own.
	fn show(entity: &mut EntityCommands) {
		if Self::is_stopped() {
			entity.with_child(rsx! {
				<form method="post" action=StartDebugger::PATH>
					<p>"You stopped this extension's debugger. It carries on without what the debugger gave it."</p>
					<button {Classes::new([classes::BTN, classes::BTN_OUTLINED])}>"Start it again"</button>
				</form>
			});
		}
	}

	#[cfg(all(target_arch = "wasm32", feature = "debugger"))]
	fn is_stopped() -> bool {
		crate::extension::ExtensionApi::debugger() == Some(false)
	}

	#[cfg(not(all(target_arch = "wasm32", feature = "debugger")))]
	fn is_stopped() -> bool { false }
}

/// Lets this extension use its debugger again, which its user stopped, and
/// answers the panel's first page. Its user's alone to ask: an agent is never
/// given this route.
///
/// Its path is its own rather than its scene's, since the form of a
/// [`DebuggerSwitch`] posts to it.
#[action(exchange)]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(
	HttpMethod = HttpMethod::Post,
	PathPartial = PathPartial::new(StartDebugger::PATH)
)]
pub async fn StartDebugger(
	_cx: ActionContext<RequestParts>,
) -> Result<Response> {
	StartDebugger::start().await?;
	Response::see_other("/").xok()
}

impl StartDebugger {
	/// Where it is asked.
	pub const PATH: &'static str = "/debugger/start";

	#[cfg(all(target_arch = "wasm32", feature = "debugger"))]
	async fn start() -> Result {
		// a browser's promise stays on its one thread
		send_wrapper::SendWrapper::new(
			crate::extension::ExtensionApi::stop_debugger(false),
		)
		.await
	}

	#[cfg(not(all(target_arch = "wasm32", feature = "debugger")))]
	async fn start() -> Result { bevybail!("this runtime has no debugger") }
}
