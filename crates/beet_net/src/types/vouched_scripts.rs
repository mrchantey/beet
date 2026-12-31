//! [`VouchedScripts`]: the inline scripts of a page that a rule lets run.
use beet_core::prelude::*;

/// The inline scripts of a page beet itself wrote, each by its digest, which the
/// router answering the page names in its `Content-Security-Policy`: a browser
/// runs those and no other.
///
/// Left on the root an html render started from, and carried by the page's
/// response as one of its
/// [`extensions`](crate::prelude::ResponseParts::extensions). Whoever writes a
/// script vouches for it, never whoever reads the page: a digest taken of
/// whatever text a page holds would vouch for anything. A handler answering html
/// of its own vouches for what it wrote:
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let mut response =
/// 	Response::ok_body("<script>run()</script>", MediaType::Html);
/// response
/// 	.parts
/// 	.extensions
/// 	.get_or_default::<VouchedScripts>()
/// 	.vouch("run()")
/// 	.unwrap();
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Component)]
pub struct VouchedScripts(Vec<SmolStr>);

impl VouchedScripts {
	/// Vouch for the inline script `text`, exactly as the page holds it.
	///
	/// ## Errors
	/// Errors where its digest cannot be taken.
	pub fn vouch(&mut self, text: &str) -> Result<&mut Self> {
		let digest = SmolStr::from(Cid::raw(text.as_bytes()).integrity()?);
		if !self.0.contains(&digest) {
			self.0.push(digest);
		}
		self.xok()
	}

	/// The digest of each, `sha256-<base64>`, in the order they were vouched
	/// for.
	pub fn digests(&self) -> &[SmolStr] { &self.0 }

	/// Whether none is vouched for.
	pub fn is_empty(&self) -> bool { self.0.is_empty() }
}
