use crate::prelude::*;

/// A stack's name, the first part of every resource name it composes
/// (`<stack-name>--<stage>--<label>`, ie `beetmania--prod--events`), under a
/// [`PackageName`]'s rules, so it holds no `--` to corrupt the separator. A
/// stack that names none takes its package's, which is always a valid one.
///
/// ```
/// # use beet_core::prelude::*;
/// StackName::parse("beetmania-social").unwrap();
/// StackName::parse("beetmania--social").unwrap_err();
/// StackName::from(package_name!("beetmania")).as_str().xpect_eq("beetmania");
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect, StringPrimitive,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct StackName(SmolStr);

impl StackName {
	/// Parse a stack name under a [`PackageName`]'s rules.
	pub fn parse(text: &str) -> Result<Self> {
		match PackageName::is_canonical(text) {
			true => Self(SmolStr::new(text)).xok(),
			false => {
				bevybail!("`{text}` is no stack name: {}", PackageName::RULES)
			}
		}
	}

	/// A name already known to be one, ie a literal checked as the code
	/// builds by [`stack_name!`](crate::stack_name).
	pub const fn from_canonical(text: &'static str) -> Self {
		Self(SmolStr::new_static(text))
	}
}

/// A package's name is always a valid stack name, the one a stack naming
/// none takes.
impl From<PackageName> for StackName {
	fn from(name: PackageName) -> Self { Self(name.into()) }
}

impl PartialEq<str> for StackName {
	fn eq(&self, other: &str) -> bool { self.0 == other }
}

impl PartialEq<&str> for StackName {
	fn eq(&self, other: &&str) -> bool { self.0 == *other }
}

/// A [`StackName`] literal, checked as the code builds.
///
/// ```
/// # use beet_core::prelude::*;
/// stack_name!("beetmania-social").as_str().xpect_eq("beetmania-social");
/// ```
#[macro_export]
macro_rules! stack_name {
	($text:expr) => {{
		const _: () = if !$crate::prelude::PackageName::is_canonical($text) {
			::core::panic!("a stack name literal breaks the package name rules")
		};
		$crate::prelude::StackName::from_canonical($text)
	}};
}
