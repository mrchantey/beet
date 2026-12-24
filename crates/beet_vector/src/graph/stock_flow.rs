//! [`StockFlow`], a [`StockFlowView`]'s stocks and flows as read from the
//! world.
use super::network::Network;
use super::relation_reader::*;
use crate::prelude::*;
use bevy::ecs::component::ComponentId;
use bevy::ecs::world::EntityRef;

/// What a [`StockFlowView`] draws, sorted by key.
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct StockFlow {
	pub stocks: Vec<Stock>,
	pub flows: Vec<Flow>,
	/// How many flows have no end that is a stock here, and are not drawn.
	pub loose: usize,
	/// How many have one end that is a stock here and another that is not,
	/// drawn as crossing the boundary, since they moved this one all the same.
	pub beyond: usize,
	/// How many stocks and flows are of another period.
	pub elsewhen: usize,
	/// How many are drawn though they say no period.
	pub undated: usize,
}

/// An amount as held: a number, words that are none, or nothing.
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct Quantity {
	pub number: Option<f64>,
	/// What is written, where that is no number.
	pub words: Option<SmolStr>,
}

/// An entity holding one of [`StockFlowView::stocks`].
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Stock {
	/// What names it in an address.
	pub key: SmolStr,
	pub label: SmolStr,
	pub unit: Option<SmolStr>,
	pub opening: Quantity,
	pub reported: Quantity,
}

/// An entity holding one of [`StockFlowView::flows`], with at least one end.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Flow {
	/// What names it in an address.
	pub key: SmolStr,
	pub label: SmolStr,
	/// The stock it leaves, `None` from across the boundary.
	pub source: Option<usize>,
	/// The stock it fills, `None` to across the boundary.
	pub target: Option<usize>,
	pub amount: Quantity,
	pub unit: Option<SmolStr>,
}

/// Where one end of a flow leads.
enum FlowEnd {
	Stock(usize),
	Boundary,
	/// At what is no stock here.
	Beyond,
}

impl FlowEnd {
	/// The stock it is at.
	fn stock(&self) -> Option<usize> {
		match self {
			Self::Stock(stock) => Some(*stock),
			Self::Boundary | Self::Beyond => None,
		}
	}
}

impl StockFlow {
	/// Reads what `view`, on `entity`, names, answering it and every
	/// component it read.
	///
	/// # Errors
	/// Errors where the view names a type nothing registers, a relationship
	/// that is none, or flows with neither end.
	pub fn read(
		world: &mut World,
		entity: Entity,
		view: &StockFlowView,
	) -> Result<(Self, Vec<ComponentId>)> {
		if !view.flows.is_empty() && view.from.is_none() && view.to.is_none() {
			bevybail!(
				"a `StockFlowView` with `flows` names the relationship each \
				 leaves a stock by, `from`, fills one by, `to`, or both"
			);
		}
		// what is read
		let ids = |world: &mut World, names: &[SmolStr]| {
			names
				.iter()
				.map(|name| {
					ComponentField::parse(name)?.reader(world)?.id().xok()
				})
				.collect::<Result<Vec<_>>>()
		};
		let all = |world: &mut World, fields: &[ComponentField]| {
			fields
				.iter()
				.map(|field| field.reader(world))
				.collect::<Result<Vec<_>>>()
		};
		let (stock_ids, flow_ids) =
			(ids(world, &view.stocks)?, ids(world, &view.flows)?);
		let label = match view.label.is_empty() {
			true => vec![ComponentField::parse("Name")?.reader(world)?],
			false => all(world, &view.label)?,
		};
		let (unit, period) =
			(all(world, &view.unit)?, all(world, &view.period)?);
		let mut one = |field: &Option<ComponentField>| {
			field.as_ref().map(|field| field.reader(world)).transpose()
		};
		let opening = one(&view.opening)?;
		let closing = one(&view.closing)?;
		let amount = one(&view.amount)?;
		let mut relation = |name: &Option<SmolStr>| {
			name.as_ref()
				.map(|name| Relation::new(world, name))
				.transpose()
		};
		let (from, to) = (relation(&view.from)?, relation(&view.to)?);
		let watched = stock_ids
			.iter()
			.chain(&flow_ids)
			.copied()
			.chain(from.iter().chain(&to).map(|relation| relation.id))
			.chain(
				label
					.iter()
					.chain(&unit)
					.chain(&period)
					.chain(&opening)
					.chain(&closing)
					.chain(&amount)
					.map(ComponentReader::id),
			)
			.collect::<HashSet<_>>()
			.into_iter()
			.collect::<Vec<_>>();

		// who holds it, of the period shown
		let reach = Reach::of(world, entity);
		let mut read = Self::default();
		let mut holding = |world: &mut World, ids: &[ComponentId]| {
			let mut seen = HashSet::<Entity>::default();
			let mut held = Vec::new();
			for id in ids {
				for found in Reach::holding(world, *id) {
					if !reach.holds(world, found) || !seen.insert(found) {
						continue;
					}
					let said = period.text(world, world.entity(found));
					match said {
						_ if view.during.is_empty() => {}
						Some(said) if said != view.during => {
							read.elsewhen += 1;
							continue;
						}
						Some(_) => {}
						// one no field of the view asks is of every period
						None => {
							let entity = world.entity(found);
							let asked = period
								.iter()
								.any(|field| entity.contains_id(field.id()));
							read.undated += usize::from(asked);
						}
					}
					held.push(found);
				}
			}
			held
		};
		let stocks = holding(world, &stock_ids);
		let flows = holding(world, &flow_ids);
		let world = &*world;
		let name = |entity: EntityRef| {
			label
				.text(world, entity)
				.unwrap_or_else(|| "unnamed".into())
		};

		// stocks
		let mut found = stocks
			.into_iter()
			.map(|stock| {
				let held = world.entity(stock);
				let label = name(held);
				(stock, Stock {
					key: Network::slug(&label),
					label,
					unit: unit.text(world, held),
					opening: Quantity::read(&opening, world, held),
					reported: Quantity::read(&closing, world, held),
				})
			})
			.collect::<Vec<_>>();
		found.sort_by(|(_, a), (_, b)| {
			(&a.key, &a.label, &a.unit)
				.cmp(&(&b.key, &b.label, &b.unit))
				.then_with(|| a.opening.order(&b.opening))
				.then_with(|| a.reported.order(&b.reported))
		});
		let index = found
			.iter()
			.enumerate()
			.map(|(position, (entity, _))| (*entity, position))
			.collect::<HashMap<_, _>>();
		read.stocks = found.into_iter().map(|(_, stock)| stock).collect();

		// flows, each between the stocks its ends are part of
		let end = |relation: &Option<Relation>, flow: EntityRef| match relation
			.as_ref()
			.and_then(|relation| relation.reflect.target(flow))
		{
			Some(end) => Reach::part_of(world, end, &index)
				.map_or(FlowEnd::Beyond, FlowEnd::Stock),
			None => FlowEnd::Boundary,
		};
		for flow in flows {
			let held = world.entity(flow);
			let (source, target) = (end(&from, held), end(&to, held));
			let (is_beyond, source, target) = (
				matches!(source, FlowEnd::Beyond)
					|| matches!(target, FlowEnd::Beyond),
				source.stock(),
				target.stock(),
			);
			if source.is_none() && target.is_none() {
				read.loose += 1;
				continue;
			}
			read.beyond += is_beyond as usize;
			let label = name(held);
			read.flows.push(Flow {
				key: Network::slug(&label),
				label,
				source,
				target,
				amount: Quantity::read(&amount, world, held),
				unit: unit.text(world, held),
			});
		}
		read.flows.sort_by(|a, b| {
			(&a.key, &a.label, a.source, a.target, &a.unit)
				.cmp(&(&b.key, &b.label, b.source, b.target, &b.unit))
				.then_with(|| a.amount.order(&b.amount))
		});
		Network::part_keys(
			read.stocks
				.iter_mut()
				.map(|stock| &mut stock.key)
				.chain(read.flows.iter_mut().map(|flow| &mut flow.key)),
			'-',
		);
		(read, watched).xok()
	}

	/// The flows into the stock numbered `stock`, then those out of it.
	pub fn through(&self, stock: usize) -> (Vec<&Flow>, Vec<&Flow>) {
		(
			self.flows
				.iter()
				.filter(|flow| flow.target == Some(stock))
				.collect(),
			self.flows
				.iter()
				.filter(|flow| flow.source == Some(stock))
				.collect(),
		)
	}

	/// The balance of the stock numbered `stock`, a flow in another unit one
	/// nobody knows in this one.
	pub fn balance(&self, stock: usize) -> Balance {
		let held = &self.stocks[stock];
		let (inflows, outflows) = self.through(stock);
		let numbers = |flows: Vec<&Flow>| {
			flows
				.into_iter()
				.map(|flow| flow.amount.number.filter(|_| flow.fits(held)))
				.collect()
		};
		Balance {
			opening: held.opening.number,
			inflows: numbers(inflows),
			outflows: numbers(outflows),
			reported: held.reported.number,
		}
	}
}

impl Flow {
	/// Whether it is measured in what `stock` is, one saying nothing taken
	/// to be.
	pub fn fits(&self, stock: &Stock) -> bool {
		self.unit.is_none() || self.unit == stock.unit
	}

	/// How much it moved as words, ie `8 ML`, in `stock`'s unit where it
	/// says none.
	pub fn amount_words(&self, stock: &Stock) -> String {
		self.amount
			.words(self.unit.as_ref().or(stock.unit.as_ref()))
	}
}

impl Quantity {
	/// What `reader` reads of `entity`.
	fn read(
		reader: &Option<ComponentReader>,
		world: &World,
		entity: EntityRef,
	) -> Self {
		let text = reader.text(world, entity);
		let number = text
			.as_ref()
			.and_then(|text| text.parse::<f64>().ok())
			.filter(|number| number.is_finite());
		Self {
			words: text.filter(|_| number.is_none()),
			number,
		}
	}

	/// This as words, `unknown` where it is no number, beside what is
	/// written instead.
	pub fn words(&self, unit: Option<&SmolStr>) -> String {
		match (self.number, &self.words) {
			(Some(number), _) => Self::with_unit(number, unit),
			(None, Some(words)) => format!("unknown ({words})"),
			(None, None) => "unknown".into(),
		}
	}

	/// `number` of `unit`.
	pub fn with_unit(number: f64, unit: Option<&SmolStr>) -> String {
		match unit {
			Some(unit) => format!("{number} {unit}"),
			None => number.to_string(),
		}
	}

	/// An order telling any two apart, so what is drawn never shows the
	/// order it was spawned in.
	fn order(&self, other: &Self) -> core::cmp::Ordering {
		let key = |held: &Self| held.number.unwrap_or(f64::NEG_INFINITY);
		key(self)
			.total_cmp(&key(other))
			.then_with(|| self.words.cmp(&other.words))
	}
}
