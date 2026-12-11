//! [`DesignTokens`], the Material design tokens by the names markup binds
//! them with, `$token:Primary`.
use crate::prelude::*;
use crate::style::material::colors;
use crate::style::material::geometry;
use crate::style::material::typography;
use beet_core::prelude::*;
use bevy::platform::sync::LazyLock;

/// The Material design tokens by name, the target of a `$token:Name` binding
/// in a `<Rule>`, a `bx:style` or a [`Paint`](crate::style::Paint): a color
/// role (`Primary`, `OnSurface`), a typography ref (`TypefaceMono`,
/// `FontSizeLabelMedium`, `WeightBold`) or a shape (`ShapeMedium`). The names
/// match the token idents of [`colors`], [`typography`] and [`geometry`].
pub struct DesignTokens;

impl DesignTokens {
	/// Every design token by name, built once.
	pub fn map() -> &'static HashMap<SmolStr, Token> {
		static MAP: LazyLock<HashMap<SmolStr, Token>> = LazyLock::new(build);
		&MAP
	}

	/// The token `name` binds, ie `Primary`, `None` for an unknown name.
	pub fn get(name: &str) -> Option<&'static Token> { Self::map().get(name) }

	/// The name `token` is bound by, `None` for a token with no name here.
	pub fn name_of(token: &Token) -> Option<&'static str> {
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
