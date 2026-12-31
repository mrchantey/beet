//! The shared class-name vocabulary and the Material Design 3 rules that style it.
//!
//! Each submodule colocates a category's [`ClassName`] constants with the
//! [`Rule`]s that map them to design tokens, so the names that widgets *emit*
//! and the rules that *style* them live side by side. The constants are the
//! contract between the two layers: widgets (the `template` feature) emit these
//! classes and this rule set (the `style` feature, Material Design 3 today) maps
//! them to design tokens.
//!
//! This is the *shared* vocabulary, which is why it is central rather than
//! colocated with one widget (see `style`'s module docs): a name here is claimed
//! by more than one widget and implemented by whichever styling system is
//! installed. A class only one widget emits stays with that widget.
//!
//! Exported as `pub mod classes`, so callers always reach a class name through
//! the `classes::` prefix, eg `classes::CARD_FILLED` rather than a bare
//! `CARD_FILLED`.
use crate::prelude::*;
use crate::style::material::typography as type_tokens;
use crate::style::*;
use beet_core::prelude::*;

pub mod buttons;
pub mod color_scheme;
pub mod forms;
pub mod geometry;
pub mod layout;
pub mod record;
pub mod sidebar;
pub mod table;
pub mod typography;
pub mod utilities;

pub use buttons::*;
pub use color_scheme::*;
pub use forms::*;
pub use geometry::*;
pub use layout::*;
pub use record::*;
pub use sidebar::*;
pub use table::*;
pub use typography::*;
pub use utilities::*;

/// Every Material Design component rule, a widget family's with its feature. A
/// rule for a plain element (`<table>`, `<form>`, `<main>`) is always held, as
/// a document writes one with no widget.
///
/// The order is the cascade's: a later rule wins a tie.
pub fn all_rules() -> Vec<Rule> {
	let mut rules = Vec::new();
	rules.extend([
		button_base(),
		button_filled(),
		button_outlined(),
		button_text(),
		button_tonal(),
		button_elevated(),
		button_secondary(),
		button_tertiary(),
		button_error(),
		button_icon(),
		button_icon_standard(),
		// the focus ring, after every variant it rings
		button_focus(),
		card_filled(),
		card_elevated(),
		card_outlined(),
		text_display_large(),
		text_display_medium(),
		text_display_small(),
		text_headline_large(),
		text_headline_medium(),
		text_headline_small(),
		text_title_large(),
		text_title_medium(),
		text_title_small(),
		text_body_large(),
		text_body_medium(),
		text_body_small(),
		text_label_large(),
		text_label_medium(),
		text_label_small(),
		text_wordmark(),
		text_eyebrow(),
		color_primary(),
		shape_none(),
		shape_extra_small(),
		shape_small(),
		shape_medium(),
		shape_large(),
		shape_extra_large(),
		shape_full(),
		elevation_0(),
		elevation_1(),
		elevation_2(),
		elevation_3(),
		elevation_4(),
		elevation_5(),
	]);
	#[cfg(feature = "chrome")]
	rules.extend(page_bar_rules());
	rules.extend([
		footer(),
		footer_side(),
		container(),
		grid(),
		// prose overrides of the user agent element defaults, which every
		// author rule outranks
		prose_block_gap(),
		link_prose(),
		// terminal-only: the `<img>`/`<iframe>` link fallbacks read as links
		link_fallback_prose(),
		mark_prose(),
		code_prose(),
		pre_prose(),
		pre_code_prose(),
		blockquote_prose(),
		hr_prose(),
		// terminal-only heading hue, gated behind `@media` Terminal
		terminal_headings(),
		// a page's main column
		main_content(),
		main_content_basis(),
		main_content_measure(),
		page(),
	]);
	#[cfg(feature = "controls")]
	rules.extend(control_focus_rules());
	rules.extend([form_layout(), narrow_form(), form_button(), label_field()]);
	#[cfg(feature = "controls")]
	rules.extend(control_rules());
	rules.extend([
		// table (the `.table-vertical-borders` column dividers are drawn per target:
		// an adjacent-sibling rule in `browser_overrides.css` on the web, the
		// `apply_table_vertical_borders` decorate system on the terminal)
		table_scroll(),
		table(),
		table_vertical_borders(),
		table_th(),
		table_td(),
		table_cell_focus(),
	]);
	#[cfg(feature = "controls")]
	rules.extend(record_rules());
	#[cfg(feature = "chrome")]
	rules.extend(sidebar_rules());
	// after the sidebar's own link rules, whose current page it marks over
	rules.extend(link_focus());
	rules.extend([
		// utilities
		hidden(),
		text_align(TEXT_LEFT, TextAlign::Left),
		text_align(TEXT_CENTER, TextAlign::Center),
		text_align(TEXT_RIGHT, TextAlign::Right),
		text_size(TEXT_XS, type_tokens::FontSizeLabelSmall),
		text_size(TEXT_SM, type_tokens::FontSizeBodySmall),
		text_size(TEXT_BASE, type_tokens::FontSizeBodyLarge),
		text_size(TEXT_LG, type_tokens::FontSizeTitleLarge),
		text_size(TEXT_XL, type_tokens::FontSizeHeadlineSmall),
		text_size(TEXT_2XL, type_tokens::FontSizeHeadlineMedium),
		// print utilities — gated behind `@media print`
		print_hidden(),
		page_break(),
		// target forks — hide/show per target (eg an icon's svg and glyph);
		// each `_only_shown` after its default so it wins ties
		terminal_hidden(),
		terminal_only_hidden(),
		terminal_only_shown(),
		painted_only_hidden(),
		painted_only_shown(),
		icon(),
		// the one icon of a scheme toggle its user's scheme shows
		scheme_icon("auto"),
		scheme_icon(ColorScheme::Light.keyword()),
		scheme_icon(ColorScheme::Dark.keyword()),
		// reduced motion — gated behind `@media (prefers-reduced-motion)`
		reduced_motion(),
		// interaction — shared hover affordance for buttons and links, plus the
		// painted-only companions for the `<img>`/`<iframe>` link fallbacks
		interactive_transition(),
		interactive_fallback_transition(),
		hover_dim(),
		hover_dim_fallback(),
		// container-less interactives get a light-scheme hover fill; dark keeps
		// the dim alone (the token is unset there)
		hover_state_layer(),
		hover_surface_light(),
		// accessibility — global state rules
		disabled_state(),
	]);
	#[cfg(feature = "chrome")]
	rules.extend(page_bar_nav_rules());
	rules.extend([
		// viewport-fill: both targets fill the window so the footer pins to the
		// bottom (charcell resolves `100vh` against the cell viewport)
		page_fill_viewport(),
		container_grow(),
	]);
	// prose heading sizes (the MD3 type scale per `<h1>`..`<h6>`); appended so
	// these tag rules win the cascade over the user-agent heading defaults.
	rules.extend(heading_sizes());
	// the terminal's collapsed caret, outranking `sidebar_caret_closed` by
	// specificity rather than order
	#[cfg(feature = "chrome")]
	rules.extend(sidebar_caret_collapsed_painted());
	rules
}

/// The app bar's.
#[cfg(feature = "chrome")]
fn page_bar_rules() -> Vec<Rule> {
	vec![
		app_bar(),
		app_bar_scrolled(),
		app_bar_nav(),
		app_bar_nav_link(),
		app_bar_leading(),
		app_bar_title(),
		app_bar_terminal(),
		// the `@media screen` narrow-screen app-bar wrap, ignored by charcell
		app_bar_web(),
	]
}

/// The form controls' focus rings, state rules ahead of the bases they
/// outrank.
#[cfg(feature = "controls")]
fn control_focus_rules() -> Vec<Rule> {
	let mut rules = vec![input_focus(), slider_focus(), select_focus()];
	rules.extend(checkbox_focus());
	rules
}

/// The form controls'.
#[cfg(feature = "controls")]
fn control_rules() -> Vec<Rule> {
	vec![
		input_base(),
		input_outlined(),
		input_filled(),
		input_text(),
		checkbox_base(),
		slider_base(),
		color_field(),
		select_base(),
		select_outlined(),
		select_filled(),
		select_text(),
		// trails both control bases so the terminal padding trim wins over them
		control_terminal(),
		// trail `.input` so a color's hex and a slider's number keep their
		// narrower widths
		color_hex(),
		slider_field(),
		slider_field_number(),
		slider_field_slider_screen(),
		// the dropdown state rules trail their base so they win the cascade
		select_dropdown(),
		select_filter(),
		select_option(),
		select_option_active(),
		select_option_selected(),
		error_text(),
		error_box(),
		error_box_terminal(),
		error_box_text(),
	]
}

/// A record's marks, on the controls and rows showing it.
#[cfg(feature = "controls")]
fn record_rules() -> Vec<Rule> {
	vec![
		// a record's marks, failed after unsaved so a record both reads failed
		record_unsaved(),
		record_failed(),
		record_params_stale(),
		record_params_failed(),
		record_changed(),
		record_open(),
		record_label(),
		row_marks(),
	]
}

/// The sidebar's, the generic disclosure rules living in `style::elements`.
#[cfg(feature = "chrome")]
fn sidebar_rules() -> Vec<Rule> {
	vec![
		sidebar_summary(),
		sidebar_branch(),
		sidebar_caret(),
		sidebar_caret_screen(),
		sidebar_caret_closed(),
		sidebar_caret_collapsed(),
		sidebar_list(),
		sidebar(),
		sidebar_screen(),
		sidebar_terminal(),
		// responsive: the narrow-screen drawer overlay (after the width rules so
		// its `max-width` cap wins the tie), the collapse, and the header toggle
		// that drives them
		sidebar_overlay(),
		sidebar_hidden(),
		menu_button(),
		menu_button_screen(),
		menu_button_visible(),
		sidebar_link(),
		sidebar_active(),
		// keeps the active pill on hover (the dark-scheme hover state layer would
		// otherwise clear it); higher specificity than the shared `:hover` layer.
		sidebar_active_hover(),
		sidebar_item(),
		sidebar_label(),
		// terminal padding-strip last so it wins the tie over both the web
		// `.sidebar-link` and `.sidebar-label` padding (later rule wins ties)
		sidebar_link_terminal(),
	]
}

/// The app bar's navigation per viewport, after the hover and state rules it outranks.
#[cfg(feature = "chrome")]
fn page_bar_nav_rules() -> Vec<Rule> {
	vec![
		// the `@media screen` app-bar override, ignored by charcell
		app_bar_nav_screen(),
		// after the nav's display rules so the narrow-viewport hide wins ties
		app_bar_nav_hidden(),
	]
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::style::material::*;

	/// CSS map covering both the material tokens and the common props the
	/// component rules reference.
	fn css_map() -> CssTokenMap {
		default_token_map().with_extend(crate::style::properties::token_map())
	}

	#[beet_core::test]
	fn component_rules_css() {
		let rule_set = RuleSet::new(Rule::new()).with_rules(vec![
			error_text(),
			input_base(),
			input_outlined(),
			input_focus(),
			table_scroll(),
			table_th(),
			sidebar_summary(),
			hidden(),
			text_align(TEXT_CENTER, TextAlign::Center),
		]);
		CssBuilder::default()
			.with_minify(false)
			.with_format_variables(FormatVariables::short())
			.build(&css_map(), &rule_set)
			.unwrap()
			.xpect_snapshot();
	}

	#[beet_core::test]
	fn all_rules_emit_selectors() {
		let css = CssBuilder::default()
			.with_format_variables(FormatVariables::short())
			.build(
				&css_map(),
				&RuleSet::new(Rule::new()).with_rules(all_rules()),
			)
			.unwrap();
		// compound `.input:focus-visible` exercises Selector::AllOf serialization
		css.as_str()
			.xpect_contains(".input:focus-visible")
			// a nested AnyOf distributes: `button, .btn:focus-visible` would ring
			// every button
			.xpect_contains("button:focus-visible, .btn:focus-visible")
			.xpect_contains("button:hover, a:hover")
			.xpect_contains(".btn")
			.xpect_contains(".btn-error")
			.xpect_contains(".error-text")
			.xpect_contains(".sidebar-summary")
			.xpect_contains(".hidden")
			.xpect_contains(".text-center")
			.xpect_contains(":disabled")
			// print utilities serialize wrapped in an `@media print` at-rule
			.xpect_contains("@media print")
			.xpect_contains(".print-hidden")
			.xpect_contains("break-after")
			// reduced-motion serializes wrapped in its own `@media` at-rule
			.xpect_contains("@media (prefers-reduced-motion: reduce)")
			.xpect_contains("transition-duration")
			// the centered content column: a direct-child measure cap
			.xpect_contains("main > *")
			.xpect_contains("70rem");
	}

	/// Author content names color roles freely, so a class named after one
	/// restyles it: the `.error` box once shrank the `Error` swatch on the
	/// palette page to its small type.
	#[beet_core::test]
	fn no_class_is_named_after_a_color_role() {
		use heck::ToKebabCase;
		fn push_classes(selector: &Selector, classes: &mut Vec<SmolStr>) {
			match selector {
				Selector::Class(class) => classes.push(class.clone()),
				Selector::Not(inner) => push_classes(inner, classes),
				Selector::AnyOf(parts) | Selector::AllOf(parts) => {
					for part in parts {
						push_classes(part, classes);
					}
				}
				Selector::Descendant {
					ancestor: first,
					descendant: second,
				}
				| Selector::Child {
					parent: first,
					child: second,
				} => {
					push_classes(first, classes);
					push_classes(second, classes);
				}
				_ => {}
			}
		}
		let mut classes = Vec::new();
		for rule in all_rules() {
			push_classes(rule.selector(), &mut classes);
		}
		colors::token_map()
			.keys()
			.map(|key| key.name())
			.map(|role| role.to_kebab_case())
			.filter(|role| classes.iter().any(|class| class == role))
			.collect::<Vec<_>>()
			.xpect_empty();
	}

	/// The narrow-screen sidebar collapse is CSS-first: below the breakpoint the
	/// rule hides the rail unless `sidebar.js` has marked it
	/// `aria-hidden="false"`, so the served page (which carries no `aria-hidden`
	/// attribute) never flashes the rail before the deferred script runs.
	#[beet_core::test]
	fn sidebar_hidden_is_css_first() {
		let css = CssBuilder::default()
			.with_minify(true)
			.with_format_variables(FormatVariables::short())
			.build(
				&css_map(),
				&RuleSet::new(Rule::new()).with_rules(vec![sidebar_hidden()]),
			)
			.unwrap();
		css.as_str()
			.xpect_contains(&format!(
				"@media (max-width: {SIDEBAR_BREAKPOINT_PX}px)"
			))
			.xpect_contains(".sidebar:not([aria-hidden=\"false\"])")
			.xpect_contains("display: none;");
	}

	/// The main column's basis is one rule for both targets, serialized with no
	/// `@media` wrapper, and the flex factors serialize as plain CSS numbers.
	#[beet_core::test]
	fn flex_props_serialize() {
		let css = CssBuilder::default()
			.with_minify(true)
			.with_format_variables(FormatVariables::short())
			.build(
				&css_map(),
				&RuleSet::new(Rule::new()).with_rules(vec![
					main_content_basis(),
					Rule::class("fixed")
						.with_value(style::properties::FlexGrowProp, 1_f32)
						.with_value(style::properties::FlexShrinkProp, 0_f32),
				]),
			)
			.unwrap();
		css.as_str()
			.xpect_contains("flex-basis: 72rem;")
			.xpect_contains("flex-grow: 1;")
			.xpect_contains("flex-shrink: 0;")
			.xnot()
			.xpect_contains("@media");
	}

	/// The target-fork utilities serialize asymmetrically: the ungated
	/// `terminal-only` default reaches CSS (so the web hides an icon's glyph),
	/// while both `Terminal`-gated halves never do (so the web shows its svg
	/// untouched, and the terminal restore leaks nowhere).
	#[beet_core::test]
	fn target_fork_utilities_serialize_asymmetrically() {
		let css = CssBuilder::default()
			.with_minify(true)
			.with_format_variables(FormatVariables::short())
			.build(
				&css_map(),
				&RuleSet::new(Rule::new()).with_rules(vec![
					terminal_hidden(),
					terminal_only_hidden(),
					terminal_only_shown(),
				]),
			)
			.unwrap();
		css.as_str()
			.xpect_contains(".terminal-only")
			.xpect_contains("display: none;")
			.xnot()
			.xpect_contains(".terminal-hidden");
	}

	/// A media-gated rule serializes wrapped in its `@media` at-rule, with the
	/// selector + declaration nested inside the block.
	#[beet_core::test]
	fn print_rule_wraps_in_media_block() {
		let css = CssBuilder::default()
			.with_minify(true)
			.with_format_variables(FormatVariables::short())
			.build(
				&css_map(),
				&RuleSet::new(Rule::new()).with_rules(vec![print_hidden()]),
			)
			.unwrap();
		// `@media print{ .print-hidden { display: none; } }`
		css.as_str()
			.xpect_contains("@media print{")
			.xpect_contains(".print-hidden")
			.xpect_contains("display: none;");
		// the at-rule wraps the selector (appears before it in the output)
		(css.find("@media print").unwrap()
			< css.find(".print-hidden").unwrap())
		.xpect_true();
	}

	/// The reduced-motion rule serializes wrapped in its `@media` at-rule and
	/// zeroes both transition and animation duration.
	#[beet_core::test]
	fn reduced_motion_wraps_in_media_block() {
		let css = CssBuilder::default()
			.with_minify(true)
			.with_format_variables(FormatVariables::short())
			.build(
				&css_map(),
				&RuleSet::new(Rule::new()).with_rules(vec![reduced_motion()]),
			)
			.unwrap();
		css.as_str()
			.xpect_contains("@media (prefers-reduced-motion: reduce){")
			.xpect_contains("transition-duration: 0ms;")
			.xpect_contains("animation-duration: 0ms;");
	}

	/// Terminal cascade: every heading level resolves its foreground to the
	/// theme's `Primary` via the `Terminal`-gated [`terminal_headings`] rule,
	/// coloring the plain user-agent heading default.
	#[beet_core::test]
	fn terminal_headings_resolve_to_primary() {
		let mut world =
			(MaterialStylePlugin::default(), StylePlugin).into_world();
		let heading = world.spawn(rsx! { <h1/> }).id();
		world.with_state::<RuleSetQuery, _>(|query| {
			let foreground = query
				.resolve(
					heading,
					style::properties::ForegroundColor,
					&mut default(),
				)
				.unwrap();
			let primary = query
				.resolve(heading, colors::Primary, &mut default())
				.unwrap();
			foreground.xpect_eq(primary);
		});
	}

	/// A rule reads on a light page: `hr` resolves the outline variant's light
	/// tone rather than a user agent color made for a dark one.
	#[beet_core::test]
	fn light_scheme_hr_resolves_outline_variant() {
		let mut world =
			(MaterialStylePlugin::default(), StylePlugin).into_world();
		let page = world
			.spawn((
				rsx! { <div><hr/></div> },
				ColorScheme::Light,
				FlexBuffer::new(40),
			))
			.id();
		world.run_schedule(PostParseTree);
		let rule = world.entity(page).get::<Children>().unwrap()[0];
		let light_variant = world.with_state::<RuleSetQuery, _>(|query| {
			query
				.resolve(
					rule,
					colors::OutlineVariant,
					&mut CascadeMemo::for_media(
						MediaContext::new(Medium::Terminal)
							.with_scheme(ColorScheme::Light),
					),
				)
				.unwrap()
		});
		world
			.entity(rule)
			.get::<VisualStyle>()
			.unwrap()
			.foreground
			.xpect_eq(Some(light_variant));
	}

	/// Regression: an `<img>` is a link only as the terminal fallback; its link
	/// color, underline, and hover affordance are all `Terminal`-gated, so the
	/// serialized web stylesheet never mentions the tag — a web image is its
	/// picture, not a hoverable link.
	#[beet_core::test]
	fn img_link_fallback_stays_off_the_web() {
		(MaterialStylePlugin::default(), StylePlugin)
			.into_world()
			.with_state::<StyleQuery, _>(|query| {
				query.build_css(query.global(), &default())
			})
			.xunwrap()
			// the shared hover affordance still reaches buttons and anchors
			.xpect_contains("a:hover")
			.xnot()
			.xpect_contains("img");
	}

	/// Terminal cascade: the `<img>` link fallback still reads as a themed link
	/// there, resolving its foreground to `Primary` via the terminal-gated
	/// [`link_fallback_prose`] rule.
	#[beet_core::test]
	fn img_fallback_resolves_to_primary_in_terminal() {
		let mut world =
			(MaterialStylePlugin::default(), StylePlugin).into_world();
		let img = world.spawn(rsx! { <img src="foo.png"/> }).id();
		world.with_state::<RuleSetQuery, _>(|query| {
			let foreground = query
				.resolve(
					img,
					style::properties::ForegroundColor,
					&mut default(),
				)
				.unwrap();
			let primary =
				query.resolve(img, colors::Primary, &mut default()).unwrap();
			foreground.xpect_eq(primary);
		});
	}

	/// Charcell path: a `.error-text` span resolves its foreground through the
	/// cascade to the same color as the `Error` token (light `:root` fallback).
	#[beet_core::test]
	fn error_text_resolves_to_error_color() {
		let mut world = MaterialStylePlugin::world();
		let entity = world
			.spawn(rsx! { <span {Classes::new([ERROR_TEXT])}/> })
			.id();
		world.with_state::<RuleSetQuery, _>(|query| {
			let foreground = query
				.resolve(
					entity,
					style::properties::ForegroundColor,
					&mut default(),
				)
				.unwrap();
			let error = query
				.resolve(entity, colors::Error, &mut default())
				.unwrap();
			foreground.xpect_eq(error);
		});
	}
}
