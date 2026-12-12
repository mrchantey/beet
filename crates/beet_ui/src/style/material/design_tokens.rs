//! [`DesignTokens`], the design tokens by the names markup binds them with,
//! `$token:Primary`.
use crate::prelude::*;
use crate::style::material::colors;
use crate::style::material::geometry;
use crate::style::material::typography;
use beet_core::prelude::*;
use bevy::platform::sync::LazyLock;

/// The design tokens by name, the target of a `$token:Name` binding in a
/// `<Rule>`, a `bx:style` or a [`Paint`](crate::style::Paint).
///
/// A name is a Material token's where it is one: a color role (`Primary`,
/// `OnSurface`), a typography ref (`TypefaceMono`, `FontSizeLabelMedium`,
/// `WeightBold`) or a shape (`ShapeMedium`), matching the token idents of
/// [`colors`], [`typography`] and [`geometry`]. Any other name is a
/// [declared](Self::declared) token, one a document declares in scope, ie
/// `<ToneToken name="LogoOld" palette=Primary tone=24/>`
/// ([`ToneToken`](crate::style::material::ToneToken)). A declaration of a
/// Material name shadows it under its scope.
pub struct DesignTokens;

impl DesignTokens {
	/// The lexicon a declared token's key is a def of, ie
	/// `org.beet.ui.declared#LogoOld`.
	pub const DECLARED_LEXICON: &str = "org.beet.ui.declared";

	/// Every Material design token by name, built once.
	pub fn map() -> &'static HashMap<SmolStr, Token> {
		static MAP: LazyLock<HashMap<SmolStr, Token>> = LazyLock::new(build);
		&MAP
	}

	/// The Material token `name` binds, ie `Primary`, `None` for any other
	/// name.
	pub fn get(name: &str) -> Option<&'static Token> { Self::map().get(name) }

	/// The token `text` binds, a name or a key: a Material token by name
	/// (`Primary`) or key (`org.beet.ui#primary`), else the token a
	/// document declares by that name (`LogoOld`) or key
	/// (`org.beet.ui.declared#LogoOld`). Whether a declared token is
	/// declared is known only in scope.
	///
	/// ```
	/// # use beet_ui::style::material::DesignTokens;
	/// # use beet_core::prelude::*;
	/// DesignTokens::bind("Primary")
	/// 	.unwrap()
	/// 	.key()
	/// 	.to_string()
	/// 	.xpect_eq("org.beet.ui#primary");
	/// DesignTokens::bind("LogoOld")
	/// 	.unwrap()
	/// 	.key()
	/// 	.to_string()
	/// 	.xpect_eq("org.beet.ui.declared#LogoOld");
	/// DesignTokens::bind("logo-old").unwrap_err();
	/// ```
	///
	/// # Errors
	/// Errors where `text` is neither, ie `logo-old`.
	pub fn bind(text: &str) -> Result<Token> {
		if let Some(token) = Self::get(text) {
			return token.clone().xok();
		}
		match text.split_once('#') {
			Some((lexicon, name)) if lexicon == Self::DECLARED_LEXICON => {
				Self::declared(name)
			}
			Some(_) => Self::map()
				.values()
				.find(|token| token.key().as_str() == text)
				.cloned()
				.ok_or_else(|| bevyhow!("`{text}` keys no design token")),
			None => Self::declared(text),
		}
	}

	/// The color token a document declares as `name`, ie `LogoOld`, keyed
	/// `org.beet.ui.declared#LogoOld` and so its css variable
	/// `--org-beet-ui-declared-logo-old`, which the sheet names as it names
	/// every other.
	///
	/// # Errors
	/// Errors where `name` is no def name, 1 to 63 letters and digits
	/// starting with a letter.
	pub fn declared(name: &str) -> Result<Token> {
		DefId::parse(&format!("{}#{name}", Self::DECLARED_LEXICON))
			.map_err(|_| {
				bevyhow!(
					"`{name}` is no token name: 1 to 63 letters and digits \
					 starting with a letter, ie `LogoOld`"
				)
			})?
			.xmap(TokenKey::new)
			.xmap(|key| Token::new(key, ValueSchema::type_ref::<Color>()))
			.xok()
	}

	/// Whether `key` is a [declared](Self::declared) token's.
	pub fn is_declared(key: &TokenKey) -> bool {
		key.as_str()
			.split_once('#')
			.is_some_and(|(lexicon, _)| lexicon == Self::DECLARED_LEXICON)
	}

	/// The name `token` is bound by, a Material token's or a declared one's,
	/// `None` for a token with no name here.
	pub fn name_of(token: &Token) -> Option<&str> {
		if Self::is_declared(token.key()) {
			return token.key().name().xsome();
		}
		Self::map()
			.iter()
			.find(|(_, held)| held.key() == token.key())
			.map(|(name, _)| name.as_str())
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
