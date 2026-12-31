//! The compile's read of every shape a package names by its def id
//! ([`SchemaDefs`]): each its entry offers, and each its documents and
//! collections take of another's lexicon.
use super::package_compiler::DependencyPackage;
use super::*;
use crate::load::SceneSet;
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// What the shapes of one package are read from.
pub(super) struct SchemaDefsRead<'a> {
	/// The types a def id may name instead.
	pub parsers: &'a DocParsers,
	/// The package's documents, where an error is placed.
	pub documents: &'a [Arc<CompiledDocument>],
	/// The record of every scene, a patched document's as its patches leave
	/// it.
	pub scenes: &'a SceneSet,
	/// The document every declaration is read from.
	pub entry: &'a FwdPath,
	/// What the entry declares.
	pub declarations: &'a EntityBodyRecord,
	/// Each dependency, whose own shapes are read before any lexicon.
	pub dependencies: &'a BTreeMap<PackageName, DependencyPackage>,
	/// The published lexicons.
	pub lexicons: &'a PublishedLexicons,
	/// The shapes the last compile read, a lexicon's kept where it cannot be
	/// read now.
	pub previous: &'a SchemaDefs,
}

impl SchemaDefsRead<'_> {
	/// Every shape the package names by its def id, whole.
	///
	/// ## Errors
	/// Errors when a [`SchemaDef`] names no document of named fields, a Rust
	/// type's id, or a document another offers, and when a field names an id
	/// no type, dependency, lexicon or last compile answers.
	pub async fn read(self) -> Result<SchemaDefs> {
		let declared = self
			.declarations
			.try_get::<SchemaDefs>()?
			.unwrap_or_default();
		let offered = declared.offered_paths(self.entry)?;
		let mut defs = SchemaDefs::default();
		for (path, def) in &offered {
			let schema = self
				.scenes
				.shape_of(path, &offered)?
				.ok_or_else(|| self.no_shape(def, path))?;
			// a shape is referred to as an object, so its fields are named
			if !matches!(schema, ValueSchema::Struct(_)) {
				bevybail!(
					"the schema `{def}` is offered from `{path}`, whose value \
					 is no object: name the value as a field"
				);
			}
			if self.is_type(def)? {
				bevybail!(
					"the schema `{def}` is a type of this runtime, whose own \
					 crate publishes it: offer `{path}` under another name"
				);
			}
			defs.0.insert(def.clone(), SchemaDefDecl {
				source: SchemaDefSource::Document(path.clone().into()),
				schema: Some(schema),
			});
		}

		// each id a schema names, then those the shapes read name in turn
		let mut wanted = self.named()?;
		wanted.extend(
			defs.offered()
				.flat_map(|(_, schema)| Self::defs_of(schema))
				.collect::<Vec<_>>(),
		);
		while let Some(def) = wanted.pop() {
			if defs.0.contains_key(&def) || self.is_type(&def)? {
				continue;
			}
			let decl = self
				.find(&def)
				.await
				.map_err(|err| self.unknown(&def, err))?;
			wanted.extend(decl.schema.iter().flat_map(Self::defs_of));
			defs.0.insert(def, decl);
		}

		// a shape offered is published and checked whole, as a collection's
		// fields are
		let whole = defs
			.offered()
			.map(|(def, schema)| {
				let lookup = |def: &DefId| defs.schema(def).cloned();
				(def.clone(), schema.clone().inline_defs(&lookup))
			})
			.collect::<Vec<_>>();
		for (def, schema) in whole {
			if let Some(decl) = defs.0.get_mut(&def) {
				decl.schema = Some(schema);
			}
		}
		defs.xok()
	}

	/// The refusal of `def` offered from `path`, which declares no field.
	fn no_shape(&self, def: &DefId, path: &FwdPath) -> BevyError {
		match self.scenes.records.contains_key(path) {
			true => bevyhow!(
				"the schema `{def}` is offered from `{path}`, which declares \
				 no field"
			),
			false => bevyhow!(
				"the schema `{def}` is offered from `{path}`, no document of \
				 its package"
			),
		}
	}

	/// Each def id a document's fields or a collection's name, a
	/// dependency's documents left to their own compile where they stand
	/// alone and read here where a document of this package reaches them.
	fn named(&self) -> Result<Vec<DefId>> {
		let mut found = Vec::new();
		for record in self.scenes.records.values() {
			if let Some(fields) = record.try_get::<DocumentSchema>()? {
				found.extend(Self::defs_of(&fields.schema));
			}
		}
		let collections = self
			.declarations
			.try_get::<Collections>()?
			.unwrap_or_default();
		for decl in collections.0.iter().filter(|decl| !decl.typed) {
			found.extend(decl.fields.iter().flat_map(Self::defs_of));
		}
		found.xok()
	}

	fn defs_of(schema: &ValueSchema) -> Vec<DefId> {
		schema
			.references()
			.into_iter()
			.filter_map(|reference| match reference {
				SchemaRef::Def(def) => Some(def.clone()),
				_ => None,
			})
			.collect()
	}

	/// Whether `def` names a type the compiling runtime registers.
	fn is_type(&self, def: &DefId) -> Result<bool> {
		let types = self.parsers.types().read();
		let is_type = self.parsers.def_ids().find(&types, def)?.is_some();
		(is_type || SchemaRegistry::default().contains(def)).xok()
	}

	/// The shape `def` names: a dependency's own reading of it, else its
	/// lexicon's, else the last compile's copy of that.
	///
	/// ## Errors
	/// Errors when none holds it, and where it names a collection.
	async fn find(&self, def: &DefId) -> Result<SchemaDefDecl> {
		for (name, dependency) in self.dependencies {
			let held = dependency
				.package
				.body()
				.try_get::<SchemaDefs>()?
				.and_then(|defs| defs.schema(def).cloned());
			if let Some(schema) = held {
				return SchemaDefDecl {
					source: SchemaDefSource::Dependency(name.clone()),
					schema: Some(schema),
				}
				.xok();
			}
		}
		match self.lexicons.read(&def.lexicon()).await {
			Ok((_, lexicon))
				if let Some(LexiconSchema {
					kind: LexiconKind::Record { .. },
					..
				}) = lexicon.defs.get(def.name()) =>
			{
				bevybail!(
					"it is a collection, whose record no lexicon may refer \
					 to: take a shape its publisher offers beside it, or \
					 name one of its records by a `StrongRef`"
				)
			}
			Ok((cid, lexicon)) => SchemaDefDecl {
				source: SchemaDefSource::Lexicon(cid),
				schema: Some(lexicon.def_schema(def.name())?),
			}
			.xok(),
			Err(err) => {
				let Some(decl) = self.previous.0.get(def) else {
					return Err(err);
				};
				let SchemaDefSource::Lexicon(cid) = &decl.source else {
					return Err(err);
				};
				warn!(
					"the lexicon of `{def}` cannot be read, so the package \
					 keeps the copy last read, {cid}: {err}"
				);
				decl.clone().xok()
			}
		}
	}

	/// The refusal of `def`, which nothing answers, `err` saying why its
	/// lexicon did not, at the [`SchemaField`] naming it where one does.
	fn unknown(&self, def: &DefId, err: BevyError) -> BevyError {
		let err = bevyhow!("unknown schema `{def}`: {err}");
		let types = self.parsers.types().read();
		for document in self.documents {
			let fields = document.body().and_then(|body| {
				SceneMetaHoist::components::<SchemaField>(
					&types,
					self.parsers.def_ids(),
					&body,
				)
			});
			let named = fields.ok().and_then(|fields| {
				fields
					.into_iter()
					.find(|(_, field)| field.schema.as_str() == def.as_str())
			});
			if let Some((key, _)) = named {
				return bevyhow!("{}: {err}", document.position(&key));
			}
		}
		err
	}
}

#[cfg(test)]
mod test {
	use super::super::package_compiler::test::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	const ITEM: &str = r#"<StringField name="title" label="What to do"/>
<U8Field name="effort" min=1 max=5/>"#;

	/// A package offering its todo item, a list of which is its collection's
	/// record.
	const OFFERS: &str = r#"<Package name="todos" version="0.1.0"/>
<SchemaDef name="org.beet.beetmania.todo#item" document="TodoItem.bsx"/>
<Collection name="org.beet.beetmania.todo" key="tid">
	<ListField name="items"><DocumentField document="TodoItem.bsx"/></ListField>
</Collection>"#;

	/// A document taking the item by its id.
	const TAKES: &str = r#"<SchemaField name="next" label="Up next" schema="org.beet.beetmania.todo#item"/>
<p>{$prop:next.title}</p>"#;

	fn item() -> DefId { DefId::parse("org.beet.beetmania.todo#item").unwrap() }

	/// The [`SchemaDefs`] and [`Collections`] of the package record at
	/// `report`.
	async fn held(
		source: &BlobStore,
		report: &CompileReport,
	) -> (SchemaDefs, Collections) {
		let record = space(source, "todos")
			.get::<PackageRecord>(&report.package_record.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.value;
		(
			record.body().try_get().unwrap().unwrap_or_default(),
			record.body().try_get().unwrap().unwrap_or_default(),
		)
	}

	/// The lexicon the package offering the item publishes.
	async fn published() -> LexiconDoc {
		let source =
			source(&[("todos/main.bsx", OFFERS), ("todos/TodoItem.bsx", ITEM)])
				.await;
		let report = compile(&source).await.unwrap();
		let (defs, collections) = held(&source, &report).await;
		collections
			.lexicons(&defs)
			.unwrap()
			.get("org.beet.beetmania.todo")
			.unwrap()
			.clone()
	}

	#[beet_core::test]
	async fn a_document_is_offered_under_its_id() {
		let source =
			source(&[("todos/main.bsx", OFFERS), ("todos/TodoItem.bsx", ITEM)])
				.await;
		let report = compile(&source).await.unwrap();
		let (defs, collections) = held(&source, &report).await;
		let schema = defs.schema(&item()).unwrap();
		schema.name().unwrap().as_str().xpect_eq(item().as_str());
		// the collection's record holds the one shape, checked with no
		// resolver
		let ValueSchema::Struct(fields) =
			collections.0[0].fields.clone().unwrap()
		else {
			panic!("a record is an object");
		};
		let ValueSchema::List(list) = &fields.fields[0].schema else {
			panic!("the items are a list");
		};
		(*list.item).xpect_eq(schema.clone());
		// and the lexicon says it once
		let doc = published().await;
		doc.defs.len().xpect_eq(2);
		doc.def_schema("item").unwrap().xpect_eq(schema.clone());
	}

	#[beet_core::test]
	async fn a_field_takes_a_published_shape() {
		let lexicons =
			PublishedLexicons::offline().with_lexicon(published().await);
		let source = source(&[
			(
				"todos/main.bsx",
				r#"<Instance document="Next.bsx" props={next:{title:"Dance", effort:2}}/>"#,
			),
			("todos/Next.bsx", TAKES),
		])
		.await;
		let entry = fwd_path!("todos/main.bsx");
		let report = compiler(&source)
			.with_lexicons(lexicons.clone())
			.compile(&source, &entry)
			.await
			.unwrap();
		let (defs, _) = held(&source, &report).await;
		let decl = defs.0.get(&item()).unwrap().clone();
		decl.source.clone().xpect_eq(SchemaDefSource::Lexicon(
			lexicons.cid(&item().lexicon()).unwrap(),
		));
		// a compile with no network keeps the copy last read
		let report = compile(&source).await.unwrap();
		held(&source, &report)
			.await
			.0
			.0
			.get(&item())
			.unwrap()
			.clone()
			.xpect_eq(decl);
		// and what an instance passes is checked against it
		source
			.insert(
				&entry,
				r#"<Instance document="Next.bsx" props={next:{title:"Dance", effort:9}}/>"#,
			)
			.await
			.unwrap();
		compile(&source)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("effort");
	}

	#[beet_core::test]
	async fn refuses_a_shape_no_one_publishes() {
		compile_err(&[
			("todos/main.bsx", "<Entity/>"),
			("todos/Next.bsx", TAKES),
		])
		.await
		.xpect_contains("Next.bsx:1:")
		.xpect_contains("unknown schema `org.beet.beetmania.todo#item`: ")
		.xpect_contains("no lexicon is fetched here");
	}

	/// A collection's id names a record, which no lexicon refers to and no
	/// field holds.
	#[beet_core::test]
	async fn refuses_a_field_shaped_by_a_collection() {
		let mut set = LexiconSet::default();
		set.insert_value_schema(
			&DefId::parse("com.example.people#author").unwrap(),
			&ValueSchema::Struct(default()),
		)
		.unwrap();
		let mut lexicon = set.get("com.example.people").unwrap().clone();
		let object = lexicon.defs.remove("author").unwrap();
		lexicon.defs.insert(
			LexiconDoc::MAIN.into(),
			LexiconSchema::from(LexiconKind::Record {
				key: "tid".into(),
				record: Box::new(object),
			}),
		);
		let source = source(&[
			("todos/main.bsx", "<Entity/>"),
			(
				"todos/Next.bsx",
				r#"<SchemaField name="author" schema="com.example.people"/>"#,
			),
		])
		.await;
		compiler(&source)
			.with_lexicons(PublishedLexicons::offline().with_lexicon(lexicon))
			.compile(&source, &fwd_path!("todos/main.bsx"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("Next.bsx:1:")
			.xpect_contains("it is a collection");
	}

	/// A dependency's shape is read of its package, no lexicon needed.
	#[beet_core::test]
	async fn takes_a_dependencys_shape() {
		let source = source(&[
			(
				"todos/main.bsx",
				r#"<Package name="todos"><Dependency path="../widgets"/></Package>
<Collection name="com.example.plan" key="tid">
	<SchemaField name="next" schema="org.beet.beetmania.todo#item"/>
</Collection>"#,
			),
			(
				"widgets/main.bsx",
				r#"<Package name="widgets" version="0.2.0"/>
<SchemaDef name="org.beet.beetmania.todo#item" document="TodoItem.bsx"/>"#,
			),
			("widgets/TodoItem.bsx", ITEM),
		])
		.await;
		let report = compile(&source).await.unwrap();
		let (defs, collections) = held(&source, &report).await;
		defs.0.get(&item()).unwrap().source.clone().xpect_eq(
			SchemaDefSource::Dependency(PackageName::parse("widgets").unwrap()),
		);
		// referred to in the lexicon published, never declared by it
		let set = collections.lexicons(&defs).unwrap();
		set.docs().count().xpect_eq(1);
		Value::from_serde(set.get("com.example.plan").unwrap())
			.unwrap()
			.to_json_string()
			.xpect_contains("org.beet.beetmania.todo#item")
			.xnot()
			.xpect_contains("What to do");
	}

	/// Why an entry offering `decl` beside `TodoItem.bsx` fails to compile.
	async fn refused(decl: &str) -> String {
		compile_err(&[
			("todos/main.bsx", decl),
			("todos/TodoItem.bsx", ITEM),
			("todos/Count.bsx", "<U8Field/>"),
			("todos/Plain.bsx", "<p>plain</p>"),
		])
		.await
	}

	#[beet_core::test]
	async fn refuses_a_shape_offered_wrongly() {
		let offer = |name: &str, document: &str| {
			format!(r#"<SchemaDef name="{name}" document="{document}"/>"#)
		};
		let id = "org.beet.beetmania.todo#item";
		refused(&offer("item", "TodoItem.bsx"))
			.await
			.xpect_contains("the schema name `item`");
		refused(r#"<SchemaDef name="org.beet.beetmania.todo#item"/>"#)
			.await
			.xpect_contains("names no `document`");
		refused(&offer(id, "Missing.bsx"))
			.await
			.xpect_contains("Missing.bsx");
		refused(&offer(id, "Plain.bsx"))
			.await
			.xpect_contains("declares no field");
		refused(&offer(id, "Count.bsx"))
			.await
			.xpect_contains("is no object");
		refused(&offer("org.beet.core#provenance", "TodoItem.bsx"))
			.await
			.xpect_contains("is a type of this runtime");
		refused(&format!(
			"{}{}",
			offer(id, "TodoItem.bsx"),
			offer("org.beet.beetmania.todo#entry", "TodoItem.bsx")
		))
		.await
		.xpect_contains("is offered as both");
		refused(&format!(
			r#"<AtprotoAccount {{AtprotoIdentity{{handle:"turtle.example.com", did:"did:plc:7bxw2ljdoqcny4rio7oiqsru"}}}}/>{}"#,
			offer(id, "TodoItem.bsx")
		))
		.await
		.xpect_contains("outside the package's authority");
		compile_err(&[
			("todos/main.bsx", "<Entity/>"),
			("todos/TodoItem.bsx", ITEM),
			("todos/Page.bsx", &offer(id, "TodoItem.bsx")),
		])
		.await
		.xpect_contains("declared in the entry");
	}
}
