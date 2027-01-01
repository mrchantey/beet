//! [`SchemaDef`]: a shape a package offers others under a def id, hoisted
//! with every shape the package reads by one as [`SchemaDefs`] onto its
//! scene, branch, package and release records.
use crate::prelude::*;
use alloc::collections::BTreeMap;

/// A document's shape offered to other packages under a def id, declared in
/// the entry and nowhere else. The release publishes it in the lexicon its
/// name spells, and every field of the package taking the document's shape
/// (`<DocumentField document="TodoItem.bsx"/>`) refers to it there, so a
/// record of this package and of another holding the shape agree on it.
///
/// ```html
/// <SchemaDef name="org.beet.beetmania.todo#item" document="TodoItem.bsx"/>
/// ```
///
/// Another package takes the shape by its id, with its labels, bounds and
/// defaults:
///
/// ```html
/// <ListField name="items"><SchemaField schema="org.beet.beetmania.todo#item"/></ListField>
/// ```
///
/// - `name` is under the package's authority as a [`Collection`]'s is, its
///   lexicon a collection's own or one of shapes alone.
/// - `document` is a document of the package whose fields are named, since a
///   shape is referred to as an object. One document is offered under one
///   name.
/// - A shape published is never withdrawn, and changes only as a
///   collection's fields may ([`ValueSchema::record_breaks_from`]).
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, SceneMeta)]
pub struct SchemaDef {
	/// The def id it is published under, `<lexicon>#<name>`.
	pub name: SmolStr,
	/// The document whose fields are the shape.
	pub document: Option<DocPath>,
}

impl SceneMeta for SchemaDef {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		if cx.is_held() {
			return Err(cx.error(
				"a `<SchemaDef>` is declared in the entry, never in a \
				 `<template>`",
			));
		}
		let declared = cx.get::<Self>()?.clone();
		let def = DefId::parse(&declared.name).map_err(|err| {
			cx.error(format!("the schema name `{}` {err}", declared.name))
		})?;
		let Some(document) = declared.document else {
			return Err(cx.error(format!(
				"the schema `{def}` names no `document`, whose fields are \
				 its shape"
			)));
		};
		let decl = SchemaDefDecl {
			source: SchemaDefSource::Document(document),
			schema: None,
		};
		let defs = &mut cx.meta_mut::<SchemaDefs>().0;
		if defs.insert(def.clone(), decl).is_some() {
			return Err(
				cx.error(format!("the schema `{def}` is declared twice"))
			);
		}
		OK
	}
}

/// `org.beet.core#schemaDefs`, every shape a package names by its def id
/// where no Rust type has it: those its entry offers ([`SchemaDef`]) and
/// those its documents read of others (`<SchemaField schema=".."/>`). One
/// offered is held whole, and one of another's as it was read, each shape it
/// names held beside it. So a release holds what its forms
/// draw and its stores check, and a runtime of it reads no lexicon.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct SchemaDefs(pub BTreeMap<DefId, SchemaDefDecl>);

impl SchemaDefs {
	/// The shape `def` names, once it is read.
	pub fn schema(&self, def: &DefId) -> Option<&ValueSchema> {
		self.0.get(def)?.schema.as_ref()
	}

	/// Each shape the package offers itself, by its def id: what it
	/// publishes.
	pub fn offered(&self) -> impl Iterator<Item = (&DefId, &ValueSchema)> {
		self.0.iter().filter_map(|(def, decl)| match &decl.source {
			SchemaDefSource::Document(_) => {
				decl.schema.as_ref().map(|schema| (def, schema))
			}
			_ => None,
		})
	}

	/// The def id each document of the package held by `entry` is offered
	/// under, by its path.
	///
	/// ## Errors
	/// Errors when one document is offered under two, since a use of it
	/// refers to one.
	pub fn offered_paths(
		&self,
		entry: &FwdPath,
	) -> Result<BTreeMap<FwdPath, DefId>> {
		let mut offered = BTreeMap::new();
		for (def, decl) in &self.0 {
			let SchemaDefSource::Document(document) = &decl.source else {
				continue;
			};
			let path = document.resolve(entry)?;
			if let Some(other) = offered.insert(path, def.clone()) {
				bevybail!(
					"`{document}` is offered as both `{other}` and `{def}`: a \
					 field taking its shape refers to one"
				);
			}
		}
		offered.xok()
	}

	/// Register each shape under its def id, so a
	/// [`SchemaRef::Def`] resolves with no lexicon read.
	pub fn register(&self, schemas: &mut SchemaRegistry) {
		for (def, decl) in &self.0 {
			if let Some(schema) = &decl.schema {
				schemas.insert(def.clone(), schema.clone());
			}
		}
	}
}

/// One shape a package names by its def id, as its package record holds it.
#[derive(Debug, Clone, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct SchemaDefDecl {
	/// Where the compile read it.
	pub source: SchemaDefSource,
	/// The shape, an object named by its def id, `None` until a compile
	/// reads it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub schema: Option<ValueSchema>,
}

/// Where a compile read a shape named by its def id.
#[derive(Debug, Clone, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub enum SchemaDefSource {
	/// A document of the package, which publishes it.
	Document(DocPath),
	/// The package record of the dependency under this name.
	Dependency(PackageName),
	/// The lexicon its authority publishes, at this content id.
	Lexicon(Cid),
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn text(key: &str, label: &str) -> NamedFieldSchema {
		NamedFieldSchema {
			label: Some(label.into()),
			..NamedFieldSchema::new(key, ValueSchema::String(default()))
		}
	}

	fn object(fields: Vec<NamedFieldSchema>) -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			fields,
			..default()
		})
	}

	fn def(text: &str) -> DefId { DefId::parse(text).unwrap() }

	/// A todo item offered beside a collection of lists of them, and an
	/// author read of another's lexicon.
	fn declared() -> (Collections, SchemaDefs) {
		let item = def("org.beet.beetmania.todo#item");
		let author = def("com.example.people#author");
		let schemas = [
			(
				author.clone(),
				SchemaDefSource::Lexicon(Cid::new(Cid::DAG_CBOR, b"people")),
				object(vec![text("name", "Full name")]),
			),
			(
				item.clone(),
				SchemaDefSource::Document(
					DocPath::parse("TodoItem.bsx").unwrap(),
				),
				object(vec![
					text("title", "What to do"),
					NamedFieldSchema::new(
						"author",
						ValueSchema::Ref(SchemaRef::Def(author)),
					),
				]),
			),
		];
		let lookup = |def: &DefId| {
			schemas
				.iter()
				.find(|(held, ..)| held == def)
				.map(|(.., schema)| schema.clone())
		};
		let defs = schemas
			.iter()
			.map(|(def, source, schema)| {
				(def.clone(), SchemaDefDecl {
					source: source.clone(),
					schema: Some(
						schema
							.clone()
							.with_name(def.as_str())
							.inline_defs(&lookup),
					),
				})
			})
			.collect();
		let list = object(vec![NamedFieldSchema::new(
			"items",
			ValueSchema::List(ListSchema {
				item: Box::new(ValueSchema::Ref(SchemaRef::Def(item))),
				..default()
			}),
		)])
		.inline_defs(&lookup);
		let collection = CollectionDecl {
			typed: false,
			component: false,
			..CollectionDecl::table(
				nsid!("org.beet.beetmania.todo"),
				RecordKeyKind::Tid,
				list,
			)
		};
		(Collections(vec![collection]), SchemaDefs(defs))
	}

	/// The shape stands in the lexicon its name spells, beside the record
	/// whose list refers to it, and another's is referred to alone.
	#[crate::test]
	fn publishes_a_shape_every_use_refers_to() {
		let (collections, defs) = declared();
		let set = collections.lexicons(&defs).unwrap();
		set.docs()
			.map(|doc| doc.id.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["org.beet.beetmania.todo"]);
		let doc = set.get("org.beet.beetmania.todo").unwrap();
		doc.defs
			.keys()
			.map(SmolStr::to_string)
			.collect::<Vec<_>>()
			.xpect_eq(vec!["item", "main"]);
		Value::from_serde(doc)
			.unwrap()
			.to_json_string()
			.xpect_contains("org.beet.beetmania.todo#item")
			.xpect_contains("com.example.people#author")
			.xpect_contains("What to do")
			.xnot()
			.xpect_contains("Full name");
	}

	/// A stranger reading the lexicon reads the shape the author wrote.
	#[crate::test]
	fn reads_a_shape_back_by_its_id() {
		let (collections, defs) = declared();
		let set = collections.lexicons(&defs).unwrap();
		let doc = set.get("org.beet.beetmania.todo").unwrap();
		doc.def_schema("item").unwrap().xpect_eq(
			object(vec![
				text("title", "What to do"),
				NamedFieldSchema::new(
					"author",
					ValueSchema::Ref(SchemaRef::Def(def(
						"com.example.people#author",
					))),
				),
			])
			.with_name("org.beet.beetmania.todo#item"),
		);
		doc.def_schema("main")
			.unwrap()
			.name()
			.unwrap()
			.as_str()
			.xpect_eq("org.beet.beetmania.todo");
		doc.def_schema("missing")
			.unwrap_err()
			.to_string()
			.xpect_contains("declares no `missing`");
	}

	/// A value is checked against the shape through the registry alone.
	#[crate::test]
	async fn registers_each_shape_by_its_id() {
		let (_, defs) = declared();
		let mut schemas = SchemaRegistry::default();
		defs.register(&mut schemas);
		let item = ValueSchema::Ref(SchemaRef::Def(def(
			"org.beet.beetmania.todo#item",
		)));
		let resolver = SchemaResolver::default().with_schemas(&schemas);
		item.validate_in(
			resolver,
			&mut value!({"title": "Feed the turtle", "author": {"name": 3}}),
		)
		.await
		.len()
		.xpect_eq(1);
	}
}
