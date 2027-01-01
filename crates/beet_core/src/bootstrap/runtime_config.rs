//! The identity of the package a runtime runs, usually declared via
//! [`pkg_config!`].

use crate::prelude::*;

/// The identity of the package this runtime runs, usually set via
/// [`pkg_config!`].
///
/// Build-time facts only: what the package *is*, not how this process was
/// launched. Anything a launch decides (the stage, service access, ports) lives
/// on [`BootstrapConfig`], so the two cannot disagree.
///
/// Every runtime requires this resource, and it should be consistent across
/// launch, server and client binaries.
#[derive(Debug, Clone, Resource, Reflect)]
#[reflect(Resource, Default)]
pub struct RuntimeConfig {
	/// The pretty name of the package, shown in titles and headers.
	pub title: SmolStr,
	/// A short description of the package, used for meta tags.
	pub description: SmolStr,
	/// The package's name, the same as its `<Package name>`, usually set via
	/// `CARGO_PKG_NAME` in [`pkg_config!`]. The one place a package's identity
	/// lives: a stack naming none takes it as its [`StackName`], so a deploy
	/// names its cloud resources `<stack-name>--<stage>--<label>` (ie
	/// `beetmania--prod--events`), and the running binary resolves the same
	/// names from the same field, so the two cannot drift.
	///
	/// Always set, defaulting to [`Self::DEFAULT_PACKAGE`], so a resource name
	/// is total: a nameless package gets a generic name rather than an empty
	/// segment, and BOTH sides fall back identically so they still cannot
	/// disagree. (The live incident this guards was two INDEPENDENT
	/// derivations, not the existence of a fallback.)
	pub package: PackageName,
	/// The package version, `None` where nothing declares one: a binary's own
	/// via `CARGO_PKG_VERSION` in [`pkg_config!`], and a launch's the version
	/// of the package record its entry links, the release a deploy picked or
	/// the `<Package version>` a source launch compiled.
	pub version: Option<SmolStr>,
	/// The site's origin, ie `https://beetmania.beet.org`, usually set via
	/// `CARGO_PKG_HOMEPAGE` in [`pkg_config!`]. The base every absolute url the
	/// package publishes is resolved against (see
	/// [`absolute_url`](Self::absolute_url)).
	pub homepage: Option<Url>,
	/// The package's source repository, ie `https://github.com/mrchantey/beet`,
	/// usually set via `CARGO_PKG_REPOSITORY` in [`pkg_config!`]. A site shell
	/// links it from the header, and unset omits the link.
	pub repository: Option<Url>,
	/// The absolute URL of the social card, the image a link preview shows.
	///
	/// Absolute because a crawler resolves it against nothing, so a relative
	/// path yields no preview at all. Unset omits the tag and the preview falls
	/// back to the small summary card.
	pub social_image: Option<Url>,
}

/// The defaults govern unset fields for markup-only sites: a markup-declared
/// `<RuntimeConfig/>` is built over these when no host inserted a
/// [`pkg_config!`]. Static values only, since every launch-resolved field lives
/// on [`BootstrapConfig`].
impl Default for RuntimeConfig {
	fn default() -> Self {
		Self {
			title: "My Beet Package".into(),
			description: "A package built with beet".into(),
			package: Self::DEFAULT_PACKAGE,
			version: None,
			homepage: None,
			repository: None,
			social_image: None,
		}
	}
}

impl RuntimeConfig {
	/// The name of a package that declared none. Generic on purpose: it must
	/// not collide with a real package's name, and it must be obvious in a
	/// provisioned resource name that nobody chose it. The value predates
	/// the field's name and stays, since changing it renames every resource
	/// provisioned under it.
	pub const DEFAULT_PACKAGE: PackageName =
		PackageName::from_canonical("beet-app");

	/// A route path as an absolute url under [`homepage`](Self::homepage), eg
	/// `blog/ecs-router` -> `https://beetmania.beet.org/blog/ecs-router`.
	///
	/// # Errors
	/// Errors when `homepage` is unset, or names no origin to resolve against.
	/// A sitemap `<loc>` and a feed `<link>` are read by a crawler with no base,
	/// so a relative url there is not a degraded entry but a broken one: the
	/// loud failure names the field to set.
	pub fn absolute_url(&self, path: &str) -> Result<Url> {
		let Some(homepage) = &self.homepage else {
			bevybail!(
				"cannot resolve an absolute url for '{path}': `RuntimeConfig.homepage` is unset, set it to this site's origin, ie `<RuntimeConfig homepage=\"https://example.com\"/>`"
			);
		};
		if !homepage.is_external() {
			bevybail!(
				"cannot resolve an absolute url for '{path}': `RuntimeConfig.homepage` is {homepage:?}, which names no origin, ie `https://example.com`"
			);
		}
		// the path is rooted before the join, so it replaces the origin's path
		// rather than resolving beside it
		homepage.join(Url::coerce(path).with_rooted(true)).xok()
	}
}

/// Macro to create a `RuntimeConfig` from compile time environment variables set by Cargo.
///
/// This saves boilerplate for various `env!` environment variables.
///
/// # Example
///
/// ```
/// # use beet_core::prelude::*;
/// let mut world = World::new();
/// world.insert_resource(RuntimeConfig {
/// 	title: "My Site".into(),
/// 	..pkg_config!()
/// });
/// ```
#[macro_export]
macro_rules! pkg_config {
	() => {
		$crate::prelude::RuntimeConfig {
			title: env!("CARGO_PKG_NAME").into(),
			description: env!("CARGO_PKG_DESCRIPTION").into(),
			// a crate's `_` reads as `-`, ie `beet_core` names `beet-core`,
			// and a crate whose name breaks the rules is refused as it builds,
			// so the fallback is never taken
			package: {
				const _: () = if !$crate::prelude::PackageName::is_crate_name(
					env!("CARGO_PKG_NAME"),
				) {
					::core::panic!(
						"this crate's name, `_` read as `-`, names no package: \
						 lowercase `a-z0-9` and single dashes, starting with a \
						 letter and ending in a letter or digit"
					)
				};
				$crate::prelude::PackageName::from_crate_name(env!(
					"CARGO_PKG_NAME"
				))
				.unwrap_or($crate::prelude::RuntimeConfig::DEFAULT_PACKAGE)
			},
			version: Some(env!("CARGO_PKG_VERSION").into()),
			// an unset manifest key is no homepage, not an empty url
			homepage: match env!("CARGO_PKG_HOMEPAGE") {
				"" => None,
				homepage => Some($crate::prelude::Url::coerce(homepage)),
			},
			repository: match env!("CARGO_PKG_REPOSITORY") {
				"" => None,
				repository => Some($crate::prelude::Url::coerce(repository)),
			},
			// no cargo manifest key names a social card, so it stays the
			// caller's to set.
			social_image: None,
		}
	};
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// The name comes from the cargo package's, the one place a deploy and the
	/// running binary both read it from.
	#[crate::test]
	fn package_from_the_crate() {
		pkg_config!().package.as_str().xpect_eq("beet-core");
	}

	/// A route path joins onto the homepage with exactly one slash between them,
	/// however either side is spelled, and an unset homepage is a loud error
	/// rather than a relative url.
	#[crate::test]
	fn joins_absolute_urls() {
		let config = RuntimeConfig {
			homepage: Some("https://beetmania.beet.org/".into()),
			..default()
		};
		let url = |path: &str| config.absolute_url(path).unwrap().to_string();
		url("blog/ecs-router")
			.xpect_eq("https://beetmania.beet.org/blog/ecs-router");
		url("/blog/ecs-router")
			.xpect_eq("https://beetmania.beet.org/blog/ecs-router");
		// the root path is the origin itself, with its trailing slash
		url("").xpect_eq("https://beetmania.beet.org/");
		url("/").xpect_eq("https://beetmania.beet.org/");
		RuntimeConfig::default()
			.absolute_url("blog")
			.unwrap_err()
			.to_string()
			.xpect_contains("RuntimeConfig.homepage");
		// a homepage that names no origin cannot resolve one either
		RuntimeConfig {
			homepage: Some("/beet".into()),
			..default()
		}
		.absolute_url("blog")
		.unwrap_err()
		.to_string()
		.xpect_contains("names no origin");
	}

	#[crate::test]
	fn default_shape() {
		let config = RuntimeConfig::default();
		config.title.as_str().xpect_eq("My Beet Package");
		config
			.description
			.as_str()
			.xpect_eq("A package built with beet");
		config.package.as_str().xpect_eq("beet-app");
		config.version.xpect_none();
		config.homepage.xpect_none();
		config.repository.xpect_none();
	}
}
