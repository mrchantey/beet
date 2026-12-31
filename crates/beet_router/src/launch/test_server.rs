//! A server for a test of what a process serving somebody does.
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Run a server of `label`, parked as each long-running one is and binding
/// nothing.
pub(crate) fn start(world: &mut World, label: &'static str) -> Entity {
	let server = world.spawn_empty().id();
	RunningSet::<Request, Response>::add(
		&mut world.commands().entity(server),
		label,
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
	server
}

/// [`start`] a server of `label`, returning once it is up.
pub(crate) async fn serve(world: &mut World, label: &'static str) {
	let server = start(world, label);
	until_running(world, server).await;
}

/// [`serve`] one only the operator of the process reaches, as a terminal's is.
pub(crate) async fn serve_operator(world: &mut World, label: &'static str) {
	let server = start(world, label);
	OperatorServers::declare(&mut world.commands().entity(server), label);
	world.flush();
	until_running(world, server).await;
}

/// [`serve`] one that shows pages, as an http server does.
#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
pub(crate) async fn serve_pages(
	world: &mut World,
	label: &'static str,
) -> Entity {
	let server = start(world, label);
	PageServers::declare(&mut world.commands().entity(server), label);
	world.flush();
	until_running(world, server).await;
	server
}

async fn until_running(world: &mut World, server: Entity) {
	world
		.run_async_local_then(async move |world| {
			poll_ext::poll_async(async || {
				let is_running = world
					.with(move |world: &mut World| {
						world
							.get::<RunningSet<Request, Response>>(server)
							.is_some_and(|set| set.running().count() == 1)
					})
					.await;
				Ok(match is_running {
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				})
			})
			.await
		})
		.await
		.unwrap();
}
