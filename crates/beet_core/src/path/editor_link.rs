//! [`EditorLink`], a url opening a file in the editor.
use crate::prelude::*;
use alloc::string::String;
use core::fmt;

/// A file on this machine at a line, opened in the editor by following it:
/// `zed://file/<path>:<line>`, its path percent-encoded so it stands in markup
/// and in a markdown link whatever it holds.
///
/// ```
/// # use beet_core::prelude::*;
/// let link = EditorLink::new("/repos/beet/the till (1).rs", 12);
/// link.to_string()
/// 	.xpect_eq("zed://file/repos/beet/the%20till%20%281%29.rs:12");
/// EditorLink::parse(&link.to_string()).xpect_eq(Some(link));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorLink {
	/// The file, an absolute path.
	pub path: String,
	/// The line, from one, `None` for the file alone.
	pub line: Option<u32>,
}

impl EditorLink {
	const PREFIX: &'static str = "zed://file";

	/// The file at the absolute `path`, at `line`.
	pub fn new(path: impl Into<String>, line: u32) -> Self {
		Self {
			path: path.into(),
			line: Some(line),
		}
	}

	/// The file `url` opens, `None` for a url of any other kind.
	pub fn parse(url: &str) -> Option<Self> {
		let location = url.strip_prefix(Self::PREFIX)?;
		// the line is told before decoding, since a path may hold a colon
		let (path, line) = location
			.rsplit_once(':')
			.and_then(|(path, line)| (path, line.parse().ok()?).xsome())
			.map_or((location, None), |(path, line)| (path, Some(line)));
		Self {
			path: percent_ext::decode(path, false).into(),
			line,
		}
		.xsome()
	}
}

impl fmt::Display for EditorLink {
	fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
		let path = percent_ext::encode(&self.path, "-._~/");
		write!(formatter, "{}{path}", Self::PREFIX)?;
		match self.line {
			Some(line) => write!(formatter, ":{line}"),
			None => Ok(()),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn reads_back_what_it_writes() {
		for path in ["/a b.rs", "/a%20b.rs", "/a:3.rs", "/a)(.rs", "/é.rs"] {
			let link = EditorLink::new(path, 3);
			EditorLink::parse(&link.to_string()).xpect_eq(Some(link));
		}
		EditorLink::parse("zed://file/a.rs")
			.unwrap()
			.line
			.xpect_none();
		EditorLink::parse("https://beetstack.dev").xpect_none();
	}
}
