//! What a purge of a Worker's cache removes, the body its signed purge route
//! takes.
use beet_core::prelude::*;

/// One selector of what a purge of a Worker's cache removes, the json body
/// of its signed purge route (`<PurgeCache/>`): everything, the responses
/// carrying any of a set of `Cache-Tag`s, or those under any of a set of
/// path prefixes. Workers Cache is keyed per Worker version, so a deploy
/// needs none; a writer changing what a page renders without a deploy (a
/// record a page reads) purges, everything until a page needs less.
///
/// ```json
/// "everything"
/// {"tags": ["post-123"]}
/// {"path_prefixes": ["/blog/"]}
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CachePurge {
	/// Every cached response.
	Everything,
	/// The responses naming any of these in their `Cache-Tag`.
	Tags(Vec<SmolStr>),
	/// The responses whose path starts with any of these, each a path alone,
	/// ie `/blog/2025/`.
	PathPrefixes(Vec<SmolStr>),
}

impl CachePurge {
	/// The longest tag Workers Cache keeps.
	const MAX_TAG_LEN: usize = 1024;

	/// Refuse a selector Workers Cache would refuse or quietly misread: an
	/// empty set, which would purge nothing while looking like a purge; a tag
	/// that is not printable ascii without spaces, or longer than it keeps;
	/// and a prefix that is no path, which it rejects rather than treating
	/// as one that matches nothing.
	pub fn validate(&self) -> Result {
		match self {
			Self::Everything => OK,
			Self::Tags(tags) if tags.is_empty() => {
				bevybail!("a tag purge names no tag, and would purge nothing")
			}
			Self::Tags(tags) => {
				for tag in tags {
					let printable =
						tag.bytes().all(|byte| (0x21..=0x7e).contains(&byte));
					if tag.is_empty()
						|| !printable || tag.len() > Self::MAX_TAG_LEN
					{
						bevybail!(
							"`{tag}` is no cache tag: a tag is 1 to {} \
							 printable ascii characters, with no space",
							Self::MAX_TAG_LEN
						);
					}
				}
				OK
			}
			Self::PathPrefixes(prefixes) if prefixes.is_empty() => {
				bevybail!(
					"a prefix purge names no prefix, and would purge nothing"
				)
			}
			Self::PathPrefixes(prefixes) => {
				for prefix in prefixes {
					if !prefix.starts_with('/')
						|| prefix.contains(['?', '#'])
						|| prefix.contains("://")
					{
						bevybail!(
							"`{prefix}` is no path prefix: a prefix is a path \
							 alone, ie `/blog/`, with no host, query or fragment"
						);
					}
				}
				OK
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A selector a purge would misread is refused, naming why.
	#[beet_core::test]
	fn refuses_what_would_purge_nothing_or_misread() {
		CachePurge::Everything.validate().unwrap();
		CachePurge::Tags(vec!["post-123".into()])
			.validate()
			.unwrap();
		CachePurge::PathPrefixes(vec!["/blog/".into()])
			.validate()
			.unwrap();
		CachePurge::Tags(vec![])
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("names no tag");
		CachePurge::Tags(vec!["two words".into()])
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("no cache tag");
		CachePurge::PathPrefixes(vec!["https://beetmania.beet.org/".into()])
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("no path prefix");
	}
}
