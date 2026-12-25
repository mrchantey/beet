//! [`ColorSchemeToggle`]: the header button cycling the scheme its user
//! sets, and [`SchemePin`], the copy of it a browser applies before paint.
use crate::prelude::*;
use crate::style::material::classes;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(feature = "scene")]
use beet_scene::prelude::*;

/// A header button cycling the scheme its user sets through auto, light and
/// dark, its [`Icon`] naming the current one: [`Contrast`](IconName::Contrast),
/// [`Sun`](IconName::Sun) or [`Moon`](IconName::Moon).
///
/// The scheme is the `scheme` of [`Theme`], written as any edit of it is
/// ([`SchemeToggle`]), so it is live on both surfaces. Reaching for it boots
/// a served page's runtime ([`PreBoot::INTENT`]); until then
/// `ColorSchemeScript` shows the icon of the scheme the browser pinned
/// ([`SchemePin`]).
#[template]
pub fn ColorSchemeToggle() -> impl Bundle {
	let icon = |scheme: Option<ColorScheme>, name: IconName| {
		rsx! {
			<span
				data-color-scheme-icon={SchemeToggle::keyword(scheme)}
				{(SchemeIcon(scheme), Attribute::bundle_option("hidden", scheme.is_some().then_some("")))}
			><Icon name={name}/></span>
		}
	};
	rsx! {
		<button
			type="button"
			data-color-scheme-toggle="auto"
			aria-label="Toggle color scheme"
			title="Color scheme: auto"
			{(
				SchemeToggle::default(),
				Attribute::bundle(PreBoot::INTENT, Value::Null),
				Classes::new([classes::BTN, classes::BTN_TEXT]),
			)}>
			{icon(None, IconName::Contrast)}
			{icon(Some(ColorScheme::Light), IconName::Sun)}
			{icon(Some(ColorScheme::Dark), IconName::Moon)}
		</button>
	}
}

/// A page holding one boots its runtime on intent, the click on it.
impl NeedsRuntime for ColorSchemeToggle {
	fn need(&self) -> RuntimeNeed { RuntimeNeed::full(BootPolicy::Intent) }
}

/// The state of a [`ColorSchemeToggle`]: the scheme its user sets, `None`
/// for auto, where each scope's own shows, or on the web the OS's.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component)]
#[component(on_add = hook_ext::observe(SchemeToggle::on_click))]
pub struct SchemeToggle {
	/// The scheme set as this toggle last wrote or read it.
	set: Option<ColorScheme>,
	/// Whether it has read the scheme set, once on its first frame.
	read: bool,
}

/// An icon of a [`ColorSchemeToggle`], shown while its scheme is the one
/// set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub struct SchemeIcon(Option<ColorScheme>);

impl SchemeToggle {
	/// The keyword of `scheme`, `auto` for none.
	fn keyword(scheme: Option<ColorScheme>) -> &'static str {
		scheme.map_or("auto", ColorScheme::keyword)
	}

	/// The scheme after `scheme`: auto, light, dark, then auto again.
	fn next(scheme: Option<ColorScheme>) -> Option<ColorScheme> {
		match scheme {
			None => Some(ColorScheme::Light),
			Some(ColorScheme::Light) => Some(ColorScheme::Dark),
			Some(ColorScheme::Dark) => None,
		}
	}

	/// System: show each toggle's icon of the scheme set, its user's
	/// session's where its surface keeps one, else what it last read or
	/// wrote.
	pub(crate) fn label(
		mut toggles: Query<(Entity, &mut SchemeToggle, &Children)>,
		surfaces: SurfaceQuery,
		users: Query<&UserTheme>,
		icons: Query<&SchemeIcon>,
		mut elements: ElementQueryMut,
		mut commands: Commands,
	) {
		for (entity, mut toggle, children) in toggles.iter_mut() {
			match surfaces
				.surface_of(entity)
				.and_then(|surface| users.get(surface).ok())
			{
				Some(user) => {
					let set = user.scheme();
					if toggle.set != set {
						toggle.set = set;
					}
				}
				None if !toggle.read => {
					toggle.read = true;
					// a page no user writes, ie one a server renders, reads
					// auto and says nothing; the read ends with its toggle,
					// ie a page rendered once and released
					commands.entity(entity).queue_async_local(
						async move |button: AsyncEntity| -> Result {
							let Ok(writes) = SchemeWrites::of(&button).await
							else {
								return OK;
							};
							let set = writes.current().await.ok().flatten();
							button
								.get_mut::<Self, _>(move |mut toggle| {
									toggle.set = set
								})
								.await
								.ok();
							OK
						},
					);
				}
				None => {}
			}
			let set = toggle.set;
			let Ok(mut button) = elements.get_mut(entity) else {
				continue;
			};
			let keyword = Self::keyword(set);
			if button.attribute_str("data-color-scheme-toggle") != Some(keyword)
			{
				button.set_attribute("data-color-scheme-toggle", keyword);
				button
					.set_attribute("title", format!("Color scheme: {keyword}"));
			}
			for child in children.iter() {
				let Ok(SchemeIcon(scheme)) = icons.get(child) else {
					continue;
				};
				let Ok(mut icon) = elements.get_mut(child) else {
					continue;
				};
				let hidden = *scheme != set;
				if icon.contains_attribute("hidden") != hidden {
					icon.toggle_attribute("hidden");
				}
			}
		}
	}

	/// Observer: read the scheme set again as every layer is, ie another
	/// tab's or another device's change of it.
	#[cfg(feature = "scene")]
	pub(crate) fn follow(
		_ev: On<LayersRefreshed>,
		mut toggles: Query<&mut SchemeToggle>,
	) {
		for mut toggle in toggles.iter_mut() {
			toggle.read = false;
		}
	}

	/// Observer: a click sets the scheme after the one set, read again from
	/// where its user's writes land, so a click a served page queued
	/// before its runtime booted cycles from what the record holds. The
	/// write ends with its toggle.
	fn on_click(
		ev: On<PointerUp>,
		toggles: Query<(), With<SchemeToggle>>,
		mut commands: Commands,
	) {
		// the event bubbles; act only at the button itself
		let toggle = ev.event_target();
		if !toggles.contains(toggle) {
			return;
		}
		commands.entity(toggle).queue_async_local(
			async move |button: AsyncEntity| -> Result {
				let writes = SchemeWrites::of(&button).await?;
				let next = Self::next(writes.current().await?);
				writes.write(next).await?;
				button
					.get_mut::<Self, _>(move |mut toggle| toggle.set = next)
					.await
					.ok();
				OK
			},
		);
	}
}

/// Where a [`ColorSchemeToggle`]'s user's scheme is set: the session where
/// the surface showing it keeps one, a terminal session's, else this
/// site's patch of the theme it wears.
#[cfg(feature = "scene")]
enum SchemeWrites {
	/// The surface's session record of [`Theme`].
	Session {
		surface: AsyncEntity,
		records: Records,
	},
	/// This site's patch of the theme at `scope`, set by `toggle`.
	Site {
		toggle: Entity,
		scope: AsyncEntity,
		fields: UserFields,
	},
}

#[cfg(feature = "scene")]
impl SchemeWrites {
	/// Where the scheme of `button`, a [`ColorSchemeToggle`], is set.
	///
	/// ## Errors
	/// Errors where `button` wears no theme and its surface keeps no session.
	async fn of(button: &AsyncEntity) -> Result<Self> {
		let world = button.world();
		let toggle = button.id();
		let (surface, scope) = world
			.with(move |world: &mut World| {
				let surface = world.with_state::<SurfaceQuery, _>(|surfaces| {
					surfaces.surface_of(toggle)
				});
				let scope = AncestorQuery::world_entity::<Theme>(world, toggle);
				(surface, scope)
			})
			.await;
		if let Some(surface) = surface.map(|surface| world.entity(surface))
			&& let Ok(records) = UserTheme::records(&surface).await
			&& records
				.stores()
				.iter()
				.any(|(layer, _)| *layer == Layer::Session)
		{
			return Self::Session { surface, records }.xok();
		}
		let scope = scope.ok_or_else(|| {
			bevyhow!("the scheme toggle {toggle} wears no theme to set")
		})?;
		let fields = world
			.with(move |world: &mut World| {
				UserFields::new(
					world,
					scope,
					DefId::of::<Theme>(),
					UserReach::Site,
				)
			})
			.await?;
		Self::Site {
			toggle,
			scope: world.entity(scope),
			fields,
		}
		.xok()
	}

	/// The scheme set there, `None` for auto.
	async fn current(&self) -> Result<Option<ColorScheme>> {
		let fields = match self {
			Self::Session { records, .. } => records
				.session(&UserTheme::collection())
				.await?
				.map(Value::into_map)
				.transpose()?
				.unwrap_or_default(),
			Self::Site { scope, fields, .. } => {
				let Some(records) = Records::of(scope).await? else {
					return Ok(None);
				};
				fields.read(&records).await?
			}
		};
		fields
			.get("scheme")
			.ok()
			.and_then(|scheme| scheme.clone().into_serde::<ColorScheme>().ok())
			.xok()
	}

	/// Set `scheme` there, `None` unsetting it, and read it into what the
	/// surface wears, its session's [`UserTheme`] or the browser's
	/// [`SchemePin`], released from the page's own pin so it shows.
	async fn write(&self, scheme: Option<ColorScheme>) -> Result {
		let key = SmolStr::new_static("scheme");
		match self {
			Self::Session { surface, records } => {
				let id = RecordId::named(UserTheme::collection(), Rkey::SELF);
				let mut fields = records
					.session(&UserTheme::collection())
					.await?
					.map(Value::into_map)
					.transpose()?
					.unwrap_or_default();
				match scheme {
					Some(scheme) => {
						fields.insert(key, Value::from_serde(scheme)?);
					}
					None => {
						fields.remove(key.as_str());
					}
				}
				match fields.is_empty() {
					true => records.remove(&id).await?,
					false => records.put(&id, Value::Map(fields)).await?,
				}
				UserTheme::read(surface).await
			}
			Self::Site {
				toggle,
				scope,
				fields,
			} => {
				match scheme {
					Some(scheme) => {
						fields
							.set(
								scope,
								Map::new([(key, Value::from_serde(scheme)?)]),
							)
							.await?
					}
					None => fields.unset(scope, [key]).await?,
				}
				SchemePin::release_page(scope, *toggle).await;
				SchemePin::copy(scope).await
			}
		}
	}
}

#[cfg(not(feature = "scene"))]
struct SchemeWrites;

#[cfg(not(feature = "scene"))]
impl SchemeWrites {
	/// Without scenes nothing keeps a user's patch, so a click sets nothing.
	async fn of(button: &AsyncEntity) -> Result<Self> {
		bevybail!(
			"the scheme toggle {} has nowhere to write: enable `beet_ui/scene`",
			button.id()
		)
	}
	async fn current(&self) -> Result<Option<ColorScheme>> { Ok(None) }
	async fn write(&self, _scheme: Option<ColorScheme>) -> Result { OK }
}

/// The scheme a browser applies to the document before paint: a copy of the
/// `scheme` the user's theme sets, this site's over everywhere's, written by
/// whatever writes the record and never read back as a source, held in
/// `localStorage` under [`KEY`](Self::KEY) for `ColorSchemeScript`'s one
/// synchronous read. A change dispatches [`EVENT`](Self::EVENT) on
/// `document`, and another tab hears it as a `storage` event.
pub struct SchemePin;

impl SchemePin {
	/// The `localStorage` key of the pin, `light` or `dark`, absent where
	/// the page follows the OS.
	pub const KEY: &'static str = "beet:color-scheme";
	/// The event dispatched on `document` as this tab writes the pin.
	pub const EVENT: &'static str = "beet-color-scheme-pin";
}

#[cfg(feature = "scene")]
impl SchemePin {
	/// Copy the scheme the user of `subject`, an entity wearing a
	/// [`Theme`], sets to the pin: this site's patch of the theme, else
	/// their home's record. Outside a browser, where nothing paints before
	/// a runtime, it reads nothing.
	///
	/// ## Errors
	/// Errors when nothing keeps `subject`'s records, and as a read does.
	pub async fn copy(subject: &AsyncEntity) -> Result {
		#[cfg(target_arch = "wasm32")]
		{
			let Some(records) = Records::of(subject).await? else {
				return OK;
			};
			let scope = subject.id();
			let fields = subject
				.world()
				.with(move |world: &mut World| {
					// no scene built the runtime's own theme, so no
					// patch of it can be a site's
					SceneTarget::place(world, scope)
						.is_ok()
						.then(|| {
							UserFields::new(
								world,
								scope,
								DefId::of::<Theme>(),
								UserReach::Site,
							)
						})
						.transpose()
				})
				.await?;
			let site = match fields {
				Some(fields) => {
					fields.read(&records).await?.get("scheme").ok().cloned()
				}
				None => None,
			};
			// a runtime with no home has only this site's
			let home = match records.home(&UserTheme::collection()).await {
				Ok(home) => home.and_then(|home| home.get("scheme").cloned()),
				Err(_) => None,
			};
			let scheme = site
				.or(home)
				.and_then(|scheme| scheme.into_serde::<ColorScheme>().ok());
			Self::write(scheme);
		}
		#[cfg(not(target_arch = "wasm32"))]
		let _ = subject;
		OK
	}
}

#[cfg(feature = "scene")]
impl SchemePin {
	/// Observer: copy the scheme again as every layer is read again, from
	/// the theme the page wears, the outermost a scene declares, else the
	/// runtime's own.
	pub(crate) fn follow(
		_ev: On<LayersRefreshed>,
		themes: Query<(Entity, Option<&ChildOf>), With<Theme>>,
		outer: AncestorQuery<Entity, With<Theme>>,
		mut commands: Commands,
	) {
		if cfg!(not(target_arch = "wasm32")) {
			return;
		}
		let global = outer.global_entity();
		let outermost = themes
			.iter()
			.filter(|(theme, _)| *theme != global)
			.find(|(_, parent)| {
				parent.is_none_or(|parent| {
					outer
						.get(parent.parent())
						.map_or(true, |theme| theme == global)
				})
			})
			.map_or(global, |(theme, _)| theme);
		commands.entity(outermost).queue_async_local(
			async |theme: AsyncEntity| SchemePin::copy(&theme).await,
		);
	}

	/// Release the page `toggle` sits in from its `?color-scheme` pin, a
	/// click being its user changing their mind: the param leaves the
	/// address, so `ColorSchemeScript` applies the pin again, and the scheme
	/// class the page body was served with for it leaves the body. Outside
	/// a browser a page's pin is its session's, which the toggle writes.
	async fn release_page(subject: &AsyncEntity, toggle: Entity) {
		#[cfg(target_arch = "wasm32")]
		{
			beet_core::web_utils::search_params_ext::remove(
				ColorSchemeParams::KEY,
			);
			subject
				.world()
				.with_state::<(RenderTreeQuery, Query<&mut Classes>), _>(
					move |(tree, mut classes)| {
						for ancestor in tree.iter_ancestors_inclusive(toggle) {
							let pins = [
								ColorScheme::LIGHT_CLASS,
								ColorScheme::DARK_CLASS,
							];
							// read before writing, so a body holding no pin
							// is left unchanged
							if let Ok(mut classes) = classes.get_mut(ancestor)
								&& pins.iter().any(|pin| classes.contains(pin))
							{
								for pin in &pins {
									classes.remove(pin);
								}
							}
						}
					},
				)
				.await;
		}
		#[cfg(not(target_arch = "wasm32"))]
		let _ = (subject, toggle);
	}
}

#[cfg(target_arch = "wasm32")]
impl SchemePin {
	/// Write `scheme` as the pin, `None` removing it, and tell this tab's
	/// `ColorSchemeScript`.
	fn write(scheme: Option<ColorScheme>) {
		let Some(window) = web_sys::window() else {
			return;
		};
		if let Ok(Some(storage)) = window.local_storage() {
			let written = match scheme {
				Some(scheme) => storage.set_item(Self::KEY, scheme.keyword()),
				None => storage.remove_item(Self::KEY),
			};
			if written.is_err() {
				warn!("the color scheme pin was not stored");
			}
		}
		if let (Some(document), Ok(event)) =
			(window.document(), web_sys::Event::new(Self::EVENT))
		{
			document.dispatch_event(&event).ok();
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A toggle released before its first read runs, ie on a page rendered
	/// once and released, ends the read rather than resolving a gone entity.
	#[beet_core::test]
	fn a_released_toggle_ends_its_read() {
		let mut world = (AsyncPlugin, BsxDefaultsPlugin).into_world();
		let toggle = world.spawn((SchemeToggle::default(), children![()])).id();
		world.run_system_once(SchemeToggle::label).unwrap();
		world.entity_mut(toggle).despawn();
		world.update_local();
	}
}
