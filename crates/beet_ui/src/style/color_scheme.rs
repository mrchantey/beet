//! [`sync_color_scheme`], mirroring a [`ColorScheme`] onto its element's
//! [`Classes`] so the cascade re-themes, and the scheme as a CSS
//! `color-scheme` value, the scheme a browser draws its own controls in, and
//! the one a user set of their [`Theme`].
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

impl ColorScheme {
	/// The opposite scheme's class, removed from [`Classes`] on sync.
	fn inactive_class(self) -> ClassName {
		match self {
			Self::Light => Self::DARK_CLASS,
			Self::Dark => Self::LIGHT_CLASS,
		}
	}

	/// A binding to the scheme the user set of the nearest [`Theme`], shown as
	/// `shown` says of it, `None` where they set none.
	pub fn user_ref<Shown: Into<Value>>(
		shown: impl Fn(Option<Self>) -> Shown,
	) -> UserFieldRef {
		Self::user_field().with_shown(
			ShownAs::new(
				[Self::Light, Self::Dark]
					.map(|scheme| (scheme.variant_name(), shown(Some(scheme)))),
			)
			.unset(shown(None)),
		)
	}

	/// The class a document's root wears for the scheme its user set, none
	/// where they follow the OS, whose the stylesheet then is
	/// ([`CssBuilder`]).
	pub fn user_class() -> UserFieldRef {
		Self::user_field().with_shown(ShownAs::new(
			[Self::Light, Self::Dark].map(|scheme| {
				(scheme.variant_name(), scheme.class().as_selector())
			}),
		))
	}

	/// The `media` of a tag for this scheme alone, ie a head's tint: the OS
	/// decides until the user sets a scheme.
	pub fn user_media(self) -> UserFieldRef {
		Self::user_ref(|set| match set {
			None => {
				format!("(prefers-color-scheme: {})", self.keyword())
			}
			Some(scheme) if scheme == self => "all".into(),
			Some(_) => "not all".into(),
		})
	}

	/// This scheme as a page's address pins it, `?color-scheme=light`.
	pub fn into_pin(self) -> UserFieldPin {
		UserFieldPin {
			param: ColorSchemeParams::KEY.into(),
			value: Value::str(self.variant_name()),
		}
	}

	/// The binding to a [`Theme`]'s scheme as its user set it.
	fn user_field() -> UserFieldRef {
		UserFieldRef::new(DefId::of::<Theme>(), "scheme")
	}

	/// The scheme's name in a record.
	fn variant_name(self) -> &'static str {
		match self {
			Self::Light => "Light",
			Self::Dark => "Dark",
		}
	}
}

/// The CSS `color-scheme` keyword, `light` or `dark`.
impl AsCssValue for ColorScheme {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Light => "light",
			Self::Dark => "dark",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// Mirror [`ColorScheme`] onto an entity's [`Classes`] whenever it changes, so
/// the class-based cascade (and thus `resolve_styles`) reflects the new scheme.
pub(crate) fn sync_color_scheme(
	mut commands: Commands,
	mut query: Query<
		(Entity, &ColorScheme, Option<&mut Classes>),
		Changed<ColorScheme>,
	>,
) {
	for (entity, scheme, classes) in query.iter_mut() {
		let active = scheme.class();
		let inactive = scheme.inactive_class();
		match classes {
			Some(mut classes) => {
				classes.remove(&inactive);
				classes.insert_class(active);
			}
			None => {
				commands.entity(entity).insert(Classes::new([active]));
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::style::material::MaterialStylePlugin;
	use crate::style::material::classes;

	/// Toggling [`ColorScheme`] at runtime re-resolves the cached non-web style,
	/// so the surface foreground flips between the light and dark schemes. The
	/// page's surface *fill* is web-only, so the foreground (not the background)
	/// is what the terminal cascade themes per scheme.
	#[beet_core::test]
	fn scheme_toggle_reresolves() {
		// `RealtimeParsePlugin` wires `PostParseTree` into the main loop so
		// `update_local` re-resolves styles, matching a realtime runtime's
		// repaint
		let mut world = (
			MaterialStylePlugin::default(),
			StylePlugin,
			RealtimeParsePlugin,
		)
			.into_world();
		let entity = world
			.spawn((
				rsx! { <div/> },
				Classes::new([classes::PAGE]),
				ColorScheme::Light,
				FlexBuffer::new(40),
			))
			.id();
		world.update_local();
		let light_fg = world
			.entity(entity)
			.get::<VisualStyle>()
			.unwrap()
			.foreground;

		// flip to dark at runtime — only the typed handle changes
		world
			.entity_mut(entity)
			.get_mut::<ColorScheme>()
			.unwrap()
			.toggle();
		world.update_local();
		let dark_fg = world
			.entity(entity)
			.get::<VisualStyle>()
			.unwrap()
			.foreground;

		light_fg.is_some().xpect_true();
		(light_fg != dark_fg).xpect_true();
		// the handle also mirrored onto the cascade classes
		world
			.entity(entity)
			.get::<Classes>()
			.unwrap()
			.contains_name(&classes::DARK_SCHEME)
			.xpect_true();
	}
}
