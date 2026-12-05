//! `ThemeData` widget: the active theme as json a page's scripts read.
use crate::prelude::*;
use crate::style::CssVariable;
use crate::style::StyleQuery;
use crate::widgets::BakedStylesheet;
use beet_core::prelude::*;

/// Emits the [`ThemeTones`] its scope resolves as `<script
/// type="application/json" id="beet-theme">`, for a page whose scripts draw in
/// or edit the brand colors: a logo designer, a palette editor.
///
/// The object holds three maps, each keyed by [`ThemePalette::name`]:
/// - `keys`: each palette's key color, the theme's own where it sets one.
/// - `tones`: every tone 0 to 100 as hex, [`ThemeTones`].
/// - `variables`: the css variable each tone the cascade declares is named by
///   in the page's [`Stylesheet`], keyed by tone, so a script overriding a tone
///   on `<html>` recolors every role reading it. Each is the tone's public
///   name, `--tone-<palette>-<n>`, fixed in every build.
///
/// Only a page asking for it carries it: the tones are a few kilobytes.
#[template(system)]
pub fn ThemeData(
	entity: Entity,
	tones: AncestorQuery<&ThemeTones>,
	style: StyleQuery,
) -> Result<impl Bundle> {
	let tones = tones.get(entity)?;
	let names =
		style.variable_names(entity, &BakedStylesheet::builder(false))?;
	let tokens = ThemeTones::tokens();
	let mut keys = Map::default();
	let mut variables = Map::default();
	for palette in ThemePalette::ALL {
		keys.insert(palette.name(), tones.key(palette).to_srgba().to_hex());
		let ramp = tokens
			.iter()
			.filter(|(held, ..)| *held == palette)
			.filter_map(|(_, tone, token)| {
				names.get(&CssVariable::from_token_key(token.key())).map(
					|name| {
						(tone.to_string().into(), Value::str(name.to_string()))
					},
				)
			})
			.collect::<Map>();
		variables.insert(palette.name(), ramp);
	}
	let json = value!({
		"keys": keys,
		"tones": Value::from_serde(tones)?,
		"variables": variables,
	})
	.to_json_string();
	rsx! {
		<script type="application/json" id="beet-theme">{json}</script>
	}
	.xok()
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::style::material::MaterialStylePlugin;
	use beet_core::prelude::*;

	/// `variables` reports each tone's public name.
	#[beet_core::test]
	fn reports_public_names() {
		let mut world =
			(TemplatePlugin, MaterialStylePlugin, StylePlugin).into_world();
		let entity = world.spawn_template(rsx! { <ThemeData/> }).unwrap().id();
		crate::widgets::test_ext::render_world(&mut world, entity)
			.xpect_contains(r#""40":"--tone-primary-40""#)
			.xpect_contains(r#""94":"--tone-neutral-light-94""#);
	}
}
