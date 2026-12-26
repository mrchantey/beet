//! [`SessionTheme`]: the theme a request sets, a terminal session's pinned
//! over what its user set, a web page's for as long as its url says it.
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// The keys a request sets over every theme it shows, a terminal's for its
/// session and a web page's for its url, beside the `--color-scheme`
/// [`ColorSchemeParams`] declares, read under the name [`SessionTheme`] by
/// every server opening sessions and declared by every page's layout.
#[derive(Debug, Default, Clone, Reflect)]
pub struct SessionThemeParams {
	/// Theme keys worn over every theme shown, by a terminal for its session
	/// and by a web page while its url holds them, ie
	/// `--theme.primary=#ff0000`.
	pub theme: ThemeKeys,
}

/// A terminal session's theme (design item 318): a session is one user's,
/// as a browser tab is, so what its request sets is worn by the session, never
/// written to the theme of the scope it shows, which every other session
/// reads too.
///
/// Its request's `--color-scheme` and the dotted group `--theme.<key>` are
/// pinned over every [`Theme`] the session shows: a flag names no document
/// whose theme it patches. Beneath them it wears what its user set of each
/// theme, everywhere and at this site ([`UserReach`](beet_scene::prelude::UserReach)),
/// read into the surface's [`UserTheme`] before its first page. A pin its
/// user sets again on a page gives way to what they chose
/// ([`UserTheme::release`]).
///
/// ```sh
/// beet --server=tui --color-scheme=light --theme.primary=#ff0000
/// ssh -t <host> '/docs?theme.primary=%23ff0000'
/// ```
///
/// A web page's url sets the same keys, `/docs?theme.primary=%23ff0000`, worn
/// by the page whichever runtime renders it ([`css`](Self::css)) and stored
/// nowhere: the next page opened without them shows its own.
pub struct SessionTheme;

impl SessionTheme {
	/// The [`Installer`] declaring the session's keys on every entity
	/// `Declarer` is inserted on, so `--help` lists them and a malformed one
	/// is refused.
	pub fn declare_on<Declarer: Component>() -> impl Installer {
		SubtreeParams::declare_on_with::<Declarer>(ParamsDeclaration::new::<
			Self,
			SessionThemeParams,
		>())
	}

	/// What the surface of a session carries: `pinned` over every theme it
	/// shows, and the tables its user's records are kept in where nothing
	/// else keeps them, gone when the session ends. What its user set of each
	/// theme is read before its first page ([`UserTheme::read`]).
	pub fn surface(pinned: Map) -> impl Bundle {
		(UserTheme::new(pinned), SurfaceUserTables::default())
	}

	/// The fields `params` seed a session's theme with: `color-scheme` as
	/// `scheme`, leniently as a page reads it, and each `theme.<key>` given.
	///
	/// ## Errors
	/// Errors when a key is malformed, ie a color no spelling parses.
	pub fn seed(
		params: &RequestParams,
		registry: &AppTypeRegistry,
	) -> Result<Map> {
		let mut parts = RequestParts::get("/");
		parts.params_mut().extend(params.iter().cloned());
		let mut fields = parts
			.parse_params::<SessionThemeParams>()?
			.theme
			.fields(&registry.read())?;
		if let Some(scheme) = ColorSchemeParams::of(&parts) {
			fields.insert(
				SmolStr::new_static("scheme"),
				Value::from_serde(scheme)?,
			);
		}
		fields.xok()
	}

	/// The theme a page's url sets over the one it is served in, ie
	/// `?theme.primary=%23ff0000`, `None` where it sets no key. The scheme
	/// is the page body's ([`PageClasses`]).
	///
	/// ## Errors
	/// Errors when a key is malformed, ie a color no spelling parses.
	pub fn of_url(
		params: &RequestParams,
		registry: &AppTypeRegistry,
	) -> Result<Option<UserTheme>> {
		let mut fields = Self::seed(params, registry)?;
		fields.remove("scheme");
		(!fields.is_empty()).then(|| UserTheme::new(fields)).xok()
	}

	/// The css laying the theme `params` sets over a page's sheet baked in
	/// `theme`, `None` where it changes no tone.
	///
	/// ## Errors
	/// Errors as [`of_url`](Self::of_url) does.
	pub fn css(
		params: &RequestParams,
		theme: &Theme,
		registry: &AppTypeRegistry,
	) -> Result<Option<String>> {
		let Some(user) = Self::of_url(params, registry)? else {
			return Ok(None);
		};
		let laid = user.lay_pinned(theme, &registry.read())?;
		ThemeTones::new(&laid)
			.css_over(&ThemeTones::new(theme))
			.xok()
	}

	/// `url` without the scheme and theme keys a session's request pins, so
	/// the page it opens pins none itself and follows its user as they choose
	/// others: what is left is the page's.
	pub fn strip(mut url: Url) -> Url {
		url.params_mut().retain(|entry| {
			entry.key != ColorSchemeParams::KEY
				&& entry.key.split('.').next() != Some("theme")
		});
		url
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;
	use beet_ui::prelude::*;

	fn red() -> Color { Color::srgb_u8(0xff, 0, 0) }

	/// The fields `query` seeds, as a theme's fields read them.
	fn seed(world: &World, query: &str) -> Result<Map> {
		SessionTheme::seed(
			&RequestParams::parse_query(query),
			world.resource::<AppTypeRegistry>(),
		)
	}

	/// The scheme and each key given seed the session's theme, and nothing
	/// else the request carries.
	#[beet_core::test]
	fn seeds_the_scheme_and_keys() {
		let world = RouterPlugin::world();
		let fields = seed(
			&world,
			"server=tui&color-scheme=light&theme.primary=%23ff0000",
		)
		.unwrap();
		fields
			.keys()
			.map(SmolStr::as_str)
			.collect::<HashSet<_>>()
			.xpect_eq(
				["scheme", "primary"].into_iter().collect::<HashSet<_>>(),
			);
		let theme = UserTheme::new(fields)
			.lay_pinned(
				&Theme::default(),
				&world.resource::<AppTypeRegistry>().read(),
			)
			.unwrap();
		theme.scheme.xpect_eq(ColorScheme::Light);
		theme.primary.xpect_eq(Some(red()));
		seed(&world, "server=tui").unwrap().is_empty().xpect_true();
	}

	/// A url's keys declare the tones they change over the page's own and no
	/// other, and one setting none declares nothing.
	#[beet_core::test]
	fn a_url_lays_its_keys_over_the_page() {
		let world = RouterPlugin::world();
		let css = |query: &str| {
			SessionTheme::css(
				&RequestParams::parse_query(query),
				&Theme::default(),
				world.resource::<AppTypeRegistry>(),
			)
			.unwrap()
		};
		css("color-scheme=light").xpect_none();
		let tone = |palette| ThemeTones::variable(palette, 40).to_string();
		css("theme.primary=%23ff0000")
			.unwrap()
			.xpect_starts_with(":root{")
			.xpect_contains(&format!("{}:", tone(ThemePalette::Primary)))
			.xnot()
			.xpect_contains(&format!("{}:", tone(ThemePalette::Error)));
	}

	/// A malformed key is refused by name, as a request is.
	#[beet_core::test]
	fn refuses_a_malformed_key() {
		let world = RouterPlugin::world();
		seed(&world, "theme.primary=nope")
			.unwrap_err()
			.to_string()
			.xpect_contains("primary");
	}

	/// The theme `surface` wears of `scope`'s.
	fn worn(world: &World, surface: Entity, scope: Entity) -> Theme {
		world
			.get::<UserTheme>(surface)
			.unwrap()
			.lay(
				scope,
				world.get::<Theme>(scope).unwrap(),
				&world.resource::<AppTypeRegistry>().read(),
			)
			.unwrap()
	}

	/// A session whose user keeps a home wears its record over a site's theme
	/// with its own flag laid over both, key by key.
	#[beet_core::test]
	async fn a_signed_in_session_wears_its_home_under_its_flags() {
		let mut world = RouterPlugin::world();
		let home = TableStore::new(InMemoryTableStore::new());
		let collection = UserTheme::collection();
		let blue = Color::srgb_u8(0, 0, 0xff);
		let registry = world.resource::<AppTypeRegistry>().clone();
		let record = ThemeKeys {
			primary: Some(blue),
			secondary: Some(blue),
			..default()
		}
		.fields(&registry.read())
		.unwrap();
		Records::user(home.clone())
			.with_collection(collection.clone(), Owner::User)
			.put(&RecordId::named(collection, Rkey::SELF), Value::Map(record))
			.await
			.unwrap();
		let flags = seed(&world, "theme.primary=%23ff0000").unwrap();
		let site = world.spawn(Theme::default()).id();
		let surface = world
			.spawn((home, HomeTableStore, children![SessionTheme::surface(
				flags
			)]))
			.get::<Children>()
			.unwrap()[0];
		world
			.run_async_local_then(async move |world| {
				UserTheme::read(&world.entity(surface)).await
			})
			.await
			.unwrap();
		let theme = worn(&world, surface, site);
		theme.primary.xpect_eq(Some(red()));
		theme.secondary.xpect_eq(Some(blue));
	}

	/// A session already open wears its home's theme as it changes, ie as
	/// another device's reaches this one.
	#[beet_core::test]
	async fn an_open_session_follows_its_home() {
		let mut world = RouterPlugin::world();
		let home = TableStore::new(InMemoryTableStore::new());
		let site = world.spawn(Theme::default()).id();
		let surface = world
			.spawn((home.clone(), HomeTableStore, children![
				SessionTheme::surface(default())
			]))
			.get::<Children>()
			.unwrap()[0];
		world
			.run_async_local_then(async move |world| {
				UserTheme::read(&world.entity(surface)).await
			})
			.await
			.unwrap();
		Records::user(TableStore::new(InMemoryTableStore::new()))
			.with_home(home)
			.put_home(&UserTheme::collection(), value!({ "scheme": "Dark" }))
			.await
			.unwrap();
		SceneLayers::refresh(&mut world);
		world.run_schedule(RecordSync);
		AsyncRunner::settle_async_tasks(&mut world).await;
		world.run_schedule(RecordSync);
		worn(&world, surface, site)
			.scheme
			.xpect_eq(ColorScheme::Dark);
	}
}
