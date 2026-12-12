use crate::prelude::*;
use beet_core::prelude::*;

/// Gives the global entity ([`World::global`]) its [`RuleSet`], the layer every plugin's rules
/// land in and every tree resolves through, and teaches every authoring seam
/// how a [`ColorScheme`] is spelled.
#[derive(Default)]
pub struct TokenPlugin;

impl Plugin for TokenPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<CorePlugin>()
			.register_type::<ColorScheme>()
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>();
		// a scheme is authored as its keyword, `<Rule scheme="dark">`,
		// `--color-scheme=dark`
		LiteralParser::register::<ColorScheme>(
			LiteralParser::new(|value: &Value| match value {
				Value::Str(text) => {
					ColorScheme::parse(text).map(Some).ok_or_else(|| {
						bevyhow!(
							"`{text}` is no color scheme, ie `light` or `dark`"
						)
					})
				}
				_ => Ok(None),
			})
			.with_hint("a color scheme, `light` or `dark`"),
		);
	}
}
