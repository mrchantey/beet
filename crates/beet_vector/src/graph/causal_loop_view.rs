//! [`CausalLoopView`], what moves what among a document's entities, and the
//! loops that makes.
use super::causal_loop_draw::CausalLoopDraw;
use super::figure::Figure;
use super::network::Network;
use crate::prelude::*;
use bevy::ecs::component::ComponentId;

/// The entities holding [`nodes`](Self::nodes), which moves which and which
/// way, and every loop that leads back to where it began.
///
/// ```html
/// <CausalLoopView title="Why the queue grows"
/// 	nodes=["Factor"] links=["Moves"]
/// 	sign="Effect.sign" delay="Effect.delay" explanation="Effect.account"/>
/// ```
///
/// - **A link** is read as a [`NetworkView`]'s is, on the node it starts at
///   or on a child of it.
/// - **Its sign** is a mark by its arrowhead, `+` where both ends move the
///   same way, `−` where they move opposite ways ([`LinkSign`]) and `?` where
///   nobody knows, its line then dotted.
/// - **A delay** is two strokes across it, beside its words.
/// - **A loop** is named only where every sign in it is known, reinforcing
///   ones `R1`, `R2` and balancing ones `B1`, `B2` ([`LoopKind`]). Of one with
///   a sign nobody knows, what would decide it is named instead.
/// - **Where links name an explanation** each has a picture of its own and
///   its own loops, side by side and laid out alike, a link naming none in
///   every one.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(
	Element = Element::new("figure"),
	Classes = Classes::new([network_classes::NETWORK])
)]
pub struct CausalLoopView {
	/// What it shows, its caption.
	pub title: SmolStr,
	/// The components that make an entity a node, ie `Factor`.
	pub nodes: Vec<SmolStr>,
	/// The relationships by which one moves another, ie `Moves`.
	pub links: Vec<SmolStr>,
	/// The relationship from a link to where it starts, where that is not
	/// the node the link's entity is a part of.
	pub from: Option<SmolStr>,
	/// What names a node to a person, its [`Name`] where unset.
	pub label: Option<ComponentField>,
	/// Which way a link moves its target, as [`LinkSign::parse`] reads it.
	pub sign: Option<ComponentField>,
	/// How late a link acts: words, ie `a year`, or whether it does at all.
	pub delay: Option<ComponentField>,
	/// The explanation a link is part of.
	pub explanation: Option<ComponentField>,
	/// The key of the loop selected, ie `r1`.
	pub select: SmolStr,
	/// The prop of its document [`select`](Self::select) is bound to, which
	/// its links set.
	pub prop: SmolStr,
}

impl ElementAttributes for CausalLoopView {}

impl Default for CausalLoopView {
	fn default() -> Self {
		Self {
			title: default(),
			nodes: default(),
			links: default(),
			from: None,
			label: None,
			sign: None,
			delay: None,
			explanation: None,
			select: default(),
			prop: SmolStr::new_static("select"),
		}
	}
}

impl TypeInstaller for CausalLoopView {
	fn install(app: &mut App) { Self::install_figure(app); }
}

impl Figure for CausalLoopView {
	fn prop(&self) -> &SmolStr { &self.prop }

	fn draw(
		&self,
		world: &mut World,
		entity: Entity,
	) -> (Vec<ComponentId>, Result) {
		let network = NetworkView {
			nodes: self.nodes.clone(),
			links: self.links.clone(),
			from: self.from.clone(),
			label: self.label.clone(),
			..default()
		};
		match Network::read(world, entity, &network, &[
			&self.sign,
			&self.delay,
			&self.explanation,
		]) {
			Ok((network, watched)) => {
				(watched, CausalLoopDraw::draw(world, entity, self, &network))
			}
			Err(err) => (Vec::new(), Err(err)),
		}
	}
}
