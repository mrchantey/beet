//! [`InfluenceDraw`], who can move one decision as columns and as a list.
use super::figure_style::*;
use super::figure_tag::*;
use super::network::*;
use super::view_address::ViewAddress;
use crate::prelude::*;

/// Everything drawn beneath an [`InfluenceView`], built from one reading of
/// it.
pub(super) struct InfluenceDraw<'a> {
	view: &'a InfluenceView,
	network: &'a Network,
	/// The words of each basis, the firmest first.
	bases: Vec<SmolStr>,
	/// Where a link leads, `None` where nothing reads an address.
	address: Option<ViewAddress>,
}

/// Everyone holding one kind of power over the decision shown.
struct Column<'a> {
	kind: SmolStr,
	/// Each power, the firmest first.
	powers: Vec<&'a NetworkLink>,
}

impl<'a> InfluenceDraw<'a> {
	/// The room between two columns, and between two boxes of one.
	const GAP: Vec2 = Vec2::new(18., 10.);

	/// Draws `network` beneath `entity`, the `view` it was read by.
	///
	/// # Errors
	/// Errors where a line is no path.
	pub fn draw(
		world: &mut World,
		entity: Entity,
		view: &'a InfluenceView,
		network: &'a Network,
	) -> Result {
		let draw = Self {
			bases: view
				.bases
				.iter()
				.map(|basis| field_name_ext::words(basis))
				.collect(),
			address: ViewAddress::of(world, entity, &view.prop, Value::str("")),
			view,
			network,
		};
		let mut figure = Tag { world, entity };
		let decisions = network
			.nodes
			.iter()
			.enumerate()
			.filter(|(_, node)| node.component < view.decisions.len())
			.collect::<Vec<_>>();
		let shown = match view.select.is_empty() {
			true => decisions.first(),
			false => decisions.iter().find(|(_, node)| node.key == view.select),
		};
		let mut caption = figure.tag("figcaption");
		if !view.title.is_empty() {
			caption.tag("strong").text(view.title.clone());
			caption.text(" ");
		}
		let Some((shown, decision)) = shown else {
			caption.text(match decisions.is_empty() {
				true => "Nothing here to draw.".to_string(),
				false => {
					format!("No decision here is called `{}`.", view.select)
				}
			});
			draw.others(&mut figure, &decisions, None);
			return Ok(());
		};
		let columns = draw.columns(*shown);
		let powers = columns
			.iter()
			.map(|column| column.powers.len())
			.sum::<usize>();
		let mut said =
			format!("{}: {} known.", decision.label, count(powers, "power"));
		let loose = network.loose
			+ network
				.links
				.iter()
				.filter(|link| {
					network.nodes[link.target].component >= view.decisions.len()
				})
				.count();
		if loose > 0 {
			said.push_str(&format!(
				" {} more held by or over what is not shown here.",
				count(loose, "power")
			));
		}
		caption.text(said);
		draw.svg(&mut figure, decision, &columns)?;
		draw.list(&mut figure, decision, &columns);
		draw.others(&mut figure, &decisions, Some(*shown));
		Ok(())
	}

	/// The powers over the decision numbered `decision` by their kind.
	fn columns(&self, decision: usize) -> Vec<Column<'a>> {
		let mut columns = self
			.view
			.kinds
			.iter()
			.map(|kind| Column {
				kind: field_name_ext::words(kind),
				powers: Vec::new(),
			})
			.collect::<Vec<_>>();
		for link in self
			.network
			.links
			.iter()
			.filter(|link| link.target == decision)
		{
			match columns.iter_mut().find(|column| column.kind == link.kind) {
				Some(column) => column.powers.push(link),
				None => columns.push(Column {
					kind: link.kind.clone(),
					powers: vec![link],
				}),
			}
		}
		for column in &mut columns {
			// the links are by name already, which this keeps
			column.powers.sort_by_key(|link| {
				self.basis(link).unwrap_or(self.bases.len())
			});
		}
		columns
	}

	/// Which of the bases `link` has, `None` for one that is none of them.
	fn basis(&self, link: &NetworkLink) -> Option<usize> {
		let basis = link.certainty.as_ref()?;
		self.bases.iter().position(|held| held == basis)
	}

	/// The basis of `link` as words.
	fn basis_words(&self, link: &NetworkLink) -> SmolStr {
		match &link.certainty {
			Some(basis) if *basis != Network::UNKNOWN => basis.clone(),
			_ => "basis unknown".into(),
		}
	}

	/// The decision over a column for each kind of power.
	fn svg(
		&self,
		figure: &mut Tag,
		decision: &NetworkNode,
		columns: &[Column],
	) -> Result {
		const BAR: f32 = 44.;
		const HEADING: f32 = 96.;
		let boxes = columns
			.iter()
			.map(|column| {
				column
					.powers
					.iter()
					.map(|link| {
						MarkBox::new(&self.network.nodes[link.source].label, [
							self.basis_words(link).to_string(),
						])
					})
					.collect::<Vec<_>>()
			})
			.collect::<Vec<_>>();
		let bar = MarkBox::width(&decision.label, 13.) + 40.;
		let mut width = 0.;
		// where each column sits and how wide it is
		let columns_at = columns
			.iter()
			.zip(&boxes)
			.map(|(column, boxes)| {
				let held = boxes
					.iter()
					.map(|held| held.size.x)
					.fold(130_f32, f32::max)
					.max(MarkBox::width(&column.kind, 13.) + 60.);
				let left = width;
				width += held + Self::GAP.x;
				(left + held / 2., held)
			})
			.collect::<Vec<_>>();
		let width = (width - Self::GAP.x).max(bar);
		let height = boxes
			.iter()
			.map(|boxes| {
				boxes
					.iter()
					.map(|held| held.size.y + Self::GAP.y)
					.sum::<f32>()
			})
			.fold(30., f32::max);
		let mut svg =
			figure.picture(Rect::new(0., 0., width, HEADING + 16. + height));
		let center = Vec2::new(width / 2., BAR / 2.);
		svg.rect(center, Vec2::new(width, BAR), 8., [network_classes::GROUP]);
		svg.child((
			TextShape {
				text: decision.label.clone(),
			},
			Transform::from_xyz(center.x, center.y + 4.5, 0.),
		))
		.classes([network_classes::TEXT, network_classes::HEADING]);
		for ((column, boxes), (middle, held)) in
			columns.iter().zip(&boxes).zip(columns_at)
		{
			// what the column can do to it, an arrow each
			let route = LinkRoute::between(
				Rect::from_center_size(
					Vec2::new(middle, HEADING),
					Vec2::new(held, 20.),
				),
				Rect::from_center_size(
					Vec2::new(middle, BAR / 2.),
					Vec2::new(held, BAR),
				),
				0.,
			);
			let tone = match column.powers.is_empty() {
				true => vec![tone_class(2), dash_class(None)],
				false => vec![tone_class(0)],
			};
			svg.line(&route, tone.clone())?;
			svg.arrow(&route, ArrowShape::Triangle, tone.into_iter().take(1))?;
			svg.child((
				TextShape {
					text: format!("can {}", column.kind).into(),
				},
				Transform::from_xyz(middle, HEADING + 4., 0.),
			))
			.classes([network_classes::TEXT, network_classes::HEADING]);
			let mut top = HEADING + 16.;
			if boxes.is_empty() {
				svg.child((
					TextShape {
						text: "nobody known".into(),
					},
					Transform::from_xyz(middle, top + 14., 0.),
				))
				.classes([network_classes::TEXT, network_classes::NOTE]);
			}
			for (link, held) in column.powers.iter().zip(boxes) {
				let center = Vec2::new(middle, top + held.size.y / 2.);
				let mut group = svg.tag("g");
				group.tag("title").text(format!(
					"{} can {}, {}",
					self.network.nodes[link.source].label,
					column.kind,
					self.basis_words(link)
				));
				group.rect(center, held.size, 8., [
					network_classes::NODE,
					network_classes::POWER,
					dash_class(self.basis(link)),
				]);
				group.lines(held, center, []);
				top += held.size.y + Self::GAP.y;
			}
		}
		Ok(())
	}

	/// Each kind of power and who holds it.
	fn list(
		&self,
		figure: &mut Tag,
		decision: &NetworkNode,
		columns: &[Column],
	) {
		let mut said = figure.said();
		said.fields(&decision.detail);
		let mut list = said.tag("ul");
		for column in columns {
			let mut item = list.tag("li");
			item.tag("strong").text(format!("Can {}", column.kind));
			if column.powers.is_empty() {
				item.text(", nobody known");
				continue;
			}
			let mut held = item.tag("ul");
			for link in &column.powers {
				let mut item = held.tag("li");
				item.text(format!(
					"{}, {}",
					self.network.nodes[link.source].label,
					self.basis_words(link)
				));
				item.fields(&link.detail);
			}
		}
	}

	/// The decisions but the one `shown`, each a link to it.
	fn others(
		&self,
		figure: &mut Tag,
		decisions: &[(usize, &NetworkNode)],
		shown: Option<usize>,
	) {
		let others = decisions
			.iter()
			.filter(|(index, _)| Some(*index) != shown)
			.collect::<Vec<_>>();
		if others.is_empty() {
			return;
		}
		let mut line = figure.tag("p");
		line.text(match shown {
			Some(_) => "Other decisions: ",
			None => "Decisions: ",
		});
		for (position, (_, node)) in others.into_iter().enumerate() {
			if position > 0 {
				line.text(", ");
			}
			line.link(
				self.address
					.as_ref()
					.map(|address| address.href(Value::str(node.key.clone()))),
				&node.label,
			);
		}
	}
}
