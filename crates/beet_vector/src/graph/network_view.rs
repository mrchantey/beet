//! [`NetworkView`], a document's entities and the relationships between them
//! drawn as a network.
use super::figure::Figure;
use super::network::*;
use super::network_draw::*;
use crate::prelude::*;
use bevy::ecs::component::ComponentId;

/// A network of the entities holding [`nodes`](Self::nodes) and the
/// relationships [`links`](Self::links) between them, drawn as an `<svg>` of
/// typed shapes beside a list that says the same.
///
/// ```html
/// <SchemaField name="view" schema="org.beet.vector#networkState"/>
/// <NetworkView title="Who knows whom" view=$prop:view
/// 	nodes=["Person"] links=["Knows"]
/// 	group=["Home.street"] kind="Tie.kind" certainty="Tie.status"
/// 	certain=["seen", "said"] detail=["Tie.since", "Tie.source"]/>
/// ```
///
/// - **A link** is any entity holding one of [`links`](Self::links), from
///   the node it is, or is a part of, to the node its target is, or is a
///   part of. So a relationship on the node itself and one on a child of it,
///   which has room for a period and a source, read alike. Where the
///   link is no part of its source, [`from`](Self::from) names the
///   relationship to it. One with an end out of reach is counted in the
///   caption.
/// - **In reach** is every entity of the view's own tree and of each tree
///   its lookups pass through ([`ScopeOf`]), so a page built for a request
///   draws what its router holds, and never another request's.
/// - **Kind** is told by a word on the line, an arrowhead's shape and a
///   color, **certainty** by the line, solid, dashed or dotted, and by a
///   word in the list. Each is a class too, `kind-knows` and
///   `certainty-said`, for a rule of the document's own.
/// - **Past [`limit`](Self::limit) nodes** those sharing a
///   [`group`](Self::group) are one mark with its count, the links between
///   two groups one line with theirs, and a group opens to its members, or
///   while they too are past it to those sharing the next.
/// - **What its user chose** is [`view`](Self::view), which each thing drawn
///   links to another of where a [`RequestProps`] above it reads the page's
///   address: a selection, open groups, one node's neighbors, and one node
///   imagined gone, which marks what is then cut off.
/// - **As text**, the list beside the picture holds every node and link
///   drawn, for a terminal, a keyboard and a screen reader, the picture
///   hidden from the latter two so nothing is read twice.
///
/// Its layout is [`GraphLayout`]'s, the same for the same network every
/// time. It is drawn again as anything it reads changes, and what it draws is
/// [`Derived`], so a document holds the declaration alone.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(
	Element = Element::new("figure"),
	Classes = Classes::new([network_classes::NETWORK])
)]
pub struct NetworkView {
	/// What the network shows, its caption.
	pub title: SmolStr,
	/// The components that make an entity a node, ie `Person`.
	pub nodes: Vec<SmolStr>,
	/// The relationships drawn between them, ie `Knows`.
	pub links: Vec<SmolStr>,
	/// The relationship from a link to where it starts, where that is not
	/// the node the link's entity is a part of.
	pub from: Option<SmolStr>,
	/// What names a node to a person, its [`Name`] where unset.
	pub label: Option<ComponentField>,
	/// What names a node in an address, its label where unset. Two nodes of
	/// one name need it, or which is `bo` and which `bo-2` may change.
	pub key: Option<ComponentField>,
	/// What nodes are grouped by, each field after the first grouping what
	/// an open group past [`limit`](Self::limit) holds.
	pub group: Vec<ComponentField>,
	/// What says a link's kind, its relationship's name where unset.
	pub kind: Option<ComponentField>,
	/// What says how sure a link is.
	pub certainty: Option<ComponentField>,
	/// The words of [`certainty`](Self::certainty), the surest first, which
	/// is the order they are drawn in: solid, dashed, dotted. One not named
	/// is drawn after them, and one saying nothing as `unknown`.
	pub certain: Vec<SmolStr>,
	/// What is shown of a node or a link selected.
	pub detail: Vec<ComponentField>,
	/// How many nodes are drawn by name before they are grouped.
	pub limit: u32,
	/// What its user chose to see.
	pub view: NetworkState,
	/// The prop of its document [`view`](Self::view) is bound to, which its
	/// links set.
	pub prop: SmolStr,
}

impl ElementAttributes for NetworkView {}

impl Default for NetworkView {
	fn default() -> Self {
		Self {
			title: default(),
			nodes: default(),
			links: default(),
			from: None,
			label: None,
			key: None,
			group: default(),
			kind: None,
			certainty: None,
			certain: default(),
			detail: default(),
			limit: 40,
			view: default(),
			prop: SmolStr::new_static("view"),
		}
	}
}

impl TypeInstaller for NetworkView {
	/// Draws each view behind the bindings writing it, so a one-shot render
	/// holds it, as its tree is finished and each frame.
	fn install(app: &mut App) {
		app.register_type::<NetworkState>();
		Self::install_figure(app);
	}
}

impl Figure for NetworkView {
	fn prop(&self) -> &SmolStr { &self.prop }

	fn draw(
		&self,
		world: &mut World,
		entity: Entity,
	) -> (Vec<ComponentId>, Result) {
		match Network::read(world, entity, self, &[]) {
			Ok((network, watched)) => {
				(watched, NetworkDraw::draw(world, entity, self, &network))
			}
			Err(err) => (Vec::new(), Err(err)),
		}
	}
}
