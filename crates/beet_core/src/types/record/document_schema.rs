use crate::prelude::*;
use bevy::reflect::Typed;

/// `org.beet.core#documentSchema`: the shape of a [`Record`](super::Record),
/// on the entity holding it and, for a document declaring fields, on its
/// scene meta, hoisted at compile from its field components
/// ([`U8Field`], [`GroupField`], ..).
///
/// Paired with a `Record` on the same entity, it lets field writes be
/// type-checked. A field's schema is derived by walking the document schema
/// with the field's [`FieldPath`]. When absent, writes are untyped.
///
/// The value an instance of the document passes, its props, completes against it
/// ([`complete_in`](Self::complete_in)): an omitted root takes
/// [`default`](Self::default), every absent field its own default, then the
/// whole validates.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect, LexiconDef)]
#[reflect(Component, Default, LexiconDef)]
#[cfg_attr(
	feature = "serde",
	derive(serde::Serialize, serde::Deserialize),
	reflect(Serialize, Deserialize)
)]
pub struct DocumentSchema {
	/// The root schema.
	pub schema: ValueSchema,
	/// The value an omitted root takes, an unnamed root field's `default`,
	/// the root's zero where absent.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Option::is_none")
	)]
	pub default: Option<Value>,
	/// What the root is for, an unnamed root field's `description`.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Option::is_none")
	)]
	pub description: Option<SmolStr>,
}

impl DocumentSchema {
	/// A document of `schema`, with no root default.
	pub fn new(schema: ValueSchema) -> Self {
		Self {
			schema,
			default: None,
			description: None,
		}
	}

	/// Build a schema describing the whole document from a Rust type.
	///
	/// The schema is inlined immediately via [`ValueSchema::of`], so no type
	/// registry is needed to type-check field writes.
	pub fn of<T: Typed>() -> Self { Self::new(ValueSchema::of::<T>()) }

	/// Build a schema referencing a registered Rust type by its path.
	///
	/// Type-checks against this variant are skipped unless the schema is first
	/// resolved against a registry, since the path alone is not enough.
	pub fn type_path<T: TypePath>() -> Self {
		Self::new(ValueSchema::type_ref::<T>())
	}

	/// Validate `value` against this schema, naming `subject` on failure.
	///
	/// The read backstop: documents can diverge from their schema outside the
	/// editor, so a required field missing at read is a hard error naming the
	/// field and the document, never a silently substituted default.
	/// [`OnMissing`] policies deliberately play no part here. A key the
	/// schema does not declare is kept and warned of
	/// ([`ValueSchema::validate_stored_in`]).
	///
	/// A schema that cannot yet be resolved (a document still in flight)
	/// validates as a wildcard, so an arriving schema tightens the invariant
	/// rather than a missing one inventing failures. A record's read is never
	/// that wildcard: a named record whose fields cannot be resolved fails
	/// `unresolved` ([`RecordFailure`]), since a value nothing vouched for is
	/// never shown as one.
	pub async fn assert_valid(
		&self,
		resolver: SchemaResolver<'_>,
		subject: &str,
		value: &mut Value,
	) -> Result {
		let found = self
			.schema
			.resolve(resolver)?
			.validate_stored_in(resolver, value)
			.await;
		if !found.refused.is_empty() {
			bevybail!(
				"{subject} does not match its schema:\n{}",
				found
					.refused
					.iter()
					.map(ToString::to_string)
					.collect::<Vec<_>>()
					.join("\n")
			);
		}
		for key in &found.undeclared {
			warn!("{subject} holds `{key}`, which its schema does not declare");
		}
		OK
	}

	/// Assert the field at `path` accepts a value of type `T`.
	///
	/// Mirrors `ValueSchema::assert_eq_ty` on the token side. Passes silently
	/// when the schema does not resolve (no registry in hand, or a document
	/// still arriving) or when either side is [`ValueSchema::Any`].
	pub fn assert_field_type<T: Typed>(
		&self,
		resolver: SchemaResolver<'_>,
		path: &[FieldSegment],
	) -> Result {
		let Ok(schema) = self.schema.resolve(resolver) else {
			return Ok(());
		};
		schema
			.get_field_schema_in(resolver, path)?
			.assert_matches(&ValueSchema::of::<T>(), path)
	}

	/// Assert the field at `path` is a list whose items accept type `T`.
	///
	/// List length and uniqueness constraints are ignored; only the item type
	/// is checked. A list named by reference, or one that may be absent, is
	/// checked as the list it is. Used by the list CRUD actions.
	pub fn assert_list_item_type<T: Typed>(
		&self,
		resolver: SchemaResolver<'_>,
		path: &[FieldSegment],
	) -> Result {
		let Ok(schema) = self.schema.resolve(resolver) else {
			return Ok(());
		};
		match schema
			.get_field_schema_in(resolver, path)?
			.through_references(resolver)
		{
			ValueSchema::Any | ValueSchema::Ref(_) => Ok(()),
			ValueSchema::List(list) => {
				list.item.assert_matches(&ValueSchema::of::<T>(), path)
			}
			other => bevybail!(
				"Field Schema Mismatch at `{}`\nExpected: list\nReceived: `{other:?}`",
				FieldPath::from(path)
			),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[derive(Reflect)]
	#[allow(dead_code)]
	struct CountDoc {
		count: i64,
		todos: Vec<String>,
	}

	#[crate::test]
	fn assert_field_type_matches() {
		let schema = DocumentSchema::of::<CountDoc>();
		let resolver = SchemaResolver::default();
		schema
			.assert_field_type::<i64>(resolver, &[FieldSegment::key("count")])
			.unwrap();
		schema
			.assert_field_type::<String>(resolver, &[FieldSegment::key(
				"count",
			)])
			.is_err()
			.xpect_true();
	}

	#[crate::test]
	fn assert_list_item_type_matches() {
		let schema = DocumentSchema::of::<CountDoc>();
		let resolver = SchemaResolver::default();
		schema
			.assert_list_item_type::<String>(resolver, &[FieldSegment::key(
				"todos",
			)])
			.unwrap();
		schema
			.assert_list_item_type::<i64>(resolver, &[FieldSegment::key(
				"todos",
			)])
			.is_err()
			.xpect_true();
		// non-list field
		schema
			.assert_list_item_type::<i64>(resolver, &[FieldSegment::key(
				"count",
			)])
			.is_err()
			.xpect_true();
	}

	/// The read backstop names both the document and the field it is missing.
	#[crate::test]
	async fn missing_required_field_is_an_error() {
		DocumentSchema::of::<CountDoc>()
			.assert_valid(
				SchemaResolver::default(),
				"data.json",
				&mut value!({ "todos": [] }),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("data.json")
			.xpect_contains("count");
	}

	/// A field of an authored schema named by reference is reachable, so a
	/// typed write into a composed document is checked rather than skipped.
	#[crate::test]
	fn a_referenced_schema_is_reachable() {
		let mut registry = SchemaRegistry::default();
		registry.insert(
			def_id!("com.example.todo#item"),
			ValueSchema::of::<CountDoc>(),
		);
		let resolver = SchemaResolver::default().with_schemas(&registry);
		let schema = DocumentSchema::new(ValueSchema::reference(def_id!(
			"com.example.todo#item"
		)));
		schema
			.assert_field_type::<i64>(resolver, &[FieldSegment::key("count")])
			.unwrap();
		schema
			.assert_field_type::<String>(resolver, &[FieldSegment::key(
				"count",
			)])
			.is_err()
			.xpect_true();
	}

	#[crate::test]
	fn any_schema_passes() {
		let schema = DocumentSchema::new(ValueSchema::Any);
		let resolver = SchemaResolver::default();
		schema
			.assert_field_type::<String>(resolver, &[FieldSegment::key(
				"whatever",
			)])
			.unwrap();
		schema
			.assert_list_item_type::<i64>(resolver, &[FieldSegment::key(
				"whatever",
			)])
			.unwrap();
	}
}
