//! The compile's check of the [`Collections`] a package declares.
use super::*;
use crate::load::SceneSet;
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bytes::Bytes;

impl PackageCompiler {
	/// Declare on the entry's `declarations` each typed row table a document
	/// it reaches keeps, through instances and routes however deep. A
	/// dependency's documents are its own package's, and a document the entry
	/// never reaches adds nothing.
	///
	/// ## Errors
	/// Errors when a table is declared as two shapes.
	pub(super) fn gather_typed_tables(
		scenes: &SceneSet,
		entry: &FwdPath,
		declarations: &mut EntityBodyRecord,
	) -> Result {
		let held = declarations.try_get::<Collections>()?.unwrap_or_default();
		let mut collections = held.clone();
		let mut seen = BTreeSet::from([entry.clone()]);
		let mut queue = vec![entry.clone()];
		while let Some(path) = queue.pop() {
			if scenes.dependency_sets.contains_key(&path) {
				continue;
			}
			if path != *entry
				&& let Some(declared) = scenes.meta::<Collections>(&path)?
			{
				for decl in declared.0.into_iter().filter(|decl| decl.typed) {
					collections.declare(decl)?;
				}
			}
			for (target, _) in scenes.imports(&path)?.0 {
				if seen.insert(target.clone()) {
					queue.push(target);
				}
			}
		}
		if collections != held {
			declarations.insert(&collections)?;
		}
		OK
	}

	/// Fill each collection of the entry's `declarations` taking its fields
	/// from a document with that document's [`DocumentSchema`], each document
	/// and each shape a field takes its own from read into it, and each
	/// labeling another with who reads that ([`Collections::fill_labels`]),
	/// each field's verbs held as its document or the collection's `set` says
	/// ([`Grants::fill_fields`]), answering every collection the entry
	/// declares.
	///
	/// ## Errors
	/// Errors when the document is no document of the package or declares
	/// no field, where a field says nothing of an entry leaving it out
	/// ([`CollectionDecl::check_answered`]), where it grants what is a user's own, and where a collection
	/// labels none the package keeps.
	pub(super) fn fill_collection_fields(
		scenes: &SceneSet,
		entry: &FwdPath,
		declarations: &mut EntityBodyRecord,
	) -> Result<Collections> {
		let Some(mut collections) = declarations.try_get::<Collections>()?
		else {
			return Collections::default().xok();
		};
		let defs = &scenes.schema_defs;
		let offered = defs.offered_paths(entry)?;
		for decl in collections.0.iter_mut() {
			// where its fields are written, and what
			let (path, fields) = match (&decl.fields_document, &decl.fields) {
				(Some(document), _) => {
					let path = document.resolve(entry)?;
					if !scenes.records.contains_key(&path) {
						bevybail!(
							"the collection `{}` takes its fields from \
							 `{path}`, no document of its package",
							decl.name
						);
					}
					let fields = scenes.shape_of(&path, &offered);
					(path, fields)
				}
				(None, Some(fields)) => (
					entry.clone(),
					scenes.inlined(fields.clone(), entry, &offered).map(Some),
				),
				(None, None) => continue,
			};
			let fields = fields.map_err(|err| {
				bevyhow!(
					"the collection `{}` takes its fields from `{path}`: {err}",
					decl.name
				)
			})?;
			let Some(fields) = fields else {
				bevybail!(
					"the collection `{}` takes its fields from `{path}`, \
					 which declares no field",
					decl.name
				);
			};
			// self-contained, so a store checks a record against them with
			// no resolver, each document and each shape they name inlined
			let fields =
				fields.inline_defs(&|def: &DefId| defs.schema(def).cloned());
			// a record is an atproto record, an object of named fields
			if matches!(
				fields,
				ValueSchema::Null
					| ValueSchema::Bool(_)
					| ValueSchema::I64(_)
					| ValueSchema::U64(_)
					| ValueSchema::F64(_)
					| ValueSchema::String(_)
					| ValueSchema::Bytes(_)
					| ValueSchema::Entity(_)
					| ValueSchema::Tuple(_)
					| ValueSchema::List(_)
			) {
				bevybail!(
					"the collection `{}` takes its fields from `{path}`, whose \
					 value is no object: a record holds named fields, so name \
					 the value as one, ie `<ListField name=\"tags\">`, or keep \
					 its designs as files of the package alone",
					decl.name
				);
			}
			if decl.fields_document.is_some() {
				let written =
					scenes.meta::<DocumentGrants>(&path)?.unwrap_or_default();
				if decl.owner == Owner::User
					&& let Some(field) = written.granted()
				{
					bevybail!(
						"`{path}` grants `{field}`, and the collection `{}` \
						 is its user's, who holds every verb",
						decl.name
					);
				}
				decl.grants.fill_fields(&fields, &written);
			}
			// a type's own fields hold its own defaults
			if decl.is_package_defined() && decl.labels.is_none() {
				decl.check_answered(&fields)
					.map_err(|err| bevyhow!("`{path}`: {err}"))?;
			}
			decl.fields = Some(fields);
		}
		collections.fill_labels()?;
		declarations.insert(&collections)?;
		collections.xok()
	}

	/// Refuse a `<Collection>` or a `<SchemaDef>` declared outside the entry,
	/// a name of `collections` or of `scenes`'s schemas, the entry's, outside
	/// the package's authority, a grant written in a document no collection
	/// takes its fields from and a seed its collection's fields refuse,
	/// answering each key a seed holds that they do not declare and each
	/// collection anyone with an account changes. The name of a typed row
	/// table or of a component type's collection is its type's, under the
	/// authority of the crate defining it.
	///
	/// A name is checked against `authorities`, each account's the entry
	/// declares ([`check_accounts`](Self::check_accounts)): under one of them
	/// or refused, and with none declared a warning that publishing will
	/// check it.
	pub(super) async fn check_collections(
		documents: &[Arc<CompiledDocument>],
		collections: &Collections,
		scenes: &SceneSet,
		entry: &FwdPath,
		authorities: &[String],
		seeds: &BTreeMap<FwdPath, Bytes>,
	) -> Result<Vec<CompileWarning>> {
		let shapes = collections
			.0
			.iter()
			.filter_map(|decl| decl.fields_document.as_ref())
			.map(|document| document.resolve(entry))
			.collect::<Result<BTreeSet<_>>>()?;
		for document in documents
			.iter()
			.filter(|document| !shapes.contains(&document.path))
		{
			if let Some(grants) = document.record.try_get::<DocumentGrants>()?
				&& let Some(field) = grants.granted()
			{
				bevybail!(
					"`{}` grants `{field}`, and no `<Collection>` takes its \
					 fields from it: a grant governs a collection's records",
					document.path
				);
			}
		}
		for document in
			documents.iter().filter(|document| document.path != *entry)
		{
			// a typed row table's collection is its type's, wherever it is kept
			if let Some(declared) = document.record.try_get::<Collections>()?
				&& let Some(authored) =
					declared.0.iter().find(|decl| !decl.typed)
			{
				bevybail!(
					"`{}` declares the collection `{}`: a collection is \
					 declared in the entry, `{entry}`, alone",
					document.path,
					authored.name
				);
			}
			if let Some(declared) = document.record.try_get::<SchemaDefs>()?
				&& let Some(def) = declared.0.keys().next()
			{
				bevybail!(
					"`{}` declares the schema `{def}`: a `<SchemaDef>` is \
					 declared in the entry, `{entry}`, alone",
					document.path
				);
			}
		}
		let mut warnings = Vec::new();
		for (def, _) in scenes.schema_defs.offered() {
			Self::check_authority("schema", def.as_str(), authorities)?;
		}
		for decl in collections
			.0
			.iter()
			.filter(|decl| decl.from.is_none() && !decl.typed)
		{
			if decl.is_package_defined() {
				Self::check_authority(
					"collection",
					decl.name.as_str(),
					authorities,
				)?;
			}
			let verbs = decl.grants.signed_in_writes();
			if !verbs.is_empty() {
				warnings.push(CompileWarning::SignedInWrites {
					collection: decl.name.to_string().into(),
					verbs,
				});
			}
			let Some(seed) = &decl.seed else {
				continue;
			};
			let path = seed.resolve(entry)?;
			// a seed is a file of the package, as public as the package, so
			// one of a collection only some may read gives its records away
			if decl.owner == Owner::Package && !decl.grants.reads_publicly() {
				warnings.push(CompileWarning::PublicSeed {
					collection: decl.name.to_string().into(),
					seed: path.clone(),
				});
			}
			let Some(fields) = &decl.fields else {
				continue;
			};
			let bytes = seeds.get(&path).cloned().ok_or_else(|| {
				bevyhow!(
					"the collection `{}` is seeded from `{path}`, no file of \
					 its package",
					decl.name
				)
			})?;
			warnings
				.extend(Self::check_seed(decl, fields, &path, bytes).await?);
		}
		warnings.xok()
	}

	/// Refuse `name`, a `kind`'s, outside each of `authorities`, warning
	/// where none is declared.
	fn check_authority(
		kind: &str,
		name: &str,
		authorities: &[String],
	) -> Result {
		if authorities.is_empty() {
			warn!(
				"the {kind} `{name}` is under no account this package \
				 declares, which matters only once it is published: its \
				 name is then your account's handle backwards, ie \
				 `com.example.{kind}` for `example.com`"
			);
			return OK;
		}
		match authorities
			.iter()
			.any(|authority| name.starts_with(&format!("{authority}.")))
		{
			true => OK,
			false => bevybail!(
				"the {kind} `{name}` is outside the package's authority: \
				 name it under {}",
				authorities
					.iter()
					.map(|authority| format!("`{authority}`"))
					.collect::<Vec<_>>()
					.join(" or ")
			),
		}
	}

	/// Refuse a seed that is no map of record key to record, or holding a
	/// record the collection's fields refuse, answering each key they do not
	/// declare.
	async fn check_seed(
		decl: &CollectionDecl,
		fields: &ValueSchema,
		path: &FwdPath,
		bytes: Bytes,
	) -> Result<Vec<CompileWarning>> {
		let media = path.media_type().unwrap_or(MediaType::Json);
		let value = MediaBytes::new(media, bytes).deserialize::<Value>()?;
		let seed = Seed::new("", value).map_err(|err| {
			bevyhow!("the seed `{path}` of `{}`: {err}", decl.name)
		})?;
		let mut warnings = Vec::new();
		for (key, record) in seed.records() {
			decl.check_key(key)?;
			let found = fields
				.validate_stored_in(
					SchemaResolver::default(),
					&mut record.clone(),
				)
				.await;
			if let Some(error) = found.refused.first() {
				bevybail!(
					"the seed `{path}` of `{}` holds `{key}`, which its \
					 fields refuse: {error}",
					decl.name
				);
			}
			warnings.extend(found.undeclared.into_iter().map(|field| {
				CompileWarning::UndeclaredSeedKey {
					seed: path.clone(),
					record: key.to_string().into(),
					key: field.to_string().into(),
				}
			}));
		}
		warnings.xok()
	}
}

#[cfg(test)]
mod test {
	use super::super::package_compiler::test::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// An entry whose recipes take their fields from `Recipe.bsx`, whoever is
	/// signed in setting each that says nothing of its own.
	const RECIPES: &str = r#"<Collection name="org.beet.beetmania.recipe"
	owner="package" create="signed-in" set="signed-in" fields="Recipe.bsx"/>"#;

	/// The first collection of `source`'s package.
	async fn first_collection(source: &BlobStore) -> CollectionDecl {
		compile(source).await.unwrap();
		package_record(source, "todos:main")
			.await
			.body()
			.get::<Collections>()
			.unwrap()
			.0
			.remove(0)
	}

	#[beet_core::test]
	async fn grants_a_documents_fields() {
		let fields = r#"<StringField name="title"/>
<StringField name="reviewed" set="nobody"/>
<GroupField name="size"><U32Field name="serves" required/><U32Field name="grams" default=0 set="nobody"/></GroupField>
<CounterField name="likes" increment="signed-in"/>"#;
		let source = source(&[
			("todos/main.bsx", RECIPES),
			("todos/Recipe.bsx", fields),
		])
		.await;
		let recipes = first_collection(&source).await;
		// a change of a stored recipe by `caller`
		let change = |caller: &Caller, op: RecordOp| {
			recipes.grants.check(
				&recipes.name,
				&Rkey::SELF,
				&op,
				&GrantContext {
					caller,
					author: None,
					access: &CallerAccess::default(),
				},
			)
		};
		let set = |value: Value| RecordOp::Set { value };
		let user = Caller::Account(
			Did::parse("did:plc:xfhml5eyathkdgloyiresv4d").unwrap(),
		);
		for granted in [
			set(value!({"title": "Borscht"})),
			set(value!({"size": {"serves": 4}})),
			RecordOp::Increment {
				field: "likes".into(),
				by: 1,
			},
		] {
			change(&user, granted.clone()).unwrap();
			change(&Caller::Anonymous, granted).unwrap_err();
		}
		// a field's own grant wins
		for refused in [
			value!({"reviewed": "yes"}),
			value!({"size": {"grams": 400}}),
			value!({"likes": 9}),
		] {
			change(&user, set(refused)).unwrap_err();
		}
		// a group's required field is asked for as any other
		let fields = recipes.fields.as_ref().unwrap();
		recipes
			.check_required(fields, &value!({"title": "Borscht"}))
			.unwrap_err()
			.to_string()
			.xpect_contains("`size.serves`");
		recipes
			.check_required(fields, &value!({"size": {"serves": 4}}))
			.unwrap();
	}

	/// A choice of words and a number each say what is saved where nobody
	/// answers, in a group and in a document the collection takes its fields
	/// from too, while a counter's 0 is an answer and a form's fields are as
	/// they were.
	#[beet_core::test]
	async fn refuses_a_field_answering_for_nobody() {
		let compiled = async |entry: &str, fields: &str| {
			let source = source(&[
				("todos/main.bsx", entry),
				("todos/Recipe.bsx", fields),
			])
			.await;
			compile(&source).await.map(|_| ())
		};
		let collection = |fields: &str| {
			format!(
				r#"<Collection name="org.beet.beetmania.recipe" owner="package">{fields}</Collection>"#
			)
		};
		const TONE: &str =
			r#"<EnumField name="tone" variants=["plain", "loud"]/>"#;
		const SERVES: &str =
			r#"<GroupField name="size"><U32Field name="serves"/></GroupField>"#;
		for (entry, fields, file, says) in [
			(collection(TONE), "<p/>", "todos/main.bsx", [
				"`tone`",
				"`plain`",
				"default=\"plain\"",
			]),
			(collection(SERVES), "<p/>", "todos/main.bsx", [
				"`size.serves`",
				"`0`",
				"default=0",
			]),
			(RECIPES.to_string(), TONE, "todos/Recipe.bsx", [
				"`tone`",
				"`required`",
				"org.beet.beetmania.recipe",
			]),
		] {
			let error = compiled(&entry, fields).await.unwrap_err().to_string();
			error.as_str().xpect_contains(file);
			for say in says {
				error.as_str().xpect_contains(say);
			}
		}
		let answered = r#"<EnumField name="tone" variants=["plain", "loud"] default="loud"/>
<U32Field name="serves" required/><F64Field name="salt" nullable/>
<CounterField name="likes" increment="anyone"/>"#;
		compiled(&collection(answered), TONE).await.unwrap();
	}

	/// A collection anyone with an account changes is told of, by verb, and
	/// one kept to who is let in or a counter anybody adds to is not.
	#[beet_core::test]
	async fn tells_of_what_anybody_changes() {
		let source = source(&[(
			"todos/main.bsx",
			r#"<Collection name="org.beet.beetmania.task" owner="package"
	read="members" create="signed-in" delete="members">
	<StringField name="title" set="author, signed-in"/>
</Collection>
<Collection name="org.beet.beetmania.recipe" owner="package"
	read="signed-in" create="members" set="members" delete="author">
	<StringField name="title"/>
	<CounterField name="likes" increment="signed-in"/>
</Collection>"#,
		)])
		.await;
		compile(&source).await.unwrap();
		let warnings = package_record(&source, "todos:main")
			.await
			.body()
			.get::<CompileWarnings>()
			.unwrap()
			.0;
		warnings
			.iter()
			.map(ToString::to_string)
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"the collection `org.beet.beetmania.task` grants `create`, \
				 `set` to `signed-in`, which is anybody, since anybody can \
				 make an account: grant `members` to keep it to who you let in"
					.to_string(),
			]);
	}

	/// A package collection only some may read, seeded from a file of the
	/// package, is warned of, naming the collection and the seed, since the
	/// file is as public as the package; one anyone reads is not.
	#[beet_core::test]
	async fn warns_of_a_seed_public_beside_its_private_collection() {
		let warnings = async |read: &str| {
			let source = source(&[
				(
					"todos/main.bsx",
					&format!(
						r#"<Collection name="org.beet.beetmania.ledger" owner="package"
	key="tid" read="{read}" create="members" seed="seeds/ledger.json">
	<StringField name="text"/>
</Collection>"#
					),
				),
				(
					"todos/seeds/ledger.json",
					r#"{"3lf2a7kq3xc2a": {"text": "opening balance"}}"#,
				),
			])
			.await;
			compile(&source).await.unwrap();
			package_record(&source, "todos:main")
				.await
				.body()
				.try_get::<CompileWarnings>()
				.unwrap()
				.unwrap_or_default()
				.0
				.into_iter()
				.map(|warning| warning.to_string())
				.collect::<Vec<_>>()
		};
		// kept to its members, yet its first records sit in a public file
		let private = warnings("members").await;
		private
			.iter()
			.any(|warning| {
				warning.contains("org.beet.beetmania.ledger")
					&& warning.contains("seeds/ledger.json")
					&& warning.contains("public")
			})
			.xpect_true();
		// read by anyone, so the file gives nothing away
		warnings("anyone")
			.await
			.iter()
			.any(|warning| warning.contains("seeds/ledger.json"))
			.xpect_false();
	}

	/// A collection of a component type's values grants each of its fields.
	#[beet_core::test]
	async fn grants_a_component_types_fields() {
		let source = source(&[(
			"todos/main.bsx",
			r#"<Collection name="org.beet.core.docMeta" owner="package" set="signed-in"/>"#,
		)])
		.await;
		first_collection(&source).await.grants.fields["title"]
			.set
			.clone()
			.xpect_eq(Some(vec![Grantee::SignedIn]));
	}

	/// REGRESSION: a package with an account was refused the collection of a
	/// component type, ie who its members are, as outside its authority.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn a_component_types_collection_is_its_crates() {
		let source = source(&[
			(
				"todos/main.bsx",
				r#"<AtprotoAccount actor="actors/beetmania"/>
<Collection name="org.beet.core.packageMember" owner="package"
	read="members" create="role:admin" delete="role:admin"/>
<Collection name="org.beet.beetmania.recipe"><StringField name="title"/></Collection>"#,
			),
			("todos/actors/beetmania.md", ACTOR),
		])
		.await;
		compile(&source).await.unwrap();
		// and its lexicon is never the package's to publish
		package_record(&source, "todos:main")
			.await
			.body()
			.get::<Collections>()
			.unwrap()
			.lexicons(&default())
			.unwrap()
			.docs()
			.map(|doc| doc.id.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["org.beet.beetmania.recipe".to_string()]);
	}

	#[beet_core::test]
	async fn refuses_a_grant_no_collection_takes() {
		compile_err(&[
			("todos/main.bsx", "<main/>"),
			(
				"todos/Card.bsx",
				r#"<StringField name="title" set="anyone"/>"#,
			),
		])
		.await
		.xpect_contains("`Card.bsx` grants `title`");
	}

	#[beet_core::test]
	async fn refuses_a_grant_on_a_users_own() {
		compile_err(&[
			(
				"todos/main.bsx",
				r#"<Collection name="org.beet.beetmania.note" fields="Note.bsx"/>"#,
			),
			(
				"todos/Note.bsx",
				r#"<StringField name="title" set="anyone"/>"#,
			),
		])
		.await
		.xpect_contains("`Note.bsx` grants `title`");
	}

	const ACTOR: &str = "+++\n[AtprotoIdentity]\nhandle = \
	                     \"beetmania.beet.org\"\ndid = \
	                     \"did:plc:7bxw2ljdoqcny4rio7oiqsru\"\n+++\n";

	/// An entry signing in as the actor above, keeping a collection `name`.
	fn entry(name: &str) -> String {
		format!(
			r#"<AtprotoAccount actor="actors/beetmania"/>
<Collection name="{name}" key="tid"><StringField name="title"/></Collection>"#
		)
	}

	/// A collection is named under the handle of the actor the entry signs
	/// in as, read from the actor's own document.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn names_are_the_actors() {
		let entry = entry("org.beet.beetmania.recipe");
		let source = source(&[
			("todos/main.bsx", &entry),
			("todos/actors/beetmania.md", ACTOR),
		])
		.await;
		compile(&source).await.unwrap();
	}

	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn refuses_a_name_outside_the_actors() {
		compile_err(&[
			("todos/main.bsx", &entry("org.beet.beetlover.recipe")),
			("todos/actors/beetmania.md", ACTOR),
		])
		.await
		.xpect_contains("name it under `org.beet.beetmania`");
	}
}
