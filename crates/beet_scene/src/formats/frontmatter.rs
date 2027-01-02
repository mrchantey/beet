//! Frontmatter: the metadata a document's root entity declares, as opposed to
//! the scene beneath it. It is what the document's record holds and its
//! package lists ([`SceneRef::meta`]), so a page of cards fetches no scene.
//!
//! It is components, those whose type data says so, `#[reflect(Frontmatter)]`
//! ([`ReflectFrontmatter`]), and never a format: a BSX document writes them as
//! its root's spreads, a structured one as its root's components, and a
//! markdown document as the block it leads with. They are read from the root
//! alone. The same component on any other entity is that entity's, ie the
//! [`DocMeta`] of a route an entry declares.
//!
//! ## The block
//!
//! [`FrontmatterBlock`] is the block: YAML between `---` fences or TOML between
//! `+++`, read and written through serde ([`MediaType::Yaml`],
//! [`MediaType::Toml`]). It resolves through the reflect path a root spread
//! does rather than a hand-written key mapping. Its unsectioned keys declare
//! the registry's [metadata type](DocParsers::metadata_type), each table
//! (`[Section]` in TOML, a key holding a map in YAML) the component it names,
//! and an unsectioned key spelled as a type, a leading capital, the component
//! it names from its literal (`DateRange = "2016/.."`).
//!
//! A written block leaves out what a component's default holds, and is in the
//! format asked for, one of those [`FrontmatterBlock::fence`] knows, so another
//! format is a row there rather than a type of its own.
//!
//! ## A downstream component
//!
//! Declared and registered as any reflected component is, its default
//! optional:
//!
//! ```
//! # use beet_core::prelude::*;
//! # use beet_scene::prelude::*;
//! /// The course a document belongs to, declared by a `[Course]` table.
//! #[derive(Component, Reflect, LexiconDef, serde::Serialize, serde::Deserialize)]
//! #[reflect(Component, LexiconDef, Frontmatter)]
//! struct Course {
//! 	unit: SmolStr,
//! }
//!
//! let world = ScenePlugin::world();
//! world.resource::<AppTypeRegistry>().write().register::<Course>();
//! let body = FrontmatterBlock::parse("[Course]\nunit = \"BSBOPS404\"", MediaType::Toml)
//! 	.unwrap()
//! 	.components(&DocParsers::of(&world))
//! 	.unwrap();
//! let registry = world.resource::<AppTypeRegistry>().read();
//! BodyComponents::get::<Course>(&body, &registry)
//! 	.unwrap()
//! 	.unwrap()
//! 	.unit
//! 	.xpect_eq("BSBOPS404");
//! ```

use crate::prelude::*;
use beet_core::prelude::*;
use bevy::reflect::FromReflect;
use bevy::reflect::TypeRegistry;
use bevy::reflect::Typed;
use bevy::reflect::std_traits::ReflectDefault;
use core::ops::Range;

/// A parsed YAML or TOML block, the frontmatter of the document it leads
/// ([`components`](Self::components)).
///
/// ## Example
/// ```rust
/// # use beet_core::prelude::*;
/// # use beet_scene::prelude::*;
/// let fm = FrontmatterBlock::parse("title: Hello\nauthor: World", MediaType::Yaml).unwrap();
/// fm.media_type.xpect_eq(MediaType::Yaml);
/// ```
#[derive(Debug)]
pub struct FrontmatterBlock {
	/// The format the block was written in, one [`FrontmatterBlock::fence`] knows.
	pub media_type: MediaType,
	/// The parsed pairs grouped by the component their section names, in source
	/// order. Unsectioned pairs carry `None` and target the registry's
	/// [metadata type](DocParsers::metadata_type).
	sections: Vec<FrontmatterSection>,
	/// Where the block's content starts in its document, what an error in it
	/// counts from.
	offset: usize,
	/// Where each key was written in its document.
	written: WrittenFields,
}

/// One `[Component]` group of a frontmatter block.
#[derive(Debug)]
struct FrontmatterSection {
	/// The component this group's keys declare, `None` for the unsectioned
	/// group targeting the registry's metadata type.
	component: Option<SmolStr>,
	pairs: Vec<(String, Value)>,
}

impl FrontmatterBlock {
	/// The key the `toml` crate carries a datetime under, which a block's
	/// `created = 2025-07-11` reads as.
	const TOML_DATETIME: &str = "$__toml_private_datetime";

	/// Each format a block is written in, with the fence it sits between.
	const FORMATS: [(MediaType, &'static str); 2] =
		[(MediaType::Yaml, "---"), (MediaType::Toml, "+++")];

	/// The fence a block in `media_type` sits between, refusing a format no
	/// block is written in.
	pub fn fence(media_type: &MediaType) -> Result<&'static str> {
		Self::FORMATS
			.iter()
			.find(|(format, _)| format == media_type)
			.map(|(_, fence)| *fence)
			.ok_or_else(|| {
				bevyhow!(
					"`{media_type}` is not a frontmatter format, a block is \
					YAML or TOML"
				)
			})
	}

	/// Extract and parse a leading frontmatter block from a raw source: a
	/// `---` fence parses as YAML, a `+++` fence as TOML. Returns `None` when
	/// the source has no leading fence, and refuses one
	/// [never closed](Self::assert_closed).
	///
	/// The full markdown parser extracts frontmatter as part of its pass; this
	/// standalone form serves scan-time metadata readers (eg route discovery)
	/// that must not pay for a content parse.
	pub fn extract(source: &str) -> Result<Option<Self>> {
		Self::assert_closed(source)?;
		Self::leading_block(source)
			.map(|(media_type, content, _)| {
				Self::parse_at(
					&source[content.clone()],
					media_type,
					content.start,
				)
			})
			.transpose()
	}

	/// The document beneath its leading block, as written: the whole of one
	/// with no block.
	pub fn strip(source: &str) -> &str {
		match Self::leading_block(source) {
			Some((_, _, end)) => source[end..].trim_start_matches(['\r', '\n']),
			None => source,
		}
	}

	/// Refuse a `source` whose leading block opens and never closes, which
	/// reads as a document of no metadata whose page shows it: a `+++` line,
	/// and a `---` one, a rule too, where a `key:` line follows it.
	///
	/// ## Errors
	/// Errors at the fence that opens the block.
	pub fn assert_closed(source: &str) -> Result {
		let Some((media_type, fence, body)) = Self::opening_fence(source)
		else {
			return OK;
		};
		let opens = media_type == MediaType::Toml
			|| body.lines().nth(1).is_some_and(|line| {
				line.split_once(':').is_some_and(|(key, _)| {
					key.starts_with(|first: char| first.is_ascii_lowercase())
						&& key.chars().all(|char| {
							char.is_ascii_alphanumeric()
								|| matches!(char, '_' | '-')
						})
				})
			});
		if !opens || Self::leading_block(source).is_some() {
			return OK;
		}
		Err(SourceError::located(
			bevyhow!(
				"the frontmatter this `{fence}` opens is never closed: write \
				 `{fence}` on a line of its own after its last key"
			),
			source.len() - body.len() - fence.len(),
		))
	}

	/// The format and fence `source` leads with and the rest of it from there,
	/// where the fence is a whole line, ie not a thematic break `--- foo`.
	fn opening_fence(source: &str) -> Option<(MediaType, &'static str, &str)> {
		let trimmed = source.trim_start();
		let (media_type, fence) = Self::FORMATS
			.into_iter()
			.find(|(_, fence)| trimmed.starts_with(fence))?;
		let body = &trimmed[fence.len()..];
		(body.starts_with('\n') || body.starts_with("\r\n"))
			.then_some((media_type, fence, body))
	}

	/// The leading block of `source`, its format, where its content is and
	/// where the block ends.
	fn leading_block(source: &str) -> Option<(MediaType, Range<usize>, usize)> {
		let (media_type, fence, body) = Self::opening_fence(source)?;
		let closes = body.find(&format!("\n{fence}")).map(|end| (end, fence));
		// YAML's own end of a document, a line of its own, closes a block too
		let ends = body
			.match_indices("\n...")
			.find(|(end, close)| {
				let rest = &body[end + close.len()..];
				media_type == MediaType::Yaml
					&& (rest.is_empty() || rest.starts_with(['\r', '\n']))
			})
			.map(|(end, _)| (end, "..."));
		let (end, close) = closes.into_iter().chain(ends).min()?;
		// the content is the lines between the fences, less the first's break
		let start = body.find('\n').map_or(0, |newline| newline + 1);
		let offset = source.len() - body.len();
		Some((
			media_type,
			offset + start..offset + end.max(start),
			offset + end + 1 + close.len(),
		))
	}

	/// The components a markdown document's leading block declares, and none
	/// for any other media type or a document with no block.
	///
	/// A format property rather than a content parser's: the plain text
	/// fallback reads it too, so a scan knows a page's metadata whether or not
	/// the markdown content parser is built in.
	pub fn root_components(
		bytes: &MediaBytes,
		parsers: &DocParsers,
	) -> Result<EntityBody> {
		if !matches!(bytes.media_type(), MediaType::Markdown | MediaType::Mdx) {
			return EntityBody::default().xok();
		}
		match Self::extract(core::str::from_utf8(bytes)?)? {
			Some(frontmatter) => frontmatter.components(parsers),
			None => EntityBody::default().xok(),
		}
	}

	/// Parse a raw frontmatter block, the text between its fences, through
	/// serde in `media_type`, refusing a format no block is written in: its
	/// keys holding a map are sections, the rest unsectioned.
	pub fn parse(content: &str, media_type: MediaType) -> Result<Self> {
		Self::fence(&media_type)?;
		Self::parse_at(content, media_type, 0)
	}

	/// [`parse`](Self::parse) the block whose content starts `offset` bytes
	/// into its document, which an error in it is placed by.
	pub(super) fn parse_at(
		content: &str,
		media_type: MediaType,
		offset: usize,
	) -> Result<Self> {
		let value = match content.trim().is_empty() {
			true => Value::Map(default()),
			false => media_type
				.deserialize_document::<Value>(content.as_bytes())
				.map_err(|error| SourceError::within(error, offset))?,
		};
		let Value::Map(map) = Self::normalize(value) else {
			return Err(SourceError::located(
				bevyhow!("a frontmatter block is a map of keys"),
				offset,
			));
		};
		let mut sections = vec![FrontmatterSection {
			component: None,
			pairs: Vec::new(),
		}];
		for (key, value) in map.0 {
			match value {
				Value::Map(table) => sections.push(FrontmatterSection {
					component: Some(key),
					pairs: table
						.0
						.into_iter()
						.map(|(key, value)| (key.to_string(), value))
						.collect(),
				}),
				value => sections[0].pairs.push((key.to_string(), value)),
			}
		}
		let mut written = WrittenFields::of(content, &media_type);
		written.shift(offset as u32);
		Ok(Self {
			media_type,
			sections,
			offset,
			written,
		})
	}

	/// A value typed alike whichever format wrote it: a TOML datetime, which
	/// the `toml` crate hands serde as a one-key map, as the text it was
	/// written as, so it coerces like a quoted date, and a whole number that
	/// is not negative unsigned, as the YAML subset reads it.
	fn normalize(value: Value) -> Value {
		match value {
			Value::Map(map) => match map.0.get(Self::TOML_DATETIME) {
				Some(Value::Str(text)) if map.0.len() == 1 => {
					Value::Str(text.clone())
				}
				_ => Value::Map(Map(map
					.0
					.into_iter()
					.map(|(key, value)| (key, Self::normalize(value)))
					.collect())),
			},
			Value::List(items) => {
				Value::List(items.into_iter().map(Self::normalize).collect())
			}
			Value::Int(number) if number >= 0 => Value::Uint(number as u64),
			value => value,
		}
	}

	/// This block as its document's root components: each section names its
	/// own by short type path, an unsectioned key spelled as a type declares
	/// that component from its literal, ie `DateRange = "2016-03/2018-11"`,
	/// and every other unsectioned key declares a field of the registry's
	/// [metadata type](DocParsers::metadata_type).
	///
	/// The one lowering a root spread takes, so a frontmatter key coerces to
	/// its field type as a markup literal does, `created = "2025-07-11"` a
	/// [`PrecisionDate`]. A key with no value declares nothing, and a section
	/// with no key its component at its defaults.
	///
	/// ## Errors
	/// Errors at the key whose value does not fit, or that names no field.
	pub fn components(&self, parsers: &DocParsers) -> Result<EntityBody> {
		self.placed_components(parsers)
			.map(|(components, _)| components)
	}

	/// The [`components`](Self::components), and where the fields of each were
	/// written, by the name it is keyed by.
	///
	/// ## Errors
	/// Errors as [`components`](Self::components) does.
	pub fn placed_components(
		&self,
		parsers: &DocParsers,
	) -> Result<(EntityBody, HashMap<SmolStr, WrittenFields>)> {
		let types = parsers.types().read();
		let values = LiteralValues::new(&types, parsers.def_ids());
		let mut components = EntityBody::default();
		let mut written = HashMap::default();
		for (path, declared) in self.declarations(parsers) {
			let (name, value) =
				values.declaration(&declared).map_err(|error| {
					let path = Self::refused_at(
						&values,
						&path,
						&declared,
						&error.to_string(),
					);
					let offset = self
						.written
						.get(&path)
						.map_or(self.offset, |offset| offset as usize);
					SourceError::located(error, offset)
				})?;
			written.insert(name.clone(), self.written.beneath(&path));
			components.insert(name, value);
		}
		(components, written).xok()
	}

	/// The path of the field `declared`, written at `path`, is refused for the
	/// `reason`: the last of the fewest it is refused alike with, or `path`
	/// itself where it is with none of them, ie for a field it lacks.
	fn refused_at(
		values: &LiteralValues,
		path: &FieldPath,
		declared: &NamedLiteral,
		reason: &str,
	) -> FieldPath {
		let NamedFields::Struct(fields) = &declared.fields else {
			return path.clone();
		};
		(0..fields.len())
			.find(|count| {
				let fewer = NamedLiteral {
					name: declared.name.clone(),
					fields: NamedFields::Struct(fields[..*count].to_vec()),
				};
				values
					.declaration(&fewer)
					.is_err_and(|error| error.to_string() == reason)
			})
			.unwrap_or(fields.len())
			.checked_sub(1)
			.map_or_else(
				|| path.clone(),
				|last| path.with_pushed(fields[last].0.clone()),
			)
	}

	/// Each component the block declares, and the path in it that does.
	fn declarations(
		&self,
		parsers: &DocParsers,
	) -> Vec<(FieldPath, NamedLiteral)> {
		let mut declarations = Vec::new();
		for section in &self.sections {
			let mut fields = Vec::new();
			for (key, value) in
				section.pairs.iter().filter(|(_, value)| !value.is_null())
			{
				let literal = DataLiteral::from(value.clone());
				match section.component.is_none() && Self::names_a_type(key) {
					true => {
						declarations.push((
							FieldPath::new([key.as_str()]),
							NamedLiteral {
								name: key.into(),
								fields: NamedFields::Tuple(vec![literal]),
							},
						));
					}
					false => fields.push((SmolStr::new(key), literal)),
				}
			}
			// an empty table still declares the component it names
			if !fields.is_empty() || section.component.is_some() {
				declarations.push((
					FieldPath::new(section.component.iter().cloned()),
					NamedLiteral {
						name: section.component.clone().unwrap_or_else(|| {
							parsers.metadata_type().as_str().into()
						}),
						fields: NamedFields::Struct(fields),
					},
				));
			}
		}
		declarations
	}

	/// Whether an unsectioned `key` is spelled as a type, a leading capital,
	/// so it names a component rather than a field, which is snake case.
	fn names_a_type(key: &str) -> bool {
		key.starts_with(|first: char| first.is_ascii_uppercase())
	}

	/// The component `T` this block declares, read against the types of
	/// `parsers`, `None` where it declares none.
	///
	/// ## Errors
	/// Errors where [`components`](Self::components) does, and when what it
	/// declares does not read as a `T`.
	pub fn get<T: FromReflect + Typed>(
		&self,
		parsers: &DocParsers,
	) -> Result<Option<T>> {
		BodyComponents::get::<T>(
			&self.components(parsers)?,
			&parsers.types().read(),
		)
	}

	/// The value written under the unsectioned `key`, whatever component it
	/// goes to, for a reader with no registry.
	pub fn value(&self, key: &str) -> Option<&Value> {
		self.sections
			.iter()
			.filter(|section| section.component.is_none())
			.flat_map(|section| &section.pairs)
			.find_map(|(name, value)| (name == key).then_some(value))
	}

	/// The block declaring every frontmatter component `entity` carries, in
	/// `media_type` between its fences, the inverse of
	/// [`extract`](Self::extract) and [`components`](Self::components):
	/// `default_component`, the registry's metadata type, unsectioned,
	/// every other as its own section in name order, each with only the
	/// fields its default does not hold, in field order. `None` when no field
	/// is written, as in a world registering no frontmatter type; a format no
	/// block is written in, or a value the format cannot hold, is refused.
	pub fn write(
		world: &World,
		entity: Entity,
		default_component: &ReflectName,
		media_type: &MediaType,
	) -> Result<Option<String>> {
		let fence = Self::fence(media_type)?;
		let Some(registry) = world.get_resource::<AppTypeRegistry>() else {
			return Ok(None);
		};
		let mut block =
			Self::block(world, entity, &registry.read(), default_component)?;
		block.sections.retain(|(_, fields)| !fields.is_empty());
		if block.fields.is_empty() && block.sections.is_empty() {
			return Ok(None);
		}
		let text = media_type
			.serialize_with_options(&block, SerializeOptions {
				pretty: false,
			})?;
		format!("{fence}\n{}{fence}\n", String::from_utf8(text)?)
			.xsome()
			.xok()
	}

	/// What [`write`](Self::write) writes, read off `entity`'s frontmatter
	/// components.
	fn block(
		world: &World,
		entity: Entity,
		registry: &TypeRegistry,
		default_component: &ReflectName,
	) -> Result<WrittenBlock> {
		let mut block = WrittenBlock::default();
		for (_, info) in world.inspect_entity(entity)? {
			let Some(registration) =
				info.type_id().and_then(|type_id| registry.get(type_id))
			else {
				continue;
			};
			let Some(frontmatter) = registration.data::<ReflectFrontmatter>()
			else {
				continue;
			};
			let default = registration
				.data::<ReflectDefault>()
				.map(ReflectDefault::default);
			let Some(fields) =
				frontmatter.fields(world.entity(entity), default.as_deref())
			else {
				continue;
			};
			let path = registration.type_info().type_path_table();
			let name = SmolStr::new(path.short_path());
			match default_component.names(path) {
				true => block.fields = fields?,
				false => block.sections.push((name, fields?)),
			}
		}
		block.sections.sort_by(|left, right| left.0.cmp(&right.0));
		block.xok()
	}
}

/// A block as [`FrontmatterBlock::write`] writes it, its entries in their own
/// order where a [`Value`] map sorts its keys: the unsectioned fields, then
/// each section's table.
#[derive(Default)]
struct WrittenBlock {
	fields: Vec<(SmolStr, Value)>,
	sections: Vec<(SmolStr, Vec<(SmolStr, Value)>)>,
}

/// A table's fields in their own order.
struct InOrder<'a>(&'a [(SmolStr, Value)]);

impl serde::Serialize for InOrder<'_> {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		use serde::ser::SerializeMap;
		let mut map = serializer.serialize_map(Some(self.0.len()))?;
		for (key, value) in self.0 {
			map.serialize_entry(key.as_str(), value)?;
		}
		map.end()
	}
}

impl serde::Serialize for WrittenBlock {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		use serde::ser::SerializeMap;
		let mut map = serializer
			.serialize_map(Some(self.fields.len() + self.sections.len()))?;
		for (key, value) in &self.fields {
			map.serialize_entry(key.as_str(), value)?;
		}
		for (name, fields) in &self.sections {
			map.serialize_entry(name.as_str(), &InOrder(fields))?;
		}
		map.end()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The unsectioned pairs of a block, ie the group targeting the default
	/// component.
	fn pairs(content: &str, media_type: MediaType) -> Vec<(String, Value)> {
		FrontmatterBlock::parse(content, media_type)
			.unwrap()
			.sections
			.into_iter()
			.filter(|section| section.component.is_none())
			.flat_map(|section| section.pairs)
			.collect()
	}

	/// Both formats read through serde to the same pairs in the order they
	/// were written, scalars typed and lists in either YAML spelling.
	#[beet_core::test]
	fn reads_both_formats() {
		let expected = vec![
			("title".to_string(), Value::str("Hello, World")),
			("count".into(), Value::Uint(42)),
			("draft".into(), Value::Bool(true)),
			(
				"tags".into(),
				Value::List(vec![Value::str("ecs"), Value::str("web, http")]),
			),
		];
		pairs(
			"title: \"Hello, World\"\ncount: 42 # a comment\ndraft: true\ntags:\n  - ecs\n  - \"web, http\"",
			MediaType::Yaml,
		)
		.xpect_eq(expected.clone());
		pairs(
			"title = \"Hello, World\"\ncount = 42 # a comment\ndraft = true\ntags = [\"ecs\", \"web, http\",]",
			MediaType::Toml,
		)
		.xpect_eq(expected);
		// a TOML date reads as the text a quoted one does
		pairs("created = 2025-07-11", MediaType::Toml)
			.xpect_eq(vec![("created".into(), Value::str("2025-07-11"))]);
	}

	/// A block beyond its format, or beyond YAML's subset, is refused with
	/// the reason.
	#[beet_core::test]
	fn refuses_what_its_format_refuses() {
		FrontmatterBlock::parse("logo: &shared x", MediaType::Yaml)
			.unwrap_err()
			.to_string()
			.xpect_contains("an anchor or alias");
		FrontmatterBlock::parse("title = Hello", MediaType::Toml).xpect_err();
	}

	/// The components `frontmatter` declares against no types.
	fn components(frontmatter: &FrontmatterBlock) -> EntityBody {
		frontmatter.components(&DocParsers::default()).unwrap()
	}

	/// Every key declares a field of the default component, so nothing
	/// hand-maps frontmatter to a struct.
	#[beet_core::test]
	fn declares_the_default_component() {
		let fm = FrontmatterBlock::parse(
			"title: Hello\norder: 2\nempty:",
			MediaType::Yaml,
		)
		.unwrap();
		// the valueless key declares nothing
		components(&fm).xpect_eq(
			Map::new([(
				"DocMeta",
				value!({ "title": "Hello", "order": 2u64 }),
			)])
			.into(),
		);
	}

	/// A `YYYY-MM-DD` string coerces to the day it names, the rule a BSX
	/// spread gets for free and frontmatter used to hand-roll.
	#[beet_core::test]
	fn frontmatter_reads_article_keys() {
		let meta = FrontmatterBlock::parse(
			"created = \"2025-07-11\"\nupdated = \"2025-08-01\"\nauthors = [\"actors/beet-lover.md\", \"actors/ada.md\"]\nbyline = \"Grace Hopper\"\nvideo_url = \"https://youtu.be/7koepBSRoUI\"\ntags = [\"bevy\", \"web\"]\nlabels = [\"graphic-media\"]\ndraft = true",
			MediaType::Toml,
		)
		.unwrap()
		.get::<DocMeta>(&DocParsers::of(&ScenePlugin::world()))
		.unwrap()
		.unwrap();
		meta.draft.xpect_true();
		meta.tags
			.xpect_eq(vec![SmolStr::new("bevy"), SmolStr::new("web")]);
		meta.labels.xpect_eq(vec![SmolStr::new("graphic-media")]);
		meta.created.unwrap().format_long().xpect_eq("11 July 2025");
		// the freshness date a sitemap and a feed read, falling back to `created`
		meta.last_modified()
			.unwrap()
			.to_string()
			.xpect_eq("2025-08-01");
		meta.authors.xpect_eq(vec![
			fwd_path!("actors/beet-lover.md").into(),
			fwd_path!("actors/ada.md").into(),
		]);
		meta.byline.xpect_eq(Some("Grace Hopper".into()));
		meta.video_url
			.unwrap()
			.to_string()
			.xpect_eq("https://youtu.be/7koepBSRoUI");
	}

	/// A section declares its own component alongside the default, a TOML
	/// table and a YAML key holding a map alike.
	#[beet_core::test]
	fn declares_sectioned_components() {
		for (content, media_type) in [
			("title = \"Hello\"\n[Extra]\nnote = \"hi\"", MediaType::Toml),
			("title: Hello\nExtra:\n  note: hi", MediaType::Yaml),
		] {
			let fm = FrontmatterBlock::parse(content, media_type).unwrap();
			components(&fm).xpect_eq(
				Map::new([
					("DocMeta", value!({ "title": "Hello" })),
					("Extra", value!({ "note": "hi" })),
				])
				.into(),
			);
		}
	}

	/// A table with nothing in it declares its component at its default, where
	/// a key with no value declares nothing.
	///
	/// REGRESSION: it declared nothing, so a document marked by its table
	/// alone was not marked.
	#[beet_core::test]
	fn declares_an_empty_section() {
		let fm = FrontmatterBlock::parse(
			"title = \"Hello\"\n[Extra]",
			MediaType::Toml,
		)
		.unwrap();
		components(&fm).xpect_eq(
			Map::new([
				("DocMeta", value!({ "title": "Hello" })),
				("Extra", value!({})),
			])
			.into(),
		);
		components(
			&FrontmatterBlock::parse("Extra:", MediaType::Yaml).unwrap(),
		)
		.xpect_eq(EntityBody::default());
	}

	/// Stands in for a component declared frontmatter beside `DocMeta`.
	#[derive(
		Debug,
		Default,
		Clone,
		PartialEq,
		Component,
		Reflect,
		LexiconDef,
		serde::Serialize,
		serde::Deserialize,
	)]
	#[reflect(Component, Default, Frontmatter)]
	struct Course {
		unit: Option<SmolStr>,
		weeks: u32,
	}

	/// The components a root carries write as the block declaring them
	/// again, the default unsectioned and in field order, the rest as their
	/// tables, every default field unwritten.
	#[beet_core::test]
	fn writes_what_it_reads() {
		let mut app = App::new();
		app.add_plugins(ScenePlugin).register_type::<Course>();
		let world = app.world_mut();
		let meta = DocMeta {
			title: Some("Plan: one, two".into()),
			created: PrecisionDate::parse("2025-07-09").ok(),
			authors: vec![
				fwd_path!("actors/mel.md").into(),
				fwd_path!("actors/packwood, geoff.md").into(),
			],
			..default()
		};
		let course = Course {
			unit: Some("BSBOPS404".into()),
			weeks: 0,
		};
		let entity = world.spawn((meta.clone(), course.clone())).id();
		for (media_type, expected) in [
			(
				MediaType::Toml,
				"+++\ntitle = \"Plan: one, two\"\ncreated = \"2025-07-09\"\n\
				 authors = [\"actors/mel.md\", \"actors/packwood, geoff.md\"]\n\n\
				 [Course]\nunit = \"BSBOPS404\"\n+++\n",
			),
			(
				MediaType::Yaml,
				"---\ntitle: \"Plan: one, two\"\ncreated: 2025-07-09\n\
				 authors: [actors/mel.md, \"actors/packwood, geoff.md\"]\n\
				 Course:\n  unit: BSBOPS404\n---\n",
			),
		] {
			let block = FrontmatterBlock::write(
				world,
				entity,
				&"DocMeta".into(),
				&media_type,
			)
			.unwrap()
			.unwrap();
			block.clone().xpect_eq(expected);
			let components = FrontmatterBlock::extract(&block)
				.unwrap()
				.unwrap()
				.components(&DocParsers::of(world))
				.unwrap();
			let registry = world.resource::<AppTypeRegistry>().read();
			BodyComponents::get::<DocMeta>(&components, &registry)
				.unwrap()
				.xpect_eq(Some(meta.clone()));
			BodyComponents::get::<Course>(&components, &registry)
				.unwrap()
				.xpect_eq(Some(course.clone()));
		}
		// nothing to declare writes no block, and no format but these two is
		// a block's
		let bare = world.spawn(DocMeta::default()).id();
		FrontmatterBlock::write(
			world,
			bare,
			&"DocMeta".into(),
			&MediaType::Toml,
		)
		.unwrap()
		.xpect_none();
		FrontmatterBlock::write(
			world,
			entity,
			&"DocMeta".into(),
			&MediaType::Json,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("is not a frontmatter format");
		FrontmatterBlock::parse("{}", MediaType::Json).xpect_err();
	}

	/// Stands in for a frontmatter component with toml-safe fields, generated
	/// at random for the round-trip property below.
	#[derive(
		Debug,
		Default,
		Clone,
		PartialEq,
		Component,
		Reflect,
		LexiconDef,
		serde::Serialize,
		serde::Deserialize,
	)]
	#[reflect(Component, Default, Frontmatter)]
	struct Props {
		name: Option<SmolStr>,
		count: u32,
		flag: bool,
		tags: Vec<SmolStr>,
	}

	impl Arbitrary for Props {
		fn arbitrary(source: &mut PropGen) -> Self {
			Self {
				name: Option::<SmolStr>::arbitrary(source),
				count: u32::arbitrary(source),
				flag: bool::arbitrary(source),
				tags: Vec::<SmolStr>::arbitrary(source),
			}
		}
		fn shrink(&self) -> Vec<Self> {
			let mut out = Vec::new();
			if self.name.is_some() {
				out.push(Self {
					name: None,
					..self.clone()
				});
			}
			if self.count != 0 {
				out.push(Self {
					count: 0,
					..self.clone()
				});
			}
			if self.flag {
				out.push(Self {
					flag: false,
					..self.clone()
				});
			}
			if !self.tags.is_empty() {
				out.push(Self {
					tags: Vec::new(),
					..self.clone()
				});
			}
			out
		}
	}

	/// A document's TOML front matter read, written and read again is the same:
	/// an arbitrary frontmatter component, written as the toml block a document
	/// leads with and read back off a fresh root, is the component it started
	/// as. A field at its default is left out of the block and read back as the
	/// default, so every value round-trips, the strings carrying the control
	/// and bidirectional characters the char generator bites with. Where toml
	/// cannot hold a value it refuses the write, which the rule passes over: a
	/// limit of the format, not a fault in the round-trip.
	#[beet_core::test]
	fn toml_front_matter_read_written_and_read_is_the_same()
	-> Result<(), String> {
		check(|props: &Props| {
			let mut app = App::new();
			app.add_plugins(ScenePlugin).register_type::<Props>();
			let world = app.world_mut();
			let entity = world.spawn(props.clone()).id();
			let Ok(block) = FrontmatterBlock::write(
				world,
				entity,
				&"DocMeta".into(),
				&MediaType::Toml,
			) else {
				return;
			};
			let read = match block {
				Some(block) => {
					let components = FrontmatterBlock::extract(&block)
						.unwrap()
						.unwrap()
						.components(&DocParsers::of(world))
						.unwrap();
					let registry = world.resource::<AppTypeRegistry>().read();
					BodyComponents::get::<Props>(&components, &registry)
						.unwrap()
						.unwrap_or_default()
				}
				None => Props::default(),
			};
			read.xpect_eq(props.clone());
		})
	}

	/// A date writes back at the precision it was authored, in each format,
	/// so an authored `2016` never becomes a day or a number.
	#[beet_core::test]
	fn frontmatter_round_trips_a_year() {
		let mut world = ScenePlugin::world();
		let meta = DocMeta {
			created: PrecisionDate::parse("2016").ok(),
			..default()
		};
		let entity = world.spawn(meta.clone()).id();
		for (media_type, expected) in [
			(MediaType::Toml, "+++\ncreated = \"2016\"\n+++\n"),
			(MediaType::Yaml, "---\ncreated: \"2016\"\n---\n"),
		] {
			let block = FrontmatterBlock::write(
				&world,
				entity,
				&"DocMeta".into(),
				&media_type,
			)
			.unwrap()
			.unwrap();
			block.clone().xpect_eq(expected);
			let components = FrontmatterBlock::extract(&block)
				.unwrap()
				.unwrap()
				.components(&DocParsers::of(&world))
				.unwrap();
			let registry = world.resource::<AppTypeRegistry>().read();
			BodyComponents::get::<DocMeta>(&components, &registry)
				.unwrap()
				.xpect_eq(Some(meta.clone()));
		}
	}

	// -- extraction from raw source --

	#[beet_core::test]
	fn extract_toml_fence() {
		let fm = FrontmatterBlock::extract(
			"+++\ntitle = \"Hello\"\norder = 2\n+++\n\n# Body",
		)
		.unwrap()
		.unwrap();
		fm.media_type.xpect_eq(MediaType::Toml);
		fm.value("title")
			.xpect_eq(Some(&Value::Str("Hello".into())));
		fm.value("author").xpect_none();
		components(&fm).xpect_eq(
			Map::new([(
				"DocMeta",
				value!({ "title": "Hello", "order": 2u64 }),
			)])
			.into(),
		);
	}

	#[beet_core::test]
	fn extract_yaml_fence() {
		let fm = FrontmatterBlock::extract("---\ntitle: Hello\n---\n# Body")
			.unwrap()
			.unwrap();
		fm.media_type.xpect_eq(MediaType::Yaml);
		components(&fm).xpect_eq(
			Map::new([("DocMeta", value!({ "title": "Hello" }))]).into(),
		);
	}

	#[beet_core::test]
	fn extract_none() {
		// no fence at all
		FrontmatterBlock::extract("# Body")
			.unwrap()
			.is_none()
			.xpect_true();
		// a thematic break is not a fence
		FrontmatterBlock::extract("--- not a fence")
			.unwrap()
			.is_none()
			.xpect_true();
		// a rule over prose is one
		FrontmatterBlock::extract("---\nNote: a rule leads this")
			.unwrap()
			.is_none()
			.xpect_true();
	}

	/// YAML's own end of a document closes a block, as the markdown parser has
	/// it.
	#[beet_core::test]
	fn closes_at_the_end_of_a_document() {
		let source = "---\ntitle: Hello\n...\n\n# Body";
		FrontmatterBlock::extract(source)
			.unwrap()
			.unwrap()
			.value("title")
			.unwrap()
			.xpect_eq(Value::str("Hello"));
		FrontmatterBlock::strip(source).xpect_eq("# Body");
		// prose trailing off closes none
		FrontmatterBlock::extract("---\n\nA rule\n...and so on")
			.unwrap()
			.is_none()
			.xpect_true();
	}

	/// REGRESSION: a block never closed read as a document of no metadata, so
	/// what it declared went missing with nothing said of why.
	#[beet_core::test]
	fn refuses_a_block_never_closed() {
		for (source, fence) in [
			("\n+++\ntitle = \"Hello\"\n\n# Body", "`+++`"),
			("\n---\ntitle: Hello\n\n# Body", "`---`"),
		] {
			let (offset, error) = FrontmatterBlock::extract(source)
				.unwrap_err()
				.xmap(SourceError::split);
			offset.xpect_eq(Some(1));
			error
				.to_string()
				.xpect_contains(fence)
				.xpect_contains("never closed");
		}
	}

	/// REGRESSION: whatever a block's keys were refused for was said at its
	/// first line.
	#[beet_core::test]
	fn refuses_a_key_where_it_is_written() {
		#[derive(
			Default,
			Component,
			Reflect,
			LexiconDef,
			serde::Serialize,
			serde::Deserialize,
		)]
		#[reflect(Component, Default, LexiconDef, Frontmatter)]
		struct Course {
			units: Vec<String>,
			tutor: String,
		}
		let world = ScenePlugin::world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Course>();
		let parsers = DocParsers::of(&world);
		let refused = |source: &str| {
			let (offset, error) = FrontmatterBlock::extract(source)
				.unwrap()
				.unwrap()
				.components(&parsers)
				.unwrap_err()
				.xmap(SourceError::split);
			let line = source[..offset.unwrap() as usize].lines().count() + 1;
			(line, error.to_string())
		};
		let (line, error) = refused(
			"+++\ntitle = \"One\"\n\n[Course]\nunits = [\"a\"]\ntuter = \"Ada\"\n+++\n",
		);
		line.xpect_eq(6);
		error.xpect_contains("`tuter`");
		refused("---\ntitle: One\ncreatd: 2026-01-02\norder: 2\n---\n")
			.0
			.xpect_eq(3);
	}

	/// An empty block declares nothing.
	#[beet_core::test]
	fn frontmatter_empty() {
		components(&FrontmatterBlock::parse("", MediaType::Yaml).unwrap())
			.is_empty()
			.xpect_true();
	}

	/// A section declares its component whether or not it sets a field, a
	/// marker's whole declaration being its name.
	#[beet_core::test]
	fn an_empty_section_declares_its_component() {
		components(
			&FrontmatterBlock::parse("[Extra]", MediaType::Toml).unwrap(),
		)
		.xpect_eq(Map::new([("Extra", value!({}))]).into());
	}

	/// What is beneath a block is the document as written, and the whole of
	/// one with none.
	#[beet_core::test]
	fn strips_a_leading_block() {
		for (source, text) in [
			(
				"+++\n[Post]\n+++\n\nopen at **nine**\n",
				"open at **nine**\n",
			),
			("---\ntitle: Hello\n---\n# Body", "# Body"),
			("+++\n+++\nhi", "hi"),
			("# Body\n\n---\n", "# Body\n\n---\n"),
		] {
			FrontmatterBlock::strip(source).xpect_eq(text);
		}
	}
}
