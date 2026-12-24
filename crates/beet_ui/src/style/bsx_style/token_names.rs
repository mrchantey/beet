//! [`TokenNames`], every token by the name markup writes it with: a property
//! a declaration keys (`display`, `activate`) and a token a `$token:Name`
//! binds (`PrimaryInput`).
//!
//! The typed Rust API names a declaration by its token type
//! (`style::properties::DisplayProp`) and its value by the Rust enum form
//! (`Display::Flex`). Markup has no types: a `<Rule>` attribute and a
//! `bx:token:<name>` key each declaration by a kebab-case name (`display`,
//! `column-gap`) and parse the value through the BSX value grammar. A
//! [`TokenResolver`] bridges the two, parsing a [`DataLiteral`] into the same
//! [`TokenValue`] the typed `with_value` produces. A `$token:Name` binding
//! names a token by [`DesignTokens`](crate::style::material::DesignTokens),
//! which reads the names installed here first.
use crate::prelude::*;
use crate::style::properties::*;
use crate::style::*;
// disambiguate the property tokens from bevy's same-named `FontSize` /
// `BackgroundColor`, which `beet_core::prelude` re-exports under `bevy_default`;
// an explicit import shadows both globs (the compiler's suggested fix).
use crate::style::material::DesignTokens;
use crate::style::properties::BackgroundColor;
use crate::style::properties::FontSize;
use crate::style::properties::ShapeProps;
use beet_core::prelude::*;
use beet_scene::prelude::*;
use bevy::platform::sync::LazyLock;
use bevy::platform::sync::PoisonError;
use bevy::platform::sync::RwLock;
use bevy::reflect::FromReflect;
use bevy::reflect::GetTypeRegistration;
use bevy::reflect::TypeRegistry;
use bevy::reflect::Typed;

/// Every property markup declares and every token it binds, by the name it
/// is written with, installed by the plugin owning each, `app.install(..)`
/// of a [`TokenNames`] listing them:
///
/// ```
/// # use beet_ui::prelude::*;
/// # use beet_ui::style::*;
/// # use beet_core::prelude::*;
/// App::new().install(TokenNames::default().with_property(
/// 	"display",
/// 	TokenResolver::of::<style::properties::DisplayProp>(),
/// ));
/// TokenNames::property("display").unwrap();
/// ```
///
/// The table is per process, as [`LiteralParser`]'s is: how a token is
/// spelled is a property of the token, so every world reads one table and a
/// markup seam needs no world to parse a declaration. A name another token
/// already holds is refused at install, never shadowed; installing a name
/// again for the same token is no change, so each world a plugin builds
/// installs alike.
#[derive(Debug, Default, Clone)]
pub struct TokenNames {
	properties: Vec<(SmolStr, TokenResolver)>,
	tokens: Vec<(SmolStr, Token)>,
}

static PROPERTIES: LazyLock<RwLock<HashMap<SmolStr, TokenResolver>>> =
	LazyLock::new(default);
static TOKENS: LazyLock<RwLock<HashMap<SmolStr, Token>>> =
	LazyLock::new(default);

impl TokenNames {
	/// Declares `resolver`'s property by `name`, ie `display`.
	pub fn with_property(
		mut self,
		name: impl Into<SmolStr>,
		resolver: TokenResolver,
	) -> Self {
		self.properties.push((name.into(), resolver));
		self
	}

	/// Binds `token` by `name`, ie `PrimaryInput`, the target of a
	/// `$token:PrimaryInput`.
	pub fn with_token(
		mut self,
		name: impl Into<SmolStr>,
		token: impl Into<Token>,
	) -> Self {
		self.tokens.push((name.into(), token.into()));
		self
	}

	/// The property `name` declares, `None` where none is installed.
	pub fn property(name: &str) -> Option<TokenResolver> {
		PROPERTIES
			.read()
			.unwrap_or_else(PoisonError::into_inner)
			.get(name)
			.cloned()
	}

	/// The token `name` binds, `None` where none is installed.
	pub fn token(name: &str) -> Option<Token> {
		TOKENS
			.read()
			.unwrap_or_else(PoisonError::into_inner)
			.get(name)
			.cloned()
	}

	/// The style properties, every `css_property!` by its css name.
	pub fn style() -> Self {
		[
			("color", TokenResolver::of::<ForegroundColor>()),
			("background-color", TokenResolver::of::<BackgroundColor>()),
			("accent-color", TokenResolver::of::<AccentColorProp>()),
			("display", TokenResolver::of::<DisplayProp>()),
			("flex-direction", TokenResolver::of::<FlexDirectionProp>()),
			("flex-wrap", TokenResolver::of::<FlexWrapProp>()),
			("flex-grow", TokenResolver::of::<FlexGrowProp>()),
			("flex-shrink", TokenResolver::of::<FlexShrinkProp>()),
			("flex-basis", TokenResolver::of::<FlexBasisProp>()),
			("order", TokenResolver::of::<FlexOrderProp>()),
			("align-items", TokenResolver::of::<AlignItemsProp>()),
			("align-content", TokenResolver::of::<AlignContentProp>()),
			("align-self", TokenResolver::of::<AlignSelfProp>()),
			("justify-content", TokenResolver::of::<JustifyContentProp>()),
			("gap", TokenResolver::of::<GapProp>()),
			("column-gap", TokenResolver::of::<ColumnGapProp>()),
			("row-gap", TokenResolver::of::<RowGapProp>()),
			(
				"grid-template-columns",
				TokenResolver::of::<GridTemplateColumnsProp>(),
			),
			("grid-auto-rows", TokenResolver::of::<GridAutoRowsProp>()),
			("width", TokenResolver::of::<Width>()),
			("min-width", TokenResolver::of::<MinWidth>()),
			("max-width", TokenResolver::of::<MaxWidth>()),
			("height", TokenResolver::of::<Height>()),
			("min-height", TokenResolver::of::<MinHeight>()),
			("max-height", TokenResolver::of::<MaxHeight>()),
			("padding", TokenResolver::of::<Padding>()),
			("margin", TokenResolver::of::<MarginProp>()),
			("border-radius", TokenResolver::of::<ShapeProps>()),
			("box-shadow", TokenResolver::of::<ElevationProp>()),
			("border-color", TokenResolver::of::<BorderColorProp>()),
			("border-width", TokenResolver::of::<BorderWidth>()),
			("outline-width", TokenResolver::of::<OutlineWidth>()),
			("outline-color", TokenResolver::of::<OutlineColorProp>()),
			("outline-offset", TokenResolver::of::<OutlineOffset>()),
			("border-top-width", TokenResolver::of::<BorderTopWidth>()),
			(
				"border-right-width",
				TokenResolver::of::<BorderRightWidth>(),
			),
			(
				"border-bottom-width",
				TokenResolver::of::<BorderBottomWidth>(),
			),
			("border-left-width", TokenResolver::of::<BorderLeftWidth>()),
			("opacity", TokenResolver::of::<OpacityProp>()),
			("overflow-x", TokenResolver::of::<OverflowXProp>()),
			("overflow-y", TokenResolver::of::<OverflowYProp>()),
			("aspect-ratio", TokenResolver::of::<AspectRatioProp>()),
			(
				"scroll-target-group",
				TokenResolver::of::<ScrollTargetGroupProp>(),
			),
			("position", TokenResolver::of::<PositionProp>()),
			("top", TokenResolver::of::<InsetTop>()),
			("right", TokenResolver::of::<InsetRight>()),
			("bottom", TokenResolver::of::<InsetBottom>()),
			("left", TokenResolver::of::<InsetLeft>()),
			("z-index", TokenResolver::of::<ZIndexProp>()),
			(
				"position-try-fallbacks",
				TokenResolver::of::<PositionTryProp>(),
			),
			("cursor", TokenResolver::of::<CursorProp>()),
			("transform", TokenResolver::of::<TransformProp>()),
			("font-family", TokenResolver::of::<FontFamilyProp>()),
			("font-size", TokenResolver::of::<FontSize>()),
			("font-weight", TokenResolver::of::<FontWeightProp>()),
			("line-height", TokenResolver::of::<LineHeight>()),
			("letter-spacing", TokenResolver::of::<Tracking>()),
			("text-align", TokenResolver::of::<TextAlignProp>()),
			("white-space", TokenResolver::of::<WhiteSpaceProp>()),
			("word-break", TokenResolver::of::<WordBreakProp>()),
			("overflow-wrap", TokenResolver::of::<OverflowWrapProp>()),
			("list-style-type", TokenResolver::of::<ListStyleProp>()),
			("diagram-render", TokenResolver::of::<DiagramRenderProp>()),
			("diagram-surface", TokenResolver::of::<DiagramSurfaceProp>()),
			(
				"diagram-node-fill",
				TokenResolver::of::<DiagramNodeFillProp>(),
			),
			(
				"diagram-node-text",
				TokenResolver::of::<DiagramNodeTextProp>(),
			),
			("diagram-outline", TokenResolver::of::<DiagramOutlineProp>()),
			("diagram-line", TokenResolver::of::<DiagramLineProp>()),
			("diagram-text", TokenResolver::of::<DiagramTextProp>()),
			(
				"diagram-secondary-fill",
				TokenResolver::of::<DiagramSecondaryFillProp>(),
			),
			(
				"diagram-tertiary-fill",
				TokenResolver::of::<DiagramTertiaryFillProp>(),
			),
			(
				"diagram-tertiary-text",
				TokenResolver::of::<DiagramTertiaryTextProp>(),
			),
			(
				"diagram-cluster-fill",
				TokenResolver::of::<DiagramClusterFillProp>(),
			),
			(
				"diagram-cluster-outline",
				TokenResolver::of::<DiagramClusterOutlineProp>(),
			),
			("diagram-font", TokenResolver::of::<DiagramFontProp>()),
			("fill", TokenResolver::paint::<FillProp>()),
			("fill-opacity", TokenResolver::of::<FillOpacityProp>()),
			("fill-rule", TokenResolver::of::<FillRuleProp>()),
			("stroke", TokenResolver::paint::<StrokeProp>()),
			("stroke-width", TokenResolver::of::<StrokeWidthProp>()),
			("stroke-linecap", TokenResolver::of::<StrokeCapProp>()),
			("stroke-linejoin", TokenResolver::of::<StrokeJoinProp>()),
			("stroke-dasharray", TokenResolver::of::<StrokeDashProp>()),
			(
				"stroke-dashoffset",
				TokenResolver::of::<StrokeDashOffsetProp>(),
			),
			("stroke-opacity", TokenResolver::of::<StrokeOpacityProp>()),
			("text-anchor", TokenResolver::of::<TextAnchorProp>()),
			("justify-self", TokenResolver::of::<JustifySelfProp>()),
		]
		.into_iter()
		.fold(Self::default(), |names, (name, resolver)| {
			names.with_property(name, resolver)
		})
	}

	/// Install every name, refusing one another token holds.
	fn insert(self, registry: &mut TypeRegistry) -> Result {
		let mut properties =
			PROPERTIES.write().unwrap_or_else(PoisonError::into_inner);
		for (name, resolver) in self.properties {
			match properties.get(&name) {
				Some(held) if held.token.key() != resolver.token.key() => {
					bevybail!(
						"the property name `{name}` is `{}`'s, and `{}` claims it",
						held.token,
						resolver.token
					)
				}
				_ => {
					(resolver.register)(registry);
					properties.insert(name, resolver);
				}
			}
		}
		let mut tokens = TOKENS.write().unwrap_or_else(PoisonError::into_inner);
		for (name, token) in self.tokens {
			match tokens.get(&name) {
				Some(held) if held.key() != token.key() => {
					bevybail!(
						"the token name `{name}` is `{held}`'s, and `{token}` claims it"
					)
				}
				_ => {
					tokens.insert(name, token);
				}
			}
		}
		Ok(())
	}
}

impl Installer for TokenNames {
	fn install(self, app: &mut App) {
		let world = app.world_mut();
		let result = {
			let registry = world.resource::<AppTypeRegistry>().clone();
			let mut registry = registry.write();
			self.insert(&mut registry)
		};
		if let Err(err) = result {
			world.handle_command_error::<()>(err);
		}
	}
}

/// Resolves a `<Rule>` declaration value (a parsed [`DataLiteral`] in BSX
/// enum-form, eg `Flex` or `Rem(1.0)`) into a [`TokenValue`] for a known
/// property token. The token and parser are paired so the value coerces against
/// the token's value type identically to the typed `Rule::with_value` API.
#[derive(Debug, Clone)]
pub struct TokenResolver {
	/// The property token this name addresses, eg [`DisplayProp`].
	pub token: Token,
	/// Parse a literal value into the token's typed [`TokenValue`].
	parse: fn(&DataLiteral) -> Result<TokenValue>,
	/// The schema a design token bound to the property holds: the
	/// property's own, or for a [`Paint`] a color's.
	binds: ValueSchema,
	/// The property's value of a bound design token.
	bind: fn(Token) -> Result<TokenValue>,
	/// Registers the property's value type, so a `<Token type=..>`
	/// names it.
	register: fn(&mut TypeRegistry),
}

impl TokenResolver {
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
}

impl TokenResolver {
	/// The resolver of the property token `T`, whose value parses against
	/// `T::Value`'s reflected type (no type registry needed, the value types
	/// are self-describing through [`Typed`]).
	pub fn of<T>() -> Self
	where
		T: 'static + TypedToken + Into<Token> + Default,
		T::Value: FromReflect + Typed + Serialize + GetTypeRegistration,
	{
		Self {
			token: T::default().into(),
			parse: parse_value::<T::Value>,
			binds: ValueSchema::type_ref::<T::Value>(),
			bind: |token| TokenValue::Token(token).xok(),
			register: |registry| registry.register::<T::Value>(),
		}
	}

	/// The resolver of the [`Paint`] property `T`, a token bound as the
	/// paint of it.
	pub fn paint<T>() -> Self
	where
		T: 'static + TypedToken<Value = Paint> + Into<Token> + Default,
	{
		Self {
			binds: ValueSchema::type_ref::<Color>(),
			bind: |token| TokenValue::value(Paint::Token(token)),
			..Self::of::<T>()
		}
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
