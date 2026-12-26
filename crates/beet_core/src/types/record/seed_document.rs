//! [`SeedDocument`]: the self-describing file form of a seed.
use crate::prelude::*;

/// A seed as its file holds it: `{ "schema": .., "value": .. }`.
///
/// A seed is its author's, holding a record's first value, so it carries its
/// own schema rather than depending on the binary that opens it to know the
/// shape. `schema` is an ordinary [`ValueSchema`]: written in place, or naming
/// the document whose fields it is of, `{"Ref":{"Document":"TodoItem.bsx"}}`.
///
/// Landing it on an entity ([`bundle`](Self::bundle)) produces exactly the
/// [`Record`] / [`DocumentSchema`] pair the binding layer already syncs.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SeedDocument {
	/// How to resolve the schema the value must satisfy.
	pub schema: ValueSchema,
	/// The document's value.
	pub value: Value,
}

impl SeedDocument {
	/// A seed of `value` under `schema`.
	pub fn new(schema: ValueSchema, value: Value) -> Self {
		Self { schema, value }
	}

	/// The components a seed lands on an entity as, an inline record and its
	/// schema.
	pub fn bundle(self) -> impl Bundle {
		(Record::inline(self.value), DocumentSchema::new(self.schema))
	}

	/// Read a seed from `bytes` in the format their media type names,
	/// validating it against its own schema.
	///
	/// Validating here rather than leaving it to the caller is the read
	/// backstop: a document that diverged outside the editor must fail loudly
	/// at the moment it is read, naming `subject` and the offending field, so
	/// no reading path can quietly accept data its schema rejects.
	#[cfg(feature = "serde")]
	pub async fn read(
		resolver: SchemaResolver<'_>,
		subject: &str,
		bytes: &MediaBytes,
	) -> Result<Self> {
		let mut document: Self = bytes.deserialize()?;
		document.assert_valid(resolver, subject).await?;
		document.xok()
	}

	/// Serialize as `media_type`, pretty where the format has a pretty form.
	///
	/// Byte-deterministic: [`Map`] emits its keys sorted, so an unchanged
	/// document reopens and re-saves byte-identically.
	#[cfg(feature = "serde")]
	pub fn to_bytes(&self, media_type: MediaType) -> Result<MediaBytes> {
		MediaBytes::serialize_with_options(media_type, self, SerializeOptions {
			pretty: true,
		})
	}

	/// Validate the value against its schema, naming `subject` on failure.
	///
	/// [`read`](Self::read) runs this, so this is for revalidating a document
	/// the running runtime has since edited.
	pub async fn assert_valid(
		&mut self,
		resolver: SchemaResolver<'_>,
		subject: &str,
	) -> Result {
		DocumentSchema::new(self.schema.clone())
			.assert_valid(resolver, subject, &mut self.value)
			.await
	}
}

#[cfg(all(test, feature = "json"))]
mod test {
	use crate::prelude::*;

	/// Read `bytes` as `"todos.json"`, the subject every test here names.
	async fn read(
		resolver: SchemaResolver<'_>,
		bytes: &MediaBytes,
	) -> SeedDocument {
		SeedDocument::read(resolver, "todos.json", bytes)
			.await
			.unwrap()
	}

	fn todo_document() -> MediaBytes { MediaBytes::new_json(todo_json()) }

	fn todo_json() -> &'static str {
		r#"{
			"schema": { "Struct": {
				"name": "TodoItem",
				"allow_additional": false,
				"fields": [{
					"key": "label",
					"required": true,
					"label": null,
					"description": null,
					"on_missing": null,
					"schema": { "String": { "sensitive": false, "multiline": false, "constraints": [] } }
				}]
			} },
			"value": { "label": "buy milk" }
		}"#
	}

	#[crate::test]
	async fn round_trips_byte_identically() {
		let resolver = SchemaResolver::default();
		let bytes = read(resolver, &todo_document())
			.await
			.to_bytes(MediaType::Json)
			.unwrap();
		// a reopen of the re-serialized bytes produces the same bytes again
		read(resolver, &bytes)
			.await
			.to_bytes(MediaType::Json)
			.unwrap()
			.xpect_eq(bytes);
	}

	/// The read backstop: a document whose value lost a required field fails at
	/// read, naming both the document and the field.
	#[crate::test]
	async fn read_rejects_a_diverged_document() {
		SeedDocument::read(
			SchemaResolver::default(),
			"todos.json",
			&MediaBytes::new_json(
				todo_json().replace(r#"{ "label": "buy milk" }"#, "{}"),
			),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("todos.json")
		.xpect_contains("label");
	}

	/// The three arms are the whole vocabulary: inline, by document, by def
	/// id. A document reference defers to a wildcard while it loads, and
	/// one missing errors rather than validating as anything.
	#[crate::test]
	fn schema_arms() {
		let package = PackageKey::parse("did:web:alice.test/pkg#main").unwrap();
		let mut registry = SchemaRegistry::default();
		registry.expect_located_in(&package, fwd_path!("Late.bsx"));
		let resolver = SchemaResolver::default()
			.with_schemas(&registry)
			.with_package(&package);
		ValueSchema::document(fwd_path!("Late.bsx"))
			.resolve(resolver)
			.unwrap()
			.xpect_eq(ValueSchema::Any);
		ValueSchema::document(fwd_path!("Gone.bsx"))
			.resolve(resolver)
			.unwrap_err()
			.to_string()
			.xpect_contains("missing");
		ValueSchema::Bool(default())
			.resolve(resolver)
			.unwrap()
			.xpect_eq(ValueSchema::Bool(default()));
		ValueSchema::Ref(SchemaRef::Def(def_id!("org.beet.nope#nope")))
			.resolve(resolver)
			.is_err()
			.xpect_true();
	}

	#[crate::test]
	async fn value_lands_as_a_document_pair() {
		let mut world = RecordPlugin::world();
		let document = read(SchemaResolver::default(), &todo_document()).await;
		let entity = world.spawn(document.bundle()).id();
		world
			.entity(entity)
			.get::<Record>()
			.unwrap()
			.field_ref(&[FieldSegment::key("label")])
			.unwrap()
			.as_str()
			.unwrap()
			.xpect_eq("buy milk");
	}
}
