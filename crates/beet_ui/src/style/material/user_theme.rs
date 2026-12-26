//! [`UserTheme`]: what the user of a surface lays over every [`Theme`]
//! it shows, and [`UserTonesQuery`], the theme and tones that user wears.
use crate::prelude::*;
use crate::style::material::*;
use beet_core::prelude::*;
#[cfg(feature = "json")]
use beet_net::prelude::*;
use bevy::ecs::change_detection::ComponentTicks;
use bevy::ecs::change_detection::Tick;
use bevy::ecs::system::SystemParam;
use bevy::reflect::FromReflect;
use bevy::reflect::TypeRegistry;
use bevy::reflect::structs::Struct;
use core::any::TypeId;

/// The fields the user of one surface lays over every [`Theme`] its pages
/// resolve through, a sparse map of the theme's own fields: the layers a
/// session reads above what the package shows, its account's home record
/// then the session's own, laid in that order by whoever reads them.
///
/// On the surface, the entity a page's [`SurfaceRef`] names. What it lays
/// is the surface's alone: the scopes stay shared, and each surface's
/// pages wear its own colors, through the [`UserDefaults`] derived from
/// it beside them, which the cascade reads before each scope's own `:root`
/// tones. An unset field is the scope's, so a theme's later change shows
/// through every key its user did not set.
///
/// ```
/// # use beet_ui::prelude::*;
/// # use beet_core::prelude::*;
/// let theme = UserTheme::new(value!({ "scheme": "Light" }));
/// let registry = AppTypeRegistry::default();
/// registry.write().register::<Theme>();
/// theme
/// 	.lay(&Theme::default(), &registry.read())
/// 	.unwrap()
/// 	.scheme
/// 	.xpect_eq(ColorScheme::Light);
/// ```
#[derive(Debug, Default, Clone, PartialEq, Component, Get)]
pub struct UserTheme {
	/// The fields set, a map of [`Theme`] field to its value.
	fields: Value,
}

impl UserTheme {
	/// A user setting `fields`, a map of [`Theme`] field to its value.
	pub fn new(fields: Value) -> Self { Self { fields } }

	/// Whether it sets no field, so every scope's own theme shows.
	pub fn is_empty(&self) -> bool {
		self.fields
			.as_map()
			.map(|map| map.is_empty())
			.unwrap_or(true)
	}

	/// `theme` with these fields laid over it.
	///
	/// ## Errors
	/// Errors when a field is no field of a [`Theme`], or holds a value its
	/// field refuses.
	pub fn lay(&self, theme: &Theme, registry: &TypeRegistry) -> Result<Theme> {
		let mut value = reflect_value_ext::reflect_to_value(theme, registry)
			.ok_or_else(|| bevyhow!("a theme serializes, register `Theme`"))?;
		value.merge(self.fields.clone());
		reflect_value_ext::value_to_reflect(
			&value,
			Some(TypeId::of::<Theme>()),
			registry,
		)?
		.and_then(|reflected| Theme::from_reflect(reflected.as_ref()))
		.ok_or_else(|| {
			bevyhow!(
				"a user's theme sets fields no theme holds: {}",
				self.fields
			)
		})
	}
}

#[cfg(feature = "json")]
impl UserTheme {
	/// The collection a user's theme is a record of, the collection name of
	/// [`Theme`], whose record lays over every theme.
	pub fn collection() -> Nsid { DefId::of::<Theme>().collection() }

	/// The scheme it sets, `None` where it sets none and each scope's own
	/// shows.
	pub fn scheme(&self) -> Option<ColorScheme> {
		self.fields
			.get("scheme")?
			.clone()
			.into_serde::<ColorScheme>()
			.ok()
	}

	/// Read `surface`'s layers into its [`UserTheme`] again: its user's
	/// home record of [`Theme`], then its session's over it.
	///
	/// ## Errors
	/// Errors when nothing keeps `surface`'s records, and as a read fails.
	pub async fn read(surface: &AsyncEntity) -> Result {
		let records = Self::records(surface).await?;
		let collection = Self::collection();
		let mut fields = Value::Map(default());
		for layer in [
			records.home(&collection).await?,
			records.session(&collection).await?,
		]
		.into_iter()
		.flatten()
		{
			fields.merge(layer);
		}
		// a session that ended while its layers were read has no surface
		// left to wear them
		let id = surface.id();
		surface
			.world()
			.with(move |world: &mut World| {
				if let Ok(mut surface) = world.get_entity_mut(id) {
					surface.insert(UserTheme::new(fields));
				}
			})
			.await;
		OK
	}

	/// Observer: read each surface's layers again as every layer is, ie what
	/// its user set on another device. A surface with no session of its own,
	/// ie a tab's, keeps what it was given.
	#[cfg(feature = "scene")]
	pub(crate) fn follow(
		_ev: On<beet_scene::prelude::LayersRefreshed>,
		surfaces: Query<Entity, (With<UserTheme>, With<SessionTableStore>)>,
		mut commands: Commands,
	) {
		for surface in surfaces.iter() {
			commands.entity(surface).queue_async_local(
				async |surface: AsyncEntity| Self::read(&surface).await,
			);
		}
	}

	/// The records `surface`'s user keeps, the theme's collection declared
	/// theirs.
	///
	/// ## Errors
	/// Errors when nothing keeps them, ie a surface with no session.
	pub async fn records(surface: &AsyncEntity) -> Result<Records> {
		let id = surface.id();
		Records::of(surface)
			.await?
			.ok_or_else(|| {
				bevyhow!(
					"nothing keeps the records of the surface {id}: give it a \
					 session layer, ie a `SessionTableStore`"
				)
			})?
			.with_collection(Self::collection(), Owner::User)
			.xok()
	}
}

/// An element whose [`ColorScheme`] is the one the theme its user wears
/// sets, following it as it changes: a terminal page's body, whose scheme
/// class the charcell cascade reads, where its request pinned none.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct UserScheme;

impl UserScheme {
	/// System: bring each [`UserScheme`] element's [`ColorScheme`] to the
	/// scheme its user wears.
	pub(crate) fn follow(
		mut commands: Commands,
		elements: Query<(Entity, Option<&ColorScheme>), With<UserScheme>>,
		users: UserTonesQuery,
	) {
		for (entity, current) in elements.iter() {
			let Some(theme) = users.theme(entity) else {
				continue;
			};
			if current != Some(&theme.scheme) {
				commands.entity(entity).try_insert(theme.scheme);
			}
		}
	}
}

/// Each scope's [`Theme`] and its tones as the user of the surface
/// carrying it sees them, derived from its [`UserTheme`].
#[derive(Debug, Default, Clone, PartialEq, Component)]
#[require(UserDefaults)]
pub(crate) struct UserScopes(HashMap<Entity, (Theme, ThemeTones)>);

/// The [`Theme`] and [`ThemeTones`] an entity's user wears: its scope's,
/// with the [`UserTheme`] of the surface it renders on laid over them.
/// The one read of a user's colors, so the cascade, a picture drawn of
/// its tones and a raster drawn in them all see one palette. An entity on
/// no surface, or on one whose user sets nothing, sees its scope's.
///
/// What leaves the page (a derived file, an icon, a card) reads its scope's
/// [`ThemeTones`] alone, never this.
#[derive(SystemParam)]
pub struct UserTonesQuery<'w, 's> {
	surfaces: SurfaceQuery<'w, 's>,
	users: Query<'w, 's, &'static UserScopes>,
	themes: AncestorQuery<'w, 's, (Entity, &'static Theme)>,
	tones: AncestorQuery<'w, 's, (Entity, &'static ThemeTones)>,
}

impl UserTonesQuery<'_, '_> {
	/// The theme `entity`'s user wears, `None` where no theme applies.
	pub fn theme(&self, entity: Entity) -> Option<&Theme> {
		let (scope, theme) = self.themes.get(entity).ok()?;
		self.user(entity, scope)
			.map(|(theme, _)| theme)
			.unwrap_or(theme)
			.xsome()
	}

	/// The tones `entity`'s user wears, `None` where no theme applies.
	pub fn tones(&self, entity: Entity) -> Option<&ThemeTones> {
		let (scope, tones) = self.tones.get(entity).ok()?;
		self.user(entity, scope)
			.map(|(_, tones)| tones)
			.unwrap_or(tones)
			.xsome()
	}

	/// What the user of the surface `entity` renders on sees of `scope`.
	fn user(
		&self,
		entity: Entity,
		scope: Entity,
	) -> Option<&(Theme, ThemeTones)> {
		if self.users.is_empty() {
			return None;
		}
		self.users
			.get(self.surfaces.surface_of(entity)?)
			.ok()?
			.0
			.get(&scope)
	}
}

impl UserTonesQuery<'_, '_> {
	/// Whether what `entity`'s user wears moved between `last_run` and
	/// `this_run`: the page it is in bound to a surface, or that surface's
	/// user laying other tones, so a reader of the user's tones knows
	/// to read them again.
	pub fn changed(
		world: &mut World,
		entity: Entity,
		last_run: Tick,
		this_run: Tick,
	) -> bool {
		let changed = |ticks: Option<ComponentTicks>| {
			ticks.is_some_and(|ticks| ticks.is_changed(last_run, this_run))
		};
		let (page, surface) = world
			.with_state::<(RenderTreeQuery, Query<&SurfaceRef>), _>(
				|(tree, surfaces)| {
					tree.iter_ancestors_inclusive(entity).find_map(|ancestor| {
						surfaces
							.get(ancestor)
							.ok()
							.map(|surface| (ancestor, surface.surface()))
					})
				},
			)
			.unzip();
		page.is_some_and(|page| {
			changed(world.entity(page).get_change_ticks::<SurfaceRef>())
		}) || surface.is_some_and(|surface| {
			world.get_entity(surface).is_ok_and(|surface| {
				changed(surface.get_change_ticks::<UserScopes>())
			})
		})
	}
}

impl UserScopes {
	/// Derive each user's scopes again where its fields or any theme
	/// changed, and the `:root` tones it lays over each, the system
	/// [`MaterialStylePlugin`] runs beside the themes' own.
	pub(crate) fn derive(
		registry: Res<AppTypeRegistry>,
		themes: Query<(Entity, Ref<Theme>)>,
		mut removed: RemovedComponents<Theme>,
		mut users: Query<(
			Entity,
			Ref<UserTheme>,
			Option<&mut UserScopes>,
			Option<&mut UserDefaults>,
		)>,
		mut gone: RemovedComponents<UserTheme>,
		mut commands: Commands,
	) -> Result {
		for surface in gone.read() {
			if let Ok(mut entity) = commands.get_entity(surface) {
				// the theme's defaults go, the user's own rules stay
				entity.try_remove::<UserScopes>().queue(
					|mut entity: EntityWorldMut| {
						if let Some(mut defaults) =
							entity.get_mut::<UserDefaults>()
						{
							defaults.replace_defaults(default());
						}
					},
				);
			}
		}
		let themes_moved = removed.read().count() > 0
			|| themes.iter().any(|(_, theme)| theme.is_changed());
		let registry = registry.read();
		let mut failed = None;
		for (surface, user, scopes, defaults) in users.iter_mut() {
			if !user.is_changed() && !themes_moved && scopes.is_some() {
				continue;
			}
			if user.is_empty() {
				commands.entity(surface).try_remove::<UserScopes>();
				if let Some(mut defaults) = defaults {
					// the user's own rules stay, the theme's defaults go
					defaults.replace_defaults(default());
				}
				continue;
			}
			let mut derived = Self::default();
			let mut laid = UserDefaults::default();
			for (scope, theme) in themes.iter() {
				let theme = match user.lay(&theme, &registry) {
					Ok(theme) => theme,
					Err(err) => {
						failed.get_or_insert(err);
						continue;
					}
				};
				let tones = ThemeTones::new(&theme);
				laid.insert(
					scope,
					Rule::new().with_extend(tones.declarations()),
				);
				derived.0.insert(scope, (theme, tones));
			}
			match (scopes, defaults) {
				// an unchanged palette leaves the surface's tree resolved
				(Some(mut scopes), Some(mut defaults)) => {
					if scopes.set_if_neq(derived) {
						defaults.replace_defaults(laid);
					}
				}
				(_, Some(mut defaults)) => {
					defaults.replace_defaults(laid);
					commands.entity(surface).try_insert(derived);
				}
				_ => {
					commands.entity(surface).try_insert((derived, laid));
				}
			}
		}
		match failed {
			Some(err) => Err(err),
			None => Ok(()),
		}
	}
}

/// The keys a session sets over every theme it shows, each a field of a
/// [`Theme`] by its own name: the dotted group `--theme.<key>` a terminal
/// session's request carries, ie `--theme.primary=#ff0000`, a color in any
/// spelling a [`Color`] parses.
#[derive(Debug, Default, Clone, PartialEq, Reflect)]
#[reflect(Default)]
pub struct ThemeKeys {
	/// The seed every unset palette key derives from.
	pub color: Option<Color>,
	/// The key color of the primary palette.
	pub primary: Option<Color>,
	/// The key color of the secondary palette.
	pub secondary: Option<Color>,
	/// The key color of the tertiary palette.
	pub tertiary: Option<Color>,
	/// The key color of light surfaces and dark inverse surfaces.
	pub neutral_light: Option<Color>,
	/// The key color of dark surfaces and light inverse surfaces.
	pub neutral_dark: Option<Color>,
	/// The key color of outlines and medium-emphasis surfaces.
	pub neutral_variant: Option<Color>,
	/// The key color of the error palette.
	pub error: Option<Color>,
}

impl ThemeKeys {
	/// The fields these keys set over a [`Theme`], only those given, as
	/// the map [`UserTheme::new`] takes.
	///
	/// ## Errors
	/// Errors when a color does not serialize, ie `Color` is unregistered.
	pub fn fields(&self, registry: &TypeRegistry) -> Result<Map> {
		let mut fields = Map::default();
		for (name, field) in self.iter_fields() {
			let Some(color) = field
				.try_downcast_ref::<Option<Color>>()
				.and_then(Option::as_ref)
			else {
				continue;
			};
			let value = reflect_value_ext::reflect_to_value(color, registry)
				.ok_or_else(|| {
					bevyhow!("`{name}` serializes, register `Color`")
				})?;
			fields.insert(SmolStr::from(name), value);
		}
		fields.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::style::material::*;
	use beet_core::prelude::*;
	use bevy::reflect::TypeInfo;
	use bevy::reflect::Typed;
	use bevy::reflect::structs::Struct;

	fn red() -> Color { Color::srgb_u8(0xff, 0x00, 0x00) }

	/// Every key is a field of a theme by the same name, so a key given is
	/// the field it sets.
	#[beet_core::test]
	fn keys_are_theme_fields() {
		let TypeInfo::Struct(theme) = Theme::type_info() else {
			panic!("a theme is a struct");
		};
		ThemeKeys::default()
			.iter_fields()
			.all(|(name, _)| theme.field(name).is_some())
			.xpect_true();
	}

	/// Only the keys given are set, laid over a theme field by field.
	#[beet_core::test]
	fn lays_the_keys_given() {
		let world = MaterialStylePlugin::world();
		let registry = world.resource::<AppTypeRegistry>().read();
		let fields = ThemeKeys {
			primary: Some(red()),
			..default()
		}
		.fields(&registry)
		.unwrap();
		fields.keys().collect::<Vec<_>>().xpect_eq(vec!["primary"]);
		let theme = Theme {
			secondary: Some(Color::srgb_u8(0, 0, 0xff)),
			..default()
		};
		let laid = UserTheme::new(Value::Map(fields))
			.lay(&theme, &registry)
			.unwrap();
		laid.primary.xpect_eq(Some(red()));
		laid.secondary.xpect_eq(theme.secondary);
		laid.color.xpect_eq(theme.color);
	}

	/// A field no theme holds is refused by what it sets.
	#[beet_core::test]
	fn refuses_a_stranger() {
		let world = MaterialStylePlugin::world();
		let registry = world.resource::<AppTypeRegistry>().read();
		UserTheme::new(value!({ "scheme": "Purple" }))
			.lay(&Theme::default(), &registry)
			.unwrap_err()
			.to_string()
			.xpect_contains("Purple");
	}

	/// The primary tone `entity` resolves through the cascade.
	fn primary(world: &mut World, entity: Entity) -> Option<Color> {
		world.with_state::<RuleSetQuery, _>(|rules| {
			rules.resolve(entity, tones::Primary40, &mut CascadeMemo::default())
		})
	}

	/// A page on a surface, its root naming the surface, and a paragraph
	/// in it, a scope of `scope`.
	fn page_on(world: &mut World, surface: Entity, scope: Entity) -> Entity {
		world
			.spawn((SurfaceRef(surface), ScopeOf(scope), children![
				rsx! { <p>"hi"</p> }
			]))
			.id()
			.xmap(|page| world.entity(page).get::<Children>().unwrap()[0])
	}

	/// Two surfaces showing one scope each wear their own user's tones,
	/// one with no user the scope's, and the scope's own stay untouched.
	#[beet_core::test]
	fn each_surface_wears_its_users_tones() {
		let mut app = App::new();
		app.add_plugins((StylePlugin, MaterialStylePlugin));
		let world = app.world_mut();
		let scope = world.spawn(Theme::default()).id();
		let registry = world.resource::<AppTypeRegistry>().clone();
		let keys = |color: Color| {
			ThemeKeys {
				primary: Some(color),
				..default()
			}
			.fields(&registry.read())
			.unwrap()
			.xmap(Value::Map)
			.xmap(UserTheme::new)
		};
		let red_surface = world.spawn(keys(red())).id();
		let blue = Color::srgb_u8(0, 0, 0xff);
		let blue_surface = world.spawn(keys(blue)).id();
		let plain_surface = world.spawn(MediaViewport::new(10., 10.)).id();
		let on_red = page_on(world, red_surface, scope);
		let on_blue = page_on(world, blue_surface, scope);
		let on_plain = page_on(world, plain_surface, scope);
		app.update();
		let world = app.world_mut();
		let tone = |theme: &Theme| {
			ThemeTones::new(theme).tone(ThemePalette::Primary, 40)
		};
		let seeded = |key: Color| Theme {
			primary: Some(key),
			..default()
		};
		primary(world, on_red).xpect_eq(Some(tone(&seeded(red()))));
		primary(world, on_blue).xpect_eq(Some(tone(&seeded(blue))));
		primary(world, on_plain).xpect_eq(Some(tone(&Theme::default())));
		world
			.with_state::<UserTonesQuery, _>(|user| {
				(
					user.theme(on_red).unwrap().primary,
					user.tones(on_plain).unwrap().clone(),
				)
			})
			.xpect_eq((Some(red()), ThemeTones::default()));
	}

	/// A theme changed in place reaches each user's tones, every key the
	/// user did not set following it.
	#[beet_core::test]
	fn a_changed_theme_shows_through_unset_keys() {
		let mut app = App::new();
		app.add_plugins((StylePlugin, MaterialStylePlugin));
		let world = app.world_mut();
		let scope = world.spawn(Theme::default()).id();
		let surface = world
			.spawn(UserTheme::new(value!({ "scheme": "Light" })))
			.id();
		let paragraph = page_on(world, surface, scope);
		app.update();
		let green = Theme {
			color: Color::srgb_u8(0, 0x80, 0),
			..default()
		};
		*app.world_mut().get_mut::<Theme>(scope).unwrap() = green.clone();
		app.update();
		let world = app.world_mut();
		primary(world, paragraph).xpect_eq(Some(
			ThemeTones::new(&green).tone(ThemePalette::Primary, 40),
		));
		world
			.with_state::<UserTonesQuery, _>(|user| {
				user.theme(paragraph).unwrap().scheme
			})
			.xpect_eq(ColorScheme::Light);
	}
}
