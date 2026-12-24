//! [`CausalLoopDraw`], what moves what as a picture for each explanation, its
//! loops and its links as lists.
use super::figure_style::*;
use super::figure_tag::*;
use super::network::*;
use super::view_address::ViewAddress;
use super::word_room::WordRoom;
use crate::prelude::*;

/// Everything drawn beneath a [`CausalLoopView`], built from one reading of
/// it.
pub(super) struct CausalLoopDraw<'a> {
	view: &'a CausalLoopView,
	nodes: &'a [NetworkNode],
	/// Every link, whichever explanation it is part of.
	links: Vec<CausalLink>,
	/// How many have an end that is not here.
	loose: usize,
	/// Where a link leads, `None` where nothing reads an address.
	address: Option<ViewAddress>,
}

/// One node moving another.
struct CausalLink {
	source: usize,
	target: usize,
	sign: Option<LinkSign>,
	/// What is written of its sign, where that says neither.
	unread: Option<SmolStr>,
	delay: Option<Delay>,
	explanation: Option<SmolStr>,
}

/// How late a link acts.
enum Delay {
	/// Late, nobody saying by how long.
	Some,
	For(SmolStr),
}

/// One explanation and the loops it makes.
struct Panel {
	explanation: Option<SmolStr>,
	/// Its links, by their number among all of them.
	links: Vec<usize>,
	loops: Vec<PanelLoop>,
	/// Whether there are more loops than are listed.
	more: bool,
}

/// One loop of a [`Panel`].
struct PanelLoop {
	/// What names it in an address, ie `r1`.
	key: SmolStr,
	/// What names it to a person, ie `R1`, `None` for one of unknown kind.
	name: Option<SmolStr>,
	kind: Option<LoopKind>,
	/// The links it follows, by their number among all of them.
	links: Vec<usize>,
}

impl<'a> CausalLoopDraw<'a> {
	/// The most loops listed of one explanation, the shortest of them.
	const MAX_LOOPS: usize = 24;

	/// Draws `network`, its links' sign, delay and explanation read beside
	/// it, beneath `entity`, the `view` it was read by.
	///
	/// # Errors
	/// Errors where a line is no path.
	pub fn draw(
		world: &mut World,
		entity: Entity,
		view: &'a CausalLoopView,
		network: &'a Network,
	) -> Result {
		let draw = Self {
			links: network.links.iter().map(CausalLink::new).collect(),
			nodes: &network.nodes,
			loose: network.loose,
			address: ViewAddress::of(world, entity, &view.prop, Value::str("")),
			view,
		};
		let explanations = draw
			.links
			.iter()
			.filter_map(|link| link.explanation.clone())
			.collect::<alloc::collections::BTreeSet<_>>();
		let panels = match explanations.is_empty() {
			true => vec![draw.panel(None)],
			false => explanations
				.into_iter()
				.map(|explanation| draw.panel(Some(explanation)))
				.collect(),
		};
		let mut figure = Tag { world, entity };
		draw.caption(&mut figure, &panels);
		if draw.nodes.is_empty() {
			return Ok(());
		}
		let (places, size) = draw.places();
		let mut beside = figure.tag("div").classes([network_classes::PANELS]);
		for panel in &panels {
			let mut section = beside.tag("section");
			if let Some(explanation) = &panel.explanation {
				section
					.tag("p")
					.tag("strong")
					.text(format!("Explanation: {explanation}"));
			}
			draw.svg(&mut section, panel, &places, size)?;
			draw.said(&mut section, panel);
		}
		Ok(())
	}

	/// The links of `explanation` and the loops they make.
	fn panel(&self, explanation: Option<SmolStr>) -> Panel {
		let links = self
			.links
			.iter()
			.enumerate()
			.filter(|(_, link)| {
				link.explanation.is_none() || link.explanation == explanation
			})
			.map(|(index, _)| index)
			.collect::<Vec<_>>();
		let graph = Graph::new(
			self.nodes.len(),
			links
				.iter()
				.map(|link| {
					(self.links[*link].source, self.links[*link].target)
				})
				.collect(),
		);
		let (found, more) = LinkLoop::find(&graph, Self::MAX_LOOPS);
		// each kind numbered as it comes
		let mut counts = [0; 3];
		let prefix = explanation
			.as_ref()
			.map(|explanation| format!("{}~", Network::slug(explanation)))
			.unwrap_or_default();
		let loops = found
			.into_iter()
			.map(|held| {
				let links = held
					.links
					.into_iter()
					.map(|link| links[link])
					.collect::<Vec<_>>();
				let kind = LoopKind::of(
					links.iter().map(|link| self.links[*link].sign),
				);
				let count = match kind {
					Some(LoopKind::Reinforcing) => &mut counts[0],
					Some(LoopKind::Balancing) => &mut counts[1],
					None => &mut counts[2],
				};
				*count += 1;
				let name = kind.map(|kind| format!("{}{count}", kind.letter()));
				let key = match &name {
					Some(name) => name.to_lowercase(),
					None => format!("loop-{count}"),
				};
				PanelLoop {
					key: format!("{prefix}{key}").into(),
					name: name.map(SmolStr::from),
					kind,
					links,
				}
			})
			.collect();
		Panel {
			explanation,
			links,
			loops,
			more,
		}
	}

	/// The title, how much is shown and how its marks are read.
	fn caption(&self, figure: &mut Tag, panels: &[Panel]) {
		let mut caption = figure.tag("figcaption");
		if !self.view.title.is_empty() {
			caption.tag("strong").text(self.view.title.clone());
			caption.text(" ");
		}
		if self.nodes.is_empty() {
			caption.text("Nothing here to draw.");
			return;
		}
		let mut said = format!(
			"{} and {}.",
			count(self.nodes.len(), "node"),
			count(self.links.len(), "link")
		);
		if panels.len() > 1 {
			said.push_str(&format!(
				" {} side by side, laid out alike.",
				count(panels.len(), "explanation")
			));
		}
		if self.loose > 0 {
			said.push_str(&format!(
				" {} more with an end that is not here.",
				count(self.loose, "link")
			));
		}
		said.push_str(
			" + moves the same way, − the opposite way, ? nobody knows which.",
		);
		if self.links.iter().any(|link| link.delay.is_some()) {
			said.push_str(" Two strokes across a line are a delay.");
		}
		caption.text(said);
	}

	/// The box of each node.
	fn boxes(&self) -> Vec<MarkBox> {
		self.nodes
			.iter()
			.map(|node| MarkBox::new(&node.label, []))
			.collect()
	}

	/// Where each node sits, by every link, so all explanations are laid out
	/// alike, and the plane they are on.
	fn places(&self) -> (Vec<Rect>, Vec2) {
		let sizes = self
			.boxes()
			.into_iter()
			.map(|held| held.size)
			.collect::<Vec<_>>();
		let graph = Graph::new(
			self.nodes.len(),
			self.links
				.iter()
				.map(|link| (link.source, link.target))
				.collect(),
		);
		// room for a sign and a delay on every line
		let words = self
			.links
			.iter()
			.map(|link| match &link.delay {
				Some(Delay::For(words)) => {
					Vec2::new(MarkBox::width(words, 11.).max(44.), 44.)
				}
				_ => Vec2::splat(44.),
			})
			.collect::<Vec<_>>();
		let layout = GraphLayout::with_clusters(&graph, &sizes, &words, &vec![
				None;
				sizes
					.len()
			]);
		let places = layout
			.nodes
			.iter()
			.zip(&sizes)
			.map(|(place, size)| Rect::from_center_size(*place, *size))
			.collect();
		(places, layout.size)
	}

	/// The picture of `panel`.
	fn svg(
		&self,
		section: &mut Tag,
		panel: &Panel,
		places: &[Rect],
		size: Vec2,
	) -> Result {
		// routed among every explanation's, so one shared is drawn alike
		let routes = LinkRoute::ring(
			&self
				.links
				.iter()
				.map(|link| (link.source, link.target))
				.collect::<Vec<_>>(),
			places,
		);
		let mut room = WordRoom::new(places, &routes);
		// a sign by the tip of its line, on the side it bows to where there
		// is room
		let signs = routes
			.iter()
			.map(|route| {
				room.take(
					Vec2::splat(13.),
					[18., 26., 34.].into_iter().flat_map(|back| {
						[13., -13.].map(|aside| route.by_tip(back, aside))
					}),
				)
			})
			.collect::<Vec<_>>();
		let delays = self
			.links
			.iter()
			.zip(&routes)
			.enumerate()
			.filter_map(|(index, (link, route))| {
				let Some(Delay::For(words)) = &link.delay else {
					return None;
				};
				let size = Vec2::new(MarkBox::width(words, 11.), 14.);
				let places =
					WordRoom::beside(route, size, 8., route.ahead().perp());
				Some((index, words, room.take(size, places)))
			})
			.filter(|(index, ..)| panel.links.contains(index))
			.collect::<Vec<_>>();
		let bounds = routes
			.iter()
			.map(|route| route.bounds().inflate(12.))
			.chain(delays.iter().map(|(_, _, area)| *area))
			.fold(Rect::from_corners(Vec2::ZERO, size), |all, held| {
				all.union(held)
			});
		let mut svg = section.picture(bounds);
		for index in &panel.links {
			let sign = signs[*index].center();
			self.link(&mut svg, panel, *index, &routes[*index], sign)?;
		}
		for (index, words, area) in &delays {
			svg.word(
				(*words).clone(),
				area.center(),
				self.state(panel, *index),
			);
		}
		for (index, (held, area)) in self.boxes().iter().zip(places).enumerate()
		{
			// one no link of this explanation touches, or no part of the
			// loop selected
			let touched = |links: &[usize]| {
				links.iter().any(|link| {
					let link = &self.links[*link];
					link.source == index || link.target == index
				})
			};
			let is_faded = match self.selected(panel) {
				Some(selected) => !touched(&selected.links),
				None => {
					panel.explanation.is_some()
						&& !touched(&panel.links)
						&& touched(&(0..self.links.len()).collect::<Vec<_>>())
				}
			};
			let state = is_faded
				.then_some(network_classes::FADED)
				.into_iter()
				.collect::<Vec<_>>();
			let mut group = svg.tag("g");
			group.tag("title").text(self.nodes[index].label.clone());
			group.rect(
				area.center(),
				area.size(),
				8.,
				[network_classes::NODE].into_iter().chain(state.clone()),
			);
			group.lines(held, area.center(), state);
		}
		self.loop_names(&mut svg, panel, &routes, room);
		Ok(())
	}

	/// The name of each loop in the middle of it, or as near as there is
	/// `room`. One of unknown kind has none, the sign that would decide it
	/// marked on its line.
	fn loop_names(
		&self,
		svg: &mut Tag,
		panel: &Panel,
		routes: &[LinkRoute],
		mut room: WordRoom,
	) {
		for held in &panel.loops {
			let Some(name) = &held.name else {
				continue;
			};
			let middle =
				held.links
					.iter()
					.map(|link| routes[*link].middle())
					.sum::<Vec2>() / held.links.len() as f32;
			let place = room
				.take(Vec2::new(22., 15.), WordRoom::around(middle))
				.center();
			let is_faded = self
				.selected(panel)
				.is_some_and(|selected| selected.key != held.key);
			let mut anchor = svg.anchor(self.href(&held.key));
			anchor.tag("title").text(self.loop_words(held));
			anchor.word(
				name.clone(),
				place,
				[network_classes::LOOP]
					.into_iter()
					.chain(is_faded.then_some(network_classes::FADED)),
			);
		}
	}

	/// One link: its line, arrowhead, `sign` where it is written and delay.
	fn link(
		&self,
		svg: &mut Tag,
		panel: &Panel,
		index: usize,
		route: &LinkRoute,
		sign: Vec2,
	) -> Result {
		let link = &self.links[index];
		let (tone, name) = match link.sign {
			Some(LinkSign::Same) => (0, "sign-same"),
			Some(LinkSign::Opposite) => (1, "sign-opposite"),
			None => (2, "sign-unknown"),
		};
		let classes = [tone_class(tone), ClassName::new_static(name)]
			.into_iter()
			.chain(self.state(panel, index))
			.collect::<Vec<_>>();
		let mut group = svg.tag("g");
		group.tag("title").text(self.link_words(link));
		group.line(
			route,
			classes
				.iter()
				.cloned()
				.chain(link.sign.is_none().then(|| dash_class(None))),
		)?;
		group.arrow(route, ArrowShape::Triangle, classes.clone())?;
		if link.delay.is_some() {
			let (middle, ahead) = (route.middle(), route.ahead());
			let stroke = |along: f32| {
				let place = middle + ahead * along;
				let side = ahead.perp() * 8.;
				let (from, to) = (place - side, place + side);
				format!("M{} {}L{} {}", from.x, from.y, to.x, to.y)
			};
			group
				.child(PathShape {
					data: PathData::parse(&format!(
						"{}{}",
						stroke(-3.),
						stroke(3.)
					))?,
				})
				.classes(classes.into_iter().chain([network_classes::DELAY]));
		}
		group.word(
			link.sign.map_or("?", |sign| sign.mark()),
			sign,
			[network_classes::SIGN]
				.into_iter()
				.chain(self.state(panel, index)),
		);
		Ok(())
	}

	/// The loops of `panel` and its links as sentences.
	fn said(&self, section: &mut Tag, panel: &Panel) {
		let mut said = section.said();
		let mut list = said.tag("ul");
		if panel.loops.is_empty() {
			list.tag("li").text("No loops.");
		}
		for held in &panel.loops {
			let mut item = list.tag("li");
			item.link(self.href(&held.key), &self.loop_words(held));
			if self
				.selected(panel)
				.is_some_and(|selected| selected.key == held.key)
			{
				item.text(", selected");
			}
		}
		if panel.more {
			list.tag("li").text(format!(
				"There are more loops, longer than these {}.",
				Self::MAX_LOOPS
			));
		}
		let mut links = said.tag("ul");
		for index in &panel.links {
			links.tag("li").text(self.link_words(&self.links[*index]));
		}
	}

	/// `held` as a sentence: its kind and the nodes it passes, or what would
	/// decide its kind.
	fn loop_words(&self, held: &PanelLoop) -> String {
		let name = |node: usize| self.nodes[node].label.as_str();
		let first = name(self.links[held.links[0]].source);
		let way = held
			.links
			.iter()
			.map(|link| name(self.links[*link].source))
			.chain([first])
			.collect::<Vec<_>>()
			.join(" → ");
		match (&held.name, held.kind) {
			(Some(name), Some(kind)) => {
				format!("{name}, {}: {way}", kind.name())
			}
			_ => format!(
				"A loop of unknown kind: {way}. Nobody knows which way {}",
				held.links
					.iter()
					.map(|link| &self.links[*link])
					.filter(|link| link.sign.is_none())
					.map(|link| format!(
						"{} moves {}",
						name(link.source),
						name(link.target)
					))
					.collect::<Vec<_>>()
					.join(", or ")
			),
		}
	}

	/// `link` as a sentence, ie `More rain, more runoff, after a day`.
	fn link_words(&self, link: &CausalLink) -> String {
		let name = |node: usize| &self.nodes[node].label;
		let (source, target) = (name(link.source), name(link.target));
		let mut said = match (link.sign, &link.unread) {
			(Some(LinkSign::Same), _) => {
				format!("More {source}, more {target}")
			}
			(Some(LinkSign::Opposite), _) => {
				format!("More {source}, less {target}")
			}
			(None, None) => {
				format!("{source} moves {target}, nobody knows which way")
			}
			(None, Some(unread)) => format!(
				"{source} moves {target}, nobody knows which way ({unread})"
			),
		};
		match &link.delay {
			Some(Delay::Some) => said.push_str(", after a delay"),
			Some(Delay::For(words)) => {
				said.push_str(&format!(", after {words}"))
			}
			None => {}
		}
		said
	}

	/// The loop of `panel` selected.
	fn selected<'p>(&self, panel: &'p Panel) -> Option<&'p PanelLoop> {
		panel.loops.iter().find(|held| held.key == self.view.select)
	}

	/// The class saying how the link numbered `index` stands to the loop
	/// selected.
	fn state(&self, panel: &Panel, index: usize) -> Option<ClassName> {
		self.selected(panel).map(|selected| {
			match selected.links.contains(&index) {
				true => network_classes::SELECTED,
				false => network_classes::FADED,
			}
		})
	}

	/// The link selecting the loop `key`, or nothing where it already is.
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

impl CausalLink {
	/// `link` with the sign, delay and explanation it says, in turn.
	fn new(link: &NetworkLink) -> Self {
		let [sign, delay, explanation] = link.said.as_slice() else {
			unreachable!("the three are asked for")
		};
		let read = sign.as_ref().and_then(|sign| LinkSign::parse(sign));
		Self {
			source: link.source,
			target: link.target,
			sign: read,
			unread: sign.clone().filter(|_| read.is_none()),
			delay: delay.as_ref().and_then(Delay::parse),
			explanation: explanation.clone(),
		}
	}
}

impl Delay {
	/// The delay `text` says, `None` where it says there is none.
	fn parse(text: &SmolStr) -> Option<Self> {
		match text.to_lowercase().as_str() {
			"false" | "no" | "none" | "0" => None,
			"true" | "yes" => Some(Self::Some),
			_ => Some(Self::For(text.clone())),
		}
	}
}
