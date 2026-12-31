//! [`OpenTag`], pairing each opening tag with the one closing it.

use super::span::SourceSpan;
use crate::prelude::*;

/// A tag open where a document is being read, in a dialect that never closes
/// one by itself, ie BSX and XML.
///
/// A tag closed by nothing, or one closing nothing, is refused rather than
/// read as HTML reads it: a missing `</p>` would move all that follows into
/// the paragraph, and `</Ruter>` pass for `</Router>`.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenTag {
	/// The name closing it.
	tag: SmolStr,
	/// Where it was opened.
	span: SourceSpan,
}

impl OpenTag {
	/// The tag `tag` opened at `span`.
	pub fn new(tag: impl Into<SmolStr>, span: impl Into<SourceSpan>) -> Self {
		Self {
			tag: tag.into(),
			span: span.into(),
		}
	}

	/// Check that a closing `tag` at `span` closes the last of `open`, the
	/// tags open there, outermost first.
	///
	/// ## Errors
	/// Errors at whichever tag is the mistake: the one left open where `tag`
	/// closes one around it, else the closing tag itself.
	///
	/// ```rust
	/// # use beet_core::prelude::*;
	/// let open = [OpenTag::new("Router", 0..8), OpenTag::new("p", 9..12)];
	/// OpenTag::check_close(&open, "p", 20..24).unwrap();
	/// // the `<p>` is the one to mend
	/// let error = OpenTag::check_close(&open, "Router", 20..29).unwrap_err();
	/// SourceError::split(error).0.xpect_eq(Some(9));
	/// // and here the closing tag is
	/// let error = OpenTag::check_close(&open, "Ruter", 20..28).unwrap_err();
	/// SourceError::split(error).0.xpect_eq(Some(20));
	/// ```
	pub fn check_close(
		open: &[Self],
		tag: &str,
		span: impl Into<SourceSpan>,
	) -> Result {
		let Some(last) = open.last() else {
			return Err(span
				.into()
				.locate(bevyhow!("`</{tag}>` closes no open tag")));
		};
		if last.tag == tag {
			return Ok(());
		}
		match open.iter().any(|open| open.tag == tag) {
			true => last.span.locate(bevyhow!(
				"`<{}>` is never closed: `</{tag}>` closes a tag around it",
				last.tag
			)),
			false => span.into().locate(bevyhow!(
				"`</{tag}>` closes no open tag, the one open here being `<{}>`",
				last.tag
			)),
		}
		.xmap(Err)
	}

	/// The error of this tag never being closed, where it was opened.
	pub fn never_closed(&self) -> BevyError {
		self.span
			.locate(bevyhow!("`<{}>` is never closed", self.tag))
	}
}
