//! [`InfluenceView`], who can move one decision, and how.
use super::figure::Figure;
use super::influence_draw::InfluenceDraw;
use super::network::Network;
use crate::prelude::*;
use bevy::ecs::component::ComponentId;

/// Who holds a power over one of the entities holding
/// [`decisions`](Self::decisions), a column for each kind of power, those
/// held formally told apart from those only perceived.
///
/// ```html
/// <InfluenceView title="Who can move this"
/// 	decisions=["Choice"] holders=["Person"] powers=["Sways"]
/// 	kind="Power.kind" basis="Power.basis"/>
/// ```
///
/// - **A power** is a relationship from a holder to a decision, on the
///   holder or on a child of it, read as a [`NetworkView`]'s link is.
/// - **Its kind** is its column, those of [`kinds`](Self::kinds) drawn
///   though nobody is known to hold them, then any other.
/// - **Its basis** is its box's outline and the word in it, those of
///   [`bases`](Self::bases) solid then dashed, and one nobody says dotted and
///   `basis unknown`, never taken to be formal.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(
	Element = Element::new("figure"),
	Classes = Classes::new([network_classes::NETWORK])
)]
pub struct InfluenceView {
	/// What it shows, its caption.
	pub title: SmolStr,
	/// The components that make an entity a decision, ie `Choice`.
	pub decisions: Vec<SmolStr>,
	/// The components that make an entity a holder of power, ie `Person`.
	pub holders: Vec<SmolStr>,
	/// The relationships from a holder to a decision, ie `Sways`.
	pub powers: Vec<SmolStr>,
	/// The relationship from a power to who holds it, where that is not the
	/// holder the power's entity is a part of.
	pub from: Option<SmolStr>,
	/// What names a decision or a holder to a person, its [`Name`] where
	/// unset.
	pub label: Option<ComponentField>,
	/// What says what a power can do, its relationship's name where unset.
	pub kind: Option<ComponentField>,
	/// The kinds always given a column, in order: `approve`, `fund`, `block`
	/// and `shape` where unset.
	pub kinds: Vec<SmolStr>,
	/// What says whether a power is formal or perceived.
	pub basis: Option<ComponentField>,
	/// The words of [`basis`](Self::basis), the firmest first: `formal` and
	/// `perceived` where unset.
	pub bases: Vec<SmolStr>,
	/// What is said of each power, ie its source.
	pub detail: Vec<ComponentField>,
	/// The key of the decision shown, its name as a slug, the first of them
	/// where empty.
	pub select: SmolStr,
	/// The prop of its document [`select`](Self::select) is bound to, which
	/// its links set.
	pub prop: SmolStr,
}

impl ElementAttributes for InfluenceView {}

impl Default for InfluenceView {
	fn default() -> Self {
		let words = |words: &[&'static str]| {
			words.iter().copied().map(SmolStr::new_static).collect()
		};
		Self {
			title: default(),
			decisions: default(),
			holders: default(),
			powers: default(),
			from: None,
			label: None,
			kind: None,
			kinds: words(&["approve", "fund", "block", "shape"]),
			basis: None,
			bases: words(&["formal", "perceived"]),
			detail: default(),
			select: default(),
			prop: SmolStr::new_static("select"),
		}
	}
}

impl TypeInstaller for InfluenceView {
	fn install(app: &mut App) { Self::install_figure(app); }
}

impl Figure for InfluenceView {
	fn prop(&self) -> &SmolStr { &self.prop }

	fn draw(
		&self,
		world: &mut World,
		entity: Entity,
	) -> (Vec<ComponentId>, Result) {
		let network = NetworkView {
			// a decision that is a holder too is a decision
			nodes: self
				.decisions
				.iter()
				.chain(&self.holders)
				.cloned()
				.collect(),
			links: self.powers.clone(),
			from: self.from.clone(),
			label: self.label.clone(),
			kind: self.kind.clone(),
			certainty: self.basis.clone(),
			detail: self.detail.clone(),
			..default()
		};
		match Network::read(world, entity, &network, &[]) {
			Ok((network, watched)) => {
				(watched, InfluenceDraw::draw(world, entity, self, &network))
			}
			Err(err) => (Vec::new(), Err(err)),
		}
	}
}
