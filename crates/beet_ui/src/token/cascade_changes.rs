//! [`CascadeChanges`], what moved since a system last resolved the cascade.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::entity_disabling::Disabled;

/// What moved since the system holding it last ran that may change what the
/// cascade resolves, as the nodes to resolve again: the one change detection
/// every system resolving the cascade into components shares, ie the computed
/// styles and an element's claims on its controls.
///
/// A [`Selector`] reads an element and what it is under, and a token is
/// inherited from above, so what moves an element moves nothing beside or
/// above it: a focused button resolves again, never its page.
#[derive(SystemParam)]
pub struct CascadeChanges<'w, 's> {
	// classes drive the cascade (eg `.dark-scheme`), so a runtime class change
	// must re-resolve even when the [`Element`] itself is untouched
	changed: Query<'w, 's, Entity, Or<(Changed<Element>, Changed<Classes>)>>,
	// interactive state (eg `:focus`) does too, where a rule reads it of the
	// element: a pointer hovers all it is within, most of which no rule minds
	stated: Query<
		'w,
		's,
		(Entity, &'static ElementStateMap),
		Changed<ElementStateMap>,
	>,
	unstated: RemovedComponents<'w, 's, ElementStateMap>,
	/// The states each element was in when last read, which tell the ones it
	/// took or lost.
	last_states: Local<'s, HashMap<Entity, HashSet<ElementState>>>,
	elements: ElementQuery<'w, 's>,
	// a resized surface re-evaluates width-gated media rules for its whole
	// tree. `MediaViewport` is `set_if_neq`-maintained (`sync_surface`),
	// so this fires on a real resize or first sight, not on paint's per-frame
	// buffer writes.
	resized: Query<'w, 's, Entity, Changed<MediaViewport>>,
	// what shows content for another medium, or other content, ie a page bound
	// to its surface: the content inherits from there and takes its medium,
	// whatever it was resolved for before. A root made a surface shows its
	// content first, whose changes until then were seen by nothing
	holders: Query<'w, 's, Entity, ShowsOther>,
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
	// a node put somewhere else inherits from there, and a text node, which the
	// cascade does not own, is first seen by this alone
	placed: Query<'w, 's, Entity, Changed<ChildOf>>,
	// and one no longer held, disabled or unrendered, whose changes until then
	// were seen by nothing
	revealed: (
		RemovedComponents<'w, 's, NotRendered>,
		RemovedComponents<'w, 's, Disabled>,
		RemovedComponents<'w, 's, Prefab>,
	),
	// an element's own declarations re-resolve it and what inherits from it
	// alone, so a tween restyles one element each frame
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

/// A node newly showing other content, or content for another medium.
#[cfg(feature = "style")]
type ShowsOther = Or<(Changed<Portal>, Changed<Medium>, Added<SurfaceMetrics>)>;
/// See the styled form: with no styles there is no surface to become.
#[cfg(not(feature = "style"))]
type ShowsOther = Or<(Changed<Portal>, Changed<Medium>)>;

/// What [`CascadeChanges::read`] found moved.
#[derive(Debug, Default, Clone)]
pub struct CascadeChanged {
	/// Each node to resolve again with what is under it, one possibly under
	/// another.
	pub nodes: HashSet<Entity>,
	/// Whether a rule set moved, which every node the cascade owns is in
	/// [`Self::nodes`] for, and a resolver of nodes it does not own, ie a page
	/// root, reads directly.
	pub rules_moved: bool,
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
		let stated = self
			.unstated
			.read()
			.filter(|entity| !self.stated.contains(*entity))
			.map(|entity| (entity, HashSet::default()))
			.chain(
				self.stated
					.iter()
					.map(|(entity, states)| (entity, (**states).clone())),
			)
			.collect::<Vec<_>>()
			.into_iter()
			.filter_map(|(entity, states)| {
				let last = match states.is_empty() {
					true => self.last_states.remove(&entity),
					false => self.last_states.insert(entity, states.clone()),
				}
				.unwrap_or_default();
				let moved = last
					.symmetric_difference(&states)
					.cloned()
					.collect::<HashSet<_>>();
				self.elements
					.get(entity)
					.map_or(true, |el| {
						self.rule_sets.iter().any(|rule_set| {
							rule_set.reads_state_of(&el, &moved)
						})
					})
					.then_some(entity)
			})
			.collect::<Vec<_>>();
		// nothing resolves the nodes of a tree holding none the cascade owns
		let placed = self
			.placed
			.iter()
			.chain(self.revealed.0.read())
			.chain(self.revealed.1.read())
			.chain(self.revealed.2.read())
			.filter(|entity| {
				self.tree
					.iter_ancestors_inclusive(*entity)
					.any(|ancestor| self.owned.contains(ancestor))
			})
			.collect::<Vec<_>>();
		let mut nodes = self
			.changed
			.iter()
			.chain(stated)
			.chain(placed)
			.chain(self.restyled.iter())
			.chain(self.unstyled.read())
			.chain(self.attributes.iter().map(|attribute| attribute.get()))
			.chain(written)
			.chain(self.removed.iter())
			.chain(self.emptied.read())
			.chain(moved_owned)
			.map(|entity| self.tree.resolve(entity))
			// a node under one held or never rendered is resolved when shown
			.filter(|entity| self.tree.is_shown(*entity))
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
				nodes.insert(entity);
				continue;
			}
			pending.extend(self.tree.children(entity));
		}
		CascadeChanged { nodes, rules_moved }
	}
}
