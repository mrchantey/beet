//! [`RequestPrompt`]: the box a runtime asks its user in, over the page.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;
use core::marker::PhantomData;

/// The prompt a `Request` is answered by, a [`Notice`] on every surface its
/// runtime shows, so it covers no other, a terminal following each button as any link: what it asks,
/// and a button for each answer ([`UserRequest`]). Gone once the request is.
///
/// The runtime's own, drawn by no page, since what it asks about is the user's
/// and not the package's.
#[derive(Debug, Component)]
pub struct RequestPrompt<Request: UserRequest> {
	/// The entity carrying the request.
	pub asking: Entity,
	/// The surface it is shown on.
	surface: Entity,
	/// The request's type.
	_marker: PhantomData<fn() -> Request>,
}

impl<Request: UserRequest> RequestPrompt<Request> {
	/// Observer: draw a prompt on every surface shown as a request lands.
	fn requested(
		ev: On<Insert<Request>>,
		surfaces: Query<Entity, With<SurfaceRefs>>,
		mut commands: Commands,
	) {
		for surface in surfaces.iter() {
			Self::draw(&mut commands, surface, ev.event_target());
		}
	}

	/// Observer: draw each request waiting on a surface as its page is bound.
	fn surface_bound(
		ev: On<Insert<SurfaceRefs>>,
		requests: Query<Entity, With<Request>>,
		mut commands: Commands,
	) {
		for asking in requests.iter() {
			Self::draw(&mut commands, ev.event_target(), asking);
		}
	}

	/// Draw the request on `asking` on `surface`, once.
	fn draw(commands: &mut Commands, surface: Entity, asking: Entity) {
		commands.queue(move |world: &mut World| {
			let is_drawn = world
				.query_once::<&Self>()
				.into_iter()
				.any(|prompt| {
					prompt.asking == asking && prompt.surface == surface
				});
			if is_drawn || world.get_entity(surface).is_err() {
				return;
			}
			let Some((summary, agree, decline)) = world
				.get_entity(asking)
				.ok()
				.and_then(|entity| entity.get::<Request>())
				.map(|request| {
					(
						request.summary(),
						request.agree_words(),
						request.decline_words(),
					)
				})
			else {
				return;
			};
			let prompt = (
				Self {
					asking,
					surface,
					_marker: PhantomData,
				},
				rsx! {
					<div role="alertdialog" {Classes::new([ClassName::new_static(Request::CLASS)])}>
						<p>{summary}</p>
						<button type="button" {OnSpawn::observe(Self::agree)}>{agree}</button>
						" "<button type="button" {OnSpawn::observe(Self::decline)}>{decline}</button>
					</div>
				},
			);
			Notice::show(&mut world.commands(), surface, prompt);
			world.flush();
		});
	}

	/// Observer: despawn each prompt of a request that was answered.
	fn erase(
		ev: On<Remove<Request>>,
		prompts: Query<(Entity, &Self)>,
		mut commands: Commands,
	) {
		for (entity, _) in prompts
			.iter()
			.filter(|(_, prompt)| prompt.asking == ev.event_target())
		{
			commands.entity(entity).try_despawn();
		}
	}

	/// The user agreed.
	fn agree(
		ev: On<PointerUp>,
		prompts: AncestorQuery<&'static Self>,
		mut commands: Commands,
	) {
		if let Ok(prompt) = prompts.get(ev.event_target()) {
			Request::agree(&mut commands.entity(prompt.asking));
		}
	}

	/// The user declined.
	fn decline(
		ev: On<PointerUp>,
		prompts: AncestorQuery<&'static Self>,
		mut commands: Commands,
	) {
		if let Ok(prompt) = prompts.get(ev.event_target()) {
			Request::decline(&mut commands.entity(prompt.asking));
		}
	}
}

/// Draws a [`RequestPrompt`] wherever a `Request` waits.
#[derive(Debug, Clone, Copy)]
pub struct RequestPromptPlugin<Request>(PhantomData<fn() -> Request>);

impl<Request> Default for RequestPromptPlugin<Request> {
	fn default() -> Self { Self(PhantomData) }
}

impl<Request: UserRequest> Plugin for RequestPromptPlugin<Request> {
	fn build(&self, app: &mut App) {
		app.add_observer(RequestPrompt::<Request>::requested)
			.add_observer(RequestPrompt::<Request>::surface_bound)
			.add_observer(RequestPrompt::<Request>::erase);
	}
}

#[cfg(all(test, feature = "records"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	fn address(address: &str) -> PackageAddress {
		PackageAddress::parse(address).unwrap()
	}

	/// The prompt is drawn on a surface shown before the request and on one
	/// shown after, Not now drops it from both and writes nothing, and Take it
	/// along carries.
	#[beet_core::test]
	async fn asks_on_every_surface() {
		let mut world = (
			AsyncPlugin,
			TemplatePlugin,
			ScenePlugin,
			RecordPlugin,
			SceneStorePlugin,
			RequestPromptPlugin::<MoveRequest>::default(),
		)
			.into_world();
		let from = address("@did:web:ada.example/site");
		let to = address("@did:web:garden.example/site");
		let home = TableStore::new(InMemoryTableStore::new());
		let authorizations = Authorizations::new(home.clone());
		authorizations
			.authorize(&from, &[Permission::new(
				&Nsid::parse("com.example.theme").unwrap(),
				CollectionSource::Home,
				&[PermissionAction::Read],
			)
			.unwrap()])
			.await
			.unwrap();
		let request = MoveRequest::new(
			from.clone(),
			to.clone(),
			SpaceMove::new(vec![from.clone()], UpstreamRecord::new(to.clone()))
				.with_home(home.clone()),
		);
		let show = |world: &mut World| {
			let surface = world.spawn_empty().id();
			world.spawn(SurfaceRef(surface));
			surface
		};
		let prompts = |world: &mut World| {
			world.query_once::<&RequestPrompt<MoveRequest>>().len()
		};
		let press = |world: &mut World, words: &str| {
			let button = world
				.query_once::<(&Value, &ChildOf)>()
				.into_iter()
				.find(|(value, _)| **value == Value::str(words))
				.unwrap()
				.1
				.parent();
			world.entity_mut(button).trigger(PointerUp::new(button));
			world.flush();
		};

		show(&mut world);
		let root = world.spawn(request.clone()).id();
		world.flush();
		prompts(&mut world).xpect_eq(1);
		show(&mut world);
		world.flush();
		prompts(&mut world).xpect_eq(2);
		press(&mut world, "Not now");
		prompts(&mut world).xpect_eq(0);
		authorizations.get(&to).await.unwrap().xpect_none();

		world.entity_mut(root).insert(request);
		world.flush();
		press(&mut world, "Take it along");
		AsyncRunner::settle_async_tasks(&mut world).await;
		prompts(&mut world).xpect_eq(0);
		authorizations.get(&to).await.unwrap().xpect_some();
	}

	/// The words a sync replaced are asked about on the page, still as it is
	/// opened again, and put back they are shown and asked about no more.
	#[beet_core::test]
	async fn asks_about_the_words_that_lost() {
		const THEME: Nsid = nsid!("org.beet.ui.theme");
		const DID: &str = "did:plc:xfhml5eyathkdgloyiresv4d";
		let tables = || TableStore::new(InMemoryTableStore::new());
		let account = tables();
		let (old, new) = (tables(), tables());
		let open = async |home: &TableStore, account: Option<&TableStore>| {
			let mut world = (
				AsyncPlugin,
				TemplatePlugin,
				RecordPlugin,
				BsxDefaultsPlugin,
				StorePlugin,
				SceneStorePlugin,
			)
				.into_world();
			let surface = world.spawn_empty().id();
			world.spawn(SurfaceRef(surface));
			world.global_mut().insert((home.clone(), HomeTableStore));
			AsyncRunner::settle_async_tasks(&mut world).await;
			if let Some(account) = account {
				world.global_mut().insert((
					Pds::new(EmulatorPds::temp()),
					AccountHomeTables(account.clone()),
				));
			}
			world.global_mut().insert(UserAccount {
				did: Did::parse(DID).unwrap().xsome(),
				..default()
			});
			world
				.global_mut()
				.trigger(|entity| UserAccountChanged { entity });
			AsyncRunner::settle_async_tasks(&mut world).await;
			world
		};
		let home = |world: &World| {
			Records::user(tables())
				.with_home(world.global().get::<TableStore>().unwrap().clone())
		};
		let set = async |world: &mut World, scheme: &str| {
			home(world)
				.put_home(&THEME, value!({ "scheme": scheme }))
				.await
				.unwrap();
			AsyncRunner::settle_async_tasks(world).await;
		};
		let asked = |world: &mut World| {
			world
				.query_once::<&Value>()
				.into_iter()
				.map(ToString::to_string)
				.find(|words| words.contains("on two devices"))
		};

		set(&mut open(&old, Some(&account)).await, "System").await;
		set(&mut open(&old, None).await, "Dark").await;
		let mut phone = open(&new, Some(&account)).await;
		set(&mut phone, "Light").await;
		asked(&mut phone).xpect_none();

		let said = asked(&mut open(&old, Some(&account)).await).unwrap();
		said.as_str()
			.xpect_contains("this from your other device was not")
			.xpect_contains("scheme \"Light\"");
		// closed unanswered, and opened again with no server to reach
		asked(&mut open(&old, None).await).xpect_eq(Some(said));
		let mut old = open(&old, Some(&account)).await;
		let button = old
			.query_once::<(&Value, &ChildOf)>()
			.into_iter()
			.find(|(value, _)| **value == Value::str("Put it back"))
			.unwrap()
			.1
			.parent();
		old.entity_mut(button).trigger(PointerUp::new(button));
		old.flush();
		AsyncRunner::settle_async_tasks(&mut old).await;
		asked(&mut old).xpect_none();
		home(&old).home(&THEME).await.unwrap().unwrap()["scheme"]
			.xpect_eq(Value::str("Light"));
	}
}
