//! [`LocalDevice`]: what the device of whoever is at this process's own
//! terminal or window keeps for them.
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Keeps what whoever is at this process's own terminal or window saves on
/// their device, for each package it opens ([`DeviceSpaces`]), signed in or
/// not, while the process is theirs alone ([`SoleUser`]).
///
/// One that serves anybody else shows its pages to them too, so nothing of
/// theirs is ever kept here, the surface beside it keeping its session
/// alone. A server started later closes what was open.
pub(crate) struct LocalDevice;

impl LocalDevice {
	/// Keep what whoever is at the surface saves on their device, before
	/// their first page, where the process is theirs alone. With nowhere to
	/// keep it, it lasts their session.
	pub(crate) async fn open(world: &AsyncWorld) {
		match DeviceSpaces::terminal() {
			Ok(spaces) => Self::open_with(world, spaces).await,
			Err(err) => warn!("this device keeps nothing saved here: {err}"),
		}
	}

	/// See [`open`](Self::open), kept in `spaces`.
	async fn open_with(world: &AsyncWorld, spaces: DeviceSpaces) {
		world
			.with(move |world: &mut World| {
				if world.with_state::<SoleUser, _>(|user| user.is_served()) {
					world.global_mut().insert(spaces);
				}
			})
			.await;
	}

	/// System: let go of the device once the process serves anybody else,
	/// what it keeps left there for a process of their own.
	pub(crate) fn close(
		user: SoleUser,
		spaces: Populated<Entity, With<DeviceSpaces>>,
		mut commands: Commands,
	) {
		if user.is_served() {
			return;
		}
		warn!(
			"this process now serves others, so what whoever is at its own \
			 terminal or window saves is kept for the session alone: open one \
			 of their own with `--server=tui` or `--server=window`"
		);
		for entity in spaces.iter() {
			commands.entity(entity).remove::<DeviceSpaces>();
		}
		commands.queue(SceneLayers::refresh);
	}
}

#[cfg(all(test, feature = "compile"))]
pub(super) mod test {
	use super::*;
	use crate::launch::test_package;
	use crate::prelude::*;
	use beet_action::prelude::*;

	const SETTINGS: &str = r#"<Package name="garden" version="0.1.0"/>
<Collection name="org.beet.beetmania.settings">
	<StringField name="motto" default="none"/>
</Collection>
<Router/>"#;

	/// The package opened at a terminal whose device keeps it in `folders`,
	/// beside a server of `label` where given.
	async fn terminal(
		folders: &BlobStore,
		label: Option<&'static str>,
	) -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let files = test_package::store(&[("main.bsx", SETTINGS)]).await;
		let root = test_package::load(&mut world, &files).await;
		if let Some(label) = label {
			serve(&mut world, label).await;
		}
		let spaces = DeviceSpaces::new(folders.clone());
		world
			.run_async_local_then(async move |world| {
				LocalDevice::open_with(&world, spaces).await
			})
			.await;
		world.update_local();
		(world, root)
	}

	/// Run a server of `label` until it is up, parked as each long-running one
	/// is and binding nothing.
	pub async fn serve(world: &mut World, label: &'static str) {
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

	fn has_tables(world: &World, root: Entity) -> bool {
		world.entity(root).contains::<DeviceTables>()
	}

	/// A process serving nobody else keeps what is saved at it, signing
	/// nobody in, and lets go once it serves others.
	#[beet_core::test]
	async fn keeps_for_its_own_terminal() {
		let folders = BlobStore::temp();
		let (mut world, root) = terminal(&folders, Some("tui")).await;
		has_tables(&world, root).xpect_true();
		serve(&mut world, "ssh").await;
		world.update_local();
		has_tables(&world, root).xpect_false();
	}

	/// A process serving others keeps nothing on its device from the start.
	#[beet_core::test]
	async fn keeps_nothing_beside_a_server() {
		let folders = BlobStore::temp();
		let (world, root) = terminal(&folders, Some("ssh")).await;
		has_tables(&world, root).xpect_false();
	}
}
