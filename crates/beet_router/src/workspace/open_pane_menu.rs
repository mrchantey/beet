//! [`OpenPaneMenu`], what a workspace may open.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_ui::prelude::*;

/// What the routes of a runtime are called in a workspace.
#[derive(SystemParam)]
pub(super) struct PaneRouteQuery<'w, 's> {
	routes: Query<
		'w,
		's,
		(
			Option<&'static RouteMeta>,
			Option<&'static DocMeta>,
			Has<PaneOpener>,
		),
	>,
}

impl PaneRouteQuery<'_, '_> {
	/// What `node` is called, as a sidebar calls it.
	pub fn label(&self, node: &ActionNode) -> SmolStr {
		self.routes
			.get(node.entity)
			.ok()
			.and_then(|(meta, doc, _)| meta?.sidebar_label(doc))
			.map(String::from)
			.xmap(|label| {
				SidebarInfo::label_or_path(label, node.path.annotated_path())
			})
			.into()
	}

	/// Whether a workspace offers `node`: an opener that is listed, or a page a
	/// user browses to that takes no param.
	fn offers(&self, node: &ActionNode, is_prod: bool) -> bool {
		let Ok((meta, _, is_opener)) = self.routes.get(node.entity) else {
			return false;
		};
		(is_opener && meta.is_none_or(RouteMeta::is_listed))
			|| (node.is_scene()
				&& node.is_public_page(meta, is_prod)
				&& meta.is_none_or(|meta| meta.is_browsable(is_prod)))
	}

	/// Where `node` is listed: what starts something first, then by the order
	/// its author gave.
	fn rank(&self, node: &ActionNode) -> (bool, u32) {
		let Ok((meta, _, is_opener)) = self.routes.get(node.entity) else {
			return (true, u32::MAX);
		};
		let order = meta.and_then(|meta| meta.order).unwrap_or(u32::MAX);
		(!is_opener, order)
	}
}

/// The menu of what a workspace may open, a control for each: every
/// [`PaneOpener`] the runtime mounts, then every page a user browses to, less
/// the one this is on. An opener that is
/// [`Unlisted`](RouteVisibility::Unlisted) is left to a page of its own to
/// offer, as each of many is. `Alt+O` focuses the first ([`PaneMenu`]).
///
/// Builds in a page, reading its [`RequestContext`].
#[template(system)]
pub fn OpenPaneMenu(
	stack: Res<RequestContextStack>,
	trees: Query<&RouteTree>,
	routes: PaneRouteQuery,
) -> impl Bundle {
	let is_prod = BootstrapConfig::get().is_prod();
	let mut nodes = stack
		.try_current()
		.and_then(|cx| Some((cx, trees.get(cx.router()).ok()?)))
		.map(|(cx, tree)| {
			tree.flatten_nodes()
				.into_iter()
				.filter(|node| {
					node.entity != cx.route() && routes.offers(node, is_prod)
				})
				.collect::<Vec<_>>()
		})
		.unwrap_or_default();
	// what is started first, then pages as their folder orders them
	nodes.sort_by_key(|node| routes.rank(node));
	let controls = nodes
		.into_iter()
		.map(|node| {
			let label = routes.label(&node);
			let route = SmolStr::from(node.path.annotated_path().as_str());
			rsx! {
				<Button variant={ButtonVariant::Text} {OpenPaneControl { route, in_place: false }}>
					{label}
				</Button>
			}
		})
		.collect::<Vec<_>>();
	rsx! { <nav aria-label="Open" {PaneMenu}>{controls}</nav> }
}
