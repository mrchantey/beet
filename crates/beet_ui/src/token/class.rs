use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;
#[cfg(feature = "serde")]
use bevy::reflect::Typed;

/// A class name assigned to an element entity.
///
/// In addition to the `class` attribute, classes may be stored directly on an
/// element via the [`Classes`] component, allowing for efficient and ergonomic
/// runtime class addition and removal.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ClassName {
	/// An arbitrary string for a class name.
	String(SmolStr),
	/// A one-off rule's class, a hash of what the rule declares, so equal
	/// declarations share one class and the name is stable across builds.
	Inline(u64),
}

impl ClassName {
	/// A `const`-constructible class name from a static string, for declaring
	/// the shared class-name vocabulary as constants.
	pub const fn new_static(name: &'static str) -> Self {
		Self::String(SmolStr::new_static(name))
	}

	pub fn string(name: impl Into<SmolStr>) -> Self {
		Self::String(name.into())
	}

	/// An inline class keyed on a one-off rule's declaration `source`, so a
	/// server and a wasm built from different sources mint the same name: a
	/// one-off rule is a pure function of what it declares
	/// ([`digest_ext::stable_u64`]).
	pub fn from_inline_source(source: &str) -> Self {
		Self::Inline(digest_ext::stable_u64(source.as_bytes()))
	}

	/// The string used when matching against [`Selector::Class`],
	/// the class name does not have a `.` prefix.
	pub fn as_selector(&self) -> SmolStr {
		match self {
			Self::String(s) => s.clone(),
			Self::Inline(hash) => format!("inline-{hash:016x}").into(),
		}
	}
}

impl core::fmt::Display for ClassName {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		self.as_selector().fmt(f)
	}
}

/// Anything that converts into a [`SmolStr`] (`&str`, `String`, `SmolStr`, …)
/// is a class name. [`ClassName`] itself converts via the reflexive blanket, so
/// both flow through `impl Into<ClassName>` APIs like [`Classes::new`].
impl<S: Into<SmolStr>> From<S> for ClassName {
	fn from(value: S) -> Self { Self::String(value.into()) }
}

/// Classes assigned to an element entity, checked alongside the `class`
/// attribute by [`ElementView::contains_class`].
#[derive(Default, Clone, Component, Deref, DerefMut)]
pub struct Classes(HashSet<ClassName>);

impl Classes {
	pub fn new(classes: impl IntoIterator<Item: Into<ClassName>>) -> Self {
		Self(classes.into_iter().map(Into::into).collect())
	}

	pub fn insert_class(&mut self, class: ClassName) -> &mut Self {
		self.0.insert(class);
		self
	}

	/// `true` if any contained class matches the given selector string.
	pub fn contains_selector(&self, class: &str) -> bool {
		self.0.iter().any(|c| c.as_selector() == class)
	}

	/// `true` if this set contains the given [`ClassName`]. Prefer this over
	/// [`Self::contains_selector`] when asserting against the shared class-name
	/// constants, keeping widget output and style rules in lockstep.
	pub fn contains_name(&self, class: &ClassName) -> bool {
		self.0.contains(class)
	}
}

impl FromIterator<ClassName> for Classes {
	fn from_iter<I: IntoIterator<Item = ClassName>>(iter: I) -> Self {
		Self(iter.into_iter().collect())
	}
}

/// Converts a `(Token, Value)` pair into a declaration for use with
/// [`ClassName::inline_class`].
pub trait IntoDeclaration {
	fn into_declaration(self) -> (TokenKey, TokenValue);
}

#[cfg(feature = "serde")]
impl<T, V> IntoDeclaration for (T, V)
where
	T: TypedToken + Into<Token>,
	T::Value: Typed + Serialize,
	V: Into<T::Value>,
{
	fn into_declaration(self) -> (TokenKey, TokenValue) {
		let (key, value) = self;
		let token: Token = key.into();
		let value = TypedValue::new(value.into())
			.expect("inline_class: failed to serialize value");
		(token.key().clone(), TokenValue::Value(value))
	}
}

/// A pre-built [`inline_class!`] declaration, the escape hatch for a declaration
/// that isn't a plain `(prop, value)` pair (see [`token`]). A distinct type
/// rather than a `(prop, _)` tuple so it can't collide with the value impl above.
pub struct Declaration(TokenKey, TokenValue);

impl IntoDeclaration for Declaration {
	fn into_declaration(self) -> (TokenKey, TokenValue) { (self.0, self.1) }
}

impl Declaration {
	/// A token-referencing [`inline_class!`] declaration: point `prop` at a design
	/// token (a palette role, shape, or typography ramp) rather than a literal, eg
	/// `Declaration::token(BackgroundColor, colors::InverseSurface)`. The inline analogue of
	/// [`Rule::with_token`](crate::prelude::Rule::with_token).
	pub fn token<T>(prop: T, value: impl Into<Token>) -> Declaration
	where
		T: TypedToken + Into<Token>,
	{
		let key = Into::<Token>::into(prop).key().clone();
		Declaration(key, TokenValue::token(value))
	}
}
impl ClassName {
	/// Register a one-off rule declaring `declarations`, returning an
	/// [`OnSpawn`] effect that adds its class to the entity and registers the
	/// rule (only once) in the global [`RuleSet`]. The class is keyed on the
	/// declarations as an [`InlineRule`]'s is, so equal declarations share one.
	///
	/// [`OnSpawn`] is a [`BundleEffect`], so it works as a block attribute in both
	/// the bundle `rsx!` and the scene `rsx!` lowerings (scenes lift it via
	/// [`IntoScene`](crate::prelude::IntoScene)). This pattern is somewhat analogous
	/// to Component Scoped Styles as seen in frameworks like Astro.
	pub fn inline_class(
		declarations: impl IntoIterator<Item = (TokenKey, TokenValue)>,
	) -> OnSpawn {
		let inline = InlineRule::new(RuleOrigin::Author, declarations);
		let class = inline.class();
		let rule = inline.rule();
		OnSpawn::new(move |entity| {
			register_inline_rule(entity, class, rule.clone())
		})
	}
}
/// Register a one-off `rule` keyed on `class` into the element's nearest
/// [`RuleSet`] (only once) and add `class` to the element's [`Classes`].
///
/// The shared runtime of the `inline_class!` macro, [`InlineRule`] and the
/// `bx:style` markup directive, each minting `class` from its declarations.
/// The caller seeds `rule` with `Selector::Class(class.as_selector())`.
pub(crate) fn register_inline_rule(
	entity: &mut EntityWorldMut,
	class: ClassName,
	rule: Rule,
) -> Result {
	let id = entity.id();
	entity.world_scope(move |world| {
		let mut rule_set =
			match AncestorQuery::world_entity::<RuleSet>(world, id) {
				Some(scope) => world
					.get_mut::<RuleSet>(scope)
					.expect("the scope carries the rule set it was found by"),
				None => world.global_mut().get_or_init::<RuleSet>(),
			};
		// read before writing: a mutable touch marks the set changed, and a
		// baked stylesheet re-bakes on that change
		if !rule_set.has_inline(rule.selector()) {
			rule_set.try_insert_inline(rule);
		}
	});
	if let Some(mut classes) = entity.get_mut::<Classes>() {
		classes.insert_class(class);
	} else {
		entity.insert(Classes::from_iter([class]));
	}
	Ok(())
}

/// A one-off [`Rule`] for its element: the typed twin of `InlineStyle`, what
/// a reader declares a look it computed with, ie a Word run's direct
/// formatting.
///
/// Its class is a hash of what it declares ([`class`](Self::class)), so equal
/// looks share one class and one rule and unequal ones never meet. Inserting
/// it registers the rule in the [`RuleSet`] and adds the class to the
/// element's [`Classes`], as [`register_inline_rule`] does. Plain data, so a
/// scene body carries the look and a load registers it again.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(
	feature = "serde",
	derive(Serialize, Deserialize),
	reflect(Serialize, Deserialize)
)]
#[component(on_insert = InlineRule::on_insert())]
pub struct InlineRule {
	/// Where the rule ranks in the cascade.
	origin: RuleOrigin,
	/// What the rule declares.
	declarations: Vec<(TokenKey, TokenValue)>,
}

impl InlineRule {
	/// A one-off rule declaring `declarations` in `origin`.
	pub fn new(
		origin: RuleOrigin,
		declarations: impl IntoIterator<Item = (TokenKey, TokenValue)>,
	) -> Self {
		Self {
			origin,
			declarations: declarations.into_iter().collect(),
		}
	}

	/// The class the rule keys on, a hash of its origin and its declarations
	/// in any order.
	pub fn class(&self) -> ClassName {
		let mut declarations = self
			.declarations
			.iter()
			.map(|(token, value)| format!("{token}={value:?}"))
			.collect::<Vec<_>>();
		declarations.sort();
		ClassName::from_inline_source(&format!(
			"rule:{:?};{}",
			self.origin,
			declarations.join(";")
		))
	}

	/// The [`Rule`] this declares, selecting its [`class`](Self::class).
	pub fn rule(&self) -> Rule {
		Rule::new()
			.with_selector(Selector::Class(self.class().as_selector()))
			.with_origin(self.origin)
			.with_extend(self.declarations.iter().cloned())
	}

	fn on_insert() -> impl FnOnce(DeferredWorld, HookContext) {
		|mut world, cx| {
			let Some(inline) = world.get::<Self>(cx.entity).cloned() else {
				return;
			};
			let rule = inline.rule();
			// the rule lands synchronously where it can, as an `InlineStyle`'s
			// does: a stylesheet baked later in the same build reads the rule
			// set before any command flush
			if let Some(mut rules) = RuleSet::scope_mut(&mut world, cx.entity)
				&& !rules.has_inline(rule.selector())
			{
				rules.try_insert_inline(rule.clone());
			}
			world.commands().entity(cx.entity).queue(
				move |mut entity: EntityWorldMut| {
					register_inline_rule(&mut entity, inline.class(), rule)
				},
			);
		}
	}
}

/// Declare a [`RuleSet`] rule inline on an element.
///
/// ```ignore
/// rsx!{<div {inline_class![
/// 	(ForegroundColor, Color::BLUE),
/// 	(BackgroundColor, Color::RED),
/// ]} />}
/// ```
#[macro_export]
macro_rules! inline_class {
	[$($decl:expr),* $(,)?] => {
		$crate::prelude::ClassName::inline_class([
			$($crate::prelude::IntoDeclaration::into_declaration($decl)),*
		])
	};
}
