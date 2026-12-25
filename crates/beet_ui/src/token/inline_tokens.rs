//! [`InlineTokens`], an element's own declarations of any token.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;
#[cfg(feature = "serde")]
use bevy::reflect::Typed;

/// An element's own declarations, as an html `style` attribute holds them:
/// the cascade reads them as its top ranked source, above every rule of every
/// origin, with no selector to match, so changing them re-resolves that
/// element and what inherits from it alone.
///
/// `bx:token:display=Flex` writes one, `{InlineTokens{display:Flex}}`, each
/// field a token by name, parsed as the document builds, a style property
/// or an input alike (`bx:token:activate=$token:PrimaryInput`), and a typed
/// component standing for some of them (a shape's `Fill`) writes its own
/// declarations here as it changes.
///
/// The web keeps css classes rather than `style` attributes: a page's sheet
/// mints one class per distinct set of declarations among the elements it renders
/// ([`Self::class`]), in the [`Direct`](RuleOrigin::Direct) origin, which
/// the html writer adds to each element carrying it, while the live DOM sets
/// the element's own CSSOM properties as they change.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, NeedsRuntime)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct InlineTokens {
	/// Each property the element declares and its value.
	pub declarations: Declarations,
}

/// A style shows with no runtime at all. An [`Activate`] is a click made by a
/// key, which a page makes itself ([`PreBoot`]), and any other [`Intent`] a full
/// runtime's.
impl NeedsRuntime for InlineTokens {
	fn need(&self) -> RuntimeNeed {
		let activate: Token = Activate.into();
		self.declarations
			.iter()
			.filter(|(_, value)| value.schema() == activate.schema())
			.map(|(key, _)| match key == activate.key() {
				true => RuntimeNeed::thin(BootPolicy::Immediate),
				false => RuntimeNeed::full(BootPolicy::Immediate),
			})
			.fold(RuntimeNeed::NEVER, RuntimeNeed::union)
	}
}

impl InlineTokens {
	/// These declarations with `value` declared for `token`.
	pub fn with(
		mut self,
		token: impl Into<Token>,
		value: impl Into<TokenValue>,
	) -> Result<Self> {
		self.insert(token, value)?;
		self.xok()
	}

	/// Declares `value` for `token`, replacing any value it held.
	///
	/// # Errors
	/// Errors where `value` is not of `token`'s type.
	pub fn insert(
		&mut self,
		token: impl Into<Token>,
		value: impl Into<TokenValue>,
	) -> Result<&mut Self> {
		let (token, value) = (token.into(), value.into());
		token.schema().assert_eq(value.schema())?;
		self.declarations.insert(token.key().clone(), value);
		self.xok()
	}

	/// Declares the typed `value` for `token`.
	#[cfg(feature = "serde")]
	pub fn insert_value<T>(
		&mut self,
		token: T,
		value: impl Into<T::Value>,
	) -> Result<&mut Self>
	where
		T: TypedToken + Into<Token>,
		T::Value: Typed + Serialize,
	{
		self.insert(token, TypedValue::new(value.into())?)
	}

	/// Stops declaring `token`, answering what it held.
	pub fn remove(&mut self, token: impl Into<Token>) -> Option<TokenValue> {
		self.declarations.remove(token.into().key())
	}

	/// The value declared for `token`, if any.
	pub fn get(&self, token: &Token) -> Option<&TokenValue> {
		self.declarations.get(token.key())
	}

	/// Whether nothing is declared.
	pub fn is_empty(&self) -> bool { self.declarations.is_empty() }

	/// The class the web keys these declarations on, a hash of them, so
	/// identical declarations share one.
	pub fn class(&self) -> ClassName {
		let declarations = self
			.declarations
			.iter()
			.map(|(token, value)| format!("{token}={value:?}"))
			.collect::<Vec<_>>()
			.join(";");
		ClassName::from_inline_source(&format!("style:{declarations}"))
	}

	/// The class each element carrying non empty declarations wears on
	/// the web, its [`Self::class`].
	pub fn classes(world: &mut World) -> HashMap<Entity, ClassName> {
		world
			.query::<(Entity, &Self)>()
			.iter(world)
			.filter(|(_, style)| !style.is_empty())
			.map(|(entity, style)| (entity, style.class()))
			.collect()
	}

	/// An element's `class` attribute as the web writes it: its own classes
	/// `class`, then the class its declarations are written under.
	pub fn class_attribute(
		class: Option<String>,
		inline: Option<&ClassName>,
	) -> Option<String> {
		match (class, inline) {
			(Some(class), Some(inline)) => {
				format!("{class} {}", inline.as_selector()).xsome()
			}
			(None, Some(inline)) => inline.as_selector().to_string().xsome(),
			(class, None) => class,
		}
	}

	/// The rule the web writes these declarations as, selecting
	/// [`Self::class`] in the [`Direct`](RuleOrigin::Direct) origin.
	pub fn rule(&self) -> Rule {
		Rule::new()
			.with_selector(Selector::Class(self.class().as_selector()))
			.with_origin(RuleOrigin::Direct)
			.with_extend(
				self.declarations
					.iter()
					.map(|(token, value)| (token.clone(), value.clone())),
			)
	}
}

/// Each property an [`InlineTokens`] declares and its value, in the order of
/// their keys, so equal declarations hash alike. Authored by name,
/// `{display:Flex, max-width:Rem(40.0)}`, and stored as the
/// values it parses to.
#[derive(Debug, Default, Clone, PartialEq, Deref, DerefMut, Reflect)]
#[reflect(opaque)]
#[reflect(Debug, Default, Clone, PartialEq)]
#[cfg_attr(
	feature = "serde",
	derive(Serialize, Deserialize),
	serde(transparent),
	reflect(Serialize, Deserialize)
)]
pub struct Declarations(pub BTreeMap<TokenKey, TokenValue>);

#[cfg(all(test, feature = "style"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// An element claiming an intent needs what answers its key, where one
	/// that is styled alone needs nothing.
	#[beet_core::test]
	fn an_intent_needs_a_full_runtime() {
		InlineTokens::default()
			.with(
				style::properties::BackgroundColor,
				style::material::colors::Primary,
			)
			.unwrap()
			.need()
			.xpect_eq(RuntimeNeed::NEVER);
		InlineTokens::default()
			.with(Activate, PrimaryInput)
			.unwrap()
			.need()
			.xpect_eq(RuntimeNeed::thin(BootPolicy::Immediate));
		InlineTokens::default()
			.with(FocusNext, PrimaryInput)
			.unwrap()
			.need()
			.xpect_eq(RuntimeNeed::full(BootPolicy::Immediate));
	}
}
