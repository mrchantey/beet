//! [`BeetFile`]: a file of beet's own a page loads from its origin.
use crate::prelude::*;
use alloc::borrow::Cow;

/// A file of beet's own a page loads from its origin, which every router
/// serving pages answers whatever its entry declares (`beet_router`), beneath
/// [`FOLDER`](Self::FOLDER): the document a page runs scripts in, or the
/// worklet its microphone is read by.
///
/// A page's `Content-Security-Policy` runs a script by the address it came
/// from, never one a page wrote itself, so what beet would otherwise make from
/// a `blob:` is a file instead.
///
/// Its address names a digest of what it holds, so a browser keeps it for good
/// and one that changes is another file.
///
/// ```
/// # use beet_core::prelude::*;
/// let file = BeetFile::new("hello.js", MediaType::Javascript, "hello()");
/// file.src().xpect_starts_with("/_beet/hello.js?v=");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Get)]
pub struct BeetFile {
	/// Its name beneath [`FOLDER`](Self::FOLDER).
	name: SmolStr,
	/// What it is answered as.
	media_type: MediaType,
	/// What it holds.
	body: Cow<'static, str>,
	/// The `Content-Security-Policy` it is answered under, for a document.
	policy: Option<String>,
}

impl BeetFile {
	/// The first segment of every one's address. An installed file's name is
	/// answered ahead of any route, and any other name is a route's to answer.
	pub const FOLDER: &'static str = "_beet";
	/// The param naming the [`version`](Self::version) an address was written of.
	pub const VERSION_PARAM: &'static str = "v";

	/// The file `name`, holding `body`.
	pub fn new(
		name: impl Into<SmolStr>,
		media_type: MediaType,
		body: impl Into<Cow<'static, str>>,
	) -> Self {
		Self {
			name: name.into(),
			media_type,
			body: body.into(),
			policy: None,
		}
	}

	/// Answer it under `policy`, a `Content-Security-Policy` of its own.
	pub fn with_policy(mut self, policy: impl Into<String>) -> Self {
		self.policy = Some(policy.into());
		self
	}

	/// The digest its address names, of all it is answered with.
	pub fn version(&self) -> SmolStr {
		let policy = self.policy.as_deref().unwrap_or_default();
		digest_ext::stable_id(format!("{policy}{}", self.body).as_bytes())
	}

	/// Its address on the page's own origin.
	pub fn src(&self) -> SmolStr {
		format!(
			"/{}/{}?{}={}",
			Self::FOLDER,
			self.name,
			Self::VERSION_PARAM,
			self.version()
		)
		.into()
	}
}

/// Every [`BeetFile`] a world's routers answer, each installed by the plugin
/// that makes it: `app.install(BeetFile::new(..))`.
#[derive(Debug, Default, Clone, Resource)]
pub struct BeetFiles(Vec<BeetFile>);

impl BeetFiles {
	/// The file `name`, if one is installed.
	pub fn get(&self, name: &str) -> Option<&BeetFile> {
		self.0.iter().find(|file| file.name == name)
	}
}

/// Has the app's routers answer it, in place of any other of its name.
impl Installer<BeetFile> for BeetFile {
	fn install(self, app: &mut App) {
		let mut files = app.world_mut().get_resource_or_init::<BeetFiles>();
		files.0.retain(|file| file.name != self.name);
		files.0.push(self);
	}
}
