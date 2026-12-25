//! [`NetworkDraw`], a network's picture, detail and list as entities beneath
//! its view.
use super::figure_style::*;
use super::figure_tag::*;
use super::network::*;
use super::network_picture::*;
use super::view_address::ViewAddress;
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;

/// Everything drawn beneath a [`NetworkView`], built from one reading of it.
pub(super) struct NetworkDraw<'a> {
	/// The view drawn.
	view: &'a NetworkView,
	/// What it read.
	network: &'a Network,
	/// What of that is drawn.
	picture: NetworkPicture,
	/// What is selected.
	selection: Option<Selection>,
	/// What falls apart with a node gone.
	what_if: Option<WhatIf>,
	/// Where a link leads, `None` where nothing reads an address.
	address: Option<ViewAddress>,
	/// Every kind, in the order they take their colors and arrowheads.
	kinds: Vec<SmolStr>,
	/// Every certainty but unknown, the surest first.
	certainties: Vec<SmolStr>,
}

impl<'a> NetworkDraw<'a> {
	/// The most lines a word is written on, past which they would cover one
	/// another, each still named in the list and told by its arrowhead.
	const MAX_WORDS: usize = 60;

	/// Draws `network` beneath `entity`, the `view` it was read by.
	///
	/// # Errors
	/// Errors where a line is no path, ie a place that is no number.
	pub fn draw(
		world: &mut World,
		entity: Entity,
		view: &'a NetworkView,
		network: &'a Network,
	) -> Result {
		let picture = NetworkPicture::new(network, view);
		let kinds = network
			.links
			.iter()
			.map(|link| link.kind.clone())
			.collect::<BTreeSet<_>>();
		// the view's own order, then any it does not name
		let mut certainties = view
			.certain
			.iter()
			.map(|certain| field_name_ext::words(certain))
			.collect::<Vec<_>>();
		for certainty in network
			.links
			.iter()
			.filter_map(|link| link.certainty.as_ref())
			.collect::<BTreeSet<_>>()
		{
			if *certainty != Network::UNKNOWN
				&& !certainties.contains(certainty)
			{
				certainties.push(certainty.clone());
			}
		}
		let draw = Self {
			selection: picture.select(network, &view.view.select),
			what_if: WhatIf::new(network, &view.view.without),
			address: ViewAddress::of(
				world,
				entity,
				&view.prop,
				&NetworkState::default(),
			),
			kinds: kinds.into_iter().collect(),
			certainties,
			view,
			network,
			picture,
		};
		let mut figure = Tag { world, entity };
		draw.caption(&mut figure);
		if !draw.network.nodes.is_empty() {
			draw.svg(&mut figure)?;
			draw.detail(&mut figure);
			draw.list(&mut figure);
		}
		Ok(())
	}

	/// The title, how much is shown and what is not.
	fn caption(&self, figure: &mut Tag) {
		let (nodes, links) =
			(self.network.nodes.len(), self.network.links.len());
		let mut caption = figure.tag("figcaption");
		if !self.view.title.is_empty() {
			caption.tag("strong").text(self.view.title.clone());
			caption.text(" ");
		}
		let mut said = match nodes {
			0 => "Nothing here to draw.".to_string(),
			_ => format!(
				"{} and {}.",
				count(nodes, "node"),
				count(links, "link")
			),
		};
		let groups = self
			.picture
			.marks
			.iter()
			.filter(|mark| matches!(mark, Mark::Group { .. }))
			.count();
		if groups > 0 {
			let fields = self
				.view
				.group
				.iter()
				.map(|field| field.words().to_string())
				.collect::<Vec<_>>();
			said.push_str(&format!(
				" Those sharing a {} are drawn as one, {} in all.",
				fields.join(" or a "),
				count(groups, "group")
			));
		}
		if self.network.loose > 0 {
			said.push_str(&format!(
				" {} more with an end that is not here.",
				count(self.network.loose, "link")
			));
		}
		if let Some(around) = self.picture.around {
			said.push_str(&format!(
				" Only {} and its neighbors are shown.",
				self.network.nodes[around].label
			));
		}
		caption.text(said);
		self.around_links(&mut caption);
		if let Some(what_if) = &self.what_if {
			let mut sentence =
				figure.tag("p").classes([network_classes::WHAT_IF]);
			sentence.text(self.what_if_words(what_if));
			self.action(
				&mut sentence,
				&self.view.view.without(""),
				"Put it back",
			);
		}
	}

	/// The way back from one node's neighbors to everything.
	fn around_links(&self, caption: &mut Tag) {
		if self.picture.around.is_some() {
			self.action(caption, &self.view.view.around(""), "Show everything");
		}
	}

	/// What falls apart, said as the imagining it is.
	fn what_if_words(&self, what_if: &WhatIf) -> String {
		let name = &self.network.nodes[what_if.node].label;
		// the first few by name, the rest by how many
		let names = |part: &[usize]| {
			const NAMED: usize = 6;
			let mut names = part
				.iter()
				.take(NAMED)
				.map(|node| self.network.nodes[*node].label.to_string())
				.collect::<Vec<_>>()
				.join(", ");
			if part.len() > NAMED {
				names.push_str(&format!(" and {} more", part.len() - NAMED));
			}
			names
		};
		let apart = match what_if.parts.as_slice() {
			[] => "nothing was linked to it".to_string(),
			[_] => "everything it was linked to stays connected".to_string(),
			[first, rest @ ..] if first.len() > rest[0].len() => format!(
				"{} cut off from the other {}: {}",
				match rest.iter().map(Vec::len).sum::<usize>() {
					1 => "1 node is".to_string(),
					len => format!("{len} nodes are"),
				},
				first.len(),
				rest.iter()
					.map(|part| names(part))
					.collect::<Vec<_>>()
					.join("; ")
			),
			parts => format!(
				"what it was linked to falls into {} parts: {}",
				parts.len(),
				parts
					.iter()
					.map(|part| names(part))
					.collect::<Vec<_>>()
					.join("; ")
			),
		};
		format!(
			"What if {name} were gone, with its {}? By the links held here, \
			 {apart}. This is imagined, not a fact.",
			count(what_if.lost, "link")
		)
	}

	/// The picture: clusters, lines, words and boxes in turn, the last on
	/// top, and the legend beneath.
	fn svg(&self, figure: &mut Tag) -> Result {
		let boxes = self
			.picture
			.marks
			.iter()
			.map(|mark| self.mark_box(mark))
			.collect::<Vec<_>>();
		// each open group a mark is in a cluster, numbered as they come
		let held = self
			.picture
			.marks
			.iter()
			.map(|mark| self.picture.cluster(mark))
			.collect::<Vec<_>>();
		let open = held
			.iter()
			.flatten()
			.copied()
			.collect::<BTreeSet<_>>()
			.into_iter()
			.collect::<Vec<_>>();
		let clusters = held
			.iter()
			.map(|group| {
				open.iter().position(|open| Some(open) == group.as_ref())
			})
			.collect::<Vec<_>>();
		let graph = Graph::new(
			boxes.len(),
			self.picture
				.ties
				.iter()
				.map(|tie| (tie.source, tie.target))
				.collect(),
		);
		// laid out by the names alone, so a node imagined gone moves nothing
		let sizes = boxes.iter().map(|held| held.bare).collect::<Vec<_>>();
		// the word on each line, none where they would cover one another
		let words = self
			.picture
			.ties
			.iter()
			.map(|tie| match self.picture.ties.len() <= Self::MAX_WORDS {
				true => {
					Vec2::new(MarkBox::width(&self.tie_word(tie), 11.), 14.)
				}
				false => Vec2::ZERO,
			})
			.collect::<Vec<_>>();
		let layout =
			GraphLayout::with_clusters(&graph, &sizes, &words, &clusters);
		let places = layout
			.nodes
			.iter()
			.zip(&boxes)
			.map(|(place, held)| Rect::from_center_size(*place, held.size))
			.collect::<Vec<_>>();
		let routes = LinkRoute::fan(graph.links(), &places);

		// each word on the middle of its line, one from a node to itself
		// beside it, where it would cover the whole of it
		let words = self
			.picture
			.ties
			.iter()
			.zip(&routes)
			.zip(&words)
			.map(|((tie, route), word)| {
				let aside = match tie.source == tie.target {
					true => Vec2::new(word.x / 2. + 6., -word.y / 2.),
					false => Vec2::ZERO,
				};
				Rect::from_center_size(route.middle() + aside, *word)
			})
			.collect::<Vec<_>>();
		// the plane shown, whatever a bowed line leaves the boxes by
		let bounds = routes
			.iter()
			.map(LinkRoute::bounds)
			.chain(words.iter().chain(&places).copied())
			.fold(Rect::from_corners(Vec2::ZERO, layout.size), |all, held| {
				all.union(held)
			});
		let legend = self.legend();
		let width = legend
			.iter()
			.map(|entry| entry.place.x + entry.width)
			.fold(bounds.width(), f32::max);
		let height = bounds.height()
			+ legend.last().map_or(0., |entry| entry.place.y + 28.);
		let mut svg = figure.picture(Rect::from_corners(
			bounds.min,
			bounds.min + Vec2::new(width, height),
		));

		for (area, group) in layout.clusters.iter().zip(&open) {
			self.cluster(&mut svg, *area, &self.picture.groups[*group]);
		}
		for (tie, route) in self.picture.ties.iter().zip(&routes) {
			self.tie(&mut svg, tie, route)?;
		}
		for ((mark, held), area) in
			self.picture.marks.iter().zip(&boxes).zip(&places)
		{
			self.mark(&mut svg, mark, held, *area);
		}
		if self.picture.ties.len() <= Self::MAX_WORDS {
			for (tie, area) in self.picture.ties.iter().zip(&words) {
				svg.word(
					self.tie_word(tie),
					area.center(),
					self.tie_state(tie),
				);
			}
		}
		let corner = Vec2::new(bounds.min.x, bounds.max.y + 24.);
		for entry in legend {
			self.legend_entry(&mut svg, corner, &entry)?;
		}
		Ok(())
	}

	/// The words and size of the box `mark` is drawn as.
	fn mark_box(&self, mark: &Mark) -> MarkBox {
		match mark {
			Mark::Node { node } => {
				let note = self.what_if.as_ref().and_then(|what_if| {
					match what_if.node == *node {
						true => Some("imagined gone".to_string()),
						false => what_if.cut_off[*node]
							.then(|| "cut off".to_string()),
					}
				});
				MarkBox::new(&self.network.nodes[*node].label, note)
			}
			Mark::Group { group, .. } => {
				let group = &self.picture.groups[*group];
				let cut_off = self.cut_off(&group.members);
				MarkBox::new(
					&group.label,
					Some(match cut_off {
						0 => count(group.members.len(), "node"),
						_ => format!(
							"{}, {cut_off} cut off",
							count(group.members.len(), "node")
						),
					}),
				)
			}
		}
	}

	/// How many of `members` are cut off with a node gone.
	fn cut_off(&self, members: &[usize]) -> usize {
		self.what_if.as_ref().map_or(0, |what_if| {
			members
				.iter()
				.filter(|node| what_if.cut_off[**node])
				.count()
		})
	}

	/// The area of an open group, its name leading to it closed.
	fn cluster(&self, svg: &mut Tag, area: Rect, group: &NodeGroup) {
		svg.rect(area.center(), area.size(), 10., [network_classes::CLUSTER]);
		let mut anchor =
			svg.anchor(self.href(&self.view.view.toggling(&group.key)));
		anchor
			.child((
				TextShape {
					text: match self.address.is_some() {
						true => format!("{}, close", self.group_name(group)),
						false => self.group_name(group),
					}
					.into(),
				},
				Transform::from_xyz(area.min.x + 12., area.min.y + 20., 0.),
			))
			.classes([network_classes::NOTE]);
	}

	/// What `group` is called with each it is in, ie `Harbor, Baker`.
	fn group_name(&self, group: &NodeGroup) -> String {
		match group.within {
			Some(within) => format!(
				"{}, {}",
				self.group_name(&self.picture.groups[within]),
				group.label
			),
			None => group.label.to_string(),
		}
	}

	/// A line and its arrowhead.
	fn tie(&self, svg: &mut Tag, tie: &Tie, route: &LinkRoute) -> Result {
		let link = &self.network.links[tie.links[0]];
		let one = |same: bool| same.then_some(link);
		// a line for several says a kind or a certainty only where they agree
		let kind = one(tie
			.links
			.iter()
			.all(|other| self.network.links[*other].kind == link.kind))
		.map(|link| &link.kind);
		let certainty = one(tie.links.iter().all(|other| {
			self.network.links[*other].certainty == link.certainty
		}))
		.and_then(|link| link.certainty.as_ref());
		let gone = self.what_if.as_ref().is_some_and(|what_if| {
			tie.links.iter().all(|link| {
				let link = &self.network.links[*link];
				link.source == what_if.node || link.target == what_if.node
			})
		});
		let state = self
			.tie_state(tie)
			.into_iter()
			.chain(gone.then_some(network_classes::GONE))
			.collect::<Vec<_>>();
		let mut anchor =
			svg.anchor(self.href(&self.view.view.selecting(&tie.key)));
		anchor.tag("title").text(self.tie_words(tie));
		self.line(&mut anchor, route, kind, certainty, state)
	}

	/// A line along `route` and its arrowhead, by what it says.
	fn line(
		&self,
		parent: &mut Tag,
		route: &LinkRoute,
		kind: Option<&SmolStr>,
		certainty: Option<&SmolStr>,
		state: Vec<ClassName>,
	) -> Result {
		let index = kind
			.and_then(|kind| self.kinds.iter().position(|held| held == kind));
		let tone = tone_class(index.unwrap_or(2));
		let shape = ArrowShape::ALL[index.unwrap_or(0) % ArrowShape::ALL.len()];
		let mut classes = state;
		classes.push(tone);
		if let Some(kind) = kind {
			classes.push(ClassName::string(format!(
				"kind-{}",
				Network::slug(kind)
			)));
		}
		let mut line = classes.clone();
		if let Some(certainty) = certainty {
			line.push(dash_class(
				self.certainties.iter().position(|held| held == certainty),
			));
			line.push(ClassName::string(format!(
				"certainty-{}",
				Network::slug(certainty)
			)));
		}
		parent.line(route, line)?;
		parent.arrow(route, shape, classes)
	}

	/// A box and the words in it.
	fn mark(&self, svg: &mut Tag, mark: &Mark, held: &MarkBox, area: Rect) {
		let (class, members, state, name) = match mark {
			Mark::Node { node } => {
				let node_held = &self.network.nodes[*node];
				(
					network_classes::NODE,
					core::slice::from_ref(node),
					self.view.view.selecting(&node_held.key),
					node_held.label.clone(),
				)
			}
			Mark::Group { group, .. } => {
				let group = &self.picture.groups[*group];
				(
					network_classes::GROUP,
					group.members.as_slice(),
					self.view.view.toggling(&group.key),
					format!(
						"{}, {}",
						group.label,
						count(group.members.len(), "node")
					)
					.into(),
				)
			}
		};
		let mut classes = self.mark_state(mark);
		if self.cut_off(members) == members.len() {
			classes.push(network_classes::CUT_OFF);
		}
		if self
			.what_if
			.as_ref()
			.is_some_and(|what_if| members == [what_if.node])
		{
			classes.push(network_classes::GONE);
		}
		let mut anchor = svg.anchor(self.href(&state));
		anchor.tag("title").text(name);
		let center = area.center();
		// a group is drawn as a stack
		let behind = matches!(mark, Mark::Group { .. })
			.then_some(Vec2::splat(4.))
			.into_iter()
			.chain([Vec2::ZERO]);
		for offset in behind {
			anchor.rect(
				center + offset,
				area.size(),
				8.,
				classes.iter().cloned().chain([class.clone()]),
			);
		}
		let state = self.mark_state(mark);
		anchor.lines(held, center, state);
	}

	/// The marks selected: a node's own or the group holding it, and both
	/// ends of a link.
	fn selected_marks(&self) -> Vec<usize> {
		let holding = |node: usize| {
			self.picture.marks.iter().position(|mark| match mark {
				Mark::Node { node: held } => *held == node,
				Mark::Group { group, .. } => {
					self.picture.groups[*group].members.contains(&node)
				}
			})
		};
		match &self.selection {
			Some(Selection::Node(node)) => holding(*node).into_iter().collect(),
			Some(Selection::Link(link)) => {
				let link = &self.network.links[*link];
				[holding(link.source), holding(link.target)]
					.into_iter()
					.flatten()
					.collect()
			}
			Some(Selection::Tie(tie)) => {
				let tie = &self.picture.ties[*tie];
				vec![tie.source, tie.target]
			}
			Some(Selection::Missing(_)) | None => Vec::new(),
		}
	}

	/// Whether `tie` is, or holds, what is selected, or touches it.
	fn tie_selected(&self, tie: &Tie) -> bool {
		match &self.selection {
			Some(Selection::Link(link)) => tie.links.contains(link),
			Some(Selection::Tie(selected)) => {
				self.picture.ties[*selected].key == tie.key
			}
			Some(Selection::Node(node)) => tie.links.iter().any(|link| {
				let link = &self.network.links[*link];
				link.source == *node || link.target == *node
			}),
			_ => {
				let selected = self.selected_marks();
				selected.contains(&tie.source) || selected.contains(&tie.target)
			}
		}
	}

	/// The class saying how `tie` stands to what is selected.
	fn tie_state(&self, tie: &Tie) -> Vec<ClassName> {
		match (self.selected_marks().is_empty(), self.tie_selected(tie)) {
			(true, _) => Vec::new(),
			(false, true) => vec![network_classes::SELECTED],
			(false, false) => vec![network_classes::FADED],
		}
	}

	/// The class saying how `mark` stands to what is selected, one linked to
	/// it drawn as it is.
	fn mark_state(&self, mark: &Mark) -> Vec<ClassName> {
		let selected = self.selected_marks();
		let index = self.picture.marks.iter().position(|held| held == mark);
		let Some(index) = index.filter(|_| !selected.is_empty()) else {
			return Vec::new();
		};
		if selected.contains(&index) {
			return vec![network_classes::SELECTED];
		}
		let near = self.picture.ties.iter().any(|tie| {
			(tie.source == index || tie.target == index)
				&& self.tie_selected(tie)
		});
		match near {
			true => Vec::new(),
			false => vec![network_classes::FADED],
		}
	}

	/// What the legend says: each kind by its color and arrowhead, and each
	/// certainty by its line.
	fn legend(&self) -> Vec<LegendEntry> {
		const COLUMN: f32 = 700.;
		let certainties = self
			.certainties
			.iter()
			.cloned()
			.chain([Network::UNKNOWN])
			.filter(|certainty| {
				self.network
					.links
					.iter()
					.any(|link| link.certainty.as_ref() == Some(certainty))
			})
			.map(|certainty| (None, Some(certainty)));
		let mut corner = Vec2::ZERO;
		self.kinds
			.iter()
			.map(|kind| (Some(kind.clone()), None))
			.chain(certainties)
			.map(|(kind, certainty)| {
				let word = kind.as_ref().or(certainty.as_ref());
				let width = 48.
					+ word.map_or(0., |word| MarkBox::width(word, 11.))
					+ 18.;
				if corner.x > 0. && corner.x + width > COLUMN {
					corner = Vec2::new(0., corner.y + 20.);
				}
				let place = corner;
				corner.x += width;
				LegendEntry {
					kind,
					certainty,
					place,
					width,
				}
			})
			.collect()
	}

	/// One line of the legend and its word.
	fn legend_entry(
		&self,
		svg: &mut Tag,
		corner: Vec2,
		entry: &LegendEntry,
	) -> Result {
		let place = corner + entry.place;
		let route = LinkRoute {
			start: place,
			controls: [place; 2],
			end: place + Vec2::new(30., 0.),
			tip: place + Vec2::new(30. + ArrowShape::LENGTH, 0.),
		};
		match &entry.kind {
			Some(kind) => {
				self.line(svg, &route, Some(kind), None, Vec::new())?
			}
			// a certainty is its line alone
			None => {
				let index = entry.certainty.as_ref().and_then(|certainty| {
					self.certainties.iter().position(|held| held == certainty)
				});
				svg.child(PathShape {
					data: LinkRoute {
						end: route.tip,
						..route
					}
					.path()?,
				})
				.classes([
					network_classes::LINK,
					tone_class(2),
					dash_class(index),
				]);
			}
		}
		if let Some(word) = entry.kind.as_ref().or(entry.certainty.as_ref()) {
			svg.child((
				TextShape { text: word.clone() },
				Transform::from_xyz(place.x + 46., place.y + 4., 0.),
			))
			.classes([network_classes::NOTE]);
		}
		Ok(())
	}

	/// What is selected, everything held of it and where to go from it.
	fn detail(&self, figure: &mut Tag) {
		let Some(selection) = &self.selection else {
			return;
		};
		let state = &self.view.view;
		let mut section =
			figure.tag("section").classes([network_classes::DETAIL]);
		section.attribute("aria-label", "Selected");
		match selection {
			Selection::Missing(key) => {
				section
					.tag("p")
					.text(format!("Nothing here is called `{key}`."));
			}
			Selection::Node(index) => {
				let node = &self.network.nodes[*index];
				let mut heading = section.tag("p");
				heading.tag("strong").text(node.label.clone());
				for (group, field) in node.groups.iter().zip(&self.view.group) {
					if let Some(group) = group {
						heading.text(format!(" {}: {group}", field.words()));
					}
				}
				section.fields(&node.detail);
				let mut actions = section.tag("p");
				match self.picture.around == Some(*index) {
					true => self.action(
						&mut actions,
						&state.around(""),
						"Show everything",
					),
					false => self.action(
						&mut actions,
						&state.around(&node.key),
						"Show only its neighbors",
					),
				}
				match self.what_if.as_ref().map(|what_if| what_if.node)
					== Some(*index)
				{
					true => self.action(
						&mut actions,
						&state.without(""),
						"Put it back",
					),
					false => self.action(
						&mut actions,
						&state.without(&node.key),
						"What if it were gone?",
					),
				}
			}
			Selection::Link(index) => {
				let link = &self.network.links[*index];
				section
					.tag("p")
					.tag("strong")
					.text(self.link_words(link, None));
				section.fields(&link.detail);
			}
			Selection::Tie(index) => {
				let tie = &self.picture.ties[*index];
				section.tag("p").tag("strong").text(self.tie_words(tie));
				let mut list = section.tag("ul");
				for link in &tie.links {
					let link = &self.network.links[*link];
					let mut item = list.tag("li");
					self.link(
						&mut item,
						&state.selecting(&link.key),
						&self.link_words(link, None),
					);
				}
			}
		}
		if !matches!(selection, Selection::Missing(_)) {
			let mut last = section.tag("p");
			self.action(
				&mut last,
				&NetworkState {
					select: default(),
					..state.clone()
				},
				"Clear the selection",
			);
		}
	}

	/// What the picture shows as words: each node drawn with its links, and
	/// each group with its count and its links to others.
	fn list(&self, figure: &mut Tag) {
		let mut details = figure.said();
		let mut list = details.tag("ul");
		let state = &self.view.view;
		for (index, mark) in self.picture.marks.iter().enumerate() {
			let mut item = list.tag("li");
			match mark {
				Mark::Node { node } => {
					let held = &self.network.nodes[*node];
					self.link(
						&mut item,
						&state.selecting(&held.key),
						&held.label,
					);
					if let Some(what_if) = &self.what_if {
						if what_if.node == *node {
							item.text(", imagined gone");
						} else if what_if.cut_off[*node] {
							item.text(", cut off");
						}
					}
				}
				Mark::Group { group, within } => {
					let group = &self.picture.groups[*group];
					self.link(
						&mut item,
						&state.toggling(&group.key),
						&group.label,
					);
					let mut said =
						format!(", {}", count(group.members.len(), "node"));
					if !within.is_empty() {
						said.push_str(&format!(
							", {} between them",
							count(within.len(), "link")
						));
					}
					match self.cut_off(&group.members) {
						0 => {}
						cut_off => {
							said.push_str(&format!(", {cut_off} cut off"))
						}
					}
					item.text(said);
				}
			}
			let ties = self
				.picture
				.ties
				.iter()
				.filter(|tie| tie.source == index || tie.target == index)
				.collect::<Vec<_>>();
			if ties.is_empty() {
				item.text(match mark {
					Mark::Node { .. } => ", no links",
					Mark::Group { .. } => ", no links to another",
				});
				continue;
			}
			let mut links = item.tag("ul");
			for tie in ties {
				let words = match (mark, tie.links.as_slice()) {
					(Mark::Node { node }, [link]) => {
						self.link_words(&self.network.links[*link], Some(*node))
					}
					_ => self.tie_words(tie),
				};
				let mut item = links.tag("li");
				self.link(&mut item, &state.selecting(&tie.key), &words);
			}
		}
	}

	/// `link` as a sentence, ie `Ada knows Bo, seen`, without its source
	/// where it is said `of` it.
	fn link_words(&self, link: &NetworkLink, of: Option<usize>) -> String {
		let name = |node: usize| &self.network.nodes[node].label;
		let mut said = match of == Some(link.source) {
			true => format!("{} {}", link.kind, name(link.target)),
			false => format!(
				"{} {} {}",
				name(link.source),
				link.kind,
				name(link.target)
			),
		};
		if let Some(certainty) = &link.certainty {
			said.push_str(&match *certainty == Network::UNKNOWN {
				true => ", certainty unknown".to_string(),
				false => format!(", {certainty}"),
			});
		}
		said
	}

	/// `tie` as a sentence, its one link's or how many of each kind it is.
	fn tie_words(&self, tie: &Tie) -> String {
		if let [link] = tie.links.as_slice() {
			return self.link_words(&self.network.links[*link], None);
		}
		let name = |mark: usize| match &self.picture.marks[mark] {
			Mark::Node { node } => &self.network.nodes[*node].label,
			Mark::Group { group, .. } => &self.picture.groups[*group].label,
		};
		let mut kinds = BTreeMap::<&SmolStr, usize>::new();
		for link in &tie.links {
			*kinds.entry(&self.network.links[*link].kind).or_default() += 1;
		}
		format!(
			"{} to {}: {}",
			name(tie.source),
			name(tie.target),
			kinds
				.into_iter()
				.map(|(kind, count)| format!("{count} {kind}"))
				.collect::<Vec<_>>()
				.join(", ")
		)
	}

	/// The word written on `tie`: its kind, or how many links it is, a bare
	/// number since many meet between groups.
	fn tie_word(&self, tie: &Tie) -> SmolStr {
		match tie.links.as_slice() {
			[link] => self.network.links[*link].kind.clone(),
			links => links.len().to_string().into(),
		}
	}

	/// The link to `state`, `None` where nothing reads an address.
	fn href(&self, state: &NetworkState) -> Option<String> {
		self.address.as_ref().map(|address| address.href(state))
	}

	/// `words` as a link to `state`, or alone where nothing reads an address.
	fn link(&self, parent: &mut Tag, state: &NetworkState, words: &str) {
		parent.link(self.href(state), words);
	}

	/// A link to `state` that `words` tells to follow, nothing where nothing
	/// reads an address.
	fn action(&self, parent: &mut Tag, state: &NetworkState, words: &str) {
		if self.address.is_some() {
			parent.text(" ");
			self.link(parent, state, words);
		}
	}
}

/// One kind or certainty the legend names.
struct LegendEntry {
	kind: Option<SmolStr>,
	certainty: Option<SmolStr>,
	/// Where its line begins, from the legend's corner.
	place: Vec2,
	width: f32,
}
