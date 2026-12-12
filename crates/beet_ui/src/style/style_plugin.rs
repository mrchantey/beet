use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

#[derive(Default)]
pub struct StylePlugin;

impl Plugin for StylePlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(TokenPlugin, ParsePlugin, CssPlugin)>()
			.register_type::<ColorScheme>()
			.register_type::<FontFace>()
			.register_type::<Paint>()
			.add_plugins((
				TypedInlineStylePlugin::<Fill>::default(),
				TypedInlineStylePlugin::<Stroke>::default(),
				TypedInlineStylePlugin::<Opacity>::default(),
			));
		// a paint is authored as its text, `{Fill{paint: "$token:Primary"}}`
		LiteralParser::register::<Paint>(
			LiteralParser::new(|value: &Value| match value {
				Value::Str(text) => Paint::parse(text).map(Some),
				_ => Ok(None),
			})
			.with_hint("a paint, ie `#006C4F` or `$token:Primary`"),
		);

		// a scheme is authored as its keyword, `<Rule scheme="dark">`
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

		// mirror the typed scheme handle onto classes before the cascade runs,
		// so a runtime scheme switch re-themes on non-web targets.
		app.add_systems(
			PostParseTree,
			sync_color_scheme.before(ResolveStylesSet),
		);

		// ease displayed styles toward the cascade's resolved targets. `Time`
		// is initialized here so a host without `TimePlugin` (eg a one-shot
		// render) still builds; its transitions simply never advance.
		app.init_resource::<Time>()
			.configure_sets(
				PostParseTree,
				AnimateStylesSet.after(ResolveStylesSet),
			)
			.add_systems(
				PostParseTree,
				animate_visual_transitions.in_set(AnimateStylesSet),
			);

		// terminal/char-cell defaults for prose elements (em → italic,
		// a → underline, …), expressed as ordinary tag rules.
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(default_element_rules());

		// the cascade, with the fence passes ahead of it: a diagram is drawn
		// before the highlighter could tokenize it (`DiagramSet`), and
		// the spans and figures both get styled by the one pass. It runs only
		// where a charcell buffer paints what it resolves, so never on the
		// web, where the browser cascades the stylesheet the server baked
		app.configure_sets(
			PostParseTree,
			(
				DiagramSet.before(ResolveStylesSet),
				ResolveStylesSet.run_if(paints_charcell),
			),
		)
		.add_systems(PostParseTree, resolve_styles.in_set(ResolveStylesSet));

		#[cfg(feature = "mermaid")]
		{
			app.install(MermaidParser::default())
				.register_type::<MermaidDiagram>()
				.add_systems(
					PostParseTree,
					materialize_diagrams.in_set(DiagramSet),
				);
			// the `:root` defaults, so the stylesheet states `--diagram-render:
			// auto` for a script to read, the cascade always resolves a mode, and
			// every paint role has its material color for the svg's `var()`s
			let mut rules =
				app.world_mut().global_mut().get_or_init::<RuleSet>();
			rules.default_rule_mut().push_declarations(
				diagram_paint_defaults().with_canonical(DiagramRender::Auto),
			);
			rules.extend_rules(diagram_rules());
			// a page built again lays out only the diagrams that changed
			#[cfg(all(feature = "mermaid_svg", not(target_arch = "wasm32")))]
			app.init_resource::<DiagramSvgCache>();
		}

		#[cfg(all(
			feature = "syntax_highlighting",
			not(target_arch = "wasm32")
		))]
		{
			// highlight code blocks into styled spans, then resolve styles
			app.init_resource::<SyntaxHighlighting>().add_systems(
				PostParseTree,
				apply_syntax_highlighting
					.after(DiagramSet)
					.before(ResolveStylesSet),
			);
			// register the default theme so `.hl-<capture>` classes emitted by
			// `apply_syntax_highlighting` resolve to a foreground color with no
			// further setup: each class rule redirects `color` to a syntax
			// token whose value lives in the root rule's declarations.
			let mut rules =
				app.world_mut().global_mut().get_or_init::<RuleSet>();
			rules.default_rule_mut().push_declarations(
				Rule::new().with_extend(syntax::default_scheme()),
			);
			rules.extend_rules(syntax::class_rules());
			// scheme-aware overrides: the `.light-scheme`/`.dark-scheme` body class
			// re-tints the highlight tokens (the root default is the dark palette,
			// unreadable on a light background).
			rules.extend_rules(vec![
				syntax::light_scheme(),
				syntax::dark_scheme(),
			]);
			// register the syntax tokens' CSS resolvers so the web `Stylesheet`
			// can serialize the `.hl-<capture>` color variables (otherwise it
			// errors with "no CSS resolver registered" once a code block emits them).
			app.world_mut()
				.get_resource_or_init::<CssTokenMap>()
				.extend(syntax::token_map());
		}
	}
}

/// The [`PostParseTree`] set diagrams are drawn in, ahead of the syntax
/// highlighter and [`ResolveStylesSet`]: what a diagram is drawn as is in place
/// before the highlighter could tokenize it. Empty without the `mermaid`
/// feature.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct DiagramSet;

/// The [`PostParseTree`] set that resolves [`VisualStyle`](crate::style::VisualStyle),
/// [`LayoutStyle`](crate::style::LayoutStyle), and [`BoxStyle`](crate::style::BoxStyle)
/// from the [`RuleSet`] cascade. Charcell decorations and the paint pipeline
/// run after it, and it runs only in a world holding a charcell buffer
/// ([`DoubleBuffer`], [`FlexBuffer`]): a page served or painted to the DOM
/// is styled by the stylesheet the server bakes, and a writer resolving a
/// document reads [`CascadeQuery`] itself.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct ResolveStylesSet;

/// Whether anything in the world paints the cascade's output: a charcell
/// buffer, a terminal's or a one-shot render's.
fn paints_charcell(
	doubles: Query<(), With<DoubleBuffer>>,
	flexes: Query<(), With<FlexBuffer>>,
) -> bool {
	!doubles.is_empty() || !flexes.is_empty()
}
