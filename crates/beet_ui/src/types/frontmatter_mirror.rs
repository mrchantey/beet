//! A document's frontmatter as a listing reads it, off the package record
//! with no scene fetched.
//!
//! The compiler copies each frontmatter component of a document onto its
//! entry in the package record ([`SceneRef::meta`], keyed by def id). A
//! [`FrontmatterMirror`] reads them back as the components they are, so a
//! listing sorts by any field of any of them ([`SortOrder`]), keeps those a
//! field of theirs matches ([`EntryFilter`]) and a card reads them as
//! components ([`insert_into`](FrontmatterMirror::insert_into)).
//!
//! Its fields are named as frontmatter writes them: [`DocMeta`]'s keys flat
//! (`title`, `created`), each other component under its type name
//! (`DateRange.start`, `RouteMeta.slug`), one its package declares by a schema
//! alone among them ([`DynamicComponent`], `Approach.fit`), plus two a listing
//! always has, `path`, the document's package path, and `order`, its
//! [`RouteMeta`] order with the filename's number applied
//! ([`RouteMeta::with_file_defaults`]).

use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::reflect::ReflectComponent;
use bevy::reflect::PartialReflect;
use bevy::reflect::Reflect;
use bevy::reflect::TypeRegistry;
use bevy::reflect::serde::TypedReflectDeserializer;
use serde::de::DeserializeSeed;

/// One document's frontmatter components, read off its package record entry,
/// see the module docs.
#[derive(Debug)]
pub struct FrontmatterMirror {
	/// The document's package path.
	path: FwdPath,
	/// Its [`DocMeta`], `None` where it declares none.
	doc: Option<DocMeta>,
	/// Its [`RouteMeta`], the default where it declares none, the filename's
	/// order applied.
	route: RouteMeta,
	/// Every other component it declares, by the name frontmatter writes its
	/// type.
	components: Vec<(SmolStr, MirroredComponent)>,
}

/// A component a document declares, as this binary holds it.
#[derive(Debug)]
enum MirroredComponent {
	/// A type this binary registers, read as it.
	Registered(Box<dyn Reflect>),
	/// A type it does not, ie one the package declares by its schema, its
	/// value as declared.
	Declared(DefId, Value),
}

impl MirroredComponent {
	/// The component as a value a [`SortKey`] is read from.
	fn as_reflect(&self) -> &dyn PartialReflect {
		match self {
			Self::Registered(component) => component.as_partial_reflect(),
			Self::Declared(_, value) => value.as_partial_reflect(),
		}
	}
}

impl FrontmatterMirror {
	/// Mirror the document at `path` from `meta`, its package record entry's
	/// metadata keyed by def id. A component this binary does not register is
	/// mirrored as the value its document declares.
	///
	/// # Errors
	///
	/// Errors where a registered component's value does not read as it.
	pub fn new(
		path: FwdPath,
		meta: &Map,
		registry: &TypeRegistry,
	) -> Result<Self> {
		let mut doc = None;
		let mut route = None;
		let mut components = Vec::new();
		for (def, value) in meta.iter() {
			let def = DefId::parse(def.as_str())?;
			let Some(registration) =
				ReflectLexiconDef::registration(registry, &def)
			else {
				components.push((
					def.type_name(),
					MirroredComponent::Declared(def, value.clone()),
				));
				continue;
			};
			let name = registration.type_info().type_path_table().short_path();
			let patch = TypedReflectDeserializer::new(registration, registry)
				.deserialize(ValueDeserializer::new(value.clone()))
				.map_err(|err| {
					bevyhow!(
						"`{path}` declares `{name}`, which does not read: {err}"
					)
				})?;
			let component = reflect_ext::construct_reflect_value(
				patch.as_ref(),
				registration,
			)?;
			match component.downcast::<DocMeta>() {
				Ok(meta) => doc = Some(*meta),
				Err(component) => match component.downcast::<RouteMeta>() {
					Ok(meta) => route = Some(*meta),
					Err(component) => components.push((
						name.into(),
						MirroredComponent::Registered(component),
					)),
				},
			}
		}
		Self {
			route: route.unwrap_or_default().with_file_defaults(&path),
			path,
			doc,
			components,
		}
		.xok()
	}

	/// The document's package path.
	pub fn path(&self) -> &FwdPath { &self.path }

	/// The document's [`DocMeta`], `None` where it declares none.
	pub fn doc(&self) -> Option<&DocMeta> { self.doc.as_ref() }

	/// The document's [`RouteMeta`], its filename's order applied.
	pub fn route(&self) -> &RouteMeta { &self.route }

	/// The component `T` the document declares, other than [`DocMeta`] and
	/// [`RouteMeta`], which have getters of their own.
	pub fn get<T: Reflect>(&self) -> Option<&T> {
		self.components
			.iter()
			.find_map(|(_, component)| match component {
				MirroredComponent::Registered(component) => {
					component.downcast_ref::<T>()
				}
				MirroredComponent::Declared(..) => None,
			})
	}

	/// Insert each component the document declares onto `entity`, its
	/// [`RouteMeta`] with the filename's order applied, so a card reads the
	/// document's frontmatter as a page reads its own. One of a type neither
	/// registered nor declared in the entity's world is left out, as a page
	/// serves without it.
	///
	/// # Errors
	///
	/// Errors where a component's type registers no [`ReflectComponent`].
	pub fn insert_into(
		&self,
		entity: &mut EntityWorldMut,
		registry: &TypeRegistry,
	) -> Result {
		if let Some(doc) = &self.doc {
			entity.insert(doc.clone());
		}
		entity.insert(self.route.clone());
		for (name, component) in &self.components {
			let component = match component {
				MirroredComponent::Registered(component) => component,
				MirroredComponent::Declared(def, value) => {
					if let Some(id) =
						DynamicComponents::get(entity.world(), def.as_str())
					{
						DynamicComponents::insert_value(
							entity,
							id,
							value.clone(),
						);
					}
					continue;
				}
			};
			registry
				.get_type_data::<ReflectComponent>(
					component.reflect_type_info().type_id(),
				)
				.ok_or_else(|| {
					bevyhow!(
						"`{name}` is frontmatter but no reflected component"
					)
				})?
				.insert(entity, component.as_partial_reflect(), registry);
		}
		Ok(())
	}

	/// The key the document sorts by at `field`, named as the module docs
	/// say: `path`, `order`, a [`DocMeta`] field, or a component's field
	/// under its type name. `None` where the document holds no value there.
	pub fn sort_key(&self, field: &FieldPath) -> Option<SortKey> {
		let (first, rest) = field.split_first()?;
		let FieldSegment::ObjectKey(first) = first else {
			return None;
		};
		match first.as_str() {
			"path" if rest.is_empty() => {
				SortKey::Text(self.path.as_str().into()).xsome()
			}
			"order" if rest.is_empty() => {
				self.route.order.map(|order| SortKey::Number(order as f64))
			}
			// a type name, as frontmatter sections a component
			name if name
				.starts_with(|char: char| char.is_ascii_uppercase()) =>
			{
				let component = match name {
					"DocMeta" => self.doc.as_ref()?.as_partial_reflect(),
					"RouteMeta" => self.route.as_partial_reflect(),
					name => self
						.components
						.iter()
						.find(|(component, _)| component == name)
						.map(|(_, component)| component.as_reflect())?,
				};
				SortKey::at_path(component, rest)
			}
			_ => {
				SortKey::at_path(self.doc.as_ref()?.as_partial_reflect(), field)
			}
		}
	}

	/// Every key the document holds at `field`: [`sort_key`](Self::sort_key),
	/// or each item's where the field is a list.
	pub fn sort_keys(&self, field: &FieldPath) -> Vec<SortKey> {
		match self.sort_key(field) {
			Some(key) => vec![key],
			None => (0..)
				.map_while(|idx| self.sort_key(&field.with_pushed(idx)))
				.collect(),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A package record entry's metadata, as the compiler writes it.
	fn meta(entries: &[(&str, Value)]) -> Map {
		let mut map = Map::default();
		for (def, value) in entries {
			map.insert(*def, value.clone());
		}
		map
	}

	#[beet_core::test]
	fn reads_each_component_by_its_frontmatter_name() {
		let world = ParsePlugin::world();
		let registry = world.resource::<AppTypeRegistry>().read();
		let mirror = FrontmatterMirror::new(
			fwd_path!("routes/experience/2-teaching.md"),
			&meta(&[
				(
					DocMeta::DEF.as_str(),
					value!({ "title": "Teaching", "created": "2016-03" }),
				),
				(
					DateRange::DEF.as_str(),
					value!({ "start": "2016-03", "end": "2018" }),
				),
			]),
			&registry,
		)
		.unwrap();
		mirror
			.doc()
			.unwrap()
			.title
			.as_deref()
			.xpect_eq(Some("Teaching"));
		mirror.sort_key(&FieldPath::parse("created")).xpect_eq(Some(
			SortKey::Date(PrecisionDate::parse("2016-03").unwrap()),
		));
		// the filename's number, the document declaring no order
		mirror
			.sort_key(&FieldPath::parse("order"))
			.xpect_eq(Some(SortKey::Number(2.)));
		mirror
			.sort_key(&FieldPath::parse("DateRange.end"))
			.xpect_eq(Some(SortKey::Instant(
				PrecisionDate::parse("2019").unwrap().timestamp().unwrap(),
			)));
		mirror.get::<DateRange>().xpect_some();
		mirror.sort_key(&FieldPath::parse("updated")).xpect_none();
		mirror
			.sort_key(&FieldPath::parse("FolderMeta.threaded_announce"))
			.xpect_none();
	}

	/// A type this binary does not register is read by its declared name, a
	/// list's items a key each.
	#[beet_core::test]
	fn reads_a_type_it_does_not_register() {
		let world = ParsePlugin::world();
		let registry = world.resource::<AppTypeRegistry>().read();
		let mirror = FrontmatterMirror::new(
			fwd_path!("farms/hill.md"),
			&meta(&[(
				"org.beetmania.farm#farm",
				value!({ "yield": 3, "crops": ["beets", "kale"] }),
			)]),
			&registry,
		)
		.unwrap();
		mirror
			.sort_key(&FieldPath::parse("Farm.yield"))
			.xpect_eq(Some(SortKey::Number(3.)));
		mirror
			.sort_keys(&FieldPath::parse("Farm.crops"))
			.xpect_eq(vec![
				SortKey::Text("beets".into()),
				SortKey::Text("kale".into()),
			]);
		mirror
			.sort_keys(&FieldPath::parse("Barn.crops"))
			.xpect_empty();
	}
}
