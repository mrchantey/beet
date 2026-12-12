//! Markup-friendly names for the style property tokens and the Material design tokens.
//!
//! The typed Rust API names a declaration by its token type
//! (`style::properties::DisplayProp`) and its value by the Rust enum form
//! (`Display::Flex`). Markup has no types: a `<Rule>` keys each declaration by a
//! kebab-case property name (`display`, `column-gap`) and parses the value
//! through the BSX value grammar. [`PropResolver::name_map`] bridges the two,
//! a kebab property name to a [`PropResolver`] that parses a [`DataLiteral`]
//! into the same [`TokenValue`] the typed `with_value` produces. A `$token:Name` binding names a design token by
//! [`DesignTokens`](crate::style::material::DesignTokens).
use crate::prelude::*;
use crate::style::properties::*;
use crate::style::*;
// disambiguate the property tokens from bevy's same-named `FontSize` /
// `BackgroundColor`, which `beet_core::prelude` re-exports under `bevy_default`;
// an explicit import shadows both globs (the compiler's suggested fix).
use crate::style::properties::BackgroundColor;
use crate::style::properties::FontSize;
use crate::style::properties::ShapeProps;
use beet_core::prelude::*;
use beet_scene::prelude::*;
use crate::style::material::DesignTokens;
use bevy::reflect::FromReflect;
use bevy::reflect::GetTypeRegistration;
use bevy::reflect::TypeRegistry;
use bevy::reflect::Typed;

/// Resolves a `<Rule>` declaration value (a parsed [`DataLiteral`] in BSX
/// enum-form, eg `Flex` or `Rem(1.0)`) into a [`TokenValue`] for a known
/// property token. The token and parser are paired so the value coerces against
/// the token's value type identically to the typed `Rule::with_value` API.
#[derive(Clone)]
pub struct PropResolver {
	/// The property token this name addresses, eg [`DisplayProp`].
	pub token: Token,
	/// Parse a literal value into the token's typed [`TokenValue`].
	parse: fn(&DataLiteral) -> Result<TokenValue>,
	/// The schema a design token bound to the property holds: the
	/// property's own, or for a [`Paint`] a color's.
	binds: ValueSchema,
	/// The property's value of a bound design token.
	bind: fn(Token) -> Result<TokenValue>,
	/// Registers the property's value type, so a `<StyleToken type=..>`
	/// names it.
	register: fn(&mut TypeRegistry),
}

impl PropResolver {
	/// Parse `literal` into this property's [`TokenValue`].
	pub fn parse(&self, literal: &DataLiteral) -> Result<TokenValue> {
		(self.parse)(literal)
	}

	/// The schema a design token bound to this property holds.
	pub fn binds(&self) -> &ValueSchema { &self.binds }

	/// This property bound to the design token `name` binds
	/// ([`DesignTokens::bind`]): the token itself, or for a [`Paint`] the
	/// paint of it, since a paint holds any color token as one of its
	/// values.
	///
	/// # Errors
	/// Errors where `name` binds no token, or one Rust names holding another
	/// schema than [`Self::binds`].
	pub fn bind(&self, name: &str) -> Result<TokenValue> {
		DesignTokens::bind(name, &self.binds).and_then(self.bind)
	}

	/// Registers the value type of every property [`Self::name_map`] names,
	/// so `type=Length` names a reflected type.
	pub fn register_types(registry: &mut TypeRegistry) {
		for resolver in Self::name_map().values() {
			(resolver.register)(registry);
		}
	}
}

/// A [`PropResolver`] for property token `T`, whose value parses against
/// `T::Value`'s reflected type (no type registry needed, the value types are
/// self-describing through [`Typed`]).
fn prop<T>() -> PropResolver
where
	T: 'static + TypedToken + Into<Token> + Default,
	T::Value: FromReflect + Typed + Serialize + GetTypeRegistration,
{
	PropResolver {
		token: T::default().into(),
		parse: parse_value::<T::Value>,
		binds: ValueSchema::type_ref::<T::Value>(),
		bind: |token| TokenValue::Token(token).xok(),
		register: |registry| registry.register::<T::Value>(),
	}
}

/// A [`PropResolver`] for the [`Paint`] property `T`, a token bound as the
/// paint of it.
fn paint_prop<T>() -> PropResolver
where
	T: 'static + TypedToken<Value = Paint> + Into<Token> + Default,
{
	PropResolver {
		binds: ValueSchema::type_ref::<Color>(),
		bind: |token| TokenValue::value(Paint::Token(token)),
		..prop::<T>()
	}
}

/// Parse a literal into `V` the same way the typed API serializes it: resolve
/// the literal against `V`'s reflected type, then `V::from_reflect` and
/// [`TokenValue::value`] (ie `Value::from_serde(V)`), so a markup `Rem(1.0)`
/// round-trips identically to `with_value(.., Length::Rem(1.0))`.
///
/// A struct value (eg `Spacing`) gives every field, the markup twin of the typed
/// `Spacing { bottom: .., ..Spacing::DEFAULT }`, since `from_reflect` rejects a
/// struct literal missing any field.
fn parse_value<V>(literal: &DataLiteral) -> Result<TokenValue>
where
	V: FromReflect + Typed + Serialize,
{
	// the value types are self-describing, so nested-type lookups never hit the
	// (empty) registry; `$entity:name` entity refs are meaningless in a rule value.
	let registry = TypeRegistry::empty();
	let reflected = LiteralReflect::resolve(
		literal,
		Some(V::type_info()),
		&registry,
		&mut |_| Entity::PLACEHOLDER,
	)?;
	let value = V::from_reflect(reflected.as_ref()).ok_or_else(|| {
		bevyhow!("value `{literal:?}` is not a valid `{}`", V::type_path())
	})?;
	TokenValue::value(value)
}

impl PropResolver {
	/// Maps a kebab-case CSS property name to the [`PropResolver`] for its
	/// style property token. The keys mirror the
	/// property strings the `css_property!` declarations emit, so a `<Rule>`
	/// attribute reads like the CSS it produces.
	pub fn name_map() -> HashMap<SmolStr, PropResolver> {
		[
			("color", prop::<ForegroundColor>()),
			("background-color", prop::<BackgroundColor>()),
			("accent-color", prop::<AccentColorProp>()),
			("display", prop::<DisplayProp>()),
			("flex-direction", prop::<FlexDirectionProp>()),
			("flex-wrap", prop::<FlexWrapProp>()),
			("flex-grow", prop::<FlexGrowProp>()),
			("flex-shrink", prop::<FlexShrinkProp>()),
			("flex-basis", prop::<FlexBasisProp>()),
			("order", prop::<FlexOrderProp>()),
			("align-items", prop::<AlignItemsProp>()),
			("align-content", prop::<AlignContentProp>()),
			("align-self", prop::<AlignSelfProp>()),
			("justify-content", prop::<JustifyContentProp>()),
			("gap", prop::<GapProp>()),
			("column-gap", prop::<ColumnGapProp>()),
			("row-gap", prop::<RowGapProp>()),
			("grid-template-columns", prop::<GridTemplateColumnsProp>()),
			("grid-auto-rows", prop::<GridAutoRowsProp>()),
			("width", prop::<Width>()),
			("min-width", prop::<MinWidth>()),
			("max-width", prop::<MaxWidth>()),
			("height", prop::<Height>()),
			("min-height", prop::<MinHeight>()),
			("max-height", prop::<MaxHeight>()),
			("padding", prop::<Padding>()),
			("margin", prop::<MarginProp>()),
			("border-radius", prop::<ShapeProps>()),
			("box-shadow", prop::<ElevationProp>()),
			("border-color", prop::<BorderColorProp>()),
			("border-top-width", prop::<BorderTopWidth>()),
			("border-right-width", prop::<BorderRightWidth>()),
			("border-bottom-width", prop::<BorderBottomWidth>()),
			("border-left-width", prop::<BorderLeftWidth>()),
			("opacity", prop::<OpacityProp>()),
			("overflow-x", prop::<OverflowXProp>()),
			("overflow-y", prop::<OverflowYProp>()),
			("position", prop::<PositionProp>()),
			("top", prop::<InsetTop>()),
			("right", prop::<InsetRight>()),
			("bottom", prop::<InsetBottom>()),
			("left", prop::<InsetLeft>()),
			("z-index", prop::<ZIndexProp>()),
			("position-try-fallbacks", prop::<PositionTryProp>()),
			("cursor", prop::<CursorProp>()),
			("transform", prop::<TransformProp>()),
			("font-family", prop::<FontFamilyProp>()),
			("font-size", prop::<FontSize>()),
			("font-weight", prop::<FontWeightProp>()),
			("line-height", prop::<LineHeight>()),
			("letter-spacing", prop::<Tracking>()),
			("text-align", prop::<TextAlignProp>()),
			("white-space", prop::<WhiteSpaceProp>()),
			("word-break", prop::<WordBreakProp>()),
			("overflow-wrap", prop::<OverflowWrapProp>()),
			("list-style-type", prop::<ListStyleProp>()),
			("diagram-render", prop::<DiagramRenderProp>()),
			("diagram-surface", prop::<DiagramSurfaceProp>()),
			("diagram-node-fill", prop::<DiagramNodeFillProp>()),
			("diagram-node-text", prop::<DiagramNodeTextProp>()),
			("diagram-outline", prop::<DiagramOutlineProp>()),
			("diagram-line", prop::<DiagramLineProp>()),
			("diagram-text", prop::<DiagramTextProp>()),
			("diagram-secondary-fill", prop::<DiagramSecondaryFillProp>()),
			("diagram-tertiary-fill", prop::<DiagramTertiaryFillProp>()),
			("diagram-tertiary-text", prop::<DiagramTertiaryTextProp>()),
			("diagram-cluster-fill", prop::<DiagramClusterFillProp>()),
			(
				"diagram-cluster-outline",
				prop::<DiagramClusterOutlineProp>(),
			),
			("diagram-font", prop::<DiagramFontProp>()),
			("fill", paint_prop::<FillProp>()),
			("fill-opacity", prop::<FillOpacityProp>()),
			("fill-rule", prop::<FillRuleProp>()),
			("stroke", paint_prop::<StrokeProp>()),
			("stroke-width", prop::<StrokeWidthProp>()),
			("stroke-linecap", prop::<StrokeCapProp>()),
			("stroke-linejoin", prop::<StrokeJoinProp>()),
			("stroke-dasharray", prop::<StrokeDashProp>()),
			("stroke-dashoffset", prop::<StrokeDashOffsetProp>()),
			("stroke-opacity", prop::<StrokeOpacityProp>()),
			("text-anchor", prop::<TextAnchorProp>()),
			("justify-self", prop::<JustifySelfProp>()),
		]
		.into_iter()
		.map(|(name, resolver)| (SmolStr::new_static(name), resolver))
		.collect()
	}
}
