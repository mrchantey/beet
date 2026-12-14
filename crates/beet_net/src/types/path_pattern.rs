//! Pattern matching features loosely based on the [URL Pattern API](https://developer.mozilla.org/en-US/docs/Web/API/URL_Pattern_API)
use crate::prelude::*;
use alloc::collections::VecDeque;
use beet_core::prelude::*;
use thiserror::Error;

/// Modifier for path pattern segments, aligned with URL Pattern API.
///
/// These modifiers control whether a segment is static or dynamic, and for dynamic
/// segments they control cardinality and greediness:
/// - `Static` - exact string match (default)
/// - `Required` / `Optional` - match exactly one or zero-to-one segments (non-greedy)
/// - `OneOrMore` / `ZeroOrMore` - match one+ or zero+ segments (greedy, consumes rest of path)
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect,
)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PathPatternModifier {
	/// Default - static segment, exact string match
	#[default]
	Static,
	/// Exactly one segment required (`:param`)
	Required,
	/// Zero or one segment (`:param?`)
	Optional,
	/// One or more segments, greedy (`:param+` or `*param`)
	OneOrMore,
	/// Zero or more segments, greedy (`:param*` or `*param?`)
	ZeroOrMore,
}

impl PathPatternModifier {
	/// Returns true if this modifier allows zero matches
	pub fn is_optional(&self) -> bool {
		matches!(self, Self::Optional | Self::ZeroOrMore)
	}

	/// Returns true if this modifier is greedy (consumes multiple segments)
	pub fn is_greedy(&self) -> bool {
		matches!(self, Self::OneOrMore | Self::ZeroOrMore)
	}

	/// Returns true if this is a static segment
	pub fn is_static(&self) -> bool { matches!(self, Self::Static) }
}

/// Represents the next part of the route pattern.
/// All ancestor [`PathPartial`] will be prepended when determining the route pattern
/// at this point in the tree, up to and including the nearest
/// [url space root](Self::root).
/// This is used to determine whether a handler should be invoked for a given request,
/// and whether its children should be processed.
#[derive(Debug, Clone, PartialEq, Deref, DerefMut, Component, Reflect)]
#[reflect(Component)]
pub struct PathPartial {
	/// Segements that must match in order for the route to be valid,
	/// an empty vector means only the root path `/` is valid.
	#[deref]
	pub segments: Vec<PathPatternSegment>,
	/// Whether this entity roots a url space: ancestor segments above it do NOT
	/// prepend, and its subtree is a route tree of its own.
	///
	/// A `Router` is one, which is what lets an entry mount a whole site under a
	/// command route (`<Route path="serve" {HttpServer}><Router>..`) while the
	/// site's own urls stay rooted at `/`, and keeps a dispatching surface from
	/// reaching routes outside the url space it serves.
	pub is_root: bool,
}

impl PathPartial {
	/// Create a new `PathPartial` with the given path which is split into segments.
	pub fn new(path: impl AsRef<str>) -> Self { Self::parse(path).unwrap() }
	/// Parses a path string into a [`PathPartial`].
	pub fn parse(path: impl AsRef<str>) -> Result<Self> {
		Self {
			segments: PathPattern::new(path)?.segments,
			is_root: false,
		}
		.xok()
	}

	/// A url space root: contributes no segments and stops ancestor segments
	/// from prepending, so its subtree is a url space of its own.
	pub fn root() -> Self {
		Self {
			segments: Vec::new(),
			is_root: true,
		}
	}

	/// Creates a [`PathPartial`] from pre-parsed segments.
	pub fn from_segments(segments: Vec<PathPatternSegment>) -> Self {
		Self {
			segments,
			is_root: false,
		}
	}
}

/// A completed sequence of [`PathPatternSegment`] for some point in the route tree.
///
/// Marks its entity a route, so it requires the [`RouteInFlight`] count a
/// dispatch holds while the route answers.
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect, Component,
)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[reflect(Component)]
#[require(RouteInFlight)]
pub struct PathPattern {
	/// The complete sequence of segments
	segments: Vec<PathPatternSegment>,
	/// true if all segments are static,
	/// calculated on creation.
	is_static: bool,
	/// The segments joined with dynamic ones annotated, checked on creation.
	annotated: FwdPath,
}

impl core::ops::Deref for PathPattern {
	type Target = Vec<PathPatternSegment>;
	fn deref(&self) -> &Self::Target { &self.segments }
}

impl PathPattern {
	/// Parse a path into [`PathPatternSegments`]
	/// ## Errors
	/// - Errors if path contains a greedy pattern that isnt last
	pub fn new(path: impl AsRef<str>) -> Result<Self> {
		path.as_ref()
			.split('/')
			.filter(|segment| !segment.is_empty())
			.map(PathPatternSegment::new)
			.collect::<Vec<_>>()
			.xmap(Self::from_segments)
	}

	/// Parse segments into a [`PathPattern`]
	/// ## Errors
	/// - Errors if path contains a greedy pattern that isnt last
	pub fn from_segments(segments: Vec<PathPatternSegment>) -> Result<Self> {
		let is_static = segments.iter().all(|segment| segment.is_static());
		for (index, segment) in segments.iter().enumerate() {
			if matches!(segment.to_string_annotated().as_str(), "." | "..") {
				bevybail!(
					"Malformed Route Path: `.` and `..` are no route segment"
				);
			}
			if segment.is_greedy() && segment.is_affixed() {
				bevybail!(
					"Malformed Route Path: `{}` is greedy with fixed text around it, which matches one segment",
					segment.to_string_annotated()
				);
			}
			if segment.is_greedy() && index != segments.len() - 1 {
				bevybail!(
					"Malformed Route Path: Greedy pattern (wildcard/repeating) must be last"
				);
			}
		}

		let annotated = segments
			.iter()
			.map(|segment| segment.to_string_annotated())
			.collect::<Vec<_>>()
			.join("/")
			.xmap(FwdPath::new)?;
		Self {
			segments,
			is_static,
			annotated,
		}
		.xok()
	}

	/// Collects a [`PathPattern`] by traversing ancestor [`PathPartial`] components.
	// Exposed for use in RouteQuery
	pub fn collect(
		entity: Entity,
		parents: &Query<&ChildOf>,
		path_partials: &Query<&PathPartial>,
	) -> Result<PathPattern> {
		let mut partials = Vec::new();
		for partial in parents
			.iter_ancestors_inclusive(entity)
			.filter_map(|entity| path_partials.get(entity).ok())
		{
			partials.push(partial.clone());
			// a url space root ends the walk: nothing above it prepends.
			if partial.is_root {
				break;
			}
		}
		partials
			.into_iter()
			// reverse to start from the url space root
			.rev()
			// extract the segments
			.flat_map(|partial| partial.segments)
			.collect::<Vec<_>>()
			.xmap(Self::from_segments)
	}

	/// The entity starting `entity`'s url space: the nearest ancestor
	/// (inclusive) whose [`PathPartial`] is a [root](PathPartial::root), else the
	/// document root.
	pub fn namespace_root(
		entity: Entity,
		parents: &Query<&ChildOf>,
		path_partials: &Query<&PathPartial>,
	) -> Entity {
		parents
			.iter_ancestors_inclusive(entity)
			.find(|entity| {
				path_partials
					.get(*entity)
					.is_ok_and(|partial| partial.is_root)
			})
			.unwrap_or_else(|| parents.root_ancestor(entity))
	}

	/// Returns true if all segments are static
	pub fn is_static(&self) -> bool { self.is_static }

	/// The route at `route` as an error names it, as authored,
	/// `` `<Route path="notes">` ``, else by entity.
	pub fn describe_route(world: &World, route: Entity) -> String {
		match world.get::<Self>(route) {
			Some(pattern) => format!("`<Route path=\"{pattern}\">`"),
			None => format!("route {route}"),
		}
	}

	/// The segments as a [`FwdPath`], dynamic ones annotated, ie
	/// `foo/:bar/*bazz`: a pattern holds no `.` or `..` segment.
	pub fn annotated_path(&self) -> &FwdPath { &self.annotated }
	/// Consume a segment of the path for each segment in [`Self::segments`],
	/// returning the remaining path if all segments match.
	/// Adjacent slashes are preserved as empty strings, allowing greedy segments
	/// to reconstruct paths with double slashes like `foo//bar/baz.rs`.
	pub fn parse_path(
		&self,
		path: &[SmolStr],
	) -> Result<PathMatch, RouteMatchError> {
		let mut remaining_path = VecDeque::from(path.to_vec());

		let mut captures = PathCaptures::new();
		// check each segment against the path
		for segment in self.segments.iter() {
			segment.parse_parts(&mut captures, &mut remaining_path)?;
		}
		PathMatch {
			remaining_path,
			captures,
		}
		.xok()
	}
}

impl core::fmt::Display for PathPattern {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(self.annotated.as_str())
	}
}

/// A segment of a route path.
///
/// Contains a name and a modifier that determines how the segment matches:
/// - Static segments match exactly
/// - Dynamic segments capture values from the path
///
/// ## Syntax
///
/// Aligned with URL Pattern API conventions:
/// - `foo` - Static segment, exact match
/// - `:foo` - Dynamic segment, matches exactly one path segment
/// - `:foo?` - Optional dynamic, matches zero or one segment
/// - `:foo+` - Repeating dynamic, matches one or more segments (greedy)
/// - `:foo*` - Optional repeating, matches zero or more segments (greedy)
/// - `*foo` - Shorthand for `:foo+` (one or more, greedy)
/// - `*foo?` - Shorthand for `:foo*` (zero or more, greedy)
/// - `@:foo`, `:foo.json` - Dynamic with fixed text around it, matching a
///   path segment that starts and ends with that text and capturing what lies
///   between, so `@:handle` matches `@beetmania.beet.org` as
///   `beetmania.beet.org`. A name is letters, digits, `_` and `-`, so the
///   suffix starts at the first other character. An affixed segment matches
///   one segment (`:foo` or `:foo?`), never greedily.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PathPatternSegment {
	/// The segment name (without prefixes/suffixes like `:`, `*`, `?`, `+`)
	name: SmolStr,
	/// The modifier controlling how this segment matches
	modifier: PathPatternModifier,
	/// The fixed text a dynamic segment's value starts with, ie `@` in
	/// `@:handle`, empty for none.
	prefix: SmolStr,
	/// The fixed text a dynamic segment's value ends with, ie `.json` in
	/// `:name.json`, empty for none.
	suffix: SmolStr,
}

/// The result of a successful route match,
/// containing the remaining unmatched path parts and a map of dynamic segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathMatch {
	/// Path segments that were not consumed by the pattern.
	pub remaining_path: VecDeque<SmolStr>,
	/// What the dynamic segments captured, each greedy segment's matched
	/// path segments in order. An optional segment that matched nothing
	/// captures nothing.
	pub captures: PathCaptures,
}
impl PathMatch {
	/// Returns true if there is no remaining path to match
	pub fn exact_match(&self) -> bool { self.remaining_path.is_empty() }
}

/// Result type for route matching operations.
pub type RouteMatchResult = Result<PathMatch, RouteMatchError>;

/// Errors that can occur when matching a route pattern against a path.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RouteMatchError {
	/// A static segment did not match its corresponding [`FwdPath`] part.
	#[error(
		"a static segment '{segment}' did not match its corresponding path part '{path}'"
	)]
	InvalidStatic {
		/// The expected static segment.
		segment: SmolStr,
		/// The actual path part that didn't match.
		path: SmolStr,
	},
	/// A dynamic segment's affix did not match its path part, or the part
	/// was empty.
	#[error(
		"a dynamic segment '{segment}' did not match its corresponding path part '{path}'"
	)]
	InvalidDynamic {
		/// The dynamic segment, annotated.
		segment: SmolStr,
		/// The path part that didn't match.
		path: SmolStr,
	},
	/// A segment expected at least one path part but the path was empty.
	#[error(
		"a segment '{segment}' expected at least one path segment, but it was empty"
	)]
	EmptyPath {
		/// The segment that expected a path part.
		segment: PathPatternSegment,
	},
}

impl PathPatternSegment {
	/// Parses a segment from a string, determining if it is static or dynamic,
	/// and extracting any modifiers.
	///
	/// ## Syntax
	/// - `foo` - Static segment
	/// - `:foo` - Dynamic, required (one segment)
	/// - `:foo?` - Dynamic, optional (zero or one segment)
	/// - `:foo+` - Dynamic, one or more (greedy)
	/// - `:foo*` - Dynamic, zero or more (greedy)
	/// - `*foo` - Shorthand for `:foo+`
	/// - `*foo?` - Shorthand for `:foo*`
	///
	/// ## Panics
	/// - Panics if the segment is empty after trimming leading and trailing slashes.
	/// - Panics if the segment contains internal slashes '/'
	pub fn new(segment: impl AsRef<str>) -> Self {
		let segment = segment.as_ref();
		// trim leading and trailing slashes
		let trimmed = segment.trim_matches('/');
		if trimmed.is_empty() {
			panic!("PathPatternSegment cannot be empty");
		} else if trimmed.contains('/') {
			panic!(
				"PathPatternSegment cannot contain internal slashes: {}",
				segment
			);
		} else if let Some(name) = trimmed.strip_prefix('*') {
			// Wildcard shorthand: *foo or *foo?
			match name.strip_suffix('?') {
				// *foo? = zero or more (optional greedy)
				Some(name) => Self::zero_or_more(name),
				// *foo = one or more (required greedy)
				None => Self::one_or_more(name),
			}
		} else if let Some((prefix, rest)) = trimmed.split_once(':') {
			// Dynamic segment: its fixed prefix, name, fixed suffix and modifier
			let name_len = rest
				.find(|char: char| {
					!(char.is_alphanumeric() || char == '_' || char == '-')
				})
				.unwrap_or(rest.len());
			let (name, tail) = rest.split_at(name_len);
			let (suffix, modifier) = match tail.chars().last() {
				Some('?') => {
					(&tail[..tail.len() - 1], PathPatternModifier::Optional)
				}
				Some('+') => {
					(&tail[..tail.len() - 1], PathPatternModifier::OneOrMore)
				}
				Some('*') => {
					(&tail[..tail.len() - 1], PathPatternModifier::ZeroOrMore)
				}
				_ => (tail, PathPatternModifier::Required),
			};
			Self {
				prefix: prefix.into(),
				suffix: suffix.into(),
				..Self::dynamic(name, modifier)
			}
		} else {
			Self::new_static(trimmed)
		}
	}

	/// Creates a static segment
	pub fn new_static(name: impl Into<SmolStr>) -> Self {
		Self::dynamic(name, PathPatternModifier::Static)
	}
	/// Creates a required segment
	pub fn new_required(name: impl Into<SmolStr>) -> Self {
		Self::dynamic(name, PathPatternModifier::Required)
	}

	/// Creates a dynamic segment with the given modifier
	pub fn dynamic(
		name: impl Into<SmolStr>,
		modifier: PathPatternModifier,
	) -> Self {
		Self {
			name: name.into(),
			modifier,
			prefix: SmolStr::default(),
			suffix: SmolStr::default(),
		}
	}

	/// Creates a required dynamic segment (`:param`)
	pub fn dynamic_required(name: impl Into<SmolStr>) -> Self {
		Self::dynamic(name, PathPatternModifier::Required)
	}

	/// Creates an optional dynamic segment (`:param?`)
	pub fn dynamic_optional(name: impl Into<SmolStr>) -> Self {
		Self::dynamic(name, PathPatternModifier::Optional)
	}

	/// Creates a one-or-more greedy segment (`:param+` or `*param`)
	pub fn one_or_more(name: impl Into<SmolStr>) -> Self {
		Self::dynamic(name, PathPatternModifier::OneOrMore)
	}

	/// Creates a zero-or-more greedy segment (`:param*` or `*param?`)
	pub fn zero_or_more(name: impl Into<SmolStr>) -> Self {
		Self::dynamic(name, PathPatternModifier::ZeroOrMore)
	}

	/// Uses conventions of `:`, `*`, `?`, `+` to annotate segments
	pub fn to_string_annotated(&self) -> String {
		let Self {
			name,
			prefix,
			suffix,
			..
		} = self;
		match self.modifier {
			PathPatternModifier::Static => name.to_string(),
			PathPatternModifier::Required => format!("{prefix}:{name}{suffix}"),
			PathPatternModifier::Optional => {
				format!("{prefix}:{name}{suffix}?")
			}
			PathPatternModifier::OneOrMore => format!("*{name}"),
			PathPatternModifier::ZeroOrMore => format!("*{name}?"),
		}
	}

	/// Whether this is a dynamic segment with fixed text around its value,
	/// ie `@:handle`.
	pub fn is_affixed(&self) -> bool {
		!self.prefix.is_empty() || !self.suffix.is_empty()
	}

	/// The fixed text a dynamic segment's value starts with, empty for none.
	pub fn prefix(&self) -> &str { &self.prefix }

	/// The fixed text a dynamic segment's value ends with, empty for none.
	pub fn suffix(&self) -> &str { &self.suffix }

	/// What this segment captures from one path segment, `None` when it
	/// cannot match it: a static segment its own name, a dynamic one the
	/// value between its prefix and suffix, never empty.
	pub fn match_one<'a>(&self, value: &'a str) -> Option<&'a str> {
		if self.is_static() {
			return (self.name == value).then_some(value);
		}
		value
			.strip_prefix(self.prefix.as_str())?
			.strip_suffix(self.suffix.as_str())
			.filter(|inner| !inner.is_empty())
	}

	/// The order a router tries segments at one level, lowest first: a
	/// static, then an affixed dynamic segment, then a bare dynamic one.
	pub fn precedence(&self) -> u8 {
		match (self.is_static(), self.is_affixed()) {
			(true, _) => 0,
			(false, true) => 1,
			(false, false) => 2,
		}
	}

	/// Whether some one path segment could match both this segment and
	/// `other`, so a route tree cannot hold them side by side: two statics
	/// with one name, or two dynamic segments whose prefixes and suffixes
	/// overlap. A static never overlaps an affixed segment, being matched
	/// first, but does a bare dynamic one.
	pub fn overlaps(&self, other: &Self) -> bool {
		match (self.is_static(), other.is_static()) {
			(true, true) => self.name == other.name,
			(true, false) => !other.is_affixed(),
			(false, true) => !self.is_affixed(),
			(false, false) => {
				(self.prefix.starts_with(other.prefix.as_str())
					|| other.prefix.starts_with(self.prefix.as_str()))
					&& (self.suffix.ends_with(other.suffix.as_str())
						|| other.suffix.ends_with(self.suffix.as_str()))
			}
		}
	}

	/// Returns true if this segment is greedy (consumes multiple path segments)
	pub fn is_greedy(&self) -> bool { self.modifier.is_greedy() }

	/// Attempts to match the segment against a path,
	/// returning the remaining path if it matches.
	///
	/// For greedy segments (OneOrMore, ZeroOrMore), all remaining parts are consumed
	/// and captured in order.
	pub fn parse_parts(
		&self,
		captures: &mut PathCaptures,
		path: &mut VecDeque<SmolStr>,
	) -> Result<(), RouteMatchError> {
		match (&self.modifier, path.pop_front()) {
			// Static match - must match exactly
			(PathPatternModifier::Static, Some(other))
				if self.name == other =>
			{
				Ok(())
			}
			(PathPatternModifier::Static, Some(other)) => {
				Err(RouteMatchError::InvalidStatic {
					segment: self.name.clone(),
					path: other,
				})
			}
			(PathPatternModifier::Static, None) => {
				Err(RouteMatchError::EmptyPath {
					segment: self.clone(),
				})
			}

			// Dynamic Required - must match exactly one non-empty segment,
			// capturing what lies between its prefix and suffix
			(PathPatternModifier::Required, Some(value)) => {
				match self.match_one(&value) {
					Some(inner) => {
						captures
							.push(self.name.as_str(), [SmolStr::from(inner)]);
						Ok(())
					}
					None => Err(RouteMatchError::InvalidDynamic {
						segment: self.to_string_annotated().into(),
						path: value,
					}),
				}
			}
			(PathPatternModifier::Required, None) => {
				Err(RouteMatchError::EmptyPath {
					segment: self.clone(),
				})
			}

			// Dynamic Optional - matches zero or one segment
			(PathPatternModifier::Optional, Some(value)) => {
				match self.match_one(&value) {
					Some(inner) => {
						captures
							.push(self.name.as_str(), [SmolStr::from(inner)]);
					}
					// an empty string from an adjacent slash, or a value
					// outside the affix: no match, so put it back
					None => path.push_front(value),
				}
				Ok(())
			}
			(PathPatternModifier::Optional, None) => Ok(()),

			// Dynamic OneOrMore - greedy, must have at least one segment
			(PathPatternModifier::OneOrMore, Some(value)) => {
				// the first segment, then every remaining one in order
				captures.push(
					self.name.as_str(),
					core::iter::once(value).chain(path.drain(..)),
				);
				Ok(())
			}
			(PathPatternModifier::OneOrMore, None) => {
				Err(RouteMatchError::EmptyPath {
					segment: self.clone(),
				})
			}

			// Dynamic ZeroOrMore - greedy, can match empty
			(PathPatternModifier::ZeroOrMore, Some(value)) => {
				// the first segment, then every remaining one in order
				captures.push(
					self.name.as_str(),
					core::iter::once(value).chain(path.drain(..)),
				);
				Ok(())
			}
			// zero matches is valid for ZeroOrMore, and captures nothing
			(PathPatternModifier::ZeroOrMore, None) => Ok(()),
		}
	}

	/// Returns true if this is a static segment
	pub fn is_static(&self) -> bool { self.modifier.is_static() }

	/// Returns the name of this segment
	pub fn as_str(&self) -> &str { &self.name }

	/// Returns the name of this segment
	pub fn name(&self) -> &str { &self.name }

	/// Returns the modifier for this segment
	pub fn modifier(&self) -> PathPatternModifier { self.modifier }
}

impl AsRef<str> for PathPatternSegment {
	fn as_ref(&self) -> &str { &self.name }
}

impl From<&str> for PathPatternSegment {
	fn from(value: &str) -> Self { Self::new(value) }
}
impl From<String> for PathPatternSegment {
	fn from(value: String) -> Self { Self::new(value) }
}
/// Print the segment name without dynamic and wildcard annotations
impl core::fmt::Display for PathPatternSegment {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}", self.name)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// match segments against a route path
	fn parse(
		segments: &str,
		route_path: &str,
	) -> Result<PathMatch, RouteMatchError> {
		let parts = RequestParts::get(route_path);
		PathPattern::new(segments).unwrap().parse_path(parts.path())
	}

	#[beet_core::test]
	fn root() {
		parse("/", "/").xpect_ok();
		parse("", "").xpect_ok();
		parse("", "/").xpect_ok();
		parse("/", "").xpect_ok();
		parse("/", "/foo").unwrap().exact_match().xpect_false();

		for (filter, request) in [("/", "/"), ("", ""), ("", "/"), ("/", "")] {
			parse(filter, request)
				.unwrap()
				.captures
				.is_empty()
				.xpect_true();
		}
	}

	#[beet_core::test]
	fn static_path() {
		parse("/foobar", "foobar")
			.unwrap()
			.exact_match()
			.xpect_true();
		parse("foobar", "/foobar")
			.unwrap()
			.exact_match()
			.xpect_true();
		parse("foo/bar", "foo/bar")
			.unwrap()
			.exact_match()
			.xpect_true();
		parse("foo", "foo/bar").unwrap().exact_match().xpect_false();
		parse("/", "/foo").unwrap().exact_match().xpect_false();
		parse("foo/bar", "foo").xpect_err();

		for (filter, request) in [
			("/foobar", "foobar"),
			("foobar", "/foobar"),
			("foo/bar", "foo/bar"),
			("foo", "foo/bar"),
		] {
			let map = parse(filter, request).unwrap().captures;
			map.is_empty().xpect_true();
		}
	}

	#[beet_core::test]
	fn dynamic_path() {
		parse("/:foo", "bar").xpect_ok();
		parse("/:foo", "/bar").xpect_ok();
		parse("/:foo/:baz", "bar/baz").xpect_ok();
		parse("/:foo/:baz", "/bar/baz").xpect_ok();
		parse("/:foo", "bar/baz").xpect_ok();
		parse("/:foo/:baz", "bar").xpect_err();
		parse("/:foo", "").xpect_err();

		let map = parse("/:foo", "bar").unwrap().captures;
		map.joined("foo").unwrap().xpect_eq("bar");
		map.len().xpect_eq(1);

		let map = parse("/:foo", "/bar").unwrap().captures;
		map.joined("foo").unwrap().xpect_eq("bar");
		map.len().xpect_eq(1);

		let map = parse("/:foo/:baz", "bar/baz").unwrap().captures;
		map.joined("foo").unwrap().xpect_eq("bar");
		map.joined("baz").unwrap().xpect_eq("baz");
		map.len().xpect_eq(2);

		let map = parse("/:foo/:baz", "/bar/baz").unwrap().captures;
		map.joined("foo").unwrap().xpect_eq("bar");
		map.joined("baz").unwrap().xpect_eq("baz");
		map.len().xpect_eq(2);

		let map = parse("/:foo", "bar/baz").unwrap().captures;
		map.joined("foo").unwrap().xpect_eq("bar");
		map.len().xpect_eq(1);
	}

	#[beet_core::test]
	fn wildcard_path() {
		// Using *foo syntax (shorthand for :foo+, OneOrMore)
		parse("/*foo", "bar").xpect_ok();
		parse("/*foo", "/bar").xpect_ok();
		parse("/*foo", "bar/baz").xpect_ok();
		parse("/*foo", "/bar/baz").xpect_ok();
		parse("foo/*bar", "foo/bar/baz").xpect_ok();
		// missing final segment - OneOrMore requires at least one
		parse("foo/*bar", "foo").xpect_eq(Err(RouteMatchError::EmptyPath {
			segment: PathPatternSegment::new("*bar"),
		}));
		parse("foo/*bar", "bar").xpect_err();
		parse("/*foo", "").xpect_err();

		let map = parse("/*foo", "bar").unwrap().captures;
		map.joined("foo").unwrap().xpect_eq("bar");
		map.len().xpect_eq(1);

		let map = parse("/*foo", "bar/baz").unwrap().captures;
		map.joined("foo").unwrap().xpect_eq("bar/baz");
		map.len().xpect_eq(1);

		let map = parse("/*foo", "/bar/baz").unwrap().captures;
		map.joined("foo").unwrap().xpect_eq("bar/baz");
		map.len().xpect_eq(1);

		let map = parse("foo/*bar", "foo/bar/baz").unwrap().captures;
		map.joined("bar").unwrap().xpect_eq("bar/baz");
		map.len().xpect_eq(1);
	}

	#[beet_core::test]
	fn optional_wildcard_path() {
		// Using *foo? syntax (shorthand for :foo*, ZeroOrMore)
		parse("/*foo?", "bar").xpect_ok();
		parse("/*foo?", "/bar").xpect_ok();
		parse("/*foo?", "bar/baz").xpect_ok();
		// ZeroOrMore allows empty!
		parse("/*foo?", "").xpect_ok();
		parse("foo/*bar?", "foo").xpect_ok();

		// an empty match captures nothing
		let map = parse("/*foo?", "").unwrap().captures;
		map.get("foo").xpect_none();
		map.is_empty().xpect_true();

		let map = parse("foo/*bar?", "foo").unwrap().captures;
		map.get("bar").xpect_none();
		map.is_empty().xpect_true();

		// a non-empty match captures each segment in order
		let map = parse("/*foo?", "bar/baz").unwrap().captures;
		map.joined("foo").unwrap().xpect_eq("bar/baz");
		map.len().xpect_eq(1);
	}

	#[beet_core::test]
	fn optional_dynamic_path() {
		// Using :foo? syntax (Optional)
		parse("/:foo?", "bar").xpect_ok();
		parse("/:foo?", "").xpect_ok();
		parse("/prefix/:foo?", "prefix").xpect_ok();
		parse("/prefix/:foo?", "prefix/value").xpect_ok();

		// an empty match captures nothing
		let map = parse("/:foo?", "").unwrap().captures;
		map.get("foo").xpect_none();
		map.is_empty().xpect_true();

		// With prefix
		let map = parse("/prefix/:foo?", "prefix").unwrap().captures;
		map.get("foo").xpect_none();
		map.is_empty().xpect_true();

		// Non-empty match
		let map = parse("/:foo?", "bar").unwrap().captures;
		map.joined("foo").unwrap().xpect_eq("bar");
		map.len().xpect_eq(1);
	}

	/// Fixed text around a dynamic segment must match, and is not captured.
	#[beet_core::test]
	fn affixed_path() {
		let map = parse("@:handle/*path?", "@beetmania.beet.org/docs")
			.unwrap()
			.captures;
		map.joined("handle").unwrap().xpect_eq("beetmania.beet.org");
		map.joined("path").unwrap().xpect_eq("docs");
		parse(":name.json", "scene.json")
			.unwrap()
			.captures
			.joined("name")
			.unwrap()
			.xpect_eq("scene");
		// the affix alone, or text without it, is no match
		for path in ["@", "beetmania.beet.org", "docs"] {
			parse("@:handle", path).xpect_err();
		}
		parse(":name.json", ".json").xpect_err();
		// an optional affixed segment leaves a value without it in the path
		parse("@:handle?", "docs")
			.unwrap()
			.remaining_path
			.len()
			.xpect_eq(1);
		// annotated as authored
		for pattern in ["@:handle", ":name.json?", "v:major.x"] {
			PathPattern::new(pattern)
				.unwrap()
				.annotated_path()
				.to_string()
				.xpect_eq(pattern);
		}
		// an affixed segment matches one segment, never greedily
		PathPattern::new("@:path+").xpect_err();
	}

	/// Segments that could match one path segment overlap, a static never an
	/// affixed one.
	#[beet_core::test]
	fn overlapping_segments() {
		let overlaps = |left: &str, right: &str| {
			PathPatternSegment::new(left)
				.overlaps(&PathPatternSegment::new(right))
		};
		overlaps("docs", "docs").xpect_true();
		overlaps("docs", ":page").xpect_true();
		overlaps("@:handle", "@x:handle").xpect_true();
		overlaps(":name.json", ":name").xpect_true();
		overlaps("docs", "about").xpect_false();
		overlaps("@about", "@:handle").xpect_false();
		overlaps(":name.json", ":name.md").xpect_false();
		overlaps("@:handle", "~:handle").xpect_false();
	}

	#[beet_core::test]
	fn explicit_modifier_syntax() {
		// Test :foo+ syntax (explicit OneOrMore)
		parse("/:foo+", "bar").xpect_ok();
		parse("/:foo+", "bar/baz").xpect_ok();
		parse("/:foo+", "").xpect_err();

		let map = parse("/:foo+", "bar/baz").unwrap().captures;
		map.joined("foo").unwrap().xpect_eq("bar/baz");

		// Test :foo* syntax (explicit ZeroOrMore)
		parse("/:foo*", "bar").xpect_ok();
		parse("/:foo*", "bar/baz").xpect_ok();
		parse("/:foo*", "").xpect_ok();

		let map = parse("/:foo*", "").unwrap().captures;
		map.get("foo").xpect_none();
	}

	#[beet_core::test]
	fn adjacent_slashes() {
		// greedy segments store each part separately
		let map = parse("foo/*bar", "foo//bar/baz.rs").unwrap().captures;
		map.joined("bar").unwrap().xpect_eq("bar/baz.rs");
		map.len().xpect_eq(1);

		let map = parse("/*file", "/bar//baz.rs").unwrap().captures;
		map.joined("file").unwrap().xpect_eq("bar/baz.rs");
		map.len().xpect_eq(1);

		// multiple adjacent slashes stored as empty strings
		let map = parse("/*path", "foo///bar").unwrap().captures;
		map.joined("path").unwrap().xpect_eq("foo/bar");
		map.len().xpect_eq(1);
	}

	#[beet_core::test]
	fn segment_parsing() {
		// Static
		let seg = PathPatternSegment::new("foo");
		seg.is_static().xpect_true();
		seg.name().xpect_eq("foo");

		// Dynamic Required
		let seg = PathPatternSegment::new(":foo");
		seg.modifier().xpect_eq(PathPatternModifier::Required);
		seg.name().xpect_eq("foo");

		// Dynamic Optional
		let seg = PathPatternSegment::new(":foo?");
		seg.modifier().xpect_eq(PathPatternModifier::Optional);
		seg.name().xpect_eq("foo");

		// Dynamic OneOrMore (explicit)
		let seg = PathPatternSegment::new(":foo+");
		seg.modifier().xpect_eq(PathPatternModifier::OneOrMore);
		seg.name().xpect_eq("foo");

		// Dynamic ZeroOrMore (explicit)
		let seg = PathPatternSegment::new(":foo*");
		seg.modifier().xpect_eq(PathPatternModifier::ZeroOrMore);
		seg.name().xpect_eq("foo");

		// Wildcard shorthand (OneOrMore)
		let seg = PathPatternSegment::new("*foo");
		seg.modifier().xpect_eq(PathPatternModifier::OneOrMore);
		seg.name().xpect_eq("foo");

		// Optional Wildcard shorthand (ZeroOrMore)
		let seg = PathPatternSegment::new("*foo?");
		seg.modifier().xpect_eq(PathPatternModifier::ZeroOrMore);
		seg.name().xpect_eq("foo");
	}

	#[beet_core::test]
	fn annotated_output() {
		PathPatternSegment::new("foo")
			.to_string_annotated()
			.xpect_eq("foo".to_string());
		PathPatternSegment::new(":foo")
			.to_string_annotated()
			.xpect_eq(":foo".to_string());
		PathPatternSegment::new(":foo?")
			.to_string_annotated()
			.xpect_eq(":foo?".to_string());
		PathPatternSegment::new(":foo+")
			.to_string_annotated()
			.xpect_eq("*foo".to_string());
		PathPatternSegment::new(":foo*")
			.to_string_annotated()
			.xpect_eq("*foo?".to_string());
		PathPatternSegment::new("*foo")
			.to_string_annotated()
			.xpect_eq("*foo".to_string());
		PathPatternSegment::new("*foo?")
			.to_string_annotated()
			.xpect_eq("*foo?".to_string());
	}

	#[beet_core::test]
	fn greedy_must_be_last() {
		// Greedy patterns must be last
		PathPattern::new("*foo/bar").xpect_err();
		PathPattern::new(":foo+/bar").xpect_err();
		PathPattern::new(":foo*/bar").xpect_err();

		// Non-greedy patterns can be anywhere
		PathPattern::new(":foo/bar").xpect_ok();
		PathPattern::new(":foo?/bar").xpect_ok();
	}
}
