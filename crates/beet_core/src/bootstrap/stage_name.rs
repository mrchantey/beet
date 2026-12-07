use crate::prelude::*;

/// An infrastructure stage's name, ie `dev` or `prod`: lowercase `a-z0-9` and
/// single dashes, starting with a letter and never ending in a dash, so it
/// composes into every resource name (`<app>--<stage>--<label>`) as it stands,
/// with no `--` of its own to split on.
///
/// ```
/// # use beet_core::prelude::*;
/// StageName::parse("staging-2").unwrap();
/// StageName::parse("Prod").unwrap_err();
/// StageName::parse("pr--1").unwrap_err();
/// StageName::default().xpect_eq(StageName::DEV);
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect, StringPrimitive,
)]
#[reflect(Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct StageName(SmolStr);

impl StageName {
	/// The stage an unqualified launch runs in. A deploy names its own stage on
	/// either transport, so only a local run relies on this.
	pub const DEV: Self = Self(SmolStr::new_inline("dev"));
	/// The stage that turns on production behavior, ie dropping draft routes
	/// from a static export.
	pub const PROD: Self = Self(SmolStr::new_inline("prod"));
	/// The stage of what every other stage shares, ie a shared assets bucket.
	pub const SHARED: Self = Self(SmolStr::new_inline("shared"));

	/// Parse a stage name, refusing anything but lowercase letters, digits and
	/// single dashes, starting with a letter and ending in no dash.
	pub fn parse(text: &str) -> Result<Self> {
		match PackageName::is_canonical(text)
			&& !text.contains("--")
			&& !text.ends_with('-')
		{
			true => Self(SmolStr::new(text)).xok(),
			false => bevybail!(
				"`{text}` is no stage name: lowercase `a-z0-9` and single \
				 dashes, starting with a letter"
			),
		}
	}

	/// Whether this is the [production stage](Self::PROD).
	pub fn is_prod(&self) -> bool { *self == Self::PROD }
}

impl Default for StageName {
	fn default() -> Self { Self::DEV }
}

impl PartialEq<str> for StageName {
	fn eq(&self, other: &str) -> bool { self.0 == other }
}

impl PartialEq<&str> for StageName {
	fn eq(&self, other: &&str) -> bool { self.0 == *other }
}
