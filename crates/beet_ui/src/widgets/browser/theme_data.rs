//! `ThemeData` widget: the active theme as json a page's scripts read.
use crate::prelude::*;
use beet_core::prelude::*;

/// Emits the [`ThemeTones`] its scope resolves as `<script
/// type="application/json" id="beet-theme">`, for a page whose scripts draw
/// in the brand colors, the logo designer alone. A user's change of a theme
/// is a patch any edit writes (`ComponentInspector`), never a script's.
///
/// The object holds two maps, each keyed by [`ThemePalette::name`]:
/// - `keys`: each palette's key color, the theme's own where it sets one.
/// - `tones`: every tone 0 to 100 as hex, [`ThemeTones`].
///
/// A tone's css variable is `--org-beet-ui-themeTones-<palette>-<n>`
/// ([`ThemeTones::variable`]).
///
/// Only a page asking for it carries it: the tones are a few kilobytes.
#[template(system)]
pub fn ThemeData(
	entity: Entity,
	tones: AncestorQuery<&ThemeTones>,
) -> Result<impl Bundle> {
	let tones = tones.get(entity)?;
	let keys = ThemePalette::ALL
		.into_iter()
		.map(|palette| {
			(
				SmolStr::from(palette.name()),
				Value::str(tones.key(palette).to_srgba().to_hex()),
			)
		})
		.collect::<Map>();
	let json = value!({
		"keys": keys,
		"tones": Value::from_serde(tones)?,
	})
	.to_json_string();
	rsx! {
		<script type="application/json" id="beet-theme">{json}</script>
	}
	.xok()
}
