//! [`CascadeChanges`], what moved since a system last resolved the cascade.
use crate::prelude::*;
use beet_core::prelude::*;

/// What moved since the system holding it last ran that may change what the
/// cascade resolves, as the trees and elements to resolve again: the one
/// change detection every system resolving the cascade into components
/// shares, ie the computed styles and an element's claims on its controls.
#[derive(SystemParam)]
pub struct CascadeChanges<'w, 's> {
	// classes drive the cascade (eg `.dark-scheme`), so a runtime class change
	// must re-resolve even when the [`Element`] itself is untouched. Interactive
	// state (eg `:focus`) does too, so a focus change re-resolves the cascade.
	changed: Query<
		'w,
		's,
		Entity,
		Or<(Changed<Element>, Changed<Classes>, Changed<ElementStateMap>)>,
	>,
	// a resized surface re-evaluates width-gated media rules for its whole
	// tree. `MediaViewport` is `set_if_neq`-maintained (`sync_surface`),
	// so this fires on a real resize or first sight, not on paint's per-frame
	// buffer writes.
	resized: Query<'w, 's, Entity, Changed<MediaViewport>>,
	// what shows content for another medium, or other content, ie a page bound
	// to its surface: the content inherits from there and takes its medium,
	// whatever it was resolved for before
	holders: Query<'w, 's, Entity, Or<(Changed<Portal>, Changed<Medium>)>>,
	// a surface whose user laid other defaults or rules over its pages, or
	// which ships them other rules, re-resolves its whole tree
	reviewed: Query<
		'w,
		's,
		Entity,
		Or<(Changed<UserDefaults>, Changed<SurfaceRules>)>,
	>,
	// a rule declared, replaced or removed, or a scope's defaults rewritten
	// (its theme's tones), re-resolves every tree the cascade owns, whatever
	// scope each reads through
	rule_sets: Query<'w, 's, Ref<'static, RuleSet>>,
	// an element's own declarations re-resolve it and what inherits from it,
	// never its whole tree, so a tween restyles one element each frame
	restyled: Query<'w, 's, Entity, Changed<InlineTokens>>,
	unstyled: RemovedComponents<'w, 's, InlineTokens>,
	// an attribute selector (`[hidden]`) reads an element's attributes, so an
	// attribute added after the element first resolved re-resolves it, ie a
	// card deck hiding the cards a render does not show
	attributes: Query<
		'w,
		's,
		&'static AttributeOf,
		Or<(Changed<AttributeOf>, Changed<Attribute>)>,
	>,
	// as does a new value of one a rule reads, ie `aria-hidden` toggled,
	// while a bound value no rule reads, ie a slider's, re-resolves nothing
	values: Query<
		'w,
		's,
		(
			&'static AttributeOf,
			&'static Attribute,
			Ref<'static, Value>,
		),
		Changed<Value>,
	>,
	// and one removed, ie `open` toggled off, which leaves its element's
	// attributes changed, or removes them with the last
	removed: Query<'w, 's, Entity, (With<Element>, Changed<Attributes>)>,
	emptied: RemovedComponents<'w, 's, Attributes>,
	ancestors: Query<'w, 's, &'static ChildOf>,
	// content transcluded by reference has no `ChildOf` edge to the layout, so the
	// traversal follows holders to re-resolve referenced content under the layout's
	// cascade (eg the color scheme), even when the content itself is unchanged.
	tree: RenderTreeQuery<'w, 's>,
	// the nodes the cascade owns: what the change filters above watch
	owned: Query<
		'w,
		's,
		Entity,
		Or<(With<Element>, With<Classes>, With<ElementStateMap>)>,
	>,
}

/// What [`CascadeChanges::read`] found moved.
#[derive(Debug, Default, Clone)]
pub struct CascadeChanged {
	/// The root of each tree to resolve whole, by its `ChildOf` root or the
	/// nearest node the cascade owns under a moved surface.
	pub roots: HashSet<Entity>,
	/// Each element whose own declarations changed under no root above,
	/// resolved with what inherits from it alone.
	pub restyled: Vec<Entity>,
	/// Whether a rule set moved, which every tree the cascade owns is
	/// seeded by in [`Self::roots`], and a resolver of nodes it does not
	/// own, ie a page root, reads directly.
	pub rules_moved: bool,
}

impl CascadeChanged {
	/// Whether nothing moved.
	pub fn is_empty(&self) -> bool {
		self.roots.is_empty() && self.restyled.is_empty() && !self.rules_moved
	}
}

impl CascadeChanges<'_, '_> {
	/// What moved since the holding system last ran, consuming the removals
	/// it reads.
	pub fn read(&mut self) -> CascadeChanged {
		// an added attribute is seeded above, so only a value written in place
		// is weighed, against the attributes the rules read, collected once
		let mut written =
			self.values.iter().filter(|(_, _, value)| !value.is_added());
		let written = match written.next() {
			Some(first) => {
				let mut read = HashSet::default();
				for rule_set in self.rule_sets.iter() {
					rule_set.read_attributes(&mut read);
				}
				core::iter::once(first)
					.chain(written)
					.filter(|(_, key, _)| read.contains(key.as_str()))
					.map(|(owner, _, _)| owner.get())
					.collect::<Vec<_>>()
			}
			None => Vec::new(),
		};
		let rules_moved =
			self.rule_sets.iter().any(|rule_set| rule_set.is_changed());
		let moved_owned = match rules_moved {
			true => self.owned.iter().collect(),
			false => Vec::new(),
		};
		let mut roots = self
			.changed
			.iter()
			.chain(self.attributes.iter().map(|attribute| attribute.get()))
			.chain(written)
			.chain(self.removed.iter())
			.chain(self.emptied.read())
			.chain(moved_owned)
			.map(|entity| self.ancestors.root_ancestor(entity))
			.collect::<HashSet<_>>();
		// a resized surface seeds the traversal (its whole tree, portals
		// included, re-resolves below), only worth it when a width-gated rule
		// exists to change the outcome, as does a surface whose user's
		// defaults moved, and a holder of other content or another medium. The
		// seeds are the nearest nodes the cascade owns: a bare buffer host, or
		// a text node carrying an authored style, is walked through rather
		// than resolved, so a resize never touches a node nothing in the
		// cascade would otherwise reach.
		let width_media = || {
			self.rule_sets
				.iter()
				.any(|rule_set| rule_set.has_width_media())
		};
		let resized = match self.resized.is_empty() || !width_media() {
			true => Vec::new(),
			false => self.resized.iter().collect(),
		};
		let mut pending = resized
			.into_iter()
			.chain(self.reviewed.iter())
			.chain(self.holders.iter())
			.map(|entity| self.tree.resolve(entity))
			.collect::<Vec<_>>();
		while let Some(entity) = pending.pop() {
			if self.owned.contains(entity) {
				roots.insert(entity);
				continue;
			}
			pending.extend(self.tree.children(entity));
		}
		// a restyled element under no tree already seeded is its own seed
		let restyled = self
			.restyled
			.iter()
			.chain(self.unstyled.read())
			.filter(|entity| {
				!roots.contains(&self.ancestors.root_ancestor(*entity))
			})
			.collect::<HashSet<_>>()
			.into_iter()
			.collect();
		CascadeChanged {
			roots,
			restyled,
			rules_moved,
		}
	}
}
