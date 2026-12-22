//! [`UserDefaults`]: what a surface's user lays over the pages it shows, the
//! `:root` defaults of each scope and rules of their own.
use crate::prelude::*;
use beet_core::prelude::*;

/// What the user of one surface lays over the pages it shows: the `:root`
/// defaults of each scope its pages resolve through, keyed by the scope
/// entity whose [`RuleSet`] they shadow, and rules of the user's own, ranked
/// in the [`User`](RuleOrigin::User) origin above every declaration a
/// document makes, as CSS's user `!important` sits.
///
/// On the surface, the entity a page's [`SurfaceRef`] names, and found
/// from an element by its visual ancestry, so one page built per surface
/// resolves each surface's own while the scopes it reads stay shared.
/// [`RuleSetQuery`] reads a key here before the scope's own defaults, so a
/// key declared here is the user's and every other the scope's, and a rule
/// here matching an element outranks the document's.
///
/// The defaults are written by whatever derives a user's looks, ie the
/// material theme laying a session's keys over every
/// [`Theme`](crate::prelude::Theme) it shows; the rules by what the user
/// sets, ie a remapped binding.
#[derive(Debug, Default, Clone, Component)]
pub struct UserDefaults {
	/// The defaults laid over each scope.
	defaults: HashMap<Entity, Rule>,
	/// The user's own rules, each in the [`User`](RuleOrigin::User) origin.
	rules: Vec<Rule>,
}

impl UserDefaults {
	/// The defaults laid over the scope `scope`, `None` where its own apply.
	pub fn get(&self, scope: Entity) -> Option<&Rule> {
		self.defaults.get(&scope)
	}

	/// Lay `rule` over the defaults of the scope `scope`.
	pub fn insert(&mut self, scope: Entity, rule: Rule) {
		self.defaults.insert(scope, rule);
	}

	/// Replace every scope's defaults with those of `other`, keeping the
	/// user's rules.
	pub fn replace_defaults(&mut self, other: Self) {
		self.defaults = other.defaults;
	}

	/// Keep only the scopes `keep` accepts, ie those still in the world.
	pub fn retain(&mut self, mut keep: impl FnMut(Entity) -> bool) {
		self.defaults.retain(|scope, _| keep(*scope));
	}

	/// The user's rules, in the order they were added.
	pub fn rules(&self) -> &[Rule] { &self.rules }

	/// Add `rule` as the user's own, in the [`User`](RuleOrigin::User)
	/// origin whatever it held, so it outranks a document's declarations;
	/// of two user rules alike the later wins.
	pub fn insert_rule(&mut self, rule: Rule) {
		self.rules.push(rule.with_origin(RuleOrigin::User));
	}

	/// [`Self::insert_rule`], by value.
	pub fn with_rule(mut self, rule: Rule) -> Self {
		self.insert_rule(rule);
		self
	}

	/// Whether nothing is laid over any scope and the user has no rules.
	pub fn is_empty(&self) -> bool {
		self.defaults.is_empty() && self.rules.is_empty()
	}
}
