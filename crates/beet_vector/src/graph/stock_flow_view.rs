//! [`StockFlowView`], a document's stocks and the flows between them, each
//! stock's balance worked out.
use super::figure::Figure;
use super::stock_flow::*;
use super::stock_flow_draw::StockFlowDraw;
use crate::prelude::*;
use bevy::ecs::component::ComponentId;

/// The entities holding [`stocks`](Self::stocks), what flows between them
/// over a period, and what each should close at.
///
/// ```html
/// <StockFlowView title="The dam" during="2024"
/// 	stocks=["Store"] flows=["Release"] from="DrawnFrom" to="FilledInto"
/// 	opening="Store.opening" closing="Store.closing" amount="Release.amount"
/// 	unit=["Store.unit", "Release.unit"] period=["Store.year", "Release.year"]/>
/// ```
///
/// - **A flow** holds the relationship [`from`](Self::from),
///   [`to`](Self::to) or both, each leading to a stock or a part of one. One
///   with a single end crosses the boundary, from or to a cloud, as does one
///   whose other end is no stock shown, which the caption counts.
/// - **A stock closes** at its opening, plus what came in, less what went
///   out ([`Balance`]). Where another number was reported the difference is
///   said to be unexplained, and never put down to a flow.
/// - **A number nobody knows** is drawn dotted and said to be unknown, never
///   read as zero, and leaves the balance incomplete.
/// - **Units are compared, never converted**: a flow in another than its
///   stock's leaves the balance incomplete. One saying none is in its
///   stock's.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(
	Element = Element::new("figure"),
	Classes = Classes::new([network_classes::NETWORK])
)]
pub struct StockFlowView {
	/// What it shows, its caption.
	pub title: SmolStr,
	/// The components that make an entity a stock, ie `Store`.
	pub stocks: Vec<SmolStr>,
	/// The components that make an entity a flow, ie `Release`.
	pub flows: Vec<SmolStr>,
	/// The relationship from a flow to the stock it leaves, ie `DrawnFrom`.
	pub from: Option<SmolStr>,
	/// The relationship from a flow to the stock it fills, ie `FilledInto`.
	pub to: Option<SmolStr>,
	/// What names a stock or a flow, the first of them it holds, its [`Name`]
	/// where unset.
	pub label: Vec<ComponentField>,
	/// What a stock held as the period began.
	pub opening: Option<ComponentField>,
	/// What a stock was reported to hold as it ended.
	pub closing: Option<ComponentField>,
	/// How much a flow moved.
	pub amount: Option<ComponentField>,
	/// What a stock or a flow is measured in, the first of them it holds.
	pub unit: Vec<ComponentField>,
	/// The period a stock or a flow is of, the first of them it holds.
	pub period: Vec<ComponentField>,
	/// The period shown. One of another is left out, and one saying none is
	/// counted in the caption.
	pub during: SmolStr,
	/// The key of the stock or flow selected, its name as a slug.
	pub select: SmolStr,
	/// The prop of its document [`select`](Self::select) is bound to, which
	/// its links set.
	pub prop: SmolStr,
}

impl ElementAttributes for StockFlowView {}

impl Default for StockFlowView {
	fn default() -> Self {
		Self {
			title: default(),
			stocks: default(),
			flows: default(),
			from: None,
			to: None,
			label: default(),
			opening: None,
			closing: None,
			amount: None,
			unit: default(),
			period: default(),
			during: default(),
			select: default(),
			prop: SmolStr::new_static("select"),
		}
	}
}

impl TypeInstaller for StockFlowView {
	fn install(app: &mut App) { Self::install_figure(app); }
}

impl Figure for StockFlowView {
	fn prop(&self) -> &SmolStr { &self.prop }

	fn draw(
		&self,
		world: &mut World,
		entity: Entity,
	) -> (Vec<ComponentId>, Result) {
		match StockFlow::read(world, entity, self) {
			Ok((read, watched)) => {
				(watched, StockFlowDraw::draw(world, entity, self, &read))
			}
			Err(err) => (Vec::new(), Err(err)),
		}
	}
}
