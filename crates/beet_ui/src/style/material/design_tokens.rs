//! [`DesignTokens`], the design tokens by the names markup binds them with,
//! `$token:Primary`, `$token:Primary24` and `$token:LogoBottom`.
use crate::prelude::*;
use crate::style::material::ThemeTones;
use crate::style::material::colors;
use crate::style::material::geometry;
use crate::style::material::typography;
use beet_core::prelude::*;
use bevy::platform::sync::LazyLock;

/// The design tokens by name, the target of a `$token:Name` binding in a
/// `<Rule>`, a `bx:token`, a [`Paint`](crate::style::Paint) or a
/// `<Token>` alias.
///
/// A name is a token Rust names where it is one: a Material color role
/// (`Primary`, `OnSurface`), a typography ref (`TypefaceMono`,
/// `FontSizeLabelMedium`, `WeightBold`) or a shape (`ShapeMedium`), matching
/// the token idents of [`colors`], [`typography`] and [`geometry`], or a
/// palette tone, its palette then its tone (`Primary24`, `NeutralLight8`,
/// [`ThemeTones::parse_token`](crate::style::material::ThemeTones::parse_token)).
/// Any other name is a [declared](Self::declared) token, one a document
/// declares in scope with a
/// [`DeclaredToken`](crate::prelude::DeclaredToken), ie
/// `<Token name="LogoBottom" value="$token:Primary24"/>`. A declaration
/// of a name Rust names is one more rule for its key.
pub struct DesignTokens;

impl DesignTokens {
	/// The lexicon a declared token's key is a def of, ie
	/// `org.beet.ui.declared#LogoBottom`.
	pub const DECLARED_LEXICON: &str = "org.beet.ui.declared";

	/// Every Material design token by name, built once.
	pub fn map() -> &'static HashMap<SmolStr, Token> {
		static MAP: LazyLock<HashMap<SmolStr, Token>> = LazyLock::new(build);
		&MAP
	}

	/// The Material token `name` binds, ie `Primary`, `None` for any other
	/// name.
	pub fn get(name: &str) -> Option<&'static Token> { Self::map().get(name) }

	/// The token Rust names, by its name, a Material token's (`Primary`) or
	/// a palette tone's (`Primary24`), or by its key (`org.beet.ui#primary`),
	/// `None` for `text` naming a [declared](Self::declared) token.
	///
	/// # Errors
	/// Errors for a palette's tone past 100, ie `Primary101`, and a key of
	/// no design token.
	pub fn named(text: &str) -> Option<Result<Token>> {
		match text.split_once('#') {
			None => match Self::get(text) {
				Some(token) => token.clone().xok().xsome(),
				#[cfg(feature = "scene")]
				None if let Some(token) =
					crate::style::TokenNames::token(text) =>
				{
					token.xok().xsome()
				}
				None => ThemeTones::parse_token(text),
			},
			Some((lexicon, _)) if lexicon == Self::DECLARED_LEXICON => None,
			Some(_) => Self::map()
				.values()
				.find(|token| token.key().as_str() == text)
				.cloned()
				.or_else(|| {
					ThemeTones::tokens()
						.iter()
						.find(|(_, _, token)| token.key().as_str() == text)
						.map(|(_, _, token)| token.clone())
				})
				.ok_or_else(|| bevyhow!("`{text}` keys no design token"))
				.xsome(),
		}
	}

	/// The token `text` binds where a value of `schema` is read, a name or a
	/// key: a token Rust names ([`Self::named`]), else the token a document
	/// declares by that name (`LogoBottom`) or key
	/// (`org.beet.ui.declared#LogoBottom`), of `schema`. Whether a declared
	/// token is declared, and of that schema, is known only in scope
	/// ([`DeclaredToken::check_bindings`]).
	///
	/// ```
	/// # use beet_ui::style::material::DesignTokens;
	/// # use beet_core::prelude::*;
	/// let color = ValueSchema::type_ref::<Color>();
	/// DesignTokens::bind("Primary", &color)
	/// 	.unwrap()
	/// 	.key()
	/// 	.to_string()
	/// 	.xpect_eq("org.beet.ui#primary");
	/// DesignTokens::bind("Primary24", &color)
	/// 	.unwrap()
	/// 	.key()
	/// 	.to_string()
	/// 	.xpect_eq("org.beet.ui#primary24");
	/// DesignTokens::bind("LogoBottom", &color)
	/// 	.unwrap()
	/// 	.key()
	/// 	.to_string()
	/// 	.xpect_eq("org.beet.ui.declared#LogoBottom");
	/// DesignTokens::bind("logo-bottom", &color).unwrap_err();
	/// DesignTokens::bind("Primary", &ValueSchema::type_ref::<f32>()).unwrap_err();
	/// ```
	///
	/// [`DeclaredToken::check_bindings`]: crate::prelude::DeclaredToken::check_bindings
	///
	/// # Errors
	/// Errors where `text` is neither, ie `logo-bottom`, names a tone past 100,
	/// or names a token Rust names holding another schema than `schema`.
	pub fn bind(text: &str, schema: &ValueSchema) -> Result<Token> {
		let Some(token) = Self::named(text) else {
			return Self::declared(Self::declared_name(text), schema.clone());
		};
		let token = token?;
		match token.schema() == schema {
			true => token.xok(),
			false => bevybail!(
				"`{text}` holds a {}, where a {schema} is read",
				token.schema()
			),
		}
	}

	/// The name of the declared token `text` binds by name or key, ie
	/// `LogoBottom` of `org.beet.ui.declared#LogoBottom`.
	fn declared_name(text: &str) -> &str {
		text.strip_prefix(Self::DECLARED_LEXICON)
			.and_then(|rest| rest.strip_prefix('#'))
			.unwrap_or(text)
	}

	/// The key of the token a document declares, by its name or key, see
	/// [`Self::declared`].
	///
	/// # Errors
	/// Errors where the name is no def name.
	pub fn declared_key(text: &str) -> Result<TokenKey> {
		let name = Self::declared_name(text);
		DefId::parse(&format!("{}#{name}", Self::DECLARED_LEXICON))
			.map_err(|_| {
				bevyhow!(
					"`{name}` is no token name: 1 to 63 letters and digits \
					 starting with a letter, ie `LogoBottom`"
				)
			})?
			.xmap(TokenKey::new)
			.xok()
	}

	/// The token a document declares as `name`, ie `LogoBottom`, holding a
	/// value of `schema`, keyed `org.beet.ui.declared#LogoBottom` and so its css
	/// variable `--org-beet-ui-declared-logo-bottom`, which the sheet names as
	/// it names every other.
	///
	/// # Errors
	/// Errors where `name` is no def name, 1 to 63 letters and digits
	/// starting with a letter.
	pub fn declared(name: &str, schema: ValueSchema) -> Result<Token> {
		Self::declared_key(name)?
			.xmap(|key| Token::new(key, schema))
			.xok()
	}

	/// Whether `key` is a [declared](Self::declared) token's.
	pub fn is_declared(key: &TokenKey) -> bool {
		key.as_str()
			.split_once('#')
			.is_some_and(|(lexicon, _)| lexicon == Self::DECLARED_LEXICON)
	}

	/// The name `token` is bound by, a Material token's, a tone's or a
	/// declared one's, `None` for a token with no name here.
	pub fn name_of(token: &Token) -> Option<SmolStr> {
		if Self::is_declared(token.key()) {
			return SmolStr::new(token.key().name()).xsome();
		}
		Self::map()
			.iter()
			.find(|(_, held)| held.key() == token.key())
			.map(|(name, _)| name.clone())
			.or_else(|| ThemeTones::name_of(token.key()).map(SmolStr::from))
	}
}

/// Each design token paired with its name.
fn build() -> HashMap<SmolStr, Token> {
	use colors::*;
	use geometry::*;
	use typography::*;
	[
		("Primary", Primary.into()),
		("OnPrimary", OnPrimary.into()),
		("PrimaryContainer", PrimaryContainer.into()),
		("OnPrimaryContainer", OnPrimaryContainer.into()),
		("InversePrimary", InversePrimary.into()),
		("Secondary", Secondary.into()),
		("OnSecondary", OnSecondary.into()),
		("SecondaryContainer", SecondaryContainer.into()),
		("OnSecondaryContainer", OnSecondaryContainer.into()),
		("Tertiary", Tertiary.into()),
		("OnTertiary", OnTertiary.into()),
		("TertiaryContainer", TertiaryContainer.into()),
		("OnTertiaryContainer", OnTertiaryContainer.into()),
		("Error", Error.into()),
		("OnError", OnError.into()),
		("ErrorContainer", ErrorContainer.into()),
		("OnErrorContainer", OnErrorContainer.into()),
		("Surface", Surface.into()),
		("SurfaceDim", SurfaceDim.into()),
		("SurfaceBright", SurfaceBright.into()),
		("SurfaceContainerLowest", SurfaceContainerLowest.into()),
		("SurfaceContainerLow", SurfaceContainerLow.into()),
		("SurfaceContainer", SurfaceContainer.into()),
		("SurfaceContainerHigh", SurfaceContainerHigh.into()),
		("SurfaceContainerHighest", SurfaceContainerHighest.into()),
		("OnSurface", OnSurface.into()),
		("OnSurfaceVariant", OnSurfaceVariant.into()),
		("SurfaceVariant", SurfaceVariant.into()),
		("InverseSurface", InverseSurface.into()),
		("InverseOnSurface", InverseOnSurface.into()),
		("Outline", Outline.into()),
		("OutlineVariant", OutlineVariant.into()),
		("Category1", Category1.into()),
		("Category2", Category2.into()),
		("Category3", Category3.into()),
		("Category4", Category4.into()),
		("Category5", Category5.into()),
		("Category6", Category6.into()),
		("Category7", Category7.into()),
		("Category8", Category8.into()),
		("Background", Background.into()),
		("OnBackground", OnBackground.into()),
		("Shadow", Shadow.into()),
		("Scrim", Scrim.into()),
		("TypefaceBrand", TypefaceBrand.into()),
		("TypefacePlain", TypefacePlain.into()),
		("TypefaceMono", TypefaceMono.into()),
		("WeightRegular", WeightRegular.into()),
		("WeightMedium", WeightMedium.into()),
		("WeightBold", WeightBold.into()),
		("WeightHeavy", WeightHeavy.into()),
		("FontSizeTitleLarge", FontSizeTitleLarge.into()),
		("FontSizeTitleMedium", FontSizeTitleMedium.into()),
		("FontSizeTitleSmall", FontSizeTitleSmall.into()),
		("FontSizeBodyLarge", FontSizeBodyLarge.into()),
		("FontSizeBodyMedium", FontSizeBodyMedium.into()),
		("FontSizeBodySmall", FontSizeBodySmall.into()),
		("FontSizeLabelLarge", FontSizeLabelLarge.into()),
		("FontSizeLabelMedium", FontSizeLabelMedium.into()),
		("FontSizeLabelSmall", FontSizeLabelSmall.into()),
		("ShapeNone", ShapeNone.into()),
		("ShapeExtraSmall", ShapeExtraSmall.into()),
		("ShapeSmall", ShapeSmall.into()),
		("ShapeMedium", ShapeMedium.into()),
		("ShapeLarge", ShapeLarge.into()),
		("ShapeExtraLarge", ShapeExtraLarge.into()),
		("ShapeFull", ShapeFull.into()),
	]
	.into_iter()
	.map(|(name, token)| (SmolStr::new_static(name), token))
	.collect()
}
