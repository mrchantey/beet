use crate::prelude::*;
use crate::style::*;
use alloc::borrow::Cow;
use beet_core::prelude::*;

/// System parameter building CSS from the [`RuleSet`] an entity resolves:
/// its scope's layers flattened ([`RuleSet::flatten`]), so a page under a
/// themed subtree bakes that subtree's tones and rules, and the rule of each
/// distinct [`InlineStyle`] in its tree ([`Self::inline_rules`]).
#[derive(SystemParam, Get)]
pub struct StyleQuery<'w, 's> {
	#[get(skip)]
	rule_sets: AncestorQuery<'w, 's, &'static RuleSet>,
	css_map: Res<'w, CssTokenMap>,
	elements: ElementQuery<'w, 's>,
	#[get(skip)]
	tree: RenderTreeQuery<'w, 's>,
	#[get(skip)]
	inline_styles: Query<'w, 's, &'static InlineStyle>,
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

	/// The rule of each distinct [`InlineStyle`] in the tree `entity` is
	/// part of, in document order, each selecting the class the html writer
	/// adds to the elements carrying it ([`InlineStyle::class`]).
	pub fn inline_rules(&self, entity: Entity) -> Vec<Rule> {
		let root = self
			.tree
			.iter_ancestors_inclusive(entity)
			.last()
			.unwrap_or(entity);
		let mut classes = HashSet::<ClassName>::default();
		self.tree
			.iter_descendants_inclusive_depth_first(root)
			.filter_map(|node| self.inline_styles.get(node).ok())
			.filter(|style| !style.is_empty() && classes.insert(style.class()))
			.map(InlineStyle::rule)
			.collect()
	}

	/// The rule set `entity` resolves with its tree's inline rules after
	/// every other, what its page's sheet bakes.
	pub fn page_rule_set(&self, entity: Entity) -> Cow<'_, RuleSet> {
		let inline = self.inline_rules(entity);
		if inline.is_empty() {
			return self.rule_set(entity);
		}
		let mut rule_set = self.rule_set(entity).into_owned();
		for rule in inline {
			rule_set.try_insert_inline(rule);
		}
		Cow::Owned(rule_set)
	}

	/// Builds a CSS string from the rule set `entity` resolves and its
	/// tree's inline rules ([`Self::page_rule_set`]).
	pub fn build_css(
		&self,
		entity: Entity,
		builder: &CssBuilder,
	) -> Result<String> {
		builder.build(&self.css_map, &self.page_rule_set(entity))
	}

	/// The name each variable takes in the sheet `builder` builds from the
	/// rule set `entity` resolves, keyed by its full name.
	pub fn variable_names(
		&self,
		entity: Entity,
		builder: &CssBuilder,
	) -> Result<HashMap<CssVariable, CssVariable>> {
		builder.variable_names(&self.css_map, &self.page_rule_set(entity))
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
		builder.build_where(
			&self.css_map,
			&self.page_rule_set(entity),
			|rule| rule.selector().any_class(|class| classes.contains(class)),
		)
	}
}
