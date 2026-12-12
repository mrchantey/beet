//! [`UserDefaults`]: the `:root` defaults a surface's user lays over
//! each scope its pages resolve through.
use crate::prelude::*;
use beet_core::prelude::*;

/// The `:root` defaults the user of one surface lays over each scope its
/// pages resolve through, keyed by the scope entity whose [`RuleSet`] they
/// shadow: the nearest layer of all, so what a surface shows wears its
/// user's colors and no other surface's.
///
/// On the surface, the entity a page's [`RenderSurface`] names, and found
/// from an element by its visual ancestry, so one page built per surface
/// resolves each surface's own while the scopes it reads stay shared.
/// [`RuleSetQuery`] reads a key here before the scope's own defaults, so a
/// key declared here is the user's and every other the scope's.
///
/// Written by whatever derives a user's looks, ie the material theme
/// laying a session's keys over every [`Theme`](crate::prelude::Theme) it
/// shows.
#[derive(Debug, Default, Clone, Component)]
pub struct UserDefaults(HashMap<Entity, Rule>);

impl UserDefaults {
	/// The defaults laid over the scope `scope`, `None` where its own apply.
	pub fn get(&self, scope: Entity) -> Option<&Rule> { self.0.get(&scope) }

	/// Lay `rule` over the defaults of the scope `scope`.
	pub fn insert(&mut self, scope: Entity, rule: Rule) {
		self.0.insert(scope, rule);
	}

	/// Keep only the scopes `keep` accepts, ie those still in the world.
	pub fn retain(&mut self, mut keep: impl FnMut(Entity) -> bool) {
		self.0.retain(|scope, _| keep(*scope));
	}
}
