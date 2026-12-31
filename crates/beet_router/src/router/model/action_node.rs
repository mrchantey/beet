//! The node at a route: what the tree holds at each of its paths, and the query
//! tuple a rebuild collects one from.

use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The output handle of a scene route: a newtype over the render-root
/// [`Entity`].
///
/// A dedicated type (rather than a bare `Entity`) is required so the
/// `IntoResponseWithRequestParts` impl does not collide with the blanket `Serialize`
/// impl — `Entity` is itself `Serialize`. The render side (the impl, the
/// despawn list) lives in `scene_routes`; the type itself is here in the
/// no_std core so [`ActionNode::is_scene`] can detect scene routes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageRequest(pub Entity);

/// What `--help` says a route does, for a route whose meaning is in its data
/// rather than its handler type.
///
/// A description otherwise comes from the handler's own doc comment, which is
/// right while one type is one verb. It stops being right the moment several
/// routes share a handler and differ by what they carry: a dozen
/// `<SqlSelect>` routes are a dozen questions and one doc comment. Authored
/// beside the action, ie
/// `<Route path="senders" {(SqlSelect{sql:".."}, RouteDescription("who sends
/// the most messages"))}/>`, and preferred over the handler's doc where both
/// are present.
#[derive(Debug, Clone, PartialEq, Eq, Deref, Component, Reflect)]
#[reflect(Component)]
pub struct RouteDescription(pub SmolStr);

/// An action route node, representing a callable action at a specific path.
/// Scene routes are identified by their output type being [`PageRequest`].
#[derive(Debug, Clone)]
pub struct ActionNode {
	/// The entity containing this action.
	pub entity: Entity,
	/// Metadata about the action's input/output types.
	pub meta: ActionMeta,
	/// The params this route takes, collected by [`ParamsQuery`]: the one
	/// pattern `--help`, a strict url space and the `400` explanation read.
	pub params: ParamsPattern,
	/// The full path pattern for this action.
	pub path: PathPattern,
	/// Optional HTTP method restriction.
	pub method: Option<HttpMethod>,
	/// Whether the route carries the [`PageRoute`] marker, ie a user-facing page
	/// route rather than an infrastructure or data route. Drives inclusion in the
	/// navigation [`RouteSidebar`](crate::prelude::RouteSidebar).
	pub is_page_route: bool,
	/// Whether another route may be declared at its path ([`SharedRoute`]).
	pub is_shared: bool,
	/// The route's own [`RouteDescription`], which wins over the handler's doc.
	pub description: Option<SmolStr>,
}

impl ActionNode {
	/// Whether this action is a scene route (output type is [`PageRequest`]).
	pub fn is_scene(&self) -> bool { self.meta.output_is::<PageRequest>() }

	/// Whether the action's input is the request itself, a [`Request`] or its
	/// [`RequestParts`], so it reads its params off the request rather than
	/// taking a typed input deserialized from the body.
	pub fn reads_request(&self) -> bool {
		self.meta.input_is::<Request>() || self.meta.input_is::<RequestParts>()
	}

	/// What this route does: its own [`RouteDescription`] where it has one,
	/// else the handler's doc comment.
	pub fn description(&self) -> Option<&str> {
		self.description
			.as_deref()
			.or_else(|| self.meta.description())
	}

	/// What a refusal says of help where nothing serves any, naming what adds
	/// it rather than a `--help` that would be refused in turn.
	pub(crate) const NO_HELP: &str =
		"nothing here lists what it takes, which `<Router {HelpHandler}>` adds";

	/// Whether `--help` on this route is answered, a [`HelpHandler`] or a
	/// [`CliServer`] sitting at or above it.
	pub fn serves_help(&self) -> bool { self.params.declares_flag("help") }

	/// Whether `?help` on this route is answered whoever asks, and not the
	/// command line alone.
	#[cfg(feature = "std")]
	pub(crate) fn serves_help_page(&self) -> bool {
		self.params
			.flags()
			.iter()
			.filter(|param| param.meta.flag() == "help")
			.flat_map(|param| &param.extractors)
			.any(|extractor| {
				extractor.name != TypeName::of::<CliHelp>().short()
			})
	}

	/// The line pointing a person refused a param at this route's help, ie
	/// "`deploy --help` lists the params it takes", scoped to the route's
	/// static prefix, the part a person can type. Where the route
	/// [serves none](Self::serves_help), what would add it.
	pub fn help_hint(&self) -> String {
		if !self.serves_help() {
			return Self::NO_HELP.to_string();
		}
		self.path
			.iter()
			.take_while(|segment| segment.is_static())
			.map(|segment| segment.name())
			.collect::<Vec<_>>()
			.join("/")
			.xmap(|route| match route.is_empty() {
				true => "--help".to_string(),
				false => format!("{route} --help"),
			})
			.xmap(|help| format!("`{help}` lists the params it takes"))
	}

	/// Whether this node is a page the public may reach: a [`PageRoute`] at a
	/// fully static path answering `GET`, and not a draft where `filter`
	/// hides them.
	///
	/// The ONE visibility predicate a sitemap, a feed, a search index and the
	/// pdf export share, so a site never prints a page it does not list.
	/// [`Unlisted`](beet_ui::prelude::RouteVisibility::Unlisted) pages pass
	/// here, since they serve like any other, and each syndication route
	/// drops them itself with
	/// [`RouteMeta::is_listed`](beet_ui::prelude::RouteMeta::is_listed).
	///
	/// [`PageRoute`]: crate::prelude::PageRoute
	// Takes the metadata rather than reading it, so the same predicate serves a
	// `&World` caller (the pdf export) and a `Query` one (the syndication
	// routes). std-only: `PageFilter` is a beet_ui type, and a no_std router has
	// no scene pipeline to render a page with.
	#[cfg(feature = "std")]
	pub fn is_public_page(
		&self,
		doc: Option<&DocMeta>,
		filter: beet_ui::prelude::PageFilter,
	) -> bool {
		self.is_page_route
			&& self.path.is_static()
			&& !self.method.is_some_and(|method| method != HttpMethod::Get)
			&& filter.serves(doc)
	}

	/// Set what this node's [`PathPattern`] captures from the request's path
	/// as the request's [`PathCaptures`], a source of their own beside its
	/// params: a [`Params`] extractor reads a `:id` through them, and the
	/// request cannot also set a captured param. An optional segment that
	/// matched nothing captures nothing. A no-op when the request path does
	/// not match this node's pattern.
	pub fn capture_path(&self, parts: &mut RequestParts) {
		if let Ok(path_match) = self.path.parse_path(parts.path()) {
			parts.set_captures(path_match.captures);
		}
	}
}

/// The query tuple type used to collect action components for [`ActionNode::from_query`].
pub(crate) type ActionQueryItem<'a> = (
	Entity,
	&'a ActionMeta,
	Option<&'a HttpMethod>,
	Has<PageRoute>,
	Has<SharedRoute>,
	Option<&'a RouteDescription>,
);

impl ActionNode {
	/// Create an [`ActionNode`] from a fetched [`ActionQueryItem`] and the
	/// route's `path` and `params`. Takes the query item shape (a `Has` resolves
	/// to a `bool`), not the query-data alias itself.
	pub fn from_query(
		(entity, meta, method, is_page_route, is_shared, description): (
			Entity,
			&ActionMeta,
			Option<&HttpMethod>,
			bool,
			bool,
			Option<&RouteDescription>,
		),
		path: PathPattern,
		params: ParamsPattern,
	) -> Self {
		Self {
			entity,
			meta: meta.clone(),
			params,
			path,
			method: method.cloned(),
			is_page_route,
			is_shared,
			description: description.map(|described| described.0.clone()),
		}
	}
}
