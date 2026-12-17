//! [`SceneAddress`]: a pointer below a record, to an entity, an attribute, a
//! component, a field or a part of one, with one parser and one formatter for
//! every surface that points.
use crate::prelude::*;

/// A pointer below a record: a **place** (entity steps), then a **component**
/// and a **field**, or an **attribute**, each part present or absent by what
/// is pointed at, and above them the scene a scoped address names. A field may
/// end in a **view part**, one named part of its value seen through its
/// type's [`FieldView`].
///
/// ```text
/// address   = [ place "/" ] component [ "." field [ ":" part ] ] ; into a component
///           | [ place "/" ] attribute                  ; an element's attribute
///           | place                                    ; an entity
///           | field                                    ; into a value the root names
/// place     = key ( ">" key )*
/// component = a DefId, its fragment always written ("#main" for a main def),
///             or in source the type as markup names it, ie `Slider`
/// attribute = "@" name                                 ; to the end of the text
/// field     = segment ( "." segment )*                 ; a name, a data key or "[n]"
/// part      = name                                     ; ie `z` of a rotation
/// scoped    = docpath "#" address
/// ```
///
/// The [`AddressRoot`] a text is parsed with says which production applies.
/// The component is the part after the last `/`, since neither a component
/// nor a field holds one, and its field starts at the first `.` after a def
/// id's `#`, or after a type name. A step `>` enters the document an
/// `Instance` shows.
///
/// An attribute is named on its element, `bottom/@fill`, whether or not it is
/// there. Markup keys an attribute's own entity by the same text, so a place
/// ending in one is the attribute, unless a component of that entity follows.
/// An attribute written twice is numbered as markup keys it, `@class.1` the
/// second `class`, see [`SceneBody::attribute`].
///
/// A view part, `Transform.rotation:z`, is one part of the field's value as
/// its type's [`FieldView`] sees it, ie a rotation's angle about Z. No field segment
/// under a component holds `:`, so a part never collides with a real field,
/// and an attribute's name runs to the end of the text, so `@xlink:href` is
/// an attribute and never a view.
///
/// ```
/// # use beet_core::prelude::*;
/// let text = "routes/index.md#0/Instance.0>0/org.beet.core#value.count";
/// let address = SceneAddress::parse(text, AddressRoot::Scene).unwrap();
/// address.place().len().xpect_eq(2);
/// address.def().unwrap().as_str().xpect_eq("org.beet.core#value");
/// address.field().to_string().xpect_eq("count");
/// address.to_string().xpect_eq(text);
///
/// let address =
/// 	SceneAddress::parse("bottom/@fill", AddressRoot::Entities).unwrap();
/// address.entity().unwrap().as_str().xpect_eq("bottom");
/// address.attribute().as_deref().xpect_eq(Some("fill"));
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash, Get)]
pub struct SceneAddress {
	/// The document a scoped address names, above the record.
	scene: Option<DocPath>,
	/// The entity steps, each after the first entering the document an
	/// `Instance` shows; empty for this entity, or no entity at all.
	place: Vec<EntityKey>,
	/// The component pointed into, absent for an entity or a value's field.
	component: Option<AddressComponent>,
	/// The attribute named on the entity, never beside a component.
	attribute: Option<SmolStr>,
	/// The field within the component or value, empty for the whole of it.
	field: FieldPath,
	/// The part of the field's value its type's [`FieldView`] names, ie `z`
	/// of a rotation, only ever after a component's field.
	view_part: Option<SmolStr>,
}

/// The component of a [`SceneAddress`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AddressComponent {
	/// A component by its def id, written with its fragment, ie
	/// `org.beet.core#value` or `org.beet.scene#main`.
	Def(DefId),
	/// A component as markup names it, a type name resolved to its def id
	/// as its document lowers, ie `Slider` or `beet::Slider`.
	Named(SmolStr),
}

/// What an address is relative to, which decides the production its text
/// is parsed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AddressRoot {
	/// A scoped address, `document#address`, the first `#` ending the
	/// document: a patch's target, the editor's. Its component is a def id,
	/// so a place alone is told by the absence of one, ie
	/// `routes/guide.md#0/ul.0/li.1`.
	Scene,
	/// A document's entities, ie `$entity:`: `[place "/"] component ["."
	/// field]`, the component a def id or a type name, an attribute, or a
	/// place alone when the part after the last `/` names none of them, ie
	/// `0/#text.0`.
	Entities,
	/// A document's entities where every component is a def id, what is
	/// stored of one, ie a timeline's addresses: as [`Self::Scene`] with the
	/// document already known, so a bare name is a place and never a type.
	Compiled,
	/// The world's resources, ie `$res:`: a component and an optional
	/// field, no place and no attribute.
	Resources,
	/// A value its root already names (a record, props, a request param):
	/// a field alone, where `@type` is a data key like any other.
	Value,
}

impl SceneAddress {
	/// Parse `text` as the production `root` takes.
	///
	/// # Errors
	/// Errors naming `text` and what is wrong with it.
	pub fn parse(text: &str, root: AddressRoot) -> Result<Self> {
		let reader = Reader { text };
		match root {
			AddressRoot::Value => match text.is_empty() {
				true => Err(reader.refuse("names no field")),
				false => Self::of_field(reader.field(text)?).xok(),
			},
			AddressRoot::Resources if text.contains('/') => Err(reader.refuse(
				"names a place, and a resource is no entity's, ie \
					 `Type.field`",
			)),
			AddressRoot::Resources if text.starts_with('@') => {
				Err(reader
					.refuse("names an attribute, and a resource has none"))
			}
			AddressRoot::Resources => {
				reader.component(text, true)?.ok_or_else(|| {
					reader.refuse("names no resource, ie `Type.field`")
				})
			}
			AddressRoot::Entities => reader.relative(text, true),
			AddressRoot::Compiled => reader.relative(text, false),
			AddressRoot::Scene => {
				let Some((scene, address)) = text.split_once('#') else {
					return Err(reader.refuse(
						"names no document, a scoped address is \
						 `document#address`",
					));
				};
				reader
					.relative(address, false)?
					.with_scene(DocPath::parse(scene)?)
					.xok()
			}
		}
	}

	/// The address of `field` within a value its root names.
	pub fn of_field(field: FieldPath) -> Self { Self { field, ..default() } }

	/// The address of the whole `component` on this entity.
	pub fn of_component(component: impl Into<AddressComponent>) -> Self {
		Self {
			component: Some(component.into()),
			..default()
		}
	}

	/// The address of the attribute `name` of this entity.
	pub fn of_attribute(name: impl Into<SmolStr>) -> Self {
		Self {
			attribute: Some(name.into()),
			..default()
		}
	}

	/// The address of the entity at the end of `steps`, the attribute itself
	/// where that entity is keyed as one, ie `0/p.0/@class`.
	pub fn of_place<K: Into<EntityKey>>(
		steps: impl IntoIterator<Item = K>,
	) -> Self {
		Self::default().with_place(steps)
	}

	/// This address at the place `steps` reach.
	pub fn with_place<K: Into<EntityKey>>(
		mut self,
		steps: impl IntoIterator<Item = K>,
	) -> Self {
		self.place = steps.into_iter().map(Into::into).collect();
		if self.component.is_none()
			&& self.attribute.is_none()
			&& let Some((owner, name)) =
				self.place.last().and_then(EntityKey::as_attribute)
		{
			self.place.pop();
			self.place.push(owner);
			self.attribute = Some(name);
		}
		self
	}

	/// This address into `field`, which needs a component when a place is
	/// given, since a place alone ends at the entity.
	pub fn with_field(mut self, field: FieldPath) -> Self {
		self.field = field;
		self
	}

	/// This address at the view part `part` of its field's value.
	pub fn with_view_part(mut self, part: impl Into<SmolStr>) -> Self {
		self.view_part = Some(part.into());
		self
	}

	/// This address at its whole field, no view part.
	pub fn without_view_part(mut self) -> Self {
		self.view_part = None;
		self
	}

	/// This address scoped to the document `scene`.
	pub fn with_scene(mut self, scene: DocPath) -> Self {
		self.scene = Some(scene);
		self
	}

	/// This address with no scene, relative to the one it was scoped to.
	pub fn without_scene(mut self) -> Self {
		self.scene = None;
		self
	}

	/// The entity the place ends at, an attribute's element, `None` for this
	/// entity.
	pub fn entity(&self) -> Option<&EntityKey> { self.place.last() }

	/// The first [positional step](EntityKey::positional_step) of the
	/// place, read over each document it enters, ie `Route.1` of
	/// `main.bsx#router/Route.1`: what a source edit can renumber under it.
	pub fn positional_step(&self) -> Option<&str> {
		self.place.iter().find_map(EntityKey::positional_step)
	}

	/// The component's def id, `None` for no component or one named as
	/// markup names it.
	pub fn def(&self) -> Option<&DefId> {
		match &self.component {
			Some(AddressComponent::Def(def)) => Some(def),
			_ => None,
		}
	}
}

/// The canonical text, which [`SceneAddress::parse`] reads back with the
/// root it was parsed with.
impl core::fmt::Display for SceneAddress {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		if let Some(scene) = &self.scene {
			write!(f, "{scene}#")?;
		}
		for (index, step) in self.place.iter().enumerate() {
			if index > 0 {
				f.write_str(">")?;
			}
			f.write_str(step.as_str())?;
		}
		if !self.place.is_empty()
			&& (self.component.is_some() || self.attribute.is_some())
		{
			f.write_str("/")?;
		}
		if let Some(attribute) = &self.attribute {
			write!(f, "@{attribute}")?;
		}
		if let Some(component) = &self.component {
			write!(f, "{component}")?;
			if !self.field.is_empty() {
				f.write_str(".")?;
			}
		}
		write!(f, "{}", self.field)?;
		if let Some(part) = &self.view_part {
			write!(f, ":{part}")?;
		}
		Ok(())
	}
}

impl From<DefId> for AddressComponent {
	fn from(def: DefId) -> Self { Self::Def(def) }
}

/// A def id with its fragment always written, so it reads as no entity key.
impl core::fmt::Display for AddressComponent {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Def(def) => f.write_str(&def.explicit()),
			Self::Named(name) => f.write_str(name),
		}
	}
}

/// The productions over one address text, each error naming it.
struct Reader<'a> {
	text: &'a str,
}

impl Reader<'_> {
	const ATTRIBUTE_STEP: &'static str =
		"steps `>` into an attribute, which shows no document";

	/// A component or an attribute with an optional place, or a place alone,
	/// a component named as markup names it taken where `named`.
	fn relative(&self, text: &str, named: bool) -> Result<SceneAddress> {
		if text.is_empty() {
			return Err(self.refuse("names nothing"));
		}
		let (place, tail) = match text.rsplit_once('/') {
			Some((place, tail)) => (Some(place), tail),
			None => (None, text),
		};
		let address = match tail.strip_prefix('@') {
			Some(name) => Some(self.attribute(name)?),
			None => self.component(tail, named)?,
		};
		match (address, place) {
			(Some(address), Some(place)) => {
				address.with_place(self.place(place)?)
			}
			(Some(address), None) => address,
			(None, _) => SceneAddress::of_place(self.place(text)?),
		}
		.xok()
	}

	/// The attribute `name`, any name html allows one.
	fn attribute(&self, name: &str) -> Result<SceneAddress> {
		if name.is_empty() {
			return Err(self.refuse("names no attribute, ie `@fill`"));
		}
		match name.chars().find(|ch| {
			ch.is_whitespace()
				|| ch.is_control()
				|| matches!(ch, '"' | '\'' | '=' | '>')
		}) {
			Some('>') => Err(self.refuse(Self::ATTRIBUTE_STEP)),
			Some(ch) => Err(self.refuse(format!(
				"names the attribute `{name}`, which holds `{ch}`"
			))),
			None => SceneAddress::of_attribute(name).xok(),
		}
	}

	/// The component and field `text` names, `None` when it names no
	/// component: a key, which holds `#` only first (`#text.0`), or with no
	/// `named` one, a type name.
	fn component(
		&self,
		text: &str,
		named: bool,
	) -> Result<Option<SceneAddress>> {
		let (component, field) = match text.find('#') {
			// a def id's field starts at the first `.` after its `#`
			Some(hash) if hash > 0 => {
				let end =
					text[hash..].find('.').map_or(text.len(), |dot| hash + dot);
				let def = &text[..end];
				if let Err(reason) = DefId::check(def) {
					return Err(self.refuse(format!(
						"names the component `{def}`, a def id that {reason}"
					)));
				}
				(AddressComponent::Def(DefId::parse(def)?), &text[end..])
			}
			_ if named && text.starts_with(Self::is_name_start) => {
				let end = text.find('.').unwrap_or(text.len());
				let name = &text[..end];
				if name.replace("::", "").contains(':') {
					return Err(self.refuse(format!(
						"names a view part within `{name}`, where a part ends \
						 the address after its field, ie `Transform.rotation:z`"
					)));
				}
				if !Self::is_type_name(name) {
					return Err(self.refuse(format!(
						"names the type `{name}`, which is no type name, ie \
						 `Slider` or `beet::Slider`"
					)));
				}
				(AddressComponent::Named(name.into()), &text[end..])
			}
			_ => return Ok(None),
		};
		let (field, part) = match field.strip_prefix('.') {
			Some(field) => match field.split_once(':') {
				Some((field, part)) => {
					(self.field(field)?, Some(self.part(part)?))
				}
				None => (self.field(field)?, None),
			},
			None => (FieldPath::default(), None),
		};
		let address = SceneAddress::of_component(component).with_field(field);
		match part {
			Some(part) => address.with_view_part(part),
			None => address,
		}
		.xsome()
		.xok()
	}

	/// A view part, a name holding no separator of its own.
	fn part(&self, part: &str) -> Result<SmolStr> {
		if part.is_empty() {
			return Err(self.refuse("names no view part, ie `rotation:z`"));
		}
		match part
			.chars()
			.find(|ch| !(ch.is_ascii_alphanumeric() || *ch == '_'))
		{
			Some(ch) => Err(self.refuse(format!(
				"names the view part `{part}`, which holds `{ch}`, where a \
				 part ends the address"
			))),
			None => SmolStr::new(part).xok(),
		}
	}

	/// The steps of a place, each a key, `>` between them.
	fn place(&self, text: &str) -> Result<Vec<EntityKey>> {
		let steps = text
			.split('>')
			.map(|step| match step {
				"" => Err(self.refuse("has an empty place step")),
				step if step.starts_with('@') => Err(self.refuse(
					"has a place starting with an attribute, which follows \
					 its element, ie `bottom/@fill`",
				)),
				step => EntityKey::parse(step),
			})
			.collect::<Result<Vec<_>>>()?;
		match steps.split_last() {
			Some((_, above))
				if above.iter().any(|step| step.as_attribute().is_some()) =>
			{
				Err(self.refuse(Self::ATTRIBUTE_STEP))
			}
			_ => steps.xok(),
		}
	}

	/// A field path, each segment a name, a data key or `[n]`.
	fn field(&self, text: &str) -> Result<FieldPath> {
		text.split('.')
			.map(|segment| self.segment(segment))
			.collect::<Result<Vec<_>>>()
			.map(FieldPath::from)
	}

	/// One field segment, refusing a separator another part of the address
	/// owns.
	fn segment(&self, segment: &str) -> Result<FieldSegment> {
		if segment.is_empty() {
			return Err(self.refuse("has an empty field segment"));
		}
		if let Some(inner) = segment.strip_prefix('[') {
			return inner
				.strip_suffix(']')
				.and_then(|index| index.parse::<usize>().ok())
				.map(FieldSegment::index)
				.ok_or_else(|| {
					self.refuse(format!(
						"has the malformed index `{segment}`, ie `[0]`"
					))
				});
		}
		match segment.chars().find(|ch| {
			ch.is_whitespace() || matches!(ch, '[' | ']' | '/' | '#' | '>')
		}) {
			Some(ch) => Err(self.refuse(format!(
				"has the field segment `{segment}`, which holds `{ch}`"
			))),
			None => FieldSegment::key(segment).xok(),
		}
	}

	/// Whether `name` is a type as markup names it, `::` joined identifiers.
	fn is_type_name(name: &str) -> bool {
		name.split("::").all(|part| {
			part.starts_with(Self::is_name_start)
				&& part
					.chars()
					.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
		})
	}

	fn is_name_start(ch: char) -> bool { ch.is_ascii_alphabetic() || ch == '_' }

	/// An error naming the whole address and `reason`.
	fn refuse(&self, reason: impl core::fmt::Display) -> BevyError {
		bevyhow!("the address `{}` {reason}", self.text)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// `text` parsed with `root`, checked to format back to itself.
	fn round_trip(text: &str, root: AddressRoot) -> SceneAddress {
		let address = SceneAddress::parse(text, root).unwrap();
		address.to_string().xpect_eq(text);
		SceneAddress::parse(&address.to_string(), root)
			.unwrap()
			.xpect_eq(address.clone());
		address
	}

	fn def(text: &str) -> DefId { DefId::parse(text).unwrap() }

	fn key(text: &str) -> EntityKey { EntityKey::parse(text).unwrap() }

	fn err(text: &str, root: AddressRoot) -> String {
		SceneAddress::parse(text, root).unwrap_err().to_string()
	}

	/// An inserted entity's key, its parent's then `+` and a TID, is a place
	/// step like any, and a component with no place names a scene's resource.
	#[crate::test]
	fn an_inserted_entity_and_a_resource() {
		round_trip("routes/index.md#0/ul.0/+3lf2a7kq3xc2a", AddressRoot::Scene)
			.xpect_eq(
				SceneAddress::of_place([key("0/ul.0/+3lf2a7kq3xc2a")])
					.with_scene(DocPath::parse("routes/index.md").unwrap()),
			);
		round_trip(
			"routes/index.md#0/ul.0/+3lf2a7kq3xc2a/org.beet.core#value.count",
			AddressRoot::Scene,
		)
		.entity()
		.unwrap()
		.clone()
		.xpect_eq(key("0/ul.0/+3lf2a7kq3xc2a"));
		let resource =
			round_trip("main.bsx#org.beet.ui#theme", AddressRoot::Scene);
		resource.place().len().xpect_eq(0);
		resource
			.def()
			.unwrap()
			.clone()
			.xpect_eq(def("org.beet.ui#theme"));
	}

	#[crate::test]
	fn a_positional_step_in_any_document() {
		let step = |text: &str| {
			SceneAddress::parse(text, AddressRoot::Scene)
				.unwrap()
				.positional_step()
				.map(SmolStr::new)
		};
		step("main.bsx#router/Route.1/org.beet.core#value")
			.xpect_eq(Some("Route.1".into()));
		step("main.bsx#router>0/p.2").xpect_eq(Some("p.2".into()));
		step("main.bsx#router/org.beet.ui#theme").xpect_none();
		step("main.bsx#org.beet.ui#theme").xpect_none();
	}

	#[crate::test]
	fn site_theme() {
		round_trip("main.bsx#router/org.beet.ui#theme", AddressRoot::Scene)
			.xpect_eq(
				SceneAddress::of_component(def("org.beet.ui#theme"))
					.with_place([key("router")])
					.with_scene(DocPath::parse("main.bsx").unwrap()),
			);
	}

	#[crate::test]
	fn click_counter() {
		for index in ["0", "1"] {
			let text = format!(
				"routes/index.md#0/Instance.{index}>0/org.beet.core#value"
			);
			let address = round_trip(&text, AddressRoot::Scene);
			address.place().len().xpect_eq(2);
			address.entity().unwrap().clone().xpect_eq(EntityKey::ROOT);
			address.def().unwrap().xpect_eq(def("org.beet.core#value"));
		}
	}

	#[crate::test]
	fn a_record_field() {
		for text in ["count", "title", "displayName", "address.city"] {
			round_trip(text, AddressRoot::Value)
				.field()
				.to_string()
				.xpect_eq(text);
		}
		round_trip("rows.[0].name", AddressRoot::Value)
			.field()
			.clone()
			.xpect_eq(FieldPath::new([
				FieldSegment::key("rows"),
				FieldSegment::index(0),
				FieldSegment::key("name"),
			]));
	}

	#[crate::test]
	fn a_tone_variable() {
		round_trip(
			"org.beet.ui#themeTones.primary.[40]",
			AddressRoot::Resources,
		)
		.xpect_eq(
			SceneAddress::of_component(def("org.beet.ui#themeTones"))
				.with_field(FieldPath::new([
					FieldSegment::key("primary"),
					FieldSegment::index(40),
				])),
		);
	}

	#[crate::test]
	fn a_request_param() {
		round_trip("theme.primary", AddressRoot::Value)
			.component()
			.is_none()
			.xpect_true();
	}

	#[crate::test]
	fn the_editors_target() {
		round_trip("routes/guide.md#0/ul.0/li.1", AddressRoot::Scene).xpect_eq(
			SceneAddress::of_place([key("0/ul.0/li.1")])
				.with_scene(DocPath::parse("routes/guide.md").unwrap()),
		);
		// a minted text key holds `#` only first
		round_trip("routes/guide.md#0/#text.0", AddressRoot::Scene)
			.component()
			.is_none()
			.xpect_true();
	}

	#[crate::test]
	fn a_named_entitys_component() {
		round_trip("PageRoot/DocMeta.title", AddressRoot::Entities).xpect_eq(
			SceneAddress::of_component(AddressComponent::Named(
				"DocMeta".into(),
			))
			.with_place([key("PageRoot")])
			.with_field(FieldPath::new(["title"])),
		);
		round_trip("Slider.value", AddressRoot::Entities)
			.place()
			.is_empty()
			.xpect_true();
		round_trip("beet::Slider", AddressRoot::Resources)
			.field()
			.is_empty()
			.xpect_true();
	}

	/// A key reading as a type name in a document's source is a place in
	/// what is stored of it.
	#[crate::test]
	fn a_compiled_entity() {
		for text in ["boop", "0/Instance.0", "PageRoot/DocMeta.0"] {
			round_trip(text, AddressRoot::Compiled)
				.xpect_eq(SceneAddress::of_place([key(text)]));
		}
		round_trip("leaf/org.beet.ui#theme.primary", AddressRoot::Compiled)
			.xpect_eq(
				SceneAddress::of_component(def("org.beet.ui#theme"))
					.with_place([key("leaf")])
					.with_field(FieldPath::new(["primary"])),
			);
	}

	/// Every root taking an attribute, the address built from its key or its
	/// parts equal to the one parsed.
	#[crate::test]
	fn an_attribute() {
		let scene = |address: SceneAddress, path: &str| {
			address.with_scene(DocPath::parse(path).unwrap())
		};
		for (place, name) in [
			("bottom", "fill"),
			("0/svg.0/path.1", "stroke-width"),
			("bottom", "xlink:href"),
			("0/p.0", "class.1"),
		] {
			let text = format!("{place}/@{name}");
			let expected =
				SceneAddress::of_attribute(name).with_place([key(place)]);
			SceneAddress::of_place([key(&text)]).xpect_eq(expected.clone());
			for root in [AddressRoot::Entities, AddressRoot::Compiled] {
				round_trip(&text, root).xpect_eq(expected.clone());
			}
			round_trip(&format!("main.bsx#{text}"), AddressRoot::Scene)
				.xpect_eq(scene(expected, "main.bsx"));
		}
		for root in [AddressRoot::Entities, AddressRoot::Compiled] {
			round_trip("@fill", root)
				.xpect_eq(SceneAddress::of_attribute("fill"));
		}
		// inside the document an instance shows
		round_trip("routes/index.md#0/Instance.0>0/@fill", AddressRoot::Scene)
			.xpect_eq(scene(
				SceneAddress::of_place([key("0/Instance.0"), key("0/@fill")]),
				"routes/index.md",
			))
			.place()
			.len()
			.xpect_eq(2);
	}

	/// A component of the attribute's own entity keeps it as the place, and a
	/// value has data keys, never attributes.
	#[crate::test]
	fn an_attribute_is_never_beside_a_component() {
		let text = "0/p.0/@class/org.beet.core#value";
		let expected = SceneAddress::of_component(def("org.beet.core#value"))
			.with_place([key("0/p.0/@class")]);
		for root in [AddressRoot::Entities, AddressRoot::Compiled] {
			round_trip(text, root).xpect_eq(expected.clone());
		}
		round_trip(&format!("main.bsx#{text}"), AddressRoot::Scene)
			.attribute()
			.is_none()
			.xpect_true();
		round_trip("@type", AddressRoot::Value)
			.xpect_eq(SceneAddress::of_field(FieldPath::new(["@type"])));
	}

	#[crate::test]
	fn refuses_a_malformed_attribute() {
		for (text, expected) in [
			("@", "names no attribute"),
			("bottom/@", "names no attribute"),
			("bottom/@fill>0", "into an attribute"),
			("bottom/@fill>0/p.0", "into an attribute"),
			("bottom/@on click", "holds ` `"),
			("@fill/org.beet.core#value.x", "starting with an attribute"),
			("0>@fill", "starting with an attribute"),
		] {
			for root in [AddressRoot::Entities, AddressRoot::Compiled] {
				err(text, root).xpect_contains(expected);
			}
			err(&format!("main.bsx#{text}"), AddressRoot::Scene)
				.xpect_contains(expected);
		}
		err("@fill/Transform.scale", AddressRoot::Entities)
			.xpect_contains("starting with an attribute");
		err("@fill", AddressRoot::Resources)
			.xpect_contains("a resource has none");
	}

	/// A view part follows a component's field, and an attribute's name runs
	/// to the end of the text, so a `:` there is the name's.
	#[crate::test]
	fn a_view_part() {
		let address = round_trip("Transform.rotation:z", AddressRoot::Entities);
		address.field().to_string().xpect_eq("rotation");
		address.view_part().as_deref().xpect_eq(Some("z"));
		round_trip(
			"logo/org.beet.vnd.bevytransform#transform.rotation:z",
			AddressRoot::Compiled,
		)
		.xpect_eq(
			SceneAddress::of_component(def(
				"org.beet.vnd.bevytransform#transform",
			))
			.with_place([key("logo")])
			.with_field(FieldPath::new(["rotation"]))
			.with_view_part("z"),
		);
		round_trip(
			"main.bsx#logo/org.beet.vnd.bevytransform#transform.rotation:z",
			AddressRoot::Scene,
		);
		round_trip("bottom/@xlink:href", AddressRoot::Entities)
			.attribute()
			.as_deref()
			.xpect_eq(Some("xlink:href"));
		for (text, expected) in [
			("Transform.rotation:", "names no view part"),
			("Transform:z.rotation", "a part ends the address"),
			("Transform.rotation:z.x", "a part ends the address"),
			("Transform.rotation:z:x", "holds `:`"),
		] {
			err(text, AddressRoot::Entities).xpect_contains(expected);
		}
	}

	#[crate::test]
	fn a_main_def_writes_its_fragment() {
		let address = SceneAddress::parse(
			"org.beet.scene#main.title",
			AddressRoot::Entities,
		)
		.unwrap();
		address.def().unwrap().as_str().xpect_eq("org.beet.scene");
		address.to_string().xpect_eq("org.beet.scene#main.title");
	}

	#[crate::test]
	fn errors_name_the_text() {
		err("", AddressRoot::Value).xpect_contains("names no field");
		err("a..b", AddressRoot::Value)
			.xpect_contains("`a..b`")
			.xpect_contains("empty field segment");
		err("rows.[x]", AddressRoot::Value).xpect_contains("malformed index");
		err("a/b", AddressRoot::Value).xpect_contains("holds `/`");
		err("x/Theme.hue", AddressRoot::Resources)
			.xpect_contains("names a place");
		err("0>/Foo", AddressRoot::Entities).xpect_contains("empty place step");
		err("main.bsx#0/org.beet.ui#", AddressRoot::Scene)
			.xpect_contains("names the component `org.beet.ui#`");
		err("Bad-Type.x", AddressRoot::Entities).xpect_contains("no type name");
		err("routes/index.md", AddressRoot::Scene)
			.xpect_contains("no document");
		err("routes/index.md#", AddressRoot::Scene)
			.xpect_contains("names nothing");
	}
}
