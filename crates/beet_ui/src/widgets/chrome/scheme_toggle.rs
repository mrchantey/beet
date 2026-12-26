//! [`ColorSchemeToggle`]: the header button cycling the scheme its user sets.
use crate::prelude::*;
use crate::style::material::classes;
use beet_core::prelude::*;

/// A header button cycling the scheme its user sets through auto, light and
/// dark, its [`Icon`] naming the current one: [`Contrast`](IconName::Contrast),
/// [`Sun`](IconName::Sun) or [`Moon`](IconName::Moon).
///
/// Markup and a click script alone, over the `scheme` its user sets of the
/// nearest [`Theme`] ([`ColorScheme::user_ref`]), so it is one toggle on every
/// surface: a terminal's session, a tab's world, and a page only a script
/// serves. The button names the scheme set, and the sheet shows the icon of
/// that name ([`scheme_icon`](classes::scheme_icon)).
///
/// A page whose package ships no thin runtime boots its full one on the click
/// ([`PreBoot::SCRIPTED`]).
#[template]
pub fn ColorSchemeToggle() -> impl Bundle {
	let keyword = |scheme: Option<ColorScheme>| {
		scheme.map_or("auto", ColorScheme::keyword)
	};
	let icon = |scheme: Option<ColorScheme>, name: IconName| {
		rsx! {
			<span data-color-scheme-icon={keyword(scheme)}><Icon name={name}/></span>
		}
	};
	// a script reaching nothing but the theme it sets, whatever renders it
	#[cfg(feature = "action")]
	let reach = beet_action::prelude::ScriptConfig::new(["Theme"]);
	#[cfg(not(feature = "action"))]
	let reach = ();
	rsx! {
		<button
			type="button"
			aria-label="Toggle color scheme"
			{(
				ColorScheme::user_ref(keyword)
					.into_attribute("data-color-scheme-toggle", None),
				ColorScheme::user_ref(|scheme| format!("Color scheme: {}", keyword(scheme)))
					.into_attribute("title", None),
				Attribute::bundle(PreBoot::INTENT, PreBoot::SCRIPTED),
				Classes::new([classes::BTN, classes::BTN_TEXT]),
				reach,
			)}>
			{icon(None, IconName::Contrast)}
			{icon(Some(ColorScheme::Light), IconName::Sun)}
			{icon(Some(ColorScheme::Dark), IconName::Moon)}
			<script {OnEvent::new(OnEvent::CLICK)}>{include_str!("scheme_toggle.js")}</script>
		</button>
	}
}

/// A thin runtime serves the toggle, and shows what it set as the page paints.
/// Without one a page boots on the click.
impl NeedsRuntime for ColorSchemeToggle {
	fn need(&self) -> RuntimeNeed { RuntimeNeed::thin(BootPolicy::Intent) }
}
