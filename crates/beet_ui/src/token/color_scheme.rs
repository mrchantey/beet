//! The typed, queryable color-scheme handle for non-web targets.
//!
//! On the web the active scheme is driven entirely by the
//! `.light-scheme`/`.dark-scheme` classes, the document's own bound to what its
//! user set ([`ColorScheme::user_class`]) and the OS deciding where they set
//! nothing, and CSS re-themes for free. tui/native have no CSS engine, so [`ColorScheme`] is
//! the runtime handle: set it on an ancestor element and the style plugin
//! mirrors it onto [`Classes`], re-running the cascade.
use crate::prelude::Theme;
use beet_core::prelude::*;
use beet_net::prelude::RequestParts;

/// The param pinning a request's color scheme, `--color-scheme=light`,
/// read by whatever themes a render by request: a page's classes, a
/// terminal session, a raster.
#[derive(Debug, Default, Clone, Reflect)]
pub struct ColorSchemeParams {
	/// Pin the page's color scheme over the negotiated one.
	pub color_scheme: Option<ColorScheme>,
}

impl ColorSchemeParams {
	/// The key a request pins its scheme by, ie `?color-scheme=light`.
	pub const KEY: &str = "color-scheme";

	/// The scheme `parts` pins, if any. Lenient: a scheme no page knows is
	/// the negotiated one rather than a failed render.
	pub fn of(parts: &RequestParts) -> Option<ColorScheme> {
		parts
			.parse_params::<Self>()
			.ok()
			.and_then(|params| params.color_scheme)
	}
}

/// The active color scheme on an element, the typed counterpart to the
/// `.light-scheme`/`.dark-scheme` classes.
///
/// Query it to read the current scheme; mutate it to switch themes at runtime.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Component, Reflect,
)]
#[reflect(Component)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ColorScheme {
	/// Dark text on a light surface.
	Light,
	/// Light text on a dark surface.
	#[default]
	Dark,
}

impl ColorScheme {
	/// Parse a scheme keyword (`light`/`dark`), eg a `color-scheme` URL or CLI
	/// parameter.
	pub fn parse(value: &str) -> Option<Self> {
		match value {
			"light" => Some(Self::Light),
			"dark" => Some(Self::Dark),
			_ => None,
		}
	}

	/// The keyword [`parse`](Self::parse) reads, ie `light`.
	pub fn keyword(self) -> &'static str {
		match self {
			Self::Light => "light",
			Self::Dark => "dark",
		}
	}

	/// The light scheme's class.
	pub const LIGHT_CLASS: ClassName = ClassName::new_static("light-scheme");
	/// The dark scheme's class.
	pub const DARK_CLASS: ClassName = ClassName::new_static("dark-scheme");

	/// The scheme class this maps to.
	pub fn class(self) -> ClassName {
		match self {
			Self::Light => Self::LIGHT_CLASS,
			Self::Dark => Self::DARK_CLASS,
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

	/// The other scheme.
	pub fn other(self) -> Self {
		match self {
			Self::Light => Self::Dark,
			Self::Dark => Self::Light,
		}
	}

	/// The scheme an element resolves in by the classes of the tree: the
	/// nearest scheme class on `el` or its `ancestors` (nearest first), `None`
	/// for a tree carrying neither.
	pub fn nearest(
		el: &ElementView,
		ancestors: &[ElementView],
	) -> Option<Self> {
		core::iter::once(el).chain(ancestors).find_map(|view| {
			[Self::Light, Self::Dark].into_iter().find(|scheme| {
				view.contains_class(&scheme.class().as_selector())
			})
		})
	}

	/// Flip between light and dark.
	pub fn toggle(&mut self) {
		*self = match self {
			Self::Light => Self::Dark,
			Self::Dark => Self::Light,
		};
	}
}
