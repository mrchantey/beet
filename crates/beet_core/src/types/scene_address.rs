//! [`SceneAddress`]: a pointer below a record, to an entity, a component or a
//! field, with one parser and one formatter for every surface that points.
use crate::prelude::*;

/// A pointer below a record: a **place** (entity steps), a **component** and a
/// **field**, each part present or absent by what is pointed at, and above
/// them the scene a scoped address names.
///
/// ```text
/// address   = [ place "/" ] component [ "." field ]   ; into a component
///           | place                                    ; an entity
///           | field                                    ; into a value the root names
/// place     = key ( ">" key )*
/// component = a DefId, its fragment always written ("#main" for a main def),
///             or in source the type as markup names it, ie `Slider`
/// field     = segment ( "." segment )*                 ; a name, a data key or "[n]"
/// scoped    = docpath "#" address
/// ```
///
/// The [`AddressRoot`] a text is parsed with says which production applies.
/// The component is the part after the last `/`, since neither a component
/// nor a field holds one, and its field starts at the first `.` after a def
/// id's `#`, or after a type name. A step `>` enters the document an
/// `Instance` shows.
///
/// ```
/// # use beet_core::prelude::*;
/// let text = "routes/index.md#0/Instance.0>0/org.beet.core#value.count";
/// let address = SceneAddress::parse(text, AddressRoot::Scene).unwrap();
/// address.place().len().xpect_eq(2);
/// address.def().unwrap().as_str().xpect_eq("org.beet.core#value");
/// address.field().to_string().xpect_eq("count");
/// address.to_string().xpect_eq(text);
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
	/// The field within the component or value, empty for the whole of it.
	field: FieldPath,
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
	/// A document's entities, ie `@comp:`: `[place "/"] component ["."
	/// field]`, the component a def id or a type name, or a place alone
	/// when the part after the last `/` names neither, ie `0/#text.0`.
	Document,
	/// A document's entities where every component is a def id, what is
	/// stored of one, ie a timeline's addresses: as [`Self::Scene`] with the
	/// document already known, so a bare name is a place and never a type.
	Compiled,
	/// The world's resources, ie `@res:`: a component and an optional
	/// field, no place.
	Resources,
	/// A value its root already names (a record, props, a request param):
	/// a field alone.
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
			AddressRoot::Resources => match text.contains('/') {
				true => Err(reader.refuse(
					"names a place, and a resource is no entity's, ie \
					 `Type.field`",
				)),
				false => reader.component(text, true)?.ok_or_else(|| {
					reader.refuse("names no resource, ie `Type.field`")
				}),
			},
			AddressRoot::Document => reader.relative(text, true),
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

	/// The address of the entity at the end of `steps`.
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
		self
	}

	/// This address into `field`, which needs a component when a place is
	/// given, since a place alone ends at the entity.
	pub fn with_field(mut self, field: FieldPath) -> Self {
		self.field = field;
		self
	}

	/// This address scoped to the document `scene`.
	pub fn with_scene(mut self, scene: DocPath) -> Self {
		self.scene = Some(scene);
		self
	}

	/// The entity the place ends at, `None` for this entity.
	pub fn entity(&self) -> Option<&EntityKey> { self.place.last() }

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
		if let Some(component) = &self.component {
			if !self.place.is_empty() {
				f.write_str("/")?;
			}
			write!(f, "{component}")?;
			if !self.field.is_empty() {
				f.write_str(".")?;
			}
		}
		write!(f, "{}", self.field)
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
	/// A component address with an optional place, or a place alone, a
	/// component named as markup names it taken where `named`.
	fn relative(&self, text: &str, named: bool) -> Result<SceneAddress> {
		if text.is_empty() {
			return Err(self.refuse("names nothing"));
		}
		let (place, tail) = match text.rsplit_once('/') {
			Some((place, tail)) => (Some(place), tail),
			None => (None, text),
		};
		match self.component(tail, named)? {
			Some(address) => match place {
				Some(place) => address.with_place(self.place(place)?),
				None => address,
			},
			None => SceneAddress::of_place(self.place(text)?),
		}
		.xok()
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
		let field = match field.strip_prefix('.') {
			Some(field) => self.field(field)?,
			None => FieldPath::default(),
		};
		SceneAddress::of_component(component)
			.with_field(field)
			.xsome()
			.xok()
	}

	/// The steps of a place, each a key, `>` between them.
	fn place(&self, text: &str) -> Result<Vec<EntityKey>> {
		text.split('>')
			.map(|step| match step.is_empty() {
				true => Err(self.refuse("has an empty place step")),
				false => EntityKey::parse(step),
			})
			.collect()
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
		round_trip("PageRoot/DocMeta.title", AddressRoot::Document).xpect_eq(
			SceneAddress::of_component(AddressComponent::Named(
				"DocMeta".into(),
			))
			.with_place([key("PageRoot")])
			.with_field(FieldPath::new(["title"])),
		);
		round_trip("Slider.value", AddressRoot::Document)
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

	#[crate::test]
	fn a_main_def_writes_its_fragment() {
		let address = SceneAddress::parse(
			"org.beet.scene#main.title",
			AddressRoot::Document,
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
		err("0>/Foo", AddressRoot::Document).xpect_contains("empty place step");
		err("main.bsx#0/org.beet.ui#", AddressRoot::Scene)
			.xpect_contains("names the component `org.beet.ui#`");
		err("Bad-Type.x", AddressRoot::Document).xpect_contains("no type name");
		err("routes/index.md", AddressRoot::Scene)
			.xpect_contains("no document");
		err("routes/index.md#", AddressRoot::Scene)
			.xpect_contains("names nothing");
	}
}
