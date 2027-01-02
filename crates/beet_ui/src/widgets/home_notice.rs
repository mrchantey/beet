//! [`HomeNotice`]: the box saying which of a user's settings are on this device
//! alone, over the page.
use super::toast::overlay_style;
use crate::prelude::*;
use crate::style::Length;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// Over the page on every surface its runtime shows while the account's server
/// refuses any of the user's settings ([`HomeUnsynced`]), which work here and
/// reach no other device of theirs. It goes once each is synced, never for a
/// sync alone, or as the user closes it, until the next page.
///
/// The runtime's own, drawn by no page, since the settings are the user's and
/// not the package's.
#[derive(Debug, Component)]
pub(super) struct HomeNotice {
	/// The home it speaks of.
	home: Entity,
}

impl HomeNotice {
	/// The class the box carries.
	const CLASS: ClassName = ClassName::new_static("home-notice");

	/// Observer: say so on every surface shown, in place of what was said.
	fn told(
		ev: On<Insert<HomeUnsynced>>,
		homes: Query<&HomeUnsynced>,
		surfaces: Query<Entity, With<SurfaceRefs>>,
		notices: Query<(Entity, &Self)>,
		mut commands: Commands,
	) -> Result {
		let home = ev.event_target();
		Self::close_all(home, &notices, &mut commands);
		for surface in surfaces.iter() {
			Self::draw(&mut commands, surface, home, homes.get(home)?);
		}
		OK
	}

	/// Observer: say so on a surface as its page is bound.
	fn surface_bound(
		ev: On<Insert<SurfaceRefs>>,
		homes: Query<(Entity, &HomeUnsynced)>,
		notices: Query<(&Self, &ChildOf)>,
		mut commands: Commands,
	) {
		let surface = ev.event_target();
		for (home, unsynced) in homes.iter().filter(|(home, _)| {
			!notices.iter().any(|(notice, parent)| {
				notice.home == *home && parent.parent() == surface
			})
		}) {
			Self::draw(&mut commands, surface, home, unsynced);
		}
	}

	/// Observer: every one is synced, or the account is signed out.
	fn synced(
		ev: On<Remove<HomeUnsynced>>,
		notices: Query<(Entity, &Self)>,
		mut commands: Commands,
	) {
		Self::close_all(ev.event_target(), &notices, &mut commands);
	}

	fn close_all(
		home: Entity,
		notices: &Query<(Entity, &Self)>,
		commands: &mut Commands,
	) {
		for (entity, _) in
			notices.iter().filter(|(_, notice)| notice.home == home)
		{
			commands.entity(entity).try_despawn();
		}
	}

	fn draw(
		commands: &mut Commands,
		surface: Entity,
		home: Entity,
		unsynced: &HomeUnsynced,
	) {
		commands.spawn((
			ChildOf(surface),
			Self { home },
			overlay_style((
				crate::style::properties::InsetLeft,
				Length::Rem(1.),
			)),
			rsx! {
				<div role="status" {Classes::new([Self::CLASS])}>
					<p>{Self::message(unsynced)}</p>
					<button type="button" {OnSpawn::observe(Self::close)}>"Close"</button>
				</div>
			},
		));
	}

	fn message(unsynced: &HomeUnsynced) -> String {
		format!(
			"Some of your settings are on this device alone: {}.",
			unsynced
				.reasons()
				.map(|reason| reason.trim_end_matches('.'))
				.collect::<Vec<_>>()
				.join("; ")
		)
	}

	/// The user closed it.
	fn close(
		ev: On<PointerUp>,
		notices: AncestorQuery<(Entity, &'static Self)>,
		mut commands: Commands,
	) {
		if let Ok((entity, _)) = notices.get(ev.event_target()) {
			commands.entity(entity).try_despawn();
		}
	}
}

/// Draws a [`HomeNotice`] while any setting is on this device alone.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct HomeNoticePlugin;

impl Plugin for HomeNoticePlugin {
	fn build(&self, app: &mut App) {
		app.add_observer(HomeNotice::told)
			.add_observer(HomeNotice::surface_bound)
			.add_observer(HomeNotice::synced);
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	const THEME: Nsid = nsid!("org.beet.ui.theme");
	const SAID: &str = "Some of your settings are on this device alone: ";

	/// Each time a page says settings are on this device alone.
	fn said(world: &mut World) -> usize {
		world
			.query_once::<&Value>()
			.into_iter()
			.filter(|value| value.to_string().contains(SAID))
			.count()
	}

	/// A setting the account's server refuses is said to be on this device
	/// alone, on each page, through a sync that reaches no server, until one
	/// takes it.
	#[beet_core::test]
	async fn says_a_setting_is_on_this_device_alone() {
		let tables = || TableStore::new(InMemoryTableStore::new());
		let kept = tables();
		let server = FaultyTableStore::over(kept.clone());
		let fail = |fault: Option<TableFault>| {
			for op in [TableOp::Put, TableOp::Apply] {
				server.set_fault(op, fault);
			}
		};
		let mut world = (
			AsyncPlugin,
			TemplatePlugin,
			RecordPlugin,
			BsxDefaultsPlugin,
			StorePlugin,
			SceneStorePlugin,
		)
			.into_world();
		let show = |world: &mut World| {
			let surface = world.spawn_empty().id();
			world.spawn(SurfaceRef(surface));
			world.flush();
		};
		show(&mut world);
		world.global_mut().insert((tables(), HomeTableStore));
		AsyncRunner::settle_async_tasks(&mut world).await;
		world.global_mut().insert((
			Pds::new(EmulatorPds::temp()),
			AccountHomeTables(TableStore::new(server.clone())),
			UserAccount {
				did: Did::parse("did:plc:xfhml5eyathkdgloyiresv4d")
					.unwrap()
					.xsome(),
				..default()
			},
		));
		world
			.global_mut()
			.trigger(|entity| UserAccountChanged { entity });
		AsyncRunner::settle_async_tasks(&mut world).await;
		said(&mut world).xpect_eq(0);

		let set = async |world: &mut World, scheme: &str| {
			let home = world.global().get::<TableStore>().unwrap().clone();
			Records::user(tables())
				.with_home(home)
				.put_home(&THEME, value!({ "scheme": scheme }))
				.await
				.unwrap();
			AsyncRunner::settle_async_tasks(world).await;
		};
		fail(Some(TableFault::Limit));
		set(&mut world, "Dark").await;
		kept.scan_all(THEME.as_str(), default())
			.await
			.unwrap()
			.xpect_empty();
		said(&mut world).xpect_eq(1);
		show(&mut world);
		said(&mut world).xpect_eq(2);

		fail(Some(TableFault::Unavailable));
		set(&mut world, "Light").await;
		said(&mut world).xpect_eq(2);

		fail(None);
		set(&mut world, "Dark").await;
		kept.scan_all(THEME.as_str(), default())
			.await
			.unwrap()
			.len()
			.xpect_eq(1);
		said(&mut world).xpect_eq(0);
	}
}
