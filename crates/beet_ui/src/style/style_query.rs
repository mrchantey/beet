use crate::prelude::*;
use crate::style::*;
use alloc::borrow::Cow;
use beet_core::prelude::*;

/// System parameter building CSS from the [`RuleSet`] an entity resolves:
/// its scope's layers flattened ([`RuleSet::flatten`]), so a page under a
/// themed subtree bakes that subtree's tones and rules.
#[derive(SystemParam, Get)]
pub struct StyleQuery<'w, 's> {
	#[get(skip)]
	rule_sets: AncestorQuery<'w, 's, &'static RuleSet>,
	css_map: Res<'w, CssTokenMap>,
	elements: ElementQuery<'w, 's>,
}

impl StyleQuery<'_, '_> {
	/// The global entity ([`World::global`]), whose rule set a tree declaring none
	/// bakes.
	pub fn global(&self) -> Entity { self.rule_sets.global_entity() }

	/// The scope entities whose rule sets `entity` bakes, outermost first,
	/// which with the [`CssTokenMap`] decide its css.
	pub fn layers(&self, entity: Entity) -> Vec<Entity> {
		self.rule_sets
			.get_entities(entity)
			.into_iter()
			.rev()
			.collect()
	}

	/// The rule set `entity` bakes: every layer of its scope, outermost
	/// first, as one.
	pub fn rule_set(&self, entity: Entity) -> Cow<'_, RuleSet> {
		let layers = self
			.layers(entity)
			.into_iter()
			.filter_map(|scope| self.rule_sets.query().get(scope).ok())
			.collect::<Vec<_>>();
		RuleSet::flatten(&layers)
	}

	/// Builds a CSS string from the rule set `entity` resolves.
	pub fn build_css(
		&self,
		entity: Entity,
		builder: &CssBuilder,
	) -> Result<String> {
		builder.build(&self.css_map, &self.rule_set(entity))
	}

	/// The name each variable takes in the sheet `builder` builds from the
	/// rule set `entity` resolves, keyed by its full name.
	pub fn variable_names(
		&self,
		entity: Entity,
		builder: &CssBuilder,
	) -> Result<HashMap<CssVariable, CssVariable>> {
		builder.variable_names(&self.css_map, &self.rule_set(entity))
	}

	/// The CSS of only the rules selecting one of `classes`: the sheet a
	/// fragment rendered apart from its page carries, the page's own sheet
	/// holding the `:root` variables and every other rule. Variable names
	/// format as the whole sheet's do ([`CssBuilder::build_where`]).
	pub fn build_css_selecting(
		&self,
		entity: Entity,
		builder: &CssBuilder,
		classes: &HashSet<SmolStr>,
	) -> Result<String> {
		builder.build_where(&self.css_map, &self.rule_set(entity), |rule| {
			rule.selector().any_class(|class| classes.contains(class))
		})
	}
}
