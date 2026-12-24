//! [`Tag`] and [`MarkBox`], the elements, boxes and words a figure is drawn
//! with.
use super::network::NetworkDetail;
use crate::prelude::*;

/// An element being built, and the world it is in.
pub(super) struct Tag<'w> {
	pub world: &'w mut World,
	pub entity: Entity,
}

impl Tag<'_> {
	/// A child holding `bundle`, itself answered for more to go in.
	pub fn child(&mut self, bundle: impl Bundle) -> Tag<'_> {
		let entity = self.world.spawn((bundle, ChildOf(self.entity))).id();
		Tag {
			world: self.world,
			entity,
		}
	}

	/// A child element of `tag`.
	pub fn tag(&mut self, tag: &'static str) -> Tag<'_> {
		self.child(Element::new(tag))
	}

	/// Text in it.
	pub fn text(&mut self, text: impl Into<SmolStr>) -> &mut Self {
		self.child(Value::str(text));
		self
	}

	/// The attribute `key`.
	pub fn attribute(&mut self, key: &'static str, value: impl Into<Value>) {
		self.world.spawn((
			AttributeOf::new(self.entity),
			Attribute::new(key),
			value.into(),
		));
	}

	/// The classes `classes`.
	pub fn classes(self, classes: impl IntoIterator<Item = ClassName>) -> Self {
		let classes = Classes::new(classes);
		self.world.entity_mut(self.entity).insert(classes);
		self
	}

	/// A line along `route`.
	pub fn line(
		&mut self,
		route: &LinkRoute,
		classes: impl IntoIterator<Item = ClassName>,
	) -> Result {
		self.child(PathShape {
			data: route.path()?,
		})
		.classes(classes.into_iter().chain([network_classes::LINK]));
		Ok(())
	}

	/// The arrowhead at the end of `route`.
	pub fn arrow(
		&mut self,
		route: &LinkRoute,
		shape: ArrowShape,
		classes: impl IntoIterator<Item = ClassName>,
	) -> Result {
		self.child(PathShape {
			data: route.arrow(shape)?,
		})
		.classes(
			classes
				.into_iter()
				.chain([network_classes::ARROW])
				.chain(shape.is_open().then_some(network_classes::ARROW_OPEN)),
		);
		Ok(())
	}

	/// Words over a line, `center` the middle of them, the page's own color
	/// drawn behind.
	pub fn word(
		&mut self,
		text: impl Into<SmolStr>,
		center: Vec2,
		classes: impl IntoIterator<Item = ClassName>,
	) {
		let mut word = self.child((
			TextShape { text: text.into() },
			Transform::from_xyz(center.x, center.y + 4., 0.),
		));
		word.attribute("paint-order", "stroke");
		word.classes([network_classes::WORD].into_iter().chain(classes));
	}

	/// A rounded box about `center`.
	pub fn rect(
		&mut self,
		center: Vec2,
		size: Vec2,
		round: f32,
		classes: impl IntoIterator<Item = ClassName>,
	) {
		self.child((
			RectShape {
				half_size: size / 2.,
				round,
			},
			Transform::from_translation(center.extend(0.)),
		))
		.classes(classes);
	}

	/// The lines of `held` about `center`, its notes smaller beneath.
	pub fn lines(
		&mut self,
		held: &MarkBox,
		center: Vec2,
		classes: impl Clone + IntoIterator<Item = ClassName>,
	) {
		let rows = held.lines.len() + held.notes.len();
		let first = center.y - (rows - 1) as f32 * MarkBox::LEADING / 2. + 4.5;
		for (row, (line, is_note)) in held
			.lines
			.iter()
			.map(|line| (line, false))
			.chain(held.notes.iter().map(|note| (note, true)))
			.enumerate()
		{
			self.child((
				TextShape { text: line.into() },
				Transform::from_xyz(
					center.x,
					first + row as f32 * MarkBox::LEADING,
					0.,
				),
			))
			.classes(
				[network_classes::TEXT]
					.into_iter()
					.chain(is_note.then_some(network_classes::NOTE))
					.chain(classes.clone()),
			);
		}
	}

	/// The `<svg>` showing `bounds` and a margin around it. What it shows is
	/// in the list beside it, which a reader and a keyboard walk instead.
	pub fn picture(&mut self, bounds: Rect) -> Tag<'_> {
		/// The room around the picture.
		const MARGIN: f32 = 12.;
		let size = (bounds.size() + Vec2::splat(MARGIN * 2.)).ceil();
		let mut svg = self.child(ShapeView {
			size,
			min: Some((bounds.min - Vec2::splat(MARGIN)).floor()),
		});
		svg.attribute("aria-hidden", "true");
		svg.attribute("width", size.x.to_string());
		svg.attribute("height", size.y.to_string());
		svg.classes([network_classes::PICTURE])
	}

	/// The list saying what the picture shows, open, since a terminal hides
	/// what a closed one holds.
	pub fn said(&mut self) -> Tag<'_> {
		let mut details = self.tag("details").classes([network_classes::LIST]);
		details.attribute("open", "");
		details.tag("summary").text("The same as a list");
		let entity = details.entity;
		Tag {
			world: self.world,
			entity,
		}
	}

	/// Each field held, its name and its value, an address, whole or from the
	/// root of its site, as a link to it.
	pub fn fields(&mut self, detail: &[NetworkDetail]) {
		if detail.is_empty() {
			return;
		}
		let mut list = self.tag("dl");
		for field in detail {
			list.tag("dt").text(field.name.clone());
			let mut value = list.tag("dd");
			let is_address = ["https://", "http://", "/"]
				.iter()
				.any(|scheme| field.text.starts_with(scheme));
			match is_address {
				true => {
					let mut anchor = value.tag("a");
					anchor.attribute("href", field.text.clone());
					anchor.text(field.text.clone());
				}
				false => {
					value.text(field.text.clone());
				}
			}
		}
	}

	/// `words` as a link to `href`, or alone where there is none.
	pub fn link(&mut self, href: Option<String>, words: &str) {
		match href {
			Some(href) => {
				let mut anchor = self.tag("a");
				anchor.attribute("href", href);
				anchor.text(words);
			}
			None => {
				self.text(words);
			}
		}
	}

	/// What a part of a picture is drawn in: a link to `href`, outside the
	/// keyboard's walk since the list holds the same, or a plain group.
	pub fn anchor(&mut self, href: Option<String>) -> Tag<'_> {
		match href {
			Some(href) => {
				let mut anchor = self.tag("a");
				anchor.attribute("href", href);
				anchor.attribute("tabindex", "-1");
				anchor
			}
			None => self.tag("g"),
		}
	}
}

/// How a box is drawn: the lines of words in it and its size.
pub(super) struct MarkBox {
	pub lines: Vec<String>,
	/// Smaller lines beneath them.
	pub notes: Vec<String>,
	pub size: Vec2,
	/// Its size without the notes.
	pub bare: Vec2,
}

impl MarkBox {
	/// How many characters a line of a name holds.
	const LINE: usize = 20;
	/// How far apart lines are.
	pub const LEADING: f32 = 15.;

	/// A box holding `label`, over two lines at most, and smaller `notes`.
	pub fn new(label: &str, notes: impl IntoIterator<Item = String>) -> Self {
		let mut lines = vec![String::new()];
		for word in label.split_whitespace() {
			let line = lines.last_mut().expect("begins with one");
			let length = line.chars().count() + word.chars().count();
			match !line.is_empty() && length >= Self::LINE {
				true => lines.push(word.into()),
				false => {
					if !line.is_empty() {
						line.push(' ');
					}
					line.push_str(word);
				}
			}
		}
		if lines.len() > 2 {
			lines.truncate(2);
			lines[1].push('…');
		}
		for line in &mut lines {
			if line.chars().count() > Self::LINE + 4 {
				*line =
					line.chars().take(Self::LINE + 2).chain(['…']).collect();
			}
		}
		let bare = Vec2::new(
			lines
				.iter()
				.map(|line| Self::width(line, 13.))
				.fold(28., f32::max)
				+ 20.,
			lines.len() as f32 * Self::LEADING + 14.,
		);
		let notes = notes.into_iter().collect::<Vec<_>>();
		Self {
			size: Vec2::new(
				notes
					.iter()
					.map(|note| Self::width(note, 11.) + 20.)
					.fold(bare.x, f32::max),
				bare.y + notes.len() as f32 * Self::LEADING,
			),
			bare,
			lines,
			notes,
		}
	}

	/// About how wide `text` is at `size`, with no font to measure it by: a
	/// little over the common faces, so a word never leaves its box.
	pub fn width(text: &str, size: f32) -> f32 {
		text.chars()
			.map(|char| match char {
				'i' | 'j' | 'l' | 't' | 'f' | 'r' | 'I' | ' ' | '.' | ','
				| '\'' | '(' | ')' | '-' | ':' | '|' => 0.36,
				'm' | 'w' | 'M' | 'W' | '@' | '%' | '…' => 0.92,
				char if char.is_uppercase() => 0.7,
				char if char.is_ascii()
					|| char.is_alphabetic() && char < '\u{1100}' =>
				{
					0.58
				}
				_ => 1.,
			})
			.sum::<f32>()
			* size
	}
}

/// `number` of `what`, ie `1 link` and `2 links`.
pub(super) fn count(number: usize, what: &str) -> String {
	match number {
		1 => format!("1 {what}"),
		_ => format!("{number} {what}s"),
	}
}

/// The children of `entity`.
pub(super) fn children_of(world: &World, entity: Entity) -> Vec<Entity> {
	world
		.get::<Children>(entity)
		.map(|children| children.iter().collect())
		.unwrap_or_default()
}
