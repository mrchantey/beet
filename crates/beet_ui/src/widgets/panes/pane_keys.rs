//! [`PaneKeys`], the keys arranging panes, as a page lists them.
use super::style::PANES;
use crate::prelude::*;
use crate::style::StyleQuery;
use beet_core::prelude::*;

/// A table of each intent of [`Panes`](super::Panes), the keys meaning it in
/// the page's scope and what it does, so a rule remapping one is listed as it
/// remaps it, and one binding an intent to nothing leaves it out.
#[template(system)]
pub fn PaneKeys(entity: Entity, style: StyleQuery) -> impl Bundle {
	let rules = style.rule_set(entity);
	let rows = PaneIntentPlugin::described()
		.into_iter()
		.filter_map(|(intent, does)| {
			let keys = bound_keys(&rules, &intent)?;
			rsx! { <tr><td>{keys}</td><td>{does}</td></tr> }.xsome()
		})
		.collect::<Vec<_>>();
	rsx! {
		<Table>
			<tr slot="head"><th>"Keys"</th><th>"What they do"</th></tr>
			{rows}
		</Table>
	}
}

/// The keys `rules` bind `intent` to on [`Panes`](super::Panes), as their user
/// reads them.
fn bound_keys(rules: &RuleSet, intent: &Token) -> Option<String> {
	let element = Element::new("div");
	let classes = Classes::new([PANES]);
	let panes = ElementView::new(
		Entity::PLACEHOLDER,
		&element,
		default(),
		None,
		Some(&classes),
		None,
		None,
	);
	let binding = rules
		.rules()
		.filter(|rule| rule.selector().matches(&panes, &[]))
		.filter_map(|rule| {
			let declared = rule.declarations().get(intent.key())?;
			(CascadeRank::of(rule), declared).xsome()
		})
		// of two equal the later
		.max_by_key(|(rank, _)| *rank)
		.and_then(|(_, declared)| match declared {
			TokenValue::Value(value) => {
				value.value().clone().into_serde::<Binding>().ok()
			}
			TokenValue::Token(_) => None,
		})?;
	let keys = binding
		.iter()
		.filter_map(KeyShortcuts::spell)
		.collect::<Vec<_>>()
		.join(", ");
	(!keys.is_empty()).then_some(keys)
}
