//! [`StockFlowDraw`], stocks and flows as a picture, a table of balances and
//! a list.
use super::figure_style::*;
use super::figure_tag::*;
use super::stock_flow::*;
use super::view_address::ViewAddress;
use super::word_room::WordRoom;
use crate::prelude::*;

/// Everything drawn beneath a [`StockFlowView`], built from one reading of it.
pub(super) struct StockFlowDraw<'a> {
	view: &'a StockFlowView,
	read: &'a StockFlow,
	/// Each stock's.
	balances: Vec<Balance>,
	/// Where a link leads, `None` where nothing reads an address.
	address: Option<ViewAddress>,
}

impl<'a> StockFlowDraw<'a> {
	/// How large the cloud at the boundary is.
	const CLOUD: Vec2 = Vec2::new(44., 28.);

	/// Draws `read` beneath `entity`, the `view` it was read by.
	///
	/// # Errors
	/// Errors where a line is no path.
	pub fn draw(
		world: &mut World,
		entity: Entity,
		view: &'a StockFlowView,
		read: &'a StockFlow,
	) -> Result {
		let draw = Self {
			balances: (0..read.stocks.len())
				.map(|stock| read.balance(stock))
				.collect(),
			address: ViewAddress::of(world, entity, &view.prop, Value::str("")),
			view,
			read,
		};
		let mut figure = Tag { world, entity };
		draw.caption(&mut figure);
		if !read.stocks.is_empty() {
			draw.svg(&mut figure)?;
			let mut said = figure.said();
			draw.table(&mut said);
			draw.list(&mut said);
		}
		Ok(())
	}

	/// The title, the period, how much is shown and what is not.
	fn caption(&self, figure: &mut Tag) {
		let mut caption = figure.tag("figcaption");
		if !self.view.title.is_empty() {
			caption.tag("strong").text(self.view.title.clone());
			caption.text(" ");
		}
		if !self.view.during.is_empty() {
			caption.text(format!("{}. ", self.view.during));
		}
		if self.read.stocks.is_empty() {
			caption.text("Nothing here to draw.");
			return;
		}
		let mut said = format!(
			"{} and {}.",
			count(self.read.stocks.len(), "stock"),
			count(self.read.flows.len(), "flow")
		);
		let incomplete = self
			.balances
			.iter()
			.filter(|balance| balance.close().is_none())
			.count();
		if incomplete > 0 {
			said.push_str(&format!(
				" {} incomplete.",
				is_are(incomplete, "balance")
			));
		}
		if self.read.beyond > 0 {
			said.push_str(&format!(
				" {} more than what is shown, drawn as crossing the boundary.",
				match self.read.beyond {
					1 => "1 flow joins".to_string(),
					beyond => format!("{beyond} flows join"),
				}
			));
		}
		if self.read.loose > 0 {
			said.push_str(&format!(
				" {} more with no stock at either end.",
				count(self.read.loose, "flow")
			));
		}
		if self.read.elsewhen > 0 {
			said.push_str(&format!(
				" {} of another period and left out.",
				is_are(self.read.elsewhen, "entry")
			));
		}
		if self.read.undated > 0 {
			said.push_str(&format!(
				" {} shown though saying no period.",
				is_are(self.read.undated, "entry")
			));
		}
		caption.text(said);
	}

	/// The picture: pipes, clouds, then boxes and words on top.
	fn svg(&self, figure: &mut Tag) -> Result {
		let stocks = self.read.stocks.len();
		let boxes = (0..stocks)
			.map(|stock| self.stock_box(stock))
			.collect::<Vec<_>>();
		// each flow across the boundary has a cloud of its own
		let mut sizes = boxes.iter().map(|held| held.size).collect::<Vec<_>>();
		let links = self
			.read
			.flows
			.iter()
			.map(|flow| {
				let mut end = |stock: Option<usize>| {
					stock.unwrap_or_else(|| {
						sizes.push(Self::CLOUD);
						sizes.len() - 1
					})
				};
				(end(flow.source), end(flow.target))
			})
			.collect::<Vec<_>>();
		let words =
			self.read
				.flows
				.iter()
				.map(|flow| {
					MarkBox::new(&flow.label, [
						flow.amount_words(self.beside(flow))
					])
				})
				.collect::<Vec<_>>();
		let graph = Graph::new(sizes.len(), links);
		let layout = GraphLayout::with_clusters(
			&graph,
			&sizes,
			&words.iter().map(|word| word.size).collect::<Vec<_>>(),
			&vec![None; sizes.len()],
		);
		let places = layout
			.nodes
			.iter()
			.zip(&sizes)
			.map(|(place, size)| Rect::from_center_size(*place, *size))
			.collect::<Vec<_>>();
		let routes = LinkRoute::fan(graph.links(), &places);
		// each flow's words beside its valve, below or to the right of it
		// where there is room
		let mut room = WordRoom::new(&places, &routes);
		let words_at = routes
			.iter()
			.zip(&words)
			.map(|(route, word)| {
				let across = route.ahead().perp();
				let across = match across.y < -0.01 || across.x < -0.99 {
					true => -across,
					false => across,
				};
				room.take(
					word.size,
					WordRoom::beside(route, word.size, 4., across),
				)
			})
			.collect::<Vec<_>>();
		let bounds = places
			.iter()
			.chain(&words_at)
			.copied()
			.chain(routes.iter().map(LinkRoute::bounds))
			.fold(Rect::from_corners(Vec2::ZERO, layout.size), |all, held| {
				all.union(held)
			});
		let mut svg = figure.picture(bounds);
		for (flow, route) in self.read.flows.iter().zip(&routes) {
			self.pipe(&mut svg, flow, route)?;
		}
		for place in &places[stocks..] {
			svg.child((
				PathShape {
					data: PathData::parse(
						"M-14 12A9 9 0 0 1 -15 -5A10 10 0 0 1 3 -9\
						 A8 8 0 0 1 16 -3A8 8 0 0 1 14 12Z",
					)?,
				},
				Transform::from_translation(place.center().extend(0.)),
			))
			.classes([network_classes::CLOUD]);
		}
		for (index, (held, area)) in boxes.iter().zip(&places).enumerate() {
			let stock = &self.read.stocks[index];
			let state = self.state(self.stock_near(index), &stock.key);
			let balance = &self.balances[index];
			let kind = match (balance.close(), balance.difference()) {
				(None, _) => Some(network_classes::INCOMPLETE),
				(_, Some(difference)) if difference != 0. => {
					Some(network_classes::UNEXPLAINED)
				}
				_ => None,
			};
			let mut anchor = svg.anchor(self.href(&stock.key));
			anchor.tag("title").text(format!(
				"{}: {}",
				stock.label,
				self.balance_words(index)
			));
			anchor.rect(
				area.center(),
				area.size(),
				2.,
				[network_classes::NODE]
					.into_iter()
					.chain(kind)
					.chain(state.clone()),
			);
			anchor.lines(held, area.center(), state);
		}
		for ((flow, held), area) in
			self.read.flows.iter().zip(&words).zip(&words_at)
		{
			svg.lines(held, area.center(), self.flow_state(flow));
		}
		Ok(())
	}

	/// The stock whose unit a flow saying none is in.
	fn beside(&self, flow: &Flow) -> &Stock {
		let stock = flow.target.or(flow.source).expect("a flow has an end");
		&self.read.stocks[stock]
	}

	/// The box of the stock numbered `index`, its balance in short beneath
	/// its name.
	fn stock_box(&self, index: usize) -> MarkBox {
		let (stock, balance) =
			(&self.read.stocks[index], &self.balances[index]);
		let unit = stock.unit.as_ref();
		let number = |number: f64| Quantity::with_unit(number, unit);
		let mut notes = vec![
			format!("opened at {}", stock.opening.words(unit)),
			match balance.close() {
				Some(close) => format!("closes at {}", number(close)),
				None => "incomplete".into(),
			},
		];
		if let Some(reported) = balance.reported
			&& balance.close() != Some(reported)
		{
			notes.push(format!("reported {}", number(reported)));
		}
		if let (Some(_), Some(difference)) =
			(balance.close(), balance.difference())
			&& difference != 0.
		{
			notes.push(format!("{} unexplained", number(difference)));
		}
		MarkBox::new(&stock.label, notes)
	}

	/// One flow: a pipe with a valve, or a dotted line where nobody knows how
	/// much moved.
	fn pipe(&self, svg: &mut Tag, flow: &Flow, route: &LinkRoute) -> Result {
		let state = self.flow_state(flow);
		let mut anchor = svg.anchor(self.href(&flow.key));
		anchor.tag("title").text(self.flow_words(flow));
		let tone = tone_class(0);
		match flow.amount.number {
			Some(_) => {
				anchor.line(
					route,
					[network_classes::PIPE].into_iter().chain(state.clone()),
				)?;
				anchor.line(
					route,
					[network_classes::PIPE_INSIDE]
						.into_iter()
						.chain(state.clone()),
				)?;
			}
			None => anchor.line(
				route,
				[tone.clone(), dash_class(None)]
					.into_iter()
					.chain(state.clone()),
			)?,
		}
		anchor.arrow(
			route,
			ArrowShape::Triangle,
			[tone].into_iter().chain(state.clone()),
		)?;
		// two triangles meeting on the middle of the line
		let (middle, ahead) = (route.middle(), route.ahead());
		let point = |along: f32, across: f32| {
			let point = middle + ahead * along + ahead.perp() * across;
			format!("{} {}", point.x, point.y)
		};
		anchor
			.child(PathShape {
				data: PathData::parse(&format!(
					"M{}L{}L{}L{}Z",
					point(-9., -8.),
					point(9., 8.),
					point(9., -8.),
					point(-9., 8.)
				))?,
			})
			.classes([network_classes::VALVE].into_iter().chain(state));
		Ok(())
	}

	/// Each stock's balance, a row each.
	fn table(&self, said: &mut Tag) {
		let mut table = said.tag("table");
		let mut head = table.tag("thead");
		let mut row = head.tag("tr");
		for heading in [
			"Stock",
			"Opened at",
			"In",
			"Out",
			"Closes at",
			"Reported",
			"Unexplained",
		] {
			row.tag("th").text(heading);
		}
		let mut body = table.tag("tbody");
		for (index, (stock, balance)) in
			self.read.stocks.iter().zip(&self.balances).enumerate()
		{
			let unit = stock.unit.as_ref();
			let number = |number: f64| Quantity::with_unit(number, unit);
			let (inflows, outflows) = self.read.through(index);
			// a sum of what is known, saying what is not
			let sum = |sum: f64, flows: &[&Flow]| {
				let unknown = flows
					.iter()
					.filter(|flow| {
						flow.amount.number.is_none() || !flow.fits(stock)
					})
					.count();
				match (unknown, unknown == flows.len()) {
					(0, _) => number(sum),
					(_, true) => "unknown".into(),
					(unknown, false) => {
						format!("{} and {unknown} unknown", number(sum))
					}
				}
			};
			let mut row = body.tag("tr");
			row.tag("th").link(self.href(&stock.key), &stock.label);
			for text in [
				stock.opening.words(unit),
				sum(balance.inflow(), &inflows),
				sum(balance.outflow(), &outflows),
				balance.close().map_or("incomplete".into(), number),
				match stock.reported == Quantity::default() {
					true => "not reported".into(),
					false => stock.reported.words(unit),
				},
				match (balance.close(), balance.difference()) {
					(None, _) => "incomplete".into(),
					(_, Some(difference)) => number(difference),
					(_, None) => "not known".into(),
				},
			] {
				row.tag("td").text(text);
			}
		}
	}

	/// Each stock's balance as a sentence, and each flow as one.
	fn list(&self, said: &mut Tag) {
		let mut list = said.tag("ul");
		for (index, stock) in self.read.stocks.iter().enumerate() {
			let mut item = list.tag("li");
			item.tag("strong").text(stock.label.clone());
			item.text(format!(" {}", self.balance_words(index)));
		}
		for flow in &self.read.flows {
			let mut item = list.tag("li");
			item.link(self.href(&flow.key), &self.flow_words(flow));
		}
	}

	/// The balance of the stock numbered `index` as a sentence.
	fn balance_words(&self, index: usize) -> String {
		let (stock, balance) =
			(&self.read.stocks[index], &self.balances[index]);
		let unit = stock.unit.as_ref();
		let number = |number: f64| Quantity::with_unit(number, unit);
		if let Some(close) = balance.close() {
			let worked = format!(
				"opened at {}, {} in and {} out, so it closes at {}",
				number(balance.opening.unwrap_or_default()),
				number(balance.inflow()),
				number(balance.outflow()),
				number(close)
			);
			return match (balance.reported, balance.difference()) {
				(Some(_), Some(0.)) => format!("{worked}, as reported."),
				(Some(reported), Some(difference)) => format!(
					"{worked}. It was reported at {}, leaving {} unexplained.",
					number(reported),
					number(difference)
				),
				_ => format!("{worked}."),
			};
		}
		// what is missing, by name
		let (inflows, outflows) = self.read.through(index);
		let missing = balance
			.opening
			.is_none()
			.then(|| "what it opened at".to_string())
			.into_iter()
			.chain(inflows.into_iter().chain(outflows).filter_map(
				|flow| match (flow.amount.number, flow.fits(stock)) {
					(None, _) => Some(format!("how much {} moved", flow.label)),
					(Some(_), false) => Some(format!(
						"what the {} of {} is in {}",
						flow.amount_words(stock),
						flow.label,
						unit.map_or("its unit", |unit| unit.as_str())
					)),
					_ => None,
				},
			))
			.collect::<Vec<_>>()
			.join(", and ");
		let mut said = format!("is incomplete, not knowing {missing}.");
		if let Some(known) = balance.known() {
			said.push_str(&format!(
				" What is known comes to {}",
				number(known)
			));
			match (balance.reported, balance.difference()) {
				(Some(reported), Some(difference)) => said.push_str(&format!(
					" and {} was reported. The difference of {} is what is \
						 missing, or is unexplained, or is some of each.",
					number(reported),
					number(difference)
				)),
				_ => said.push('.'),
			}
		}
		said
	}

	/// `flow` as a sentence, ie `Rain into The dam from outside, 12 ML`.
	fn flow_words(&self, flow: &Flow) -> String {
		let name = |stock: usize| &self.read.stocks[stock].label;
		let way = match (flow.source, flow.target) {
			(Some(source), Some(target)) => {
				format!("from {} to {}", name(source), name(target))
			}
			(Some(source), None) => {
				format!("out of {} to outside", name(source))
			}
			(None, Some(target)) => {
				format!("into {} from outside", name(target))
			}
			(None, None) => unreachable!("a flow has an end"),
		};
		format!(
			"{} {way}, {}",
			flow.label,
			flow.amount_words(self.beside(flow))
		)
	}

	/// Whether the stock numbered `index` is at an end of the flow selected.
	fn stock_near(&self, index: usize) -> bool {
		self.read.flows.iter().any(|flow| {
			flow.key == self.view.select
				&& (flow.source == Some(index) || flow.target == Some(index))
		})
	}

	/// The class saying how `flow` stands to what is selected.
	fn flow_state(&self, flow: &Flow) -> Vec<ClassName> {
		let near = [flow.source, flow.target]
			.into_iter()
			.flatten()
			.any(|stock| self.read.stocks[stock].key == self.view.select);
		self.state(near, &flow.key)
	}

	/// The class saying how what is called `key` stands to what is selected,
	/// `near` where they touch.
	fn state(&self, near: bool, key: &SmolStr) -> Vec<ClassName> {
		let select = &self.view.select;
		let is_held = self
			.read
			.stocks
			.iter()
			.map(|stock| &stock.key)
			.chain(self.read.flows.iter().map(|flow| &flow.key))
			.any(|held| held == select);
		match (is_held, key == select, near) {
			(false, _, _) | (true, false, true) => Vec::new(),
			(true, true, _) => vec![network_classes::SELECTED],
			(true, false, false) => vec![network_classes::FADED],
		}
	}

	/// The link selecting `key`, or nothing where it already is.
	fn href(&self, key: &SmolStr) -> Option<String> {
		let select = match *key == self.view.select {
			true => "",
			false => key.as_str(),
		};
		self.address
			.as_ref()
			.map(|address| address.href(Value::str(select)))
	}
}

/// `number` of `what` with its verb, ie `1 balance is` and `2 entries are`.
fn is_are(number: usize, what: &str) -> String {
	match (number, what.strip_suffix('y')) {
		(1, _) => format!("1 {what} is"),
		(_, Some(stem)) => format!("{number} {stem}ies are"),
		(_, None) => format!("{number} {what}s are"),
	}
}
