use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;
use beet_ui::prelude::*;

/// Says that the user has stopped this extension's debugger, `Cancel` on the
/// bar its browser shows, with a button that starts it again by the scene's
/// [`StartDebugger`] route. Nothing where it runs, or where the extension has
/// none.
///
/// ```bsx
/// <DebuggerSwitch start="debugger/start"/>
/// ```
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::entity_hook(DebuggerSwitch::show))]
pub struct DebuggerSwitch {
	/// The path of the [`StartDebugger`] it is started again at.
	pub start: FwdPath,
}

impl DebuggerSwitch {
	/// Fill it as the debugger is now, on add since each request adds its own.
	fn show(entity: &mut EntityCommands) {
		if !Self::is_stopped() {
			return;
		}
		entity.queue(|mut entity: EntityWorldMut| -> Result {
			let start = &entity.get_or_else::<Self>()?.start;
			if start.is_empty() {
				bevybail!(
					"`<DebuggerSwitch/>` posts nowhere: give `start` the path of the scene's `{{StartDebugger}}` route"
				);
			}
			let start = start.with_leading_slash();
			entity.with_child(rsx! {
				<form method="post" action=start>
					<p>"You stopped this extension's debugger. It carries on without what the debugger gave it."</p>
					<button {Classes::new([classes::BTN, classes::BTN_OUTLINED])}>"Start it again"</button>
				</form>
			});
			Ok(())
		});
	}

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
