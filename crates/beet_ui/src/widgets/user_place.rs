//! [`UserPlace`]: where a user's own fields of a component are kept, whichever
//! tier they are using, and what reads and writes them through it: a
//! [`UserFieldRef`] and an [`EditUserField`].
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Where the fields a user sets of one component are kept, the one a write
/// goes to.
///
/// What names the component by its type alone, a script or a binding, means
/// the one its user wears ([`nearest`](Self::nearest)): their session's where
/// the surface they are using wears it from there, as a terminal's does its
/// [`Theme`] ([`UserTheme`]), so one user of a shared page never recolors
/// another's. What aims at a component where it stands, an inspector or an
/// applied palette, sets its fields there ([`of`](Self::of)), kept as every
/// patch is ([`UserFields`]).
///
/// ```mermaid
/// flowchart TD
///   subject[a script, a binding] --> worn{its surface wears\nthe type from a session?}
///   worn -- yes --> session[the session's record]
///   worn -- no --> site[this site's patch of the component]
///   inspector[an inspector, a palette] --> site
/// ```
#[derive(Clone)]
pub enum UserPlace {
	/// The surface's session record of the component's collection.
	Session {
		/// The surface.
		surface: AsyncEntity,
		/// Its session's records.
		records: Records,
	},
	/// The component's fields where it stands, or everywhere.
	Fields {
		/// The entity holding the component.
		holder: AsyncEntity,
		/// Its fields.
		fields: UserFields,
	},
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
		if let Some(session) = Self::session(subject, &component).await {
			return session.xok();
		}
		let (id, def) = (subject.id(), component.clone());
		let holder = subject
			.world()
			.with(move |world: &mut World| {
				Self::holder(world, id, &def).ok_or_else(|| {
					bevyhow!("{id} is under no `{def}` to set a field of")
				})
			})
			.await?;
		Self::of(subject.world(), holder, component, UserReach::Site).await
	}

	/// The fields of the `component` on `holder`, set at `reach`.
	///
	/// ## Errors
	/// Errors where no scene built `holder`, so no patch can name its place.
	pub async fn of(
		world: &AsyncWorld,
		holder: Entity,
		component: DefId,
		reach: UserReach,
	) -> Result<Self> {
		let fields = world
			.with(move |world: &mut World| {
				UserFields::new(world, holder, component, reach)
			})
			.await?;
		Self::Fields {
			holder: world.entity(holder),
			fields,
		}
		.xok()
	}

	/// The session `subject`'s surface wears `component` from, `None` where it
	/// wears it from none.
	async fn session(subject: &AsyncEntity, component: &DefId) -> Option<Self> {
		if *component != DefId::of::<Theme>() {
			return None;
		}
		let id = subject.id();
		let surface = subject
			.world()
			.with(move |world: &mut World| Self::surface(world, id))
			.await?
			.xmap(|surface| subject.world().entity(surface));
		let records = UserTheme::records(&surface).await.ok()?;
		records
			.stores()
			.iter()
			.any(|(layer, _)| *layer == Layer::Session)
			.then_some(Self::Session { surface, records })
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
		match self {
			Self::Session { records, .. } => records
				.session(&UserTheme::collection())
				.await?
				.map(Value::into_map)
				.transpose()?
				.unwrap_or_default()
				.xok(),
			Self::Fields { holder, fields } => {
				match Records::of(holder).await? {
					Some(records) => fields.read(&records).await,
					// a page no user writes, ie one a server renders
					None => Map::default().xok(),
				}
			}
		}
	}

	/// Run `edit` over the fields the user set there, then keep what it leaves
	/// in one write, none where it left them as they were.
	///
	/// ## Errors
	/// Errors as `edit` does, and as the read and the write do.
	pub async fn edit(
		&self,
		edit: impl FnOnce(&mut Value) -> Result,
	) -> Result {
		let before = Value::Map(self.read().await?);
		let mut after = before.clone();
		edit(&mut after)?;
		// what is unset whole is null
		if after.is_null() {
			after = Value::Map(default());
		}
		match after == before {
			true => OK,
			false => self.replace(after.into_map()?).await,
		}
	}

	/// Set `fields` as the whole of what the user set there, every other
	/// unset.
	///
	/// ## Errors
	/// Errors as the write does.
	pub async fn replace(&self, fields: Map) -> Result {
		match self {
			Self::Session { surface, records } => {
				let id = RecordId::named(UserTheme::collection(), Rkey::SELF);
				match fields.is_empty() {
					true => records.remove(&id).await?,
					false => records.put(&id, Value::Map(fields)).await?,
				}
				// so it wears them
				UserTheme::read(surface).await
			}
			Self::Fields {
				holder,
				fields: site,
			} => site.replace(holder, fields).await,
		}
	}
}

/// The bindings and events reading and writing through a [`UserPlace`].
impl UserPlace {
	/// Observer: answer an [`EditUserField`] from the place it reaches.
	pub(super) fn answer(ev: On<EditUserField>, mut commands: Commands) {
		let Some(reply) = ev.reply.claim() else {
			return;
		};
		let EditUserField {
			entity,
			component,
			path,
			op,
			..
		} = ev.event().clone();
		commands.queue_async_local(async move |world: AsyncWorld| {
			let def = component.clone();
			let answer = async {
				let place =
					Self::nearest(&world.entity(entity), component).await?;
				match op {
					UserFieldOp::Get => Value::Map(place.read().await?)
						.field_ref(&path)
						.ok()
						.cloned()
						.xok(),
					UserFieldOp::Set(value) => {
						Self::release(&world, entity, &def, &path).await;
						place
							.edit(|fields| {
								*fields.init_field(&path, &Value::Null)? =
									value;
								OK
							})
							.await?;
						None.xok()
					}
					UserFieldOp::Unset => {
						Self::release(&world, entity, &def, &path).await;
						place
							.edit(|fields| fields.unset_field(&path, None))
							.await?;
						None.xok()
					}
				}
			}
			.await;
			reply.signal(answer);
		});
	}

	/// Give up what the address of `subject`'s page pins `field` of
	/// `component` at ([`UserFieldPin`]), its user setting it being them
	/// changing their mind.
	pub(crate) async fn release(
		world: &AsyncWorld,
		subject: Entity,
		component: &DefId,
		field: &FieldPath,
	) {
		let (component, field) = (component.clone(), field.clone());
		world
			.with(move |world: &mut World| {
				let pinned = world
					.query::<(Entity, &UserFieldRef, &UserFieldPin)>()
					.iter(world)
					.filter(|(_, binding, _)| {
						binding.component == component && binding.field == field
					})
					.map(|(entity, _, pin)| (entity, pin.param.clone()))
					.collect::<Vec<_>>();
				let surface = Self::surface(world, subject);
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

	/// System: write what the user set into the [`Value`] of each
	/// [`UserFieldRef`], as it is added and each time a layer is read again or
	/// a surface's user wears another theme.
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
		let mut worn = HashMap::<(Entity, DefId), Value>::default();
		for (entity, binding) in bindings {
			let def = &binding.component;
			let surface = (*def == DefId::of::<Theme>())
				.then(|| Self::surface(world, entity))
				.flatten()
				.filter(|surface| world.get::<UserTheme>(*surface).is_some());
			let Some(place) =
				surface.or_else(|| Self::holder(world, entity, def))
			else {
				continue;
			};
			// the runtime's own component is each of its users' to set
			let wearer = match place == world.global().id() {
				true => entity,
				false => place,
			};
			let fields = match worn.get(&(wearer, def.clone())) {
				Some(fields) => fields.clone(),
				None => {
					let fields = match surface {
						Some(surface) => world
							.get::<UserTheme>(surface)
							.unwrap()
							.fields()
							.clone(),
						None => SceneLayers::set_of(world, entity, place, def),
					};
					worn.insert((wearer, def.clone()), fields.clone());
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

	async fn page() -> (World, Entity) {
		let mut world = editor_world();
		RaisedErrors::record(&mut world);
		let (mut world, root) =
			user_entry_of(world, &[("main.bsx", MAIN)]).await;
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

	/// A user of a surface keeping their session, a terminal's, sets what they
	/// alone wear: the page they share is left as it was.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_session_is_its_users_alone() {
		let (mut world, _) = page().await;
		let main = elements_in(&mut world, "main")[0];
		let surface = world
			.spawn((
				TableStore::new(InMemoryTableStore::new()),
				SessionTableStore,
			))
			.id();
		world.entity_mut(main).insert(SurfaceRef(surface));
		world
			.run_async_local_then(async move |world| {
				UserTheme::read(&world.entity(surface)).await
			})
			.await
			.unwrap();
		settle(&mut world).await;
		chosen(&mut world).xpect_eq(Value::Null);
		click(&mut world, 0).await;
		chosen(&mut world).xpect_eq(Value::str("Light"));
		world
			.get::<UserTheme>(surface)
			.unwrap()
			.scheme()
			.xpect_eq(Some(ColorScheme::Light));
		worn(&mut world).xpect_eq(ColorScheme::Dark);
		click(&mut world, 1).await;
		chosen(&mut world).xpect_eq(Value::Null);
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
