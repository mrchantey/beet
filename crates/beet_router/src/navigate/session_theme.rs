//! [`SessionTheme`]: a terminal session's theme, the session layer its
//! request seeds and the account's layers beneath it.
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// The keys a terminal session's request sets over every theme it shows,
/// beside the `--color-scheme` [`ColorSchemeParams`] declares, read under
/// the name [`SessionTheme`] by every server opening sessions.
#[derive(Debug, Default, Clone, Reflect)]
pub struct SessionThemeParams {
	/// Theme keys this session wears over every theme it shows, ie
	/// `--theme.primary=#ff0000`.
	pub theme: ThemeKeys,
}

/// A terminal session's theme (design item 318): a session is one user's,
/// as a browser tab is, so what its request sets is a layer of the session, never
/// the theme of the scope it shows, which every other session reads too.
///
/// Each session's surface is a session layer of its own, an in-memory
/// [`SessionTableStore`] ([`layer`](Self::layer)), and its request seeds
/// the session's record of `org.beet.ui.theme` there: `--color-scheme` as
/// `scheme` and the dotted group `--theme.<key>` as the keys. A flag names
/// no document whose theme it patches, so the record lays over every
/// [`Theme`] the session shows, as a record of the user's home does, and nearer.
/// Beneath it sits the account's home record, from the [`HomeTableStore`]
/// nearest above the surface (a signed in runtime's root, or the global
/// entity), and nothing terminal-only is stored: both are read into the
/// surface's [`UserTheme`] before its first page, home first and the
/// session over it.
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
	/// `Server` is inserted on, so `--help` lists them and a malformed one
	/// is refused.
	pub fn declare_on<Server: Component>() -> impl Installer {
		SubtreeParams::declare_on_with::<Server>(ParamsDeclaration::new::<
			Self,
			SessionThemeParams,
		>())
	}

	/// A session's own layer, the bundle its surface carries: an in-memory
	/// table store designated the session's, gone when the session ends.
	pub fn layer() -> impl Bundle {
		(
			TableStore::new(InMemoryTableStore::new()),
			SessionTableStore,
		)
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
		(!fields.is_empty())
			.then(|| UserTheme::new(Value::Map(fields)))
			.xok()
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
		let laid = user.lay(theme, &registry.read())?;
		ThemeTones::new(&laid)
			.css_over(&ThemeTones::new(theme))
			.xok()
	}

	/// `url` without the scheme and theme keys a session's request seeds
	/// its layer with, so the page it opens pins none and follows the
	/// session's layer as it changes: what is left is the page's.
	pub fn strip(mut url: Url) -> Url {
		url.params_mut().retain(|entry| {
			entry.key != ColorSchemeParams::KEY
				&& entry.key.split('.').next() != Some("theme")
		});
		url
	}

	/// Open `surface`'s session: write `seed` as its record, where it sets
	/// anything, then read its layers into its [`UserTheme`].
	///
	/// ## Errors
	/// Errors when `surface` keeps no session ([`layer`](Self::layer)), and
	/// as the write and read do.
	pub async fn open(surface: &AsyncEntity, seed: Map) -> Result {
		if !seed.is_empty() {
			UserTheme::records(surface)
				.await?
				.put(
					&RecordId::named(UserTheme::collection(), Rkey::SELF),
					Value::Map(seed),
				)
				.await?;
		}
		UserTheme::read(surface).await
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
		let theme = UserTheme::new(Value::Map(fields))
			.lay(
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

	/// A signed in session, its account's home above its surface, wears
	/// the home record with its own flag laid over it, key by key.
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
		let surface = world
			.spawn((home, HomeTableStore, children![SessionTheme::layer()]))
			.get::<Children>()
			.unwrap()[0];
		let flags = seed(&world, "theme.primary=%23ff0000").unwrap();
		world
			.run_async_local_then(async move |world| {
				SessionTheme::open(&world.entity(surface), flags).await
			})
			.await
			.unwrap();
		let theme = world
			.get::<UserTheme>(surface)
			.unwrap()
			.lay(&Theme::default(), &registry.read())
			.unwrap();
		theme.primary.xpect_eq(Some(red()));
		theme.secondary.xpect_eq(Some(blue));
	}

	/// A session already open wears its home's theme as it changes, ie as
	/// another device's reaches this one.
	#[beet_core::test]
	async fn an_open_session_follows_its_home() {
		let mut world = RouterPlugin::world();
		let home = TableStore::new(InMemoryTableStore::new());
		let surface = world
			.spawn((home.clone(), HomeTableStore, children![
				SessionTheme::layer()
			]))
			.get::<Children>()
			.unwrap()[0];
		world
			.run_async_local_then(async move |world| {
				SessionTheme::open(&world.entity(surface), default()).await
			})
			.await
			.unwrap();
		Records::user(TableStore::new(InMemoryTableStore::new()))
			.with_home(home)
			.put_home(&UserTheme::collection(), value!({ "scheme": "Dark" }))
			.await
			.unwrap();
		SceneLayers::refresh(&mut world);
		AsyncRunner::settle_async_tasks(&mut world).await;
		world
			.get::<UserTheme>(surface)
			.unwrap()
			.scheme()
			.xpect_eq(Some(ColorScheme::Dark));
	}
}
