use crate::prelude::*;
use beet_core::prelude::*;

/// Cargo's build directory for an environment whose userland is its image,
/// one per image: `CARGO_BUILD_BUILD_DIR` at `<root>-<digest>`, the
/// [`Fragment::digest`] of its recipe, since cargo's fingerprint never covers
/// the system libraries an image links against. An environment on the
/// machine's userland keeps the build directory its cargo config names.
///
/// ```text
/// <Environment name="container" {(PodmanEngine, ImageBuildDir{root:"../../cache/build"})}>
/// ```
#[derive(Debug, Clone, Default, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ImageBuildDir {
	/// The path each image's directory is named from.
	pub root: AbsPath,
}

impl ImageBuildDir {
	/// Every image's build directory named from `root`.
	pub fn new(root: AbsPath) -> Self { Self { root } }

	/// The build directory of the image `fragments` compose.
	pub fn path(&self, fragments: &[Fragment]) -> AbsPath {
		AbsPath::new_unchecked(format!(
			"{}-{}",
			self.root,
			Fragment::digest(fragments)
		))
	}
}
