//! [`UserPlace`]: where a user's own fields of a component are kept, whichever
//! tier they are using, and what reads and writes them through it: a
//! [`UserFieldRef`] and an [`AccessUserField`].
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Where the fields a user sets of one component are kept, the one a write
/// goes to: a patch of the component where it stands, or their home's record
/// of it ([`UserFields`]), in the records of whoever the page asking is shown
/// to, so one user of a runtime never changes what another's pages show.
///
/// What names the component by its type alone, a script or a binding, means
/// the nearest above it ([`nearest`](Self::nearest)), and what aims at one,
/// an inspector or an applied palette, means that one ([`of`](Self::of)).
///
/// The scene of a runtime many people use at once is one copy they share, so
/// a [`ConnectedUser`] sets only what their own page holds and the [`Theme`],
/// which each surface wears its own of ([`UserTheme`]).
///
/// What the page's address or its session's request pins of a field, laid over
/// what its user set, gives way as they set or unset that field here at
/// [`UserReach::Site`].
#[derive(Clone)]
pub struct UserPlace {
	/// The entity of the user's page asking.
	subject: AsyncEntity,
	/// The component's fields.
	fields: UserFields,
}

impl UserPlace {
	/// The place of the nearest `component` above `subject`.
	///
	/// ## Errors
	/// Errors where nothing above `subject` holds the component, and as
	/// [`of`](Self::of) does.
	pub async fn nearest(
		subject: &AsyncEntity,
		component: DefId,
	) -> Result<Self> {
		let (id, def) = (subject.id(), component.clone());
		let holder = subject
			.world()
			.with(move |world: &mut World| {
				Self::holder(world, id, &def).ok_or_else(|| {
					bevyhow!("{id} is under no `{def}` to set a field of")
				})
			})
			.await?;
		Self::of(subject, holder, component, UserReach::Site).await
	}

	/// The fields the user of `subject` sets of the `component` on `holder`,
	/// at `reach`.
	///
	/// ## Errors
	/// Errors where no scene built `holder`, so no patch can name its place.
	pub async fn of(
		subject: &AsyncEntity,
		holder: Entity,
		component: DefId,
		reach: UserReach,
	) -> Result<Self> {
		let fields = subject
			.world()
			.with(move |world: &mut World| {
				UserFields::new(world, holder, component, reach)
			})
			.await?;
		Self {
			subject: subject.clone(),
			fields,
		}
		.xok()
	}

	/// Refuse the `component` on `holder` to a [`ConnectedUser`] at `subject`
	/// whose own page is not where it stands.
	fn check_shared(
		world: &mut World,
		subject: Entity,
		holder: Entity,
		component: &DefId,
	) -> Result {
		let is_shared = *component != DefId::of::<Theme>()
			&& world.with_state::<AncestorQuery<(), With<ConnectedUser>>, _>(
				|users| users.contains(subject) && !users.contains(holder),
			);
		match is_shared {
			true => bevybail!(
				"`{component}` is one everybody here shares, so a change of \
				 it would show on their pages too: open this in a browser to \
				 change your own"
			),
			false => OK,
		}
	}

	fn surface(world: &mut World, subject: Entity) -> Option<Entity> {
		world.with_state::<SurfaceQuery, _>(|surfaces| {
			surfaces.surface_of(subject)
		})
	}

	/// The nearest entity holding `component`, `subject` or one above it.
	pub(crate) fn holder(
		world: &World,
		subject: Entity,
		component: &DefId,
	) -> Option<Entity> {
		let type_id = {
			let registry = world.resource::<AppTypeRegistry>().read();
			world
				.resource::<DefIds>()
				.registration(&registry, component)
				.ok()??
				.type_id()
		};
		let id = world.components().get_id(type_id)?;
		AncestorQuery::world_lineage(world, subject)
			.into_iter()
			.find(|scope| world.entity(*scope).contains_id(id))
	}

	/// The fields the user set there, empty where none are.
	///
	/// ## Errors
	/// Errors as the read does.
	pub async fn read(&self) -> Result<Map> {
		self.fields.read(&self.subject).await
	}

	/// Set each of `fields` over what the user set there, the rest kept.
	///
	/// ## Errors
	/// Errors as [`replace`](Self::replace) does, and as the read does.
	pub async fn set(&self, fields: Map) -> Result {
		let keys = fields.keys().cloned().map(Self::key).collect();
		self.edit(Some(keys), |set| {
			for (key, value) in fields {
				set.as_map_mut()?.insert(key, value);
			}
			OK
		})
		.await
	}

	/// Unset the field `key`, so what lies below shows there again.
	///
	/// ## Errors
	/// Errors as [`set`](Self::set) does.
	pub async fn unset(&self, key: SmolStr) -> Result {
		self.edit(Some(vec![Self::key(key.clone())]), |set| {
			set.as_map_mut()?.remove(&key);
			OK
		})
		.await
	}

	/// Set `fields` as the whole of what the user set there, every other
	/// unset.
	///
	/// ## Errors
	/// Errors as the write does, and where the component is of a scene its
	/// user shares with others.
	pub async fn replace(&self, fields: Map) -> Result {
		self.edit(None, |set| {
			*set = Value::Map(fields);
			OK
		})
		.await
	}

	/// The field of a component named `key`.
	fn key(key: SmolStr) -> FieldPath { FieldPath::new([key]) }

	/// Run `edit` over the fields the user set there and keep what it leaves
	/// in one write, none where it left them as they were, then
	/// [`release`](Self::release) the fields `edited`, `None` every one.
	async fn edit(
		&self,
		edited: Option<Vec<FieldPath>>,
		edit: impl FnOnce(&mut Value) -> Result,
	) -> Result {
		let (subject, holder) = (self.subject.id(), self.fields.holder());
		let component = self.fields.def().clone();
		self.subject
			.world()
			.with(move |world: &mut World| {
				Self::check_shared(world, subject, holder, &component)
			})
			.await?;
		let before = Value::Map(self.read().await?);
		let mut after = before.clone();
		edit(&mut after)?;
		if after != before {
			self.fields
				.replace(&self.subject, after.into_map()?)
				.await?;
		}
		// only once kept, so a refused edit costs no pin
		self.release(edited).await;
		OK
	}

	/// Give up what the address of the user's page pins of the fields `edited`,
	/// `None` every one ([`UserFieldPin`]), and what their session's request did
	/// ([`UserTheme`]), their setting one being them changing their mind. What
	/// is set everywhere pins nothing back, this site's own laid over it.
	async fn release(&self, edited: Option<Vec<FieldPath>>) {
		if self.fields.reach() != UserReach::Site {
			return;
		}
		let (subject, component) =
			(self.subject.id(), self.fields.def().clone());
		self.subject
			.world()
			.with(move |world: &mut World| {
				let surface = Self::surface(world, subject);
				let is_edited = |field: &FieldPath| {
					edited.as_ref().is_none_or(|edited| edited.contains(field))
				};
				let pinned = world
					.query::<(Entity, &UserFieldRef, &UserFieldPin)>()
					.iter(world)
					.filter(|(_, binding, _)| {
						binding.component == component
							&& is_edited(&binding.field)
					})
					.map(|(entity, _, pin)| (entity, pin.param.clone()))
					.collect::<Vec<_>>();
				if component == DefId::of::<Theme>()
					&& let Some(mut theme) = surface
						.and_then(|surface| world.get_mut::<UserTheme>(surface))
				{
					let fields = edited.clone().unwrap_or_else(|| {
						theme.pinned().keys().cloned().map(Self::key).collect()
					});
					for field in &fields {
						theme.release(field);
					}
				}
				for (entity, _param) in pinned {
					if Self::surface(world, entity) != surface {
						continue;
					}
					world.entity_mut(entity).remove::<UserFieldPin>();
					if let Some(mut binding) =
						world.get_mut::<UserFieldRef>(entity)
					{
						binding.set_changed();
					}
					#[cfg(target_arch = "wasm32")]
					beet_core::web_utils::search_params_ext::remove(&_param);
				}
			})
			.await;
	}
}

/// The bindings and events reading and writing through a [`UserPlace`].
impl UserPlace {
	/// Observer: answer an [`AccessUserField`] from the place it reaches.
	pub(super) fn answer(ev: On<AccessUserField>, mut commands: Commands) {
		let Some(reply) = ev.reply.claim() else {
			return;
		};
		let AccessUserField {
			entity,
			component,
			path,
			op,
			..
		} = ev.event().clone();
		commands.queue_async_local(async move |world: AsyncWorld| {
			let answer = async {
				let place =
					Self::nearest(&world.entity(entity), component).await?;
				match op {
					UserFieldOp::Get => Value::Map(place.read().await?)
						.field_ref(&path)
						.ok()
						.cloned()
						.xok(),
					op => {
						place
							.edit(Some(vec![path.clone()]), |fields| {
								op.apply(fields, &path)
							})
							.await?;
						None.xok()
					}
				}
			}
			.await;
			reply.signal(answer);
		});
	}

	/// System: write what the user set into the [`Value`] of each
	/// [`UserFieldRef`], as it is added and each time a layer is read again or
	/// a surface's user wears another theme, what their session's request
	/// pinned of it over what they set.
	pub(super) fn sync(world: &mut World, mut last_epoch: Local<u64>) {
		let epoch = SceneLayers::epoch(world);
		let has_moved = core::mem::replace(&mut *last_epoch, epoch) != epoch
			|| world
				.query_filtered::<(), Changed<UserTheme>>()
				.iter(world)
				.next()
				.is_some();
		let bindings = world
			.query::<(Entity, Ref<UserFieldRef>)>()
			.iter(world)
			.filter(|(_, binding)| has_moved || binding.is_changed())
			.map(|(entity, binding)| (entity, (*binding).clone()))
			.collect::<Vec<_>>();
		// most bindings of a page are to one component
		let mut worn =
			HashMap::<(Option<Entity>, Entity, DefId), Value>::default();
		for (entity, binding) in bindings {
			let def = &binding.component;
			let Some(holder) = Self::holder(world, entity, def) else {
				continue;
			};
			let surface = Self::surface(world, entity);
			// the runtime's own component is each of its packages' to set
			let page = match holder == world.global().id() {
				true => Some(entity),
				false => surface,
			};
			let key = (page, holder, def.clone());
			let fields = match worn.get(&key) {
				Some(fields) => fields.clone(),
				None => {
					let mut fields =
						SceneLayers::set_of(world, entity, holder, def)
							.unwrap_or_default();
					if *def == DefId::of::<Theme>()
						&& let Some(theme) = surface
							.and_then(|surface| world.get::<UserTheme>(surface))
						&& !theme.is_empty()
					{
						fields.merge(Value::Map(theme.pinned().clone()));
					}
					worn.insert(key, fields.clone());
					fields
				}
			};
			let shown = binding.read(&fields, world.get(entity));
			if let Some(mut value) = world.get_mut::<Value>(entity) {
				value.set_if_neq(shown);
			}
		}
	}
}

#[cfg(all(test, feature = "json", feature = "quickjs"))]
mod test {
	use crate::prelude::*;
	use crate::widgets::scene_editor::test_ext::editor_world;
	use crate::widgets::scene_editor::test_ext::settle;
	use crate::widgets::scene_editor::test_ext::user_entry_of;
	use crate::widgets::test_ext::elements_in;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	/// A page its author made dark, showing what its user chose, which one
	/// button cycles and another unsets.
	const MAIN: &str = r#"<main {Theme{scheme:"dark"}}>
	<p title=$user:Theme.scheme>{$user:Theme.scheme}</p>
	<button bx:event:click="{
		const theme = target.user('Theme');
		const scheme = await theme.get_field('scheme');
		await theme.set_field('scheme', scheme === undefined ? 'Light' : 'Dark');
	}">Cycle</button>
	<button bx:event:click="target.user('Theme').unset_field('scheme')">Auto</button>
</main>"#;

	async fn page() -> (World, Entity) { page_of(MAIN).await }

	async fn page_of(main: &str) -> (World, Entity) {
		let mut world = editor_world();
		RaisedErrors::record(&mut world);
		let (mut world, root) =
			user_entry_of(world, &[("main.bsx", main)]).await;
		settle(&mut world).await;
		(world, root)
	}

	async fn click(world: &mut World, index: usize) {
		let button = elements_in(world, "button")[index];
		world.entity_mut(button).trigger(PointerDown::new(button));
		settle(world).await;
	}

	/// What the page shows its user chose, in its attribute and its text.
	fn chosen(world: &mut World) -> Value {
		let shown = world
			.query_once::<(&UserFieldRef, &Value)>()
			.into_iter()
			.map(|(_, value)| value.clone())
			.collect::<Vec<_>>();
		shown.len().xpect_eq(2);
		shown[0].clone().xpect_eq(shown[1].clone());
		shown[0].clone()
	}

	/// The scheme the page wears.
	fn worn(world: &mut World) -> ColorScheme {
		let main = elements_in(world, "main")[0];
		world.get::<Theme>(main).unwrap().scheme
	}

	/// What the user chose is null while they chose nothing, though the page's
	/// author did, and a script reads, sets and unsets theirs alone.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_script_sets_what_the_user_chose() {
		let (mut world, _) = page().await;
		chosen(&mut world).xpect_eq(Value::Null);
		worn(&mut world).xpect_eq(ColorScheme::Dark);
		click(&mut world, 0).await;
		RaisedErrors::take().xpect_empty();
		chosen(&mut world).xpect_eq(Value::str("Light"));
		worn(&mut world).xpect_eq(ColorScheme::Light);
		// the author's own scheme, chosen, is still a choice
		click(&mut world, 0).await;
		chosen(&mut world).xpect_eq(Value::str("Dark"));
		click(&mut world, 1).await;
		RaisedErrors::take().xpect_empty();
		chosen(&mut world).xpect_eq(Value::Null);
		worn(&mut world).xpect_eq(ColorScheme::Dark);
	}

	/// What the user chose everywhere shows where they chose nothing here, and
	/// a script is answered with neither, a write replacing only this site's.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn everywhere_shows_beneath_this_site() {
		let mut world = editor_world();
		let home = TableStore::new(InMemoryTableStore::new());
		world.global_mut().insert((home, HomeTableStore));
		let (mut world, root) =
			user_entry_of(world, &[("main.bsx", MAIN)]).await;
		let fields = UserFields::new(
			&world,
			root,
			DefId::of::<Theme>(),
			UserReach::Everywhere,
		)
		.unwrap();
		world
			.run_async_local_then(async move |world| {
				fields
					.set(
						&world.entity(root),
						value!({ "scheme": "Light" }).into_map()?,
					)
					.await
			})
			.await
			.unwrap();
		settle(&mut world).await;
		chosen(&mut world).xpect_eq(Value::str("Light"));
		// nothing is set here, so the button sets light
		click(&mut world, 0).await;
		click(&mut world, 0).await;
		chosen(&mut world).xpect_eq(Value::str("Dark"));
		click(&mut world, 1).await;
		chosen(&mut world).xpect_eq(Value::str("Light"));
	}

	/// A page whose package sets no theme wears the runtime's own, and shows
	/// what its user chose of it everywhere all the same.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn everywhere_shows_with_no_theme_of_the_page() {
		let mut world = editor_world();
		let home = TableStore::new(InMemoryTableStore::new());
		Records::user(TableStore::new(InMemoryTableStore::new()))
			.with_home(home.clone())
			.put_home(
				&DefId::of::<Theme>().collection(),
				value!({ "scheme": "Dark" }),
			)
			.await
			.unwrap();
		world.global_mut().insert((home, HomeTableStore));
		let (mut world, _) = user_entry_of(world, &[(
			"main.bsx",
			"<main title=$user:Theme.scheme>chose {$user:Theme.scheme}</main>",
		)])
		.await;
		settle(&mut world).await;
		chosen(&mut world).xpect_eq(Value::str("Dark"));
	}

	/// Someone connected to a runtime many use at once sets what they alone
	/// wear: the scene they share is left as it was.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_session_is_its_users_alone() {
		// their own page, beneath the scene everyone shares
		let shared = MAIN
			.replace("\"dark\"}}>", "\"dark\"}}><section>")
			.replace("</main>", "</section></main>");
		let (mut world, _) = page_of(&shared).await;
		let page = elements_in(&mut world, "section")[0];
		let surface = world.spawn((ConnectedUser, UserTheme::default())).id();
		world
			.entity_mut(page)
			.insert((SurfaceRef(surface), UserSurfaceRef(surface)));
		world
			.run_async_local_then(async move |world| {
				UserTheme::read(&world.entity(surface)).await
			})
			.await
			.unwrap();
		settle(&mut world).await;
		chosen(&mut world).xpect_eq(Value::Null);
		click(&mut world, 0).await;
		RaisedErrors::take().xpect_empty();
		chosen(&mut world).xpect_eq(Value::str("Light"));
		world
			.with_state::<UserTonesQuery, _>(|user| {
				user.theme(page).unwrap().scheme
			})
			.xpect_eq(ColorScheme::Light);
		worn(&mut world).xpect_eq(ColorScheme::Dark);
		click(&mut world, 1).await;
		chosen(&mut world).xpect_eq(Value::Null);

		// a component they all see has nothing of theirs to read, and is no
		// one of theirs to change
		let main = elements_in(&mut world, "main")[0];
		world
			.run_async_local_then(async move |world| {
				let place = UserPlace::of(
					&world.entity(page),
					main,
					DefId::of::<Element>(),
					UserReach::Site,
				)
				.await
				.unwrap();
				place.read().await.unwrap().is_empty().xpect_true();
				place
					.set(value!({ "tag": "aside" }).into_map().unwrap())
					.await
					.unwrap_err()
					.to_string()
					.xpect_contains("everybody here shares");
			})
			.await;
	}

	/// What a session's request pinned gives way to its user however they set
	/// the field or reset it, once that is kept, and nothing else pinned does.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_pin_gives_way_to_its_user() {
		type Change = fn(UserPlace) -> LocalBoxedFuture<'static, Result>;
		let changes: [(Change, bool); 3] = [
			(
				|place| {
					Box::pin(async move {
						let fields = value!({ "scheme": "Light" });
						place.set(fields.into_map()?).await
					})
				},
				true,
			),
			(
				|place| {
					Box::pin(async move { place.unset("scheme".into()).await })
				},
				true,
			),
			// a palette applied, or every field reset
			(
				|place| Box::pin(async move { place.replace(default()).await }),
				false,
			),
		];
		for (change, is_primary_pinned) in changes {
			let (mut world, _) = page().await;
			let page = elements_in(&mut world, "main")[0];
			let pinned = value!({ "scheme": "Dark", "primary": "#ff0000" });
			let surface =
				world.spawn(UserTheme::new(pinned.into_map().unwrap())).id();
			world.entity_mut(page).insert(SurfaceRef(surface));
			world
				.run_async_local_then(async move |world| {
					let theme = DefId::of::<Theme>();
					let page = world.entity(page);
					let place = UserPlace::nearest(&page, theme).await?;
					change(place).await
				})
				.await
				.unwrap();
			let pinned =
				world.get::<UserTheme>(surface).unwrap().pinned().clone();
			pinned.get("scheme").is_ok().xpect_false();
			pinned.get("primary").is_ok().xpect_eq(is_primary_pinned);
		}
	}

	/// A script granted the page's records and no more is refused the user's
	/// theme, by the theme's name.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_narrowed_script_is_refused_by_name() {
		let (mut world, _) = page().await;
		let button = elements_in(&mut world, "button")[0];
		world
			.entity_mut(button)
			.insert(ScriptConfig::new(["Record"]));
		click(&mut world, 0).await;
		RaisedErrors::take()
			.into_iter()
			.map(|err| err.to_string())
			.collect::<Vec<_>>()
			.join("\n")
			.xpect_contains("may not read `org.beet.ui#theme`");
		chosen(&mut world).xpect_eq(Value::Null);
	}
}
