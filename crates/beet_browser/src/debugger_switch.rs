use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;
use beet_ui::prelude::*;

/// Says that the user has stopped this extension's debugger, `Cancel` on the
/// bar its browser shows, with a button that starts it again. Nothing where it
/// runs, or where the extension has none.
///
/// ```bsx
/// <DebuggerSwitch start_debugger_route="debugger/start"/>
/// ```
#[template]
pub fn DebuggerSwitch(
	/// The path of the scene's [`StartDebugger`].
	#[prop(required)]
	start_debugger_route: FwdPath,
) -> impl Bundle {
	match DebuggerSwitch::is_stopped() {
		true => rsx! {
			<form method="post" action={start_debugger_route.with_leading_slash()}>
				<p>"You stopped this extension's debugger. It carries on without what the debugger gave it."</p>
				<button {Classes::new([classes::BTN, classes::BTN_OUTLINED])}>"Start it again"</button>
			</form>
		},
		false => rsx! {},
	}
}

impl DebuggerSwitch {
	#[cfg(all(target_arch = "wasm32", feature = "debugger"))]
	fn is_stopped() -> bool {
		crate::extension::ExtensionApi::debugger() == Some(false)
	}

	#[cfg(not(all(target_arch = "wasm32", feature = "debugger")))]
	fn is_stopped() -> bool { false }
}

/// Lets this extension use its debugger again, which its user stopped, and
/// answers the panel's first page. Its user's alone to ask ([`UserAlone`]).
///
/// ```bsx
/// <Route path="debugger/start" {StartDebugger}/>
/// ```
#[action(exchange)]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(HttpMethod = HttpMethod::Post, UserAlone)]
pub async fn StartDebugger(
	_cx: ActionContext<RequestParts>,
) -> Result<Response> {
	StartDebugger::start().await?;
	Response::see_other("/").xok()
}

impl StartDebugger {
	#[cfg(all(target_arch = "wasm32", feature = "debugger"))]
	async fn start() -> Result {
		// a browser's promise stays on its one thread
		send_wrapper::SendWrapper::new(
			crate::extension::ExtensionApi::set_debugger_stopped(false),
		)
		.await
	}

	#[cfg(not(all(target_arch = "wasm32", feature = "debugger")))]
	async fn start() -> Result { bevybail!("this runtime has no debugger") }
}
