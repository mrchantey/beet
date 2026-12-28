use crate::prelude::*;
use alloc::borrow::Cow;
use alloc::collections::VecDeque;
use beet_core::prelude::*;
#[cfg(feature = "serde")]
use bevy::reflect::Typed;

/// A store of style [`Rule`]s, scoped by ancestry: the global entity's holds
/// every rule a plugin registers, and a subtree declaring its own lays it over
/// the enclosing scope's, so its rules, and the `:root` tones its
/// [`Theme`](crate::prelude::Theme) writes, apply under it alone.
///
/// Holds an ordered list of matching rules plus a single `:root` default rule.
/// The default rule is the **lowest-priority fallback**: the cascade only
/// consults it (via [`RuleSetQuery`]) once the matching rules and the ancestor
/// walk find nothing, so a matching rule like `.dark-scheme` always overrides a
/// value baked into `:root`. Among the matching rules the highest
/// [`RuleOrigin`] wins, then the most specific selector, and ties go to the
/// later rule, mirroring CSS's cascade and source order.
///
/// # Layers
///
/// An element resolves through every rule set from the global entity's to its
/// nearest ([`AncestorQuery::get_entities`]), as if they were one sheet in that order:
/// a nearer layer's matching rule wins a tie with an outer one's, and its
/// default declarations shadow the outer defaults key by key. A plugin
/// extends the global one (`world.global_mut().get_or_init::<RuleSet>()`), and a rule declared in a
/// tree (a `<Rule>`, an inline class) lands in the nearest layer, so another
/// package's subtree never sees it.
#[derive(Debug, Clone, Reflect, Component)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct RuleSet {
	/// The `:root` rule — the lowest-priority fallback, kept out of `rules` so
	/// it never shadows a matching rule.
	default_rule: Rule,
	/// Ordered matching rules; later rules win ties.
	rules: VecDeque<RuleEntry>,
	/// Inline rules are only declared once. Calling [`Self::try_insert_inline`]
	/// with a rule whose selector matches one of these does nothing.
	registered_inline: HashSet<Selector>,
	/// The faces declared for this scope, each with the entity that declared
	/// it ([`FontFace`]).
	font_faces: Vec<FaceEntry>,
}

/// A [`FontFace`] and the entity that declared it, owned as a [`RuleEntry`]
/// is.
#[derive(Debug, Clone, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
struct FaceEntry {
	#[reflect(ignore)]
	#[cfg_attr(feature = "serde", serde(skip))]
	owner: Option<Entity>,
	face: FontFace,
}

/// A matching rule and the entity that declared it. A markup `<Rule>` is owned
/// by its element, so tearing the scene down removes its rules
/// ([`RuleSet::remove_owned`]) rather than leaving a stale copy behind on every
/// rebuild; a plugin-registered rule has no owner and lives as long as the world.
///
/// The owner is world-local state, skipped by serde and reflect: an entity id
/// means nothing in another world, and a deserialized rule set is plugin-like,
/// unowned and living as long as the world.
#[derive(Debug, Clone, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
struct RuleEntry {
	#[reflect(ignore)]
	#[cfg_attr(feature = "serde", serde(skip))]
	owner: Option<Entity>,
	rule: Rule,
}

/// By default, the rule set is initialized with an empty `:root` rule.
impl Default for RuleSet {
	fn default() -> Self { Self::new(default()) }
}

impl RuleSet {
	pub fn new(default_rule: Rule) -> Self {
		Self {
			default_rule,
			rules: VecDeque::new(),
			registered_inline: default(),
			font_faces: default(),
		}
	}

	/// Whether an inline rule with `selector` is registered.
	pub fn has_inline(&self, selector: &Selector) -> bool {
		self.registered_inline.contains(selector)
	}

	/// Attempt to register an inline rule. If a rule with the same selector
	/// has already been registered this does nothing and returns `false`,
	/// otherwise the rule is inserted and `true` is returned.
	pub fn try_insert_inline(&mut self, rule: Rule) -> bool {
		if self.has_inline(rule.selector()) {
			return false;
		}
		self.registered_inline.insert(rule.selector().clone());
		self.insert_rule(rule);
		true
	}

	/// Add a new unowned rule, appended after every rule so far. Rules are
	/// never merged: cascade order is the semantic, so two rules with one
	/// selector stay two rules and the later wins a tie, like CSS source order.
	pub fn insert_rule(&mut self, rule: Rule) { self.insert_owned(None, rule); }

	/// Add a rule declared by `owner` (a markup `<Rule>` element), removed again
	/// by [`Self::remove_owned`] when that entity goes.
	pub fn insert_owned(&mut self, owner: Option<Entity>, rule: Rule) {
		self.rules.push_back(RuleEntry { owner, rule });
	}

	/// Replace whatever rules `owner` declared here with `rule`, ie a
	/// `<Rule>` element inserted again, in the place of its first so the
	/// cascade's order holds, else appended after every rule so far.
	pub fn replace_owned(&mut self, owner: Entity, rule: Rule) {
		match self
			.rules
			.iter()
			.position(|entry| entry.owner == Some(owner))
		{
			Some(index) => {
				self.rules[index].rule = rule;
				let mut position = 0;
				self.rules.retain(|entry| {
					position += 1;
					position - 1 == index || entry.owner != Some(owner)
				});
			}
			None => self.insert_owned(Some(owner), rule),
		}
	}

	/// Remove every rule and face `owner` declared, ie a despawned `<Rule>`
	/// element's.
	pub fn remove_owned(&mut self, owner: Entity) {
		self.rules.retain(|entry| entry.owner != Some(owner));
		self.font_faces.retain(|entry| entry.owner != Some(owner));
	}

	/// Replace the face `owner` declared here with `face`, else add it.
	pub fn replace_owned_face(&mut self, owner: Entity, face: FontFace) {
		match self
			.font_faces
			.iter_mut()
			.find(|entry| entry.owner == Some(owner))
		{
			Some(entry) => entry.face = face,
			None => self.font_faces.push(FaceEntry {
				owner: Some(owner),
				face,
			}),
		}
	}

	/// Every face declared here, with the entity that declared it, `None`
	/// for one a plugin registered.
	pub fn font_faces(
		&self,
	) -> impl Iterator<Item = (Option<Entity>, &FontFace)> {
		self.font_faces
			.iter()
			.map(|entry| (entry.owner, &entry.face))
	}

	/// This with the unowned face `face`.
	pub fn with_font_face(mut self, face: FontFace) -> Self {
		self.font_faces.push(FaceEntry { owner: None, face });
		self
	}

	/// The one rule set `layers` resolve as, outermost first: their matching
	/// rules in order, and their `:root` defaults merged with a nearer
	/// layer's declaration shadowing an outer one's, what a stylesheet bakes.
	/// A single layer is borrowed as is.
	pub fn flatten<'a>(layers: &[&'a RuleSet]) -> Cow<'a, RuleSet> {
		match layers {
			[] => Cow::Owned(default()),
			[layer] => Cow::Borrowed(*layer),
			[outer, inner @ ..] => {
				let mut flat = (*outer).clone();
				for layer in inner {
					flat.default_rule
						.push_declarations(layer.default_rule.clone());
					flat.rules.extend(layer.rules.iter().cloned());
					flat.registered_inline
						.extend(layer.registered_inline.iter().cloned());
					flat.font_faces.extend(layer.font_faces.iter().cloned());
				}
				Cow::Owned(flat)
			}
		}
	}

	/// Whether any rule or face here was declared by `owner`.
	pub fn owns(&self, owner: Entity) -> bool {
		self.rules.iter().any(|entry| entry.owner == Some(owner))
			|| self
				.font_faces
				.iter()
				.any(|entry| entry.owner == Some(owner))
	}

	/// The rule set a rule `entity` declares lands in, its nearest scope's
	/// ([`AncestorQuery::world_entity`]), `None` in a world with no rule set at all.
	/// Takes a [`DeferredWorld`] so a component hook registers synchronously,
	/// before a stylesheet baked later in the same build reads it.
	pub fn scope_mut<'w>(
		world: &'w mut DeferredWorld,
		entity: Entity,
	) -> Option<Mut<'w, RuleSet>> {
		let scope = AncestorQuery::world_entity::<Self>(world, entity)?;
		world.get_mut::<Self>(scope)
	}

	/// The rules `owner` declared here, ie a `<Token>`'s.
	pub fn owned(&self, owner: Entity) -> impl Iterator<Item = &Rule> {
		self.rules
			.iter()
			.filter(move |entry| entry.owner == Some(owner))
			.map(|entry| &entry.rule)
	}

	/// Declares `rule` as `owner`'s in its nearest scope's rule set
	/// ([`Self::scope_mut`]), replacing what it declared before: the insert
	/// of a component declaring one rule, a `<Rule>` or a `<Token>`. It
	/// lands synchronously, so a stylesheet baked later in the same build
	/// reads it, and in a world with no rule set yet in the global entity's
	/// once commands flush.
	pub fn declare_owned(world: &mut DeferredWorld, owner: Entity, rule: Rule) {
		match Self::scope_mut(world, owner) {
			Some(mut rules) => rules.replace_owned(owner, rule),
			None => world.commands().queue(move |world: &mut World| {
				world
					.global_mut()
					.get_or_init::<RuleSet>()
					.replace_owned(owner, rule);
			}),
		}
	}

	/// Declares `face` as `owner`'s in its nearest scope's rule set, as
	/// [`Self::declare_owned`] does a rule.
	pub fn declare_face(
		world: &mut DeferredWorld,
		owner: Entity,
		face: FontFace,
	) {
		match Self::scope_mut(world, owner) {
			Some(mut rules) => rules.replace_owned_face(owner, face),
			None => world.commands().queue(move |world: &mut World| {
				world
					.global_mut()
					.get_or_init::<RuleSet>()
					.replace_owned_face(owner, face);
			}),
		}
	}

	/// The discard of the component `C` that declared `owner`'s rule or face
	/// ([`Self::declare_owned`]): it goes from wherever it landed,
	/// since the walk that found its scope may already be torn down, unless
	/// `C` was inserted again and so declared it again.
	pub fn discard_owned<C: Component>(
		world: &mut DeferredWorld,
		owner: Entity,
	) {
		world.commands().queue(move |world: &mut World| {
			if world.get::<C>(owner).is_none() {
				Self::remove_owned_anywhere(world, owner);
			}
		});
	}

	/// Remove every rule `owner` declared from whichever rule set holds them,
	/// touching no other, so only that scope's stylesheets re-bake.
	pub fn remove_owned_anywhere(world: &mut World, owner: Entity) {
		let mut query = world.query::<&mut Self>();
		for mut rule_set in query
			.iter_mut(world)
			.filter(|rule_set| rule_set.owns(owner))
		{
			rule_set.remove_owned(owner);
		}
	}
	pub fn with_rule(mut self, rule: Rule) -> Self {
		self.insert_rule(rule);
		self
	}
	/// Inserts multiple rules.
	pub fn with_rules(mut self, rules: impl IntoIterator<Item = Rule>) -> Self {
		for rule in rules {
			self.insert_rule(rule);
		}
		self
	}

	/// Find the first rule matching `Selector::Entity(entity)` that contains `key`.
	pub fn find_entity_rule_mut(
		&mut self,
		entity: Entity,
		key: &TokenKey,
	) -> Option<&mut Rule> {
		self.rules
			.iter_mut()
			.map(|entry| &mut entry.rule)
			.find(|rule| {
				rule.selector() == &Selector::Entity(entity)
					&& rule.contains_key(key)
			})
	}

	/// Iterates the matching rules in insertion order, excluding the `:root`
	/// default rule.
	pub fn rules(&self) -> impl Iterator<Item = &Rule> {
		self.rules.iter().map(|entry| &entry.rule)
	}

	/// Iterates every rule for serialization — the `:root` default first, then
	/// the matching rules.
	pub fn iter(&self) -> impl Iterator<Item = &Rule> {
		core::iter::once(&self.default_rule).chain(self.rules())
	}

	/// The `:root` default rule — the lowest-priority cascade fallback.
	pub fn default_rule(&self) -> &Rule { &self.default_rule }
	/// Mutable access to the `:root` default rule.
	pub fn default_rule_mut(&mut self) -> &mut Rule { &mut self.default_rule }
	pub fn insert(
		&mut self,
		key: impl Into<Token>,
		value: impl Into<TokenValue>,
	) -> Result<&mut Self> {
		self.default_rule_mut().insert(key, value)?;
		self.xok()
	}
	fn with(
		mut self,
		key: impl Into<Token>,
		value: impl Into<TokenValue>,
	) -> Result<Self> {
		self.insert(key, value)?;
		self.xok()
	}

	pub fn with_token(
		self,
		key: impl Into<Token>,
		value: impl Into<Token>,
	) -> Result<Self> {
		self.with(key, value)
	}
	#[cfg(feature = "serde")]
	pub fn with_value(
		self,
		key: impl Into<Token>,
		value: impl Typed + Serialize,
	) -> Result<Self> {
		self.with(key, TypedValue::new(value)?)
	}

	/// Extend with multiple rules, inserting each in order.
	pub fn extend_rules(
		&mut self,
		rules: impl IntoIterator<Item = Rule>,
	) -> &mut Self {
		for rule in rules {
			self.insert_rule(rule);
		}
		self
	}

	/// Indices (into [`Self::rules`]) of the rules whose selector matches `el`,
	/// in source order. Computed once per element by [`RuleSetQuery`] and reused
	/// across that element's ~30 property lookups, so the 228-rule selector scan
	/// runs once per element instead of once per property.
	///
	/// `@media`-gated rules apply per [`MediaQuery::matches`] against the
	/// element's `media`, and scheme-gated ones ([`Rule::scheme`]) in the
	/// element's scheme, the context's or its nearest scheme class. A context
	/// stating a scheme leaves out every scheme class rule
	/// ([`Self::is_scheme_rule`]), which apply at the root instead
	/// ([`Self::scheme_value`]).
	fn matching_rule_indices(
		&self,
		el: &ElementView,
		ancestors: &[ElementView],
		media: &MediaContext,
	) -> Vec<usize> {
		self.rules()
			.enumerate()
			.filter(|(_, rule)| {
				rule.media().is_none_or(|query| {
					query.matches(*media.medium(), *media.viewport())
				}) && !(media.scheme().is_some() && Self::is_scheme_rule(rule))
					&& rule.scheme().is_none_or(|scheme| {
						media
							.scheme()
							.or_else(|| ColorScheme::nearest(el, ancestors))
							== Some(scheme)
					}) && rule.selector().matches(el, ancestors)
			})
			.map(|(index, _)| index)
			.collect()
	}

	/// Whether `rule` is a scheme class rule.
	fn is_scheme_rule(rule: &Rule) -> bool {
		rule.selector().as_scheme().is_some()
	}

	/// Indices (into [`Self::rules`]) of `scheme`'s class rules matching
	/// `media`, as the root of a tree carrying the scheme's class alone would
	/// match them.
	fn scheme_rule_indices(
		&self,
		scheme: ColorScheme,
		media: &MediaContext,
	) -> Vec<usize> {
		let selector = Selector::class(scheme.class());
		self.rules()
			.enumerate()
			.filter(|(_, rule)| {
				*rule.selector() == selector
					&& rule.media().is_none_or(|query| {
						query.matches(*media.medium(), *media.viewport())
					})
			})
			.map(|(index, _)| index)
			.collect()
	}

	/// Whether any registered rule is gated on a viewport-width query
	/// ([`MediaQuery::MaxWidth`]), ie whether the cascade must resolve each
	/// element's surface [`MediaViewport`] to match. Width-free rule sets (the
	/// common case) skip that walk, and `resolve_styles` only re-cascades on a
	/// surface resize when this holds.
	pub fn has_width_media(&self) -> bool {
		self.rules()
			.any(|rule| matches!(rule.media(), Some(MediaQuery::MaxWidth(_))))
	}

	/// Whether a rule reads one of `states` of `el`, see
	/// [`Selector::reads_state_of`].
	pub fn reads_state_of(
		&self,
		el: &ElementView,
		states: &HashSet<ElementState>,
	) -> bool {
		self.rules()
			.any(|rule| rule.selector().reads_state_of(el, states))
	}

	/// Add each attribute a registered rule's selector reads to `keys`, see
	/// [`Selector::read_attributes`].
	pub fn read_attributes(&self, keys: &mut HashSet<SmolStr>) {
		for rule in self.rules() {
			rule.selector().read_attributes(keys);
		}
	}

	/// Whether any registered rule uses a combinator selector (`>` or
	/// descendant) or a scheme gate, ie whether the cascade must build the
	/// ancestor element chain to match. Rule sets with neither (the common case)
	/// skip that work.
	fn has_combinator_rules(&self) -> bool {
		self.rules().any(|rule| {
			rule.scheme().is_some() || rule.selector().is_combinator_deep()
		})
	}

	/// The matching rule at `index` (into [`Self::rules`]).
	fn rule(&self, index: usize) -> &Rule { &self.rules[index].rule }
}

/// Within-pass cascade memo, owned by [`resolve_styles`] and fresh each pass so
/// no stale value leaks across frames. Three caches collapse the cost:
///
/// - `values`: `(Entity, TokenKey)` -> resolved [`Value`] (`None` = no match),
///   keyed by the token's unique key rather than the whole [`Token`] so a hit
///   hashes no schema. An inherited token re-walked for every descendant
///   becomes a single map hit instead of another ancestor walk, the fix for
///   the O(n²) inheritance blowup; `declared` does the same for the walk
///   itself, the `:root` defaults aside.
/// - `matched_rules`: nearest-element [`Entity`] -> the rules whose selector
///   matches it. Resolving an element touches ~30 properties; without this
///   each would re-scan all rules, so this runs the selector scan once per
///   element instead of once per property.
/// - `scopes`: [`Entity`] -> the rule sets it is under, so the scope
///   walk runs once per entity, each reusing its parent's.
#[derive(Default)]
pub struct CascadeMemo {
	/// The media every element resolves for, set by a pure resolve
	/// ([`Self::for_media`]); `None` finds each element's on its surface.
	media: Option<MediaContext>,
	/// entity -> the [`Medium`] it renders under, the nearest self or
	/// ancestor declaring one, so the surface walk runs once per entity.
	mediums: HashMap<Entity, Medium>,
	/// entity -> the surface it renders on, whose [`UserDefaults`] lay
	/// over its scopes' own, so a value is cached per entity and so per
	/// surface: one page shown on two surfaces is a page built for each.
	surfaces: HashMap<Entity, Option<Entity>>,
	values: HashMap<(Entity, TokenKey), Option<Value>>,
	/// `(Entity, TokenKey)` -> the value declared at the entity or inherited
	/// from a visual ancestor, the `:root` defaults aside, which each entity
	/// resolves in its own scope.
	declared: HashMap<(Entity, TokenKey), Option<Value>>,
	/// element -> each matching rule as its layer's scope entity and its
	/// index in that layer, outermost layer first, in source order.
	matched_rules: HashMap<Entity, Vec<(Entity, usize)>>,
	/// entity -> the scope entities whose rule sets it is under, outermost
	/// (the global entity's) first.
	scopes: HashMap<Entity, Vec<Entity>>,
	/// element -> its surface and the index of each of that surface's
	/// [`UserDefaults`] rules matching it, for an element whose surface's
	/// user has rules.
	user_rules: HashMap<Entity, (Entity, Vec<usize>)>,
	/// query [`Entity`] -> its nearest-ancestor element entity, so the
	/// `get_in_ancestors` walk + [`ElementView`] build runs once per entity
	/// rather than once per resolved property.
	nearest_element: HashMap<Entity, Entity>,
	/// Whether any rule set has a combinator (`>`/descendant) rule, resolved
	/// once per pass. `None` until first computed; gates the ancestor-chain
	/// walk so combinator-free rule sets pay nothing for it.
	has_combinators: Option<bool>,
	/// Whether any rule set has a width-gated (`MaxWidth`) media rule,
	/// resolved once per pass; gates the surface-viewport walk the same way
	/// `has_combinators` gates the ancestor chain.
	has_width_media: Option<bool>,
}

impl CascadeMemo {
	/// A memo resolving every element for `media`, whatever surface it is
	/// under: the pure resolve a writer resolves a tree with.
	pub fn for_media(media: MediaContext) -> Self {
		Self {
			media: Some(media),
			..default()
		}
	}
}

/// The cascade: resolves a token for an entity through the [`RuleSet`] layers
/// of its scope, its ancestors and the `:root` defaults, reading the world and
/// writing nothing.
#[derive(SystemParam)]
pub struct RuleSetQuery<'w, 's> {
	rule_sets: AncestorQuery<'w, 's, &'static RuleSet>,
	// the visual ancestry, so the inherited cascade crosses transclusion
	// boundaries: content transcluded into a layout by reference has no `ChildOf`
	// edge to the layout, so inheritance (eg the color scheme) continues from the
	// holder that renders it in place.
	tree: RenderTreeQuery<'w, 's>,
	// the surface viewport width-gated media rules resolve against, found by
	// walking the same Portal-aware parent chain inheritance uses.
	viewports: Query<'w, 's, &'static MediaViewport>,
	// the medium each surface declares, found the same way
	mediums: Query<'w, 's, &'static Medium>,
	element_query: ElementQuery<'w, 's>,
	// an element's own declarations, ranked above every rule
	inline_tokens: Query<'w, 's, &'static InlineTokens>,
	// the surface a page renders on, and the defaults its user lays over
	// the scopes the page resolves through
	surface_refs: Query<'w, 's, &'static SurfaceRef>,
	user_defaults: Query<'w, 's, &'static UserDefaults>,
	// the rules a surface lays beneath its pages' own scopes
	surface_rules: Query<'w, 's, &'static SurfaceRules>,
}

impl RuleSetQuery<'_, '_> {
	/// Resolve `token` for `entity`, memoizing the result in `memo`, `None`
	/// when nothing declares it. The cache collapses the inheritance ancestor
	/// walk (and `:root` fallback) so each `(entity, token)` is cascaded once
	/// per pass. Like an invalid CSS declaration, a value that is not a
	/// `T::Value` resolves as none.
	pub fn resolve<T>(
		&self,
		entity: Entity,
		token: T,
		memo: &mut CascadeMemo,
	) -> Option<T::Value>
	where
		T: TypedToken + Into<Token>,
		T::Value: DeserializeOwned,
	{
		self.resolve_untyped(entity, &token.into(), memo)?
			.into_serde::<T::Value>()
			.ok()
	}

	/// [`Self::resolve`] without the value's type, `None` when nothing
	/// declares `token`.
	pub fn resolve_untyped(
		&self,
		entity: Entity,
		token: &Token,
		memo: &mut CascadeMemo,
	) -> Option<Value> {
		// inheritance re-walks the same `(ancestor, token)` for every descendant,
		// so a cache hit here is what turns the cascade from O(n²) back to O(n).
		let key = (entity, token.key().clone());
		if let Some(cached) = memo.values.get(&key) {
			return cached.clone();
		}
		let resolved = self.resolve_untyped_uncached(entity, token, memo);
		memo.values.insert(key, resolved.clone());
		resolved
	}

	fn resolve_untyped_uncached(
		&self,
		entity: Entity,
		token: &Token,
		memo: &mut CascadeMemo,
	) -> Option<Value> {
		if let Some(value) = self.declared(entity, token, memo) {
			return Some(value);
		}
		let value = self.root_declaration(entity, token, memo)?;
		self.follow(entity, value, memo)
	}

	/// The declaration `token` resolves through for `entity` before any alias
	/// is followed, beside the entity an alias is followed from: `entity`'s
	/// own or its nearest visual ancestor's, an inherited token, else the
	/// root's. So an alias chain can be walked a hop at a time, ie to find
	/// the palette tone `$token:Primary` names. `None` when nothing declares
	/// it.
	pub fn declaration(
		&self,
		entity: Entity,
		token: &Token,
		memo: &mut CascadeMemo,
	) -> Option<(Entity, TokenValue)> {
		if let Some(declared) = self.declaring(entity, token, memo) {
			return Some(declared);
		}
		self.root_declaration(entity, token, memo)
			.map(|value| (entity, value.clone()))
	}

	/// The declaration of `token` at `entity` or, an inherited token, at its
	/// nearest visual ancestor declaring it, beside that entity, unfollowed
	/// and unmemoized, as [`Self::declared`] walks.
	fn declaring(
		&self,
		entity: Entity,
		token: &Token,
		memo: &mut CascadeMemo,
	) -> Option<(Entity, TokenValue)> {
		match self.cascade(entity, token, memo) {
			Some(value) => Some((entity, value.clone())),
			None if token.is_inherited()
				&& !self.viewports.contains(entity) =>
			{
				self.tree
					.visual_parent(entity)
					.and_then(|ancestor| self.declaring(ancestor, token, memo))
			}
			None => None,
		}
	}

	/// The root's declaration of `token` for `entity`, read once the cascade
	/// and its ancestor walk find none: the stated scheme's class rules, as
	/// if the root carried it, else the `:root` defaults. Both are read in
	/// `entity`'s own scope, not its visual root's, so a page built apart and
	/// transcluded into a host reads the tones of the theme its anchor
	/// scopes it under, not the host's.
	fn root_declaration(
		&self,
		entity: Entity,
		token: &Token,
		memo: &mut CascadeMemo,
	) -> Option<&TokenValue> {
		if let Some(media) = memo.media
			&& let Some(scheme) = media.scheme()
			&& let Some(value) =
				self.scheme_value(entity, *scheme, &media, token, memo)
		{
			return Some(value);
		}
		self.default_declaration(entity, token, memo)
	}

	/// The value of `token` declared at `entity` or, an inherited token, at
	/// its nearest visual ancestor declaring it, the `:root` defaults aside,
	/// memoized as [`resolve_untyped`](Self::resolve_untyped) is. A
	/// transcluded entity (the target of a [`Portal`]) inherits from the
	/// holder that renders it in place, not from its `ChildOf` spawn
	/// location, so the cascade (eg the color scheme) crosses the
	/// transclusion boundary. A surface is its page's window, the walk
	/// ending there so its `:root` is the surface's scope, never that of
	/// whatever it is spawned under, ie a server.
	fn declared(
		&self,
		entity: Entity,
		token: &Token,
		memo: &mut CascadeMemo,
	) -> Option<Value> {
		let key = (entity, token.key().clone());
		if let Some(cached) = memo.declared.get(&key) {
			return cached.clone();
		}
		let declared = match self.cascade(entity, token, memo) {
			Some(value) => self.follow(entity, value, memo),
			None if token.is_inherited()
				&& !self.viewports.contains(entity) =>
			{
				self.tree
					.visual_parent(entity)
					.and_then(|ancestor| self.declared(ancestor, token, memo))
			}
			None => None,
		};
		memo.declared.insert(key, declared.clone());
		declared
	}

	/// A declaration's value: the value it states, or the one the token it
	/// points at resolves to for `entity`, ie `background-color: primary`.
	fn follow(
		&self,
		entity: Entity,
		value: &TokenValue,
		memo: &mut CascadeMemo,
	) -> Option<Value> {
		match value {
			TokenValue::Value(value) => value.value().clone().xsome(),
			TokenValue::Token(next) => {
				let next = next.clone();
				self.resolve_untyped(entity, &next, memo)
			}
		}
	}

	/// The scope entities of the rule sets `entity` resolves through,
	/// outermost (the global entity's) first, its surface's
	/// ([`SurfaceRules`]) beneath its own scopes'.
	fn layers(&self, entity: Entity, memo: &mut CascadeMemo) -> Vec<Entity> {
		let mut layers = self.scopes(entity, memo);
		// no surface ships rules: walk to no surface
		if self.surface_rules.is_empty() {
			return layers;
		}
		let shipped = self
			.surface(entity, memo)
			.and_then(|surface| self.surface_rules.get(surface).ok())
			.map(|rules| rules.0)
			.filter(|rules| {
				!layers.contains(rules)
					&& self.rule_sets.query().contains(*rules)
			});
		if let Some(shipped) = shipped {
			let global = self.rule_sets.global_entity();
			let index = usize::from(layers.first() == Some(&global));
			layers.insert(index, shipped);
		}
		layers
	}

	/// The scope entities whose rule sets `entity` is under, outermost (the
	/// global entity's) first: its scope's ([`AncestorQuery::next`]), with its
	/// own laid over them where it carries one, memoized so a tree walks each
	/// scope once.
	fn scopes(&self, entity: Entity, memo: &mut CascadeMemo) -> Vec<Entity> {
		if let Some(scopes) = memo.scopes.get(&entity) {
			return scopes.clone();
		}
		// a malformed anchor loop reads the scopes walked so far
		memo.scopes.insert(entity, Vec::new());
		let mut scopes = match self.rule_sets.next(entity) {
			Some(next) => self.scopes(next, memo),
			None => Some(self.rule_sets.global_entity())
				.filter(|global| self.rule_sets.query().contains(*global))
				.into_iter()
				.collect(),
		};
		if self.rule_sets.query().contains(entity) && !scopes.contains(&entity)
		{
			scopes.push(entity);
		}
		memo.scopes.insert(entity, scopes.clone());
		scopes
	}

	/// Whether the rule set at `scope` is one `entity` resolves through, a
	/// layer of its cascade.
	pub fn reads_scope(
		&self,
		entity: Entity,
		scope: Entity,
		memo: &mut CascadeMemo,
	) -> bool {
		self.layers(entity, memo).contains(&scope)
	}

	/// The schema of each declaration of `key` in a rule set `entity`
	/// resolves through, in any rule or its `:root` defaults, whatever it
	/// selects or is gated on, empty where none declares it.
	pub fn declared_schemas(
		&self,
		entity: Entity,
		key: &TokenKey,
		memo: &mut CascadeMemo,
	) -> Vec<ValueSchema> {
		self.layers(entity, memo)
			.into_iter()
			.filter_map(|scope| self.layer(scope))
			.flat_map(|layer| layer.iter())
			.filter_map(|rule| {
				rule.iter()
					.find(|(held, _)| *held == key)
					.map(|(_, value)| value.schema().clone())
			})
			.collect()
	}

	/// The rule set the scope entity `scope` carries.
	fn layer(&self, scope: Entity) -> Option<&RuleSet> {
		self.rule_sets.query().get(scope).ok()
	}

	/// Pick the winning declaration for `key` among the pre-matched rules,
	/// outermost layer first and each in source order. The highest
	/// [`RuleOrigin`] wins, then the most specific selector (class beats tag);
	/// ties go to the later rule, a nearer layer's being later, mirroring CSS
	/// source order (and the serialized stylesheet) so a theme override
	/// appended after another author rule wins on both. The `:root` defaults
	/// are no part of it: [`Self::root_declaration`] reads them after the
	/// ancestor walk, so a matching rule (eg `.dark-scheme`) can override one.
	fn cascade_in(
		&self,
		matched: &[(Entity, usize)],
		key: &Token,
	) -> Option<(CascadeRank, &TokenValue)> {
		matched
			.iter()
			.filter_map(|&(scope, index)| {
				let rule = self.layer(scope)?.rule(index);
				rule.get(key)
					.ok()
					.flatten()
					.map(|value| (CascadeRank::of(rule), value))
			})
			.reduce(|best, next| if next.0 >= best.0 { next } else { best })
	}

	/// The winning declaration of `key` among `scheme`'s class rules matching
	/// `media` in `entity`'s layers, as the root of a tree would resolve it
	/// carrying the scheme's class alone.
	fn scheme_value(
		&self,
		entity: Entity,
		scheme: ColorScheme,
		media: &MediaContext,
		key: &Token,
		memo: &mut CascadeMemo,
	) -> Option<&TokenValue> {
		let matched = self
			.layers(entity, memo)
			.into_iter()
			.filter_map(|scope| self.layer(scope).map(|layer| (scope, layer)))
			.flat_map(|(scope, layer)| {
				layer
					.scheme_rule_indices(scheme, media)
					.into_iter()
					.map(move |index| (scope, index))
			})
			.collect::<Vec<_>>();
		self.cascade_in(&matched, key).map(|(_, value)| value)
	}

	/// The surface `entity` renders into and its [`MediaViewport`]: the nearest
	/// self-or-ancestor carrying one, walking the same
	/// [visual ancestry](RenderTreeQuery::visual_parent) inheritance uses, so transcluded content
	/// (eg a live page under a buffer host's slot) resolves the surface that
	/// renders it. `None` when no surface exists (eg building static HTML
	/// server-side), which skips width-gated rules; a terminal buffer always
	/// carries one, so this is also the "am I on a terminal" fact a pass sizing
	/// content to columns reads, and the entity is where the surface's other
	/// facts live (a terminal's graphics support).
	pub(crate) fn surface_viewport(
		&self,
		entity: Entity,
	) -> Option<(Entity, MediaViewport)> {
		self.tree
			.iter_ancestors_inclusive(entity)
			.find_map(|ancestor| {
				self.viewports
					.get(ancestor)
					.ok()
					.map(|viewport| (ancestor, *viewport))
			})
	}

	/// Whether any rule set gates a rule on a viewport width, see
	/// [`RuleSet::has_width_media`].
	pub fn has_width_media(&self) -> bool {
		self.rule_sets
			.query()
			.iter()
			.any(|rule_set| rule_set.has_width_media())
	}

	/// Every attribute a rule set's selector reads, see
	/// [`RuleSet::read_attributes`].
	pub fn read_attributes(&self) -> HashSet<SmolStr> {
		let mut keys = HashSet::default();
		for rule_set in self.rule_sets.query().iter() {
			rule_set.read_attributes(&mut keys);
		}
		keys
	}

	/// Whether any rule set has a combinator or scheme gated rule, see
	/// [`RuleSet::has_combinator_rules`].
	fn has_combinator_rules(&self) -> bool {
		self.rule_sets
			.query()
			.iter()
			.any(|rule_set| rule_set.has_combinator_rules())
	}

	/// The [`Medium`] `entity` renders under: the nearest self or
	/// [visual ancestor](RenderTreeQuery::visual_parent) declaring one, else
	/// [`Medium::Terminal`], memoized so a tree walks each surface once.
	fn medium(&self, entity: Entity, memo: &mut CascadeMemo) -> Medium {
		if let Some(medium) = memo.mediums.get(&entity) {
			return *medium;
		}
		let medium = match self.mediums.get(entity) {
			Ok(medium) => *medium,
			Err(_) => match self.tree.visual_parent(entity) {
				Some(parent) => self.medium(parent, memo),
				None => Medium::Terminal,
			},
		};
		memo.mediums.insert(entity, medium);
		medium
	}

	/// The media `element` resolves for: the memo's stated context, else the
	/// [`Medium`] and, when a width rule needs it, the viewport of the
	/// surface it renders under.
	fn media_of(
		&self,
		element: Entity,
		needs_viewport: bool,
		memo: &mut CascadeMemo,
	) -> MediaContext {
		if let Some(media) = memo.media {
			return media;
		}
		let media = MediaContext::new(self.medium(element, memo));
		match needs_viewport
			.then(|| self.surface_viewport(element))
			.flatten()
		{
			Some((_, viewport)) => media.with_viewport(viewport),
			None => media,
		}
	}

	/// The ancestor element views of `entity`, nearest-first, for evaluating the
	/// combinator selectors (`>`, descendant). Walks the same
	/// [visual ancestry](RenderTreeQuery::visual_parent) inheritance uses, so content transcluded
	/// into `<main>` is seen as its child, and skips non-element (text/fragment)
	/// nodes so `main > *` reads the same tree the HTML serializer flattens to.
	fn ancestor_elements(&self, entity: Entity) -> Vec<ElementView<'_>> {
		self.tree
			.iter_ancestors_inclusive(entity)
			.skip(1)
			.filter_map(|ancestor| self.element_query.get(ancestor).ok())
			.collect()
	}

	/// The declaration of `token` in the `:root` defaults of `entity`'s
	/// layers, nearest first, so a scope's tones shadow the global ones: the
	/// lowest-priority fallback consulted once the cascade and ancestor walk
	/// find nothing. Each scope's defaults are read through the
	/// [`UserDefaults`] of the surface `entity` renders on first, so a
	/// user's tones shadow the scope's own.
	fn default_declaration(
		&self,
		entity: Entity,
		token: &Token,
		memo: &mut CascadeMemo,
	) -> Option<&TokenValue> {
		// no user lays anything over a scope: walk to no surface
		let user = match self.user_defaults.is_empty() {
			true => None,
			false => self
				.surface(entity, memo)
				.and_then(|surface| self.user_defaults.get(surface).ok()),
		};
		self.layers(entity, memo)
			.into_iter()
			.rev()
			.find_map(|scope| {
				user.and_then(|user| user.get(scope))
					.and_then(|rule| rule.get(token).ok().flatten())
					.or_else(|| {
						self.layer(scope)?
							.default_rule()
							.get(token)
							.ok()
							.flatten()
					})
			})
	}

	/// The surface `entity` renders on: the one its nearest self or
	/// [visual ancestor](RenderTreeQuery::visual_parent) carrying a
	/// [`SurfaceRef`] names, memoized so a tree walks each surface once.
	fn surface(
		&self,
		entity: Entity,
		memo: &mut CascadeMemo,
	) -> Option<Entity> {
		if let Some(surface) = memo.surfaces.get(&entity) {
			return *surface;
		}
		let surface = match self.surface_refs.get(entity) {
			Ok(surface) => Some(surface.surface()),
			Err(_) => self
				.tree
				.visual_parent(entity)
				.and_then(|parent| self.surface(parent, memo)),
		};
		memo.surfaces.insert(entity, surface);
		surface
	}

	/// The winning declaration of `token` for `entity`'s nearest element:
	/// a rule of its surface's user, else its own [`InlineTokens`]'s, else
	/// that of the rules matching it in its layers, the `:root` defaults
	/// aside, `None` when none declares it or `entity` is under no element.
	pub fn cascade<'a>(
		&'a self,
		entity: Entity,
		token: &Token,
		memo: &mut CascadeMemo,
	) -> Option<&'a TokenValue> {
		self.cascade_ranked(entity, token, memo)
			.map(|(_, value)| value)
	}

	/// [`Self::cascade`] beside the winner's [`CascadeRank`], so two
	/// elements' declarations of one token compare as the cascade weighs
	/// them, ie the claims on one control.
	pub fn cascade_ranked<'a>(
		&'a self,
		entity: Entity,
		token: &Token,
		memo: &mut CascadeMemo,
	) -> Option<(CascadeRank, &'a TokenValue)> {
		// fast path: once an entity's nearest element and that element's matched
		// rules are cached, skip the `get_in_ancestors` walk and `ElementView`
		// build entirely (the common case across an entity's ~30 properties).
		if let Some(element) = memo.nearest_element.get(&entity).copied()
			&& memo.matched_rules.contains_key(&element)
		{
			return self.ranked_in(element, token, memo);
		}
		// cold path: resolve the nearest ancestor element (handling text and
		// fragment nodes) and the rules matching it, caching both.
		let el = self.element_query.get_in_ancestors(entity).ok()?;
		memo.nearest_element.insert(entity, el.entity);
		// only a combinator rule (`main > *`) needs the ancestor chain, and only
		// a width-gated rule needs the surface viewport, so resolve each lazily
		// and only when a rule set calls for it.
		let needs_ancestors = *memo
			.has_combinators
			.get_or_insert_with(|| self.has_combinator_rules());
		let needs_viewport = *memo
			.has_width_media
			.get_or_insert_with(|| self.has_width_media());
		if !memo.matched_rules.contains_key(&el.entity) {
			let ancestors = needs_ancestors
				.then(|| self.ancestor_elements(el.entity))
				.unwrap_or_default();
			let media = self.media_of(el.entity, needs_viewport, memo);
			let matched = self
				.layers(el.entity, memo)
				.into_iter()
				.filter_map(|scope| {
					self.layer(scope).map(|layer| (scope, layer))
				})
				.flat_map(|(scope, layer)| {
					layer
						.matching_rule_indices(&el, &ancestors, &media)
						.into_iter()
						.map(move |index| (scope, index))
				})
				.collect();
			memo.matched_rules.insert(el.entity, matched);
			// no surface's user has rules: walk to no surface
			if self
				.user_defaults
				.iter()
				.any(|user| !user.rules().is_empty())
			{
				let user_rules =
					self.surface(el.entity, memo).and_then(|surface| {
						let user = self.user_defaults.get(surface).ok()?;
						let matched = user
							.rules()
							.iter()
							.enumerate()
							.filter(|(_, rule)| {
								rule.media().is_none_or(|query| {
									query.matches(
										*media.medium(),
										*media.viewport(),
									)
								}) && rule.selector().matches(&el, &ancestors)
							})
							.map(|(index, _)| index)
							.collect::<Vec<_>>();
						(surface, matched).xsome()
					});
				if let Some(user_rules) = user_rules {
					memo.user_rules.insert(el.entity, user_rules);
				}
			}
		}
		self.ranked_in(el.entity, token, memo)
	}

	/// The winning declaration of `token` for `element`, whose matched rules
	/// are memoized: its surface user's, else its own, else its rules'.
	fn ranked_in<'a>(
		&'a self,
		element: Entity,
		token: &Token,
		memo: &CascadeMemo,
	) -> Option<(CascadeRank, &'a TokenValue)> {
		self.user_declaration(element, token, memo)
			.or_else(|| {
				self.inline_declaration(element, token)
					.map(|value| (CascadeRank::INLINE, value))
			})
			.or_else(|| self.cascade_in(&memo.matched_rules[&element], token))
	}

	/// The winning declaration of `token` among the rules `element`'s
	/// surface user lays over it, the most specific winning and of two alike
	/// the later.
	fn user_declaration<'a>(
		&'a self,
		element: Entity,
		token: &Token,
		memo: &CascadeMemo,
	) -> Option<(CascadeRank, &'a TokenValue)> {
		let (surface, matched) = memo.user_rules.get(&element)?;
		let rules = self.user_defaults.get(*surface).ok()?.rules();
		matched
			.iter()
			.filter_map(|&index| {
				let rule = rules.get(index)?;
				rule.get(token)
					.ok()
					.flatten()
					.map(|value| (CascadeRank::of(rule), value))
			})
			.reduce(|best, next| if next.0 >= best.0 { next } else { best })
	}

	/// The declaration of `token` in `element`'s own [`InlineTokens`].
	fn inline_declaration(
		&self,
		element: Entity,
		token: &Token,
	) -> Option<&TokenValue> {
		self.inline_tokens.get(element).ok()?.get(token)
	}
}

/// Where a declaration ranks in the cascade: its rule's [`RuleOrigin`]
/// first, then its selector's specificity, so of two the greater wins and
/// of two equal the later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct CascadeRank {
	/// The origin of the rule declaring it.
	pub origin: RuleOrigin,
	/// Its selector's [specificity](Selector::specificity).
	pub specificity: u32,
}

impl CascadeRank {
	/// An element's own declaration's, above every [`Direct`](RuleOrigin::Direct)
	/// rule and below every [`User`](RuleOrigin::User) one.
	pub const INLINE: Self = Self {
		origin: RuleOrigin::Direct,
		specificity: u32::MAX,
	};

	/// A `:root` default's, below every rule's.
	pub const ROOT: Self = Self {
		origin: RuleOrigin::UserAgent,
		specificity: 0,
	};

	/// The rank of a declaration of `rule`.
	pub fn of(rule: &Rule) -> Self {
		Self {
			origin: *rule.origin(),
			specificity: rule.selector().specificity(),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	token!(Foo, u32);
	token!(Bar, u32);
	token!(Unset, u32);

	#[beet_core::test]
	fn cascade() {
		let mut world = CorePlugin::world();
		// `Bar`'s value lives in the `:root` default rule (the lowest-priority
		// fallback); `Foo` points at `Bar` from a matching rule.
		world.global_mut().insert((RuleSet::default()
			.with_value(Bar, 3u32)
			.unwrap()
			.with_rule(
				Rule::new()
					.with_selector(Selector::Any)
					.with_token(Foo, Bar)
					.unwrap(),
			),));
		let mut entity = world.spawn(rsx! { <div/> });

		// a matching (non-default) rule is found directly by `cascade`
		entity
			.with_state::<RuleSetQuery, _>(|entity, query| {
				query.cascade(entity, &Foo.into(), &mut default()).cloned()
			})
			.unwrap()
			.xpect_eq(TokenValue::token(Bar));

		// `Bar` lives only in the `:root` default rule, which `cascade` excludes ...
		entity
			.with_state::<RuleSetQuery, _>(|entity, query| {
				query.cascade(entity, &Bar.into(), &mut default()).is_none()
			})
			.xpect_true();

		// ... but resolution falls back to it, following the token chain
		entity
			.with_state::<RuleSetQuery, _>(|entity, query| {
				query.resolve_untyped(entity, &Foo.into(), &mut default())
			})
			.unwrap()
			.xpect_eq(3u32.into());
	}

	/// A token nothing declares resolves to `None` at every step, a rule's
	/// own lookup included, while a rule declaring it under another schema
	/// is still an error.
	#[beet_core::test]
	fn miss_answers_none() {
		let rule = Rule::new().with_value(Bar, 1u32);
		rule.get(&Unset.into()).unwrap().xpect_none();
		let bar: Token = Bar.into();
		rule.get(&Token::new(
			bar.key().clone(),
			ValueSchema::type_ref::<bool>(),
		))
		.xpect_err();

		let mut world = CorePlugin::world();
		world
			.global_mut()
			.insert((RuleSet::default().with_value(Bar, 3u32).unwrap(),));
		let entity = world.spawn(rsx! { <div/> }).id();
		world.with_state::<RuleSetQuery, _>(|query| {
			let memo = &mut default();
			query.cascade(entity, &Unset.into(), memo).xpect_none();
			query
				.resolve_untyped(entity, &Unset.into(), memo)
				.xpect_none();
			// a second miss reads the memo, still `None`
			query.resolve(entity, Unset, memo).xpect_none();
			query.resolve(entity, Bar, memo).xpect_eq(Some(3));
		});
	}

	/// The entity of the sole element with `tag`.
	fn tag_entity(world: &mut World, tag: &str) -> Entity {
		let mut query = world.query::<(Entity, &Element)>();
		query
			.iter(world)
			.find(|(_, element)| element.tag() == tag)
			.map(|(entity, _)| entity)
			.unwrap()
	}

	/// Whether the combinator rule setting `Foo` selects `entity`. Uses `cascade`
	/// (a direct selector match) rather than `resolve` so an inherited token's
	/// ancestor fallback can't be mistaken for a combinator match.
	fn selects(world: &mut World, entity: Entity) -> bool {
		world.with_state::<RuleSetQuery, _>(|query| {
			query.cascade(entity, &Foo.into(), &mut default()).is_some()
		})
	}

	// the charcell cascade evaluates `main > *` against the real ancestor chain:
	// a direct child matches, a grandchild and main itself do not.
	#[beet_core::test]
	fn child_combinator_cascade() {
		let mut world = CorePlugin::world();
		world.global_mut().insert((RuleSet::default().with_rule(
			Rule::new()
				.with_selector(Selector::child(
					Selector::tag("main"),
					Selector::Any,
				))
				.with_value(Foo, 1u32),
		),));
		world.spawn(rsx! { <main><span><em/></span></main> });
		let (span, em, main) = (
			tag_entity(&mut world, "span"),
			tag_entity(&mut world, "em"),
			tag_entity(&mut world, "main"),
		);
		selects(&mut world, span).xpect_true();
		selects(&mut world, em).xpect_false();
		selects(&mut world, main).xpect_false();
	}

	/// A rule gating `Foo` behind `max-width: 1024px`.
	fn max_width_rule() -> Rule {
		Rule::new()
			.with_media(MediaQuery::MaxWidth(1024))
			.with_selector(Selector::Any)
			.with_value(Foo, 1u32)
	}

	/// Spawn `<div/>` under a surface `width_px` wide, returning the div.
	fn div_under_viewport(world: &mut World, width_px: f32) -> Entity {
		let surface = world
			.spawn((MediaViewport::new(width_px, 768.), children![
				rsx! { <div/> }
			]))
			.id();
		world.entity(surface).get::<Children>().unwrap()[0]
	}

	// a `MaxWidth`-gated rule applies at or below its breakpoint (inclusive,
	// like CSS `max-width`), and is skipped above it or when no surface
	// viewport exists at all (eg building static HTML, where the browser
	// evaluates the serialized `@media` instead).
	#[beet_core::test]
	fn max_width_cascade() {
		let mut world = CorePlugin::world();
		world
			.global_mut()
			.insert((RuleSet::default().with_rule(max_width_rule()),));
		let narrow = div_under_viewport(&mut world, 640.);
		let exact = div_under_viewport(&mut world, 1024.);
		let wide = div_under_viewport(&mut world, 1600.);
		let unhosted = world.spawn(rsx! { <div/> }).id();
		selects(&mut world, narrow).xpect_true();
		selects(&mut world, exact).xpect_true();
		selects(&mut world, wide).xpect_false();
		selects(&mut world, unhosted).xpect_false();
	}

	/// Whether a rule gated on `media` selects a div under a surface
	/// declaring `medium`, and under no surface resolved for `medium`.
	fn selects_in(media: MediaQuery, medium: Medium) -> (bool, bool) {
		let mut world = CorePlugin::world();
		world.global_mut().insert((RuleSet::default().with_rule(
			Rule::new()
				.with_media(media)
				.with_selector(Selector::Any)
				.with_value(Foo, 1u32),
		),));
		let surface = world.spawn((medium, children![rsx! { <div/> }])).id();
		let div = world.entity(surface).get::<Children>().unwrap()[0];
		let unhosted = world.spawn(rsx! { <div/> }).id();
		let live = selects(&mut world, div);
		let stated = world.with_state::<RuleSetQuery, _>(|query| {
			query
				.cascade(
					unhosted,
					&Foo.into(),
					&mut CascadeMemo::for_media(MediaContext::new(medium)),
				)
				.is_some()
		});
		(live, stated)
	}

	/// Each medium query matches its own medium, on a surface declaring it
	/// and in a pure resolve stating it, and a tree under no medium resolves
	/// as the terminal.
	#[beet_core::test]
	fn media_match_their_medium() {
		selects_in(MediaQuery::Print, Medium::Print).xpect_eq((true, true));
		selects_in(MediaQuery::Print, Medium::Terminal)
			.xpect_eq((false, false));
		selects_in(MediaQuery::Terminal, Medium::Terminal)
			.xpect_eq((true, true));
		selects_in(MediaQuery::Terminal, Medium::Print)
			.xpect_eq((false, false));
		selects_in(MediaQuery::Screen, Medium::Screen).xpect_eq((true, true));
		selects_in(MediaQuery::Screen, Medium::Pixels).xpect_eq((true, true));
		selects_in(MediaQuery::Painted, Medium::Pixels).xpect_eq((true, true));
		selects_in(MediaQuery::Painted, Medium::Screen)
			.xpect_eq((false, false));
		selects_in(MediaQuery::ReducedMotion, Medium::Screen)
			.xpect_eq((false, false));
		let mut world = CorePlugin::world();
		world.global_mut().insert((RuleSet::default().with_rule(
			Rule::new()
				.with_media(MediaQuery::Terminal)
				.with_selector(Selector::Any)
				.with_value(Foo, 1u32),
		),));
		let unhosted = world.spawn(rsx! { <div/> }).id();
		selects(&mut world, unhosted).xpect_true();
	}

	/// A width rule matches a print page's content box as it does a
	/// terminal's viewport.
	#[beet_core::test]
	fn max_width_against_a_print_viewport() {
		let mut world = CorePlugin::world();
		world
			.global_mut()
			.insert((RuleSet::default().with_rule(max_width_rule()),));
		let div = world.spawn(rsx! { <div/> }).id();
		let resolves = |world: &mut World, width_px: f32| {
			world.with_state::<RuleSetQuery, _>(|query| {
				query
					.cascade(
						div,
						&Foo.into(),
						&mut CascadeMemo::for_media(
							MediaContext::new(Medium::Print).with_viewport(
								MediaViewport::new(width_px, 0.),
							),
						),
					)
					.is_some()
			})
		};
		resolves(&mut world, 602.).xpect_true();
		resolves(&mut world, 1280.).xpect_false();
	}

	/// A `UserAgent` rule loses to an author rule of lower specificity, and a
	/// `Direct` rule beats an author rule of higher specificity.
	#[beet_core::test]
	fn origins_rank_before_specificity() {
		let mut world = CorePlugin::world();
		world.global_mut().insert((RuleSet::default()
			.with_rule(
				Rule::new()
					.with_origin(RuleOrigin::Direct)
					.with_selector(Selector::class("direct"))
					.with_value(Foo, 3u32),
			)
			.with_rule(
				Rule::new()
					.with_selector(Selector::AllOf(vec![
						Selector::tag("p"),
						Selector::class("theme"),
						Selector::class("direct"),
					]))
					.with_value(Foo, 2u32),
			)
			.with_rule(
				Rule::new()
					.with_origin(RuleOrigin::UserAgent)
					.with_selector(Selector::tag("em"))
					.with_value(Bar, 1u32),
			)
			.with_rule(
				Rule::new()
					.with_selector(Selector::Any)
					.with_value(Bar, 2u32),
			),));
		world.spawn(rsx! {
			<div>
				<p class="theme direct"/>
				<em/>
			</div>
		});
		let (para, em) =
			(tag_entity(&mut world, "p"), tag_entity(&mut world, "em"));
		world
			.with_state::<RuleSetQuery, _>(|query| {
				let memo = &mut CascadeMemo::default();
				(
					query.resolve(para, Foo, memo).unwrap(),
					query.resolve(em, Bar, memo).unwrap(),
				)
			})
			.xpect_eq((3, 2));
	}

	/// A rule of the surface's user outranks every declaration of the
	/// document, the element's own included, and the ranked cascade names
	/// the origin each winner holds.
	#[beet_core::test]
	fn a_user_rule_outranks_the_document() {
		let mut world = CorePlugin::world();
		world.global_mut().insert(
			RuleSet::default().with_rule(
				Rule::new()
					.with_origin(RuleOrigin::Direct)
					.with_selector(Selector::tag("p"))
					.with_value(Foo, 2u32),
			),
		);
		let surface = world
			.spawn(
				UserDefaults::default()
					.with_rule(Rule::tag("p").with_value(Foo, 9u32)),
			)
			.id();
		let mut inline = InlineTokens::default();
		inline.insert(Foo, TypedValue::new(5u32).unwrap()).unwrap();
		let page = world.spawn((SurfaceRef(surface), rsx! { <p/> })).id();
		let para = tag_entity(&mut world, "p");
		world.entity_mut(para).insert(inline);
		let ranked = |world: &mut World| {
			world.with_state::<RuleSetQuery, _>(|query| {
				query
					.cascade_ranked(para, &Foo.into(), &mut default())
					.map(|(rank, value)| (rank.origin, value.clone()))
			})
		};
		ranked(&mut world).xpect_eq(Some((
			RuleOrigin::User,
			TokenValue::value(9u32).unwrap(),
		)));
		// without the surface the element's own declaration wins
		world.entity_mut(page).remove::<SurfaceRef>();
		ranked(&mut world).xpect_eq(Some((
			RuleOrigin::Direct,
			TokenValue::value(5u32).unwrap(),
		)));
	}

	// transcluded content (eg a live page under a buffer host's `Portal` slot)
	// resolves the surface that renders it across the transclusion boundary.
	#[beet_core::test]
	fn max_width_crosses_portals() {
		let mut world = CorePlugin::world();
		world
			.global_mut()
			.insert((RuleSet::default().with_rule(max_width_rule()),));
		let content = world.spawn(rsx! { <div/> }).id();
		world.spawn((MediaViewport::new(640., 768.), children![Portal::new(
			content
		)]));
		selects(&mut world, content).xpect_true();
	}

	// the descendant combinator `main em` matches at any depth, unlike `>`.
	#[beet_core::test]
	fn descendant_combinator_cascade() {
		let mut world = CorePlugin::world();
		world.global_mut().insert((RuleSet::default().with_rule(
			Rule::new()
				.with_selector(Selector::descendant(
					Selector::tag("main"),
					Selector::tag("em"),
				))
				.with_value(Foo, 1u32),
		),));
		world.spawn(rsx! { <main><span><em/></span></main> });
		let (em, span) =
			(tag_entity(&mut world, "em"), tag_entity(&mut world, "span"));
		selects(&mut world, em).xpect_true();
		selects(&mut world, span).xpect_false();
	}

	/// The descendant combinator reaches through a `<details>`, the one element
	/// whose children the charcell disclosure re-homes: a generated form nests
	/// each collection row in a disclosure, so `form button` must match a row's
	/// `remove` exactly as it matches the collection's `add`.
	#[beet_core::test]
	fn descendant_combinator_crosses_a_disclosure() {
		let mut world = CorePlugin::world();
		world.global_mut().insert((RuleSet::default().with_rule(
			Rule::new()
				.with_selector(Selector::descendant(
					Selector::tag("form"),
					Selector::tag("button"),
				))
				.with_value(Foo, 1u32),
		),));
		world.spawn(rsx! {
			<form>
				<details open><summary>"row"</summary><button>"remove"</button></details>
				<em>"add"</em>
			</form>
		});
		let (button, em) = (
			tag_entity(&mut world, "button"),
			tag_entity(&mut world, "em"),
		);
		selects(&mut world, button).xpect_true();
		selects(&mut world, em).xpect_false();
	}

	/// A subtree's rule set lays over the global one: its rules and defaults
	/// apply under it alone, a tie going to the nearer layer, while the
	/// global one's still reach it, and a sibling sees only the global one.
	#[beet_core::test]
	fn layers_scope_by_ancestry() {
		let mut world = CorePlugin::world();
		world.global_mut().insert((RuleSet::default()
			.with_value(Bar, 1u32)
			.unwrap()
			.with_rule(Rule::tag("em").with_value(Foo, 1u32)),));
		let scoped = world
			.spawn((
				RuleSet::default()
					.with_value(Bar, 2u32)
					.unwrap()
					.with_rule(Rule::tag("em").with_value(Foo, 2u32)),
				rsx! { <div><em/></div> },
			))
			.id();
		world.flush();
		let inner = world.entity(scoped).get::<Children>().unwrap()[0];
		let outer = world.spawn(rsx! { <em/> }).id();
		let resolve = |world: &mut World, entity: Entity, token: Token| {
			world.with_state::<RuleSetQuery, _>(|query| {
				query
					.resolve_untyped(entity, &token, &mut default())
					.unwrap()
			})
		};
		resolve(&mut world, inner, Foo.into()).xpect_eq(2u32.into());
		resolve(&mut world, inner, Bar.into()).xpect_eq(2u32.into());
		resolve(&mut world, outer, Foo.into()).xpect_eq(1u32.into());
		resolve(&mut world, outer, Bar.into()).xpect_eq(1u32.into());
	}

	/// A `<Rule>` or inline class declared in a scoped subtree lands in that
	/// subtree's rule set, never the global one.
	#[beet_core::test]
	fn inline_rules_land_in_the_nearest_layer() {
		let mut world = CorePlugin::world();
		world.global_mut().insert(RuleSet::default());
		let scoped = world.spawn(RuleSet::default()).id();
		world.spawn((ChildOf(scoped), Element::new("div"), inline_class![(
			Foo, 3u32
		)]));
		world.flush();
		world
			.get::<RuleSet>(scoped)
			.unwrap()
			.rules()
			.count()
			.xpect_eq(1);
		world
			.global()
			.get::<RuleSet>()
			.unwrap()
			.rules()
			.count()
			.xpect_eq(0);
	}
}
