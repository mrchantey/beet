//! [`CoreProperties`]: a file's `docProps/core.xml`, read into and written
//! from the root's [`DocMeta`], by the mapping the [module docs](super)
//! tabulate.
use super::xml_part::XmlPart;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;
use heck::ToKebabCase;

/// A document's [`DocMeta`] as the core properties of an Office file.
#[derive(Debug, Default, Clone, PartialEq, Deref)]
pub(crate) struct CoreProperties(pub DocMeta);

impl CoreProperties {
	/// The path a package's core properties are written at.
	pub(crate) const PATH: &str = "docProps/core.xml";

	/// The core properties `package` relates, empty when it relates none.
	pub(crate) fn from_package(package: &OpcPackage) -> Result<Self> {
		match package
			.related(None, OpcRelationship::CORE_PROPERTIES)
			.and_then(|path| package.part(path))
		{
			Some(bytes) => Self::from_xml(bytes),
			None => Self::default().xok(),
		}
	}

	/// Reads a core properties part: the title, description, creator as
	/// the [`byline`](DocMeta::byline), tags split on `,` and `;` each lowercase kebab, and the days
	/// the file was created and modified, every other property dropped.
	pub(crate) fn from_xml(bytes: &[u8]) -> Result<Self> {
		let nodes = OpcPackage::read_xml(bytes)?;
		let Some(root) = BsxNode::document_element(&nodes) else {
			return Self::default().xok();
		};
		let field = |local: &str| {
			root.child(local)
				.map(|element| element.text().trim().to_string())
				.filter(|text| !text.is_empty())
		};
		let split = |text: Option<String>, separators: &[char]| {
			text.map(|text| {
				text.split(separators)
					.map(str::trim)
					.filter(|item| !item.is_empty())
					.map(String::from)
					.collect::<Vec<_>>()
			})
			.unwrap_or_default()
		};
		// a W3CDTF date at most a day precise, ie `2024-03-01` from
		// `2024-03-01T09:30:00Z`, since a byline names no time
		let day = |local: &str| {
			field(local).and_then(|text| {
				PrecisionDate::parse(&text)
					.ok()
					.map(|date| date.truncate(DatePrecision::YearMonthDay))
			})
		};
		Self(DocMeta {
			title: field("title"),
			description: field("description"),
			byline: field("creator").map(SmolStr::from),
			tags: split(field("keywords"), &[',', ';'])
				.into_iter()
				.map(|tag| SmolStr::from(tag.to_kebab_case()))
				.collect(),
			created: day("created"),
			updated: day("modified"),
			..default()
		})
		.xok()
	}

	/// Writes the core properties of the document at `root` into `package`
	/// and relates them from it, unless it declares none.
	///
	/// # Errors
	/// Errors where it credits an author who is no actor of its package.
	pub(crate) fn write_package(
		world: &mut World,
		root: Entity,
		package: &mut OpcPackage,
	) -> Result {
		let Some(meta) = world.get::<DocMeta>(root).cloned() else {
			return Ok(());
		};
		let Some(bytes) = Self(meta).to_xml(&Credits::of(world, root)?) else {
			return Ok(());
		};
		package.insert(Self::PATH, OpcPackage::CORE_PROPERTIES_TYPE, bytes);
		package.relate(None, OpcRelationship::CORE_PROPERTIES, Self::PATH);
		Ok(())
	}

	/// The core properties part, `None` when this declares none of them and
	/// `credits` nobody: names joined by `; `, tags by `, `, a date as the
	/// instant its unit begins, UTC.
	pub(crate) fn to_xml(&self, credits: &Credits) -> Option<Vec<u8>> {
		let authors = credits.names().join("; ");
		let tags = self.tags.join(", ");
		let day = |date: &Option<PrecisionDate>| {
			date.and_then(|date| date.timestamp().ok())
				.map(|timestamp| timestamp.format_iso8601_secs())
		};
		let (created, updated) = (day(&self.created), day(&self.updated));
		let fields = [
			("dc:title", self.title.as_deref()),
			("dc:description", self.description.as_deref()),
			(
				"dc:creator",
				(!authors.is_empty()).then_some(authors.as_str()),
			),
			("cp:keywords", (!tags.is_empty()).then_some(tags.as_str())),
		];
		if fields.iter().all(|(_, value)| value.is_none())
			&& created.is_none()
			&& updated.is_none()
		{
			return None;
		}
		let mut xml = XmlPart::new();
		xml.open("cp:coreProperties", &[
			("xmlns:cp", OoxmlNamespace::CORE_PROPERTIES),
			("xmlns:dc", OoxmlNamespace::DUBLIN_CORE),
			("xmlns:dcterms", OoxmlNamespace::DUBLIN_CORE_TERMS),
			("xmlns:xsi", "http://www.w3.org/2001/XMLSchema-instance"),
		]);
		for (name, value) in fields {
			if let Some(value) = value {
				xml.text_element(name, &[], value);
			}
		}
		for (name, value) in
			[("dcterms:created", created), ("dcterms:modified", updated)]
		{
			if let Some(value) = value {
				xml.text_element(
					name,
					&[("xsi:type", "dcterms:W3CDTF")],
					&value,
				);
			}
		}
		xml.close("cp:coreProperties");
		xml.into_bytes().xsome()
	}

	/// This as the root components a document declares, named as `parsers`'
	/// [metadata type](DocParsers::metadata_type), every field it maps from
	/// the core properties that is set.
	pub(crate) fn components(
		&self,
		parsers: &DocParsers,
	) -> Result<EntityBody> {
		let text = |text: &str| DataLiteral::Scalar(Value::Str(text.into()));
		let list = |items: &[SmolStr]| {
			(!items.is_empty()).then(|| {
				DataLiteral::List(items.iter().map(|item| text(item)).collect())
			})
		};
		let fields = [
			("title", self.title.as_deref().map(text)),
			("description", self.description.as_deref().map(text)),
			("byline", self.byline.as_deref().map(text)),
			("tags", list(&self.tags)),
			("created", self.created.map(|day| text(&day.to_string()))),
			("updated", self.updated.map(|day| text(&day.to_string()))),
		]
		.into_iter()
		.filter_map(|(key, value)| Some((SmolStr::new(key), value?)))
		.collect::<Vec<_>>();
		let declaration = (!fields.is_empty()).then(|| NamedLiteral {
			name: parsers.metadata_type().as_str().into(),
			fields: NamedFields::Struct(fields),
		});
		LiteralValues::new(&parsers.types().read(), parsers.def_ids())
			.declarations(declaration)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Every mapped field reads and writes back: the creator verbatim,
	/// tags kebab cased, days as their midnight, and a dropped property
	/// ignored.
	#[beet_core::test]
	fn maps_every_field_both_ways() {
		let meta = CoreProperties::from_xml(
			format!(
				"<cp:coreProperties xmlns:cp=\"{}\" xmlns:dc=\"{}\" xmlns:dcterms=\"{}\">\
				 <dc:title>Plan</dc:title><dc:description>The year ahead</dc:description>\
				 <dc:creator>Ada Lovelace; Grace Hopper</dc:creator>\
				 <cp:keywords>Machine Learning, budget;Q3</cp:keywords>\
				 <dc:subject>dropped</dc:subject><cp:revision>3</cp:revision>\
				 <dcterms:created>2024-03-01T09:30:00Z</dcterms:created>\
				 <dcterms:modified>2024-04-02T10:00:00Z</dcterms:modified>\
				 </cp:coreProperties>",
				OoxmlNamespace::CORE_PROPERTIES,
				OoxmlNamespace::DUBLIN_CORE,
				OoxmlNamespace::DUBLIN_CORE_TERMS,
			)
			.as_bytes(),
		)
		.unwrap();
		meta.0.clone().xpect_eq(DocMeta {
			title: Some("Plan".into()),
			description: Some("The year ahead".into()),
			byline: Some("Ada Lovelace; Grace Hopper".into()),
			tags: vec!["machine-learning".into(), "budget".into(), "q3".into()],
			created: PrecisionDate::parse("2024-03-01").ok(),
			updated: PrecisionDate::parse("2024-04-02").ok(),
			..default()
		});
		let credits = Credits {
			byline: meta.byline.clone(),
			..default()
		};
		let written =
			String::from_utf8(meta.to_xml(&credits).unwrap()).unwrap();
		written
			.clone()
			.xpect_contains("<dc:creator>Ada Lovelace; Grace Hopper</dc:creator>")
			.xpect_contains("<cp:keywords>machine-learning, budget, q3</cp:keywords>")
			.xpect_contains(
				"<dcterms:created xsi:type=\"dcterms:W3CDTF\">2024-03-01T00:00:00Z</dcterms:created>",
			)
			.xnot()
			.xpect_contains("subject");
		CoreProperties::from_xml(written.as_bytes())
			.unwrap()
			.xpect_eq(meta);
		CoreProperties::default().to_xml(&default()).xpect_none();
	}
}
