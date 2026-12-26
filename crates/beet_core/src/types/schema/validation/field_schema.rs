//! Field schema traversal and compatibility checking.
use crate::prelude::*;
use alloc::borrow::Cow;

impl ValueSchema {
	/// Resolve the schema of a nested field by `path`.
	///
	/// The dual of [`Document::get_field_ref`](crate::prelude::Document):
	/// descends into struct fields, map values, list items, tuple elements and
	/// an externally tagged enum's payload (keyed by its variant name).
	/// [`ValueSchema::Any`] swallows the remaining path and matches anything,
	/// as does a [`ValueSchema::Ref`] nothing in hand can resolve: whether the
	/// shape it names is late or missing is for the validation of the whole
	/// value to say.
	pub fn get_field_schema(
		&self,
		path: &[FieldSegment],
	) -> Result<Cow<'_, ValueSchema>> {
		self.get_field_schema_in(SchemaResolver::default(), path)
	}

	/// [`get_field_schema`](Self::get_field_schema), descending through each
	/// [`ValueSchema::Ref`] that `resolver` can resolve, by def id or by
	/// document, so a field of a composed authored schema is reachable. The
	/// schema the path ends on is as declared, a reference left one.
	///
	/// Borrowed from this schema or a registry, except past a keyed map entry
	/// reflection derived ([`MapSchema::entry_schema`]), which is owned.
	pub fn get_field_schema_in<'a>(
		&'a self,
		resolver: SchemaResolver<'a>,
		path: &[FieldSegment],
	) -> Result<Cow<'a, ValueSchema>> {
		let mut current = self;
		let mut remaining = path;
		while let Some(segment) = remaining.first() {
			current = match current.through_references(resolver) {
				// these match the rest of the path
				wildcard @ (ValueSchema::Any | ValueSchema::Ref(_)) => {
					return Ok(Cow::Borrowed(wildcard));
				}
				current => {
					remaining = &remaining[1..];
					match (current, segment) {
						(
							ValueSchema::Struct(schema),
							FieldSegment::ObjectKey(key),
						) => {
							&schema
								.fields
								.iter()
								.find(|field| field.key == *key)
								.ok_or_else(|| {
									bevyhow!("schema has no field `{key}`")
								})?
								.schema
						}
						// a keyed map's entry is whatever its key names; one
						// reflection derived is owned, so the rest of the path
						// walks it recursively and the result is owned too
						(
							ValueSchema::Map(schema),
							FieldSegment::ObjectKey(key),
						) => match schema.entry_schema(resolver, key)? {
							Cow::Borrowed(entry) => entry,
							Cow::Owned(entry) => {
								return entry
									.get_field_schema_in(resolver, remaining)
									.map(|schema| {
										Cow::Owned(schema.into_owned())
									});
							}
						},
						// an enum is externally tagged, so its payload sits
						// under the variant name the value itself carries
						(
							ValueSchema::Enum(schema),
							FieldSegment::ObjectKey(key),
						) => schema
							.variants
							.iter()
							.find(|variant| variant.name == *key)
							.and_then(|variant| variant.payload.as_ref())
							.ok_or_else(|| {
								bevyhow!(
									"enum schema has no variant `{key}` carrying a payload"
								)
							})?,
						(
							ValueSchema::List(schema),
							FieldSegment::ArrayIndex(_),
						) => schema.item.as_ref(),
						(
							ValueSchema::Tuple(schema),
							FieldSegment::ArrayIndex(index),
						) => {
							&schema
								.fields
								.get(*index)
								.ok_or_else(|| {
									bevyhow!(
										"tuple schema has no element {index}"
									)
								})?
								.schema
						}
						(schema, segment) => bevybail!(
							"cannot resolve segment `{segment}` against schema `{schema:?}`"
						),
					}
				}
			};
		}
		Ok(Cow::Borrowed(current))
	}

	/// The schema a value of this one is held by, following each
	/// [`Ref`](Self::Ref) `resolver` can resolve and each
	/// [`Optional`](Self::Optional) to one that is neither.
	///
	/// Still a [`Ref`](Self::Ref) where nothing in hand resolves it, or where
	/// it reaches only itself, ie `a` naming an optional `a`.
	pub fn through_references<'a>(
		&'a self,
		resolver: SchemaResolver<'a>,
	) -> &'a ValueSchema {
		let mut current = self;
		let mut followed = Vec::new();
		loop {
			current = match current {
				ValueSchema::Optional(inner) => inner,
				ValueSchema::Ref(reference)
					if !followed.contains(&reference) =>
				{
					match resolver.follow(reference) {
						Some(target) => {
							followed.push(reference);
							target
						}
						None => return current,
					}
				}
				_ => return current,
			};
		}
	}

	/// Assert this schema is exactly `other`, naming both on mismatch.
	///
	/// Strict equality, unlike [`matches`](Self::matches): the token layer
	/// identifies a value by the schema it declares, so a near-miss is an error
	/// rather than a coercion.
	pub fn assert_eq(&self, other: &ValueSchema) -> Result<&Self> {
		match self == other {
			true => self.xok(),
			false => bevybail!(
				"Schema Mismatch\nExpected: `{other}`\nReceived: `{self}`"
			),
		}
	}

	/// Assert this schema is the one naming `T` by its def id
	/// ([`type_ref`](Self::type_ref)), the identity a token declares.
	pub fn assert_eq_ty<T: TypePath>(&self) -> Result<&Self> {
		self.assert_eq(&Self::type_ref::<T>())
	}

	/// Whether this schema is compatible with `other`, treating
	/// [`ValueSchema::Any`] and an unresolved [`ValueSchema::Ref`] on either
	/// side as a wildcard.
	pub fn matches(&self, other: &ValueSchema) -> bool {
		match (self, other) {
			// an unresolved reference or `Any` is a wildcard on either side
			(ValueSchema::Any | ValueSchema::Ref(_), _)
			| (_, ValueSchema::Any | ValueSchema::Ref(_)) => true,
			// an optional matches its bare inner and another optional's inner, so a
			// typed write of `T` validates against an `Option<T>` field
			(ValueSchema::Optional(inner), other)
			| (other, ValueSchema::Optional(inner)) => inner.matches(other),
			(left, right) => left == right,
		}
	}

	/// Assert this schema [`matches`](Self::matches) `other`, reporting the
	/// field `path` on mismatch.
	///
	/// Shared by the `DocumentSchema` field-type checks and the field-local
	/// typed write fast path.
	pub fn assert_matches(
		&self,
		other: &ValueSchema,
		path: &[FieldSegment],
	) -> Result {
		if self.matches(other) {
			Ok(())
		} else {
			bevybail!(
				"Field Schema Mismatch at `{}`\nExpected: `{other:?}`\nReceived: `{self:?}`",
				FieldPath::from(path)
			)
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[derive(Reflect)]
	#[allow(dead_code)]
	struct FieldUserProfile {
		name: String,
		age: u32,
		email: Option<String>,
	}

	#[crate::test]
	fn get_field_schema_walks_struct() {
		let schema = ValueSchema::of::<FieldUserProfile>();
		matches!(
			*schema
				.get_field_schema(&[FieldSegment::key("name")])
				.unwrap(),
			ValueSchema::String(_)
		)
		.xpect_true();
		matches!(
			*schema
				.get_field_schema(&[FieldSegment::key("age")])
				.unwrap(),
			ValueSchema::U64(_)
		)
		.xpect_true();
		schema
			.get_field_schema(&[FieldSegment::key("missing")])
			.is_err()
			.xpect_true();
	}

	#[crate::test]
	fn get_field_schema_walks_list() {
		let schema = ValueSchema::of::<Vec<i64>>();
		matches!(
			*schema.get_field_schema(&[FieldSegment::index(0)]).unwrap(),
			ValueSchema::I64(_)
		)
		.xpect_true();
	}

	/// An enum's payload is reached by its variant name, the key the externally
	/// tagged value itself carries.
	#[crate::test]
	fn get_field_schema_walks_an_enum_payload() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		enum Shape {
			Empty,
			Circle { radius: u64 },
		}
		let shape = ValueSchema::of::<Shape>();
		shape
			.get_field_schema(&[
				FieldSegment::key("Circle"),
				FieldSegment::key("radius"),
			])
			.unwrap()
			.into_owned()
			.xpect_eq(ValueSchema::U64(default()));
		// a unit variant carries no payload to descend into
		shape
			.get_field_schema(&[
				FieldSegment::key("Empty"),
				FieldSegment::key("nope"),
			])
			.unwrap_err()
			.to_string()
			.xpect_contains("Empty");
	}

	/// A keyed map's entry is the schema its key names, both mid-path and as the
	/// path's end, so a typed write into a component map is checked against
	/// the component's own schema.
	#[crate::test]
	fn get_field_schema_follows_a_keyed_map_entry() {
		let mut registry = SchemaRegistry::default();
		registry.register_type::<FieldUserProfile>();
		let resolver = SchemaResolver::default().with_schemas(&registry);
		let schema = ValueSchema::Map(MapSchema::Keyed);
		let key = DefId::of::<FieldUserProfile>();
		schema
			.get_field_schema_in(resolver, &[
				FieldSegment::key(key.as_str()),
				FieldSegment::key("age"),
			])
			.unwrap()
			.into_owned()
			.xpect_eq(ValueSchema::of::<u32>());
		schema
			.get_field_schema_in(resolver, &[FieldSegment::key(key.as_str())])
			.unwrap()
			.into_owned()
			.xpect_eq(ValueSchema::of::<FieldUserProfile>());
		// an unregistered key is an error naming it
		schema
			.get_field_schema_in(resolver, &[
				FieldSegment::key("Nope"),
				FieldSegment::key("age"),
			])
			.unwrap_err()
			.to_string()
			.xpect_contains("`Nope`");
	}

	#[crate::test]
	fn get_field_schema_any_swallows_path() {
		let schema = ValueSchema::Any;
		matches!(
			*schema
				.get_field_schema(&[
					FieldSegment::key("a"),
					FieldSegment::index(2)
				])
				.unwrap(),
			ValueSchema::Any
		)
		.xpect_true();
	}

	/// A shape reaching only itself, through an optional or another document,
	/// ends the walk as a wildcard rather than never ending it.
	#[crate::test]
	fn get_field_schema_ends_at_a_shape_reaching_only_itself() {
		let looped = def_id!("com.example.palette#looped");
		let by_id = ValueSchema::reference(looped.clone());
		let by_document = ValueSchema::document(fwd_path!("Looped.bsx"));
		let mut registry = SchemaRegistry::default();
		registry.insert(
			looped,
			ValueSchema::Optional(Box::new(by_document.clone())),
		);
		registry.insert_located(fwd_path!("Looped.bsx"), by_id.clone());
		let resolver = SchemaResolver::default().with_schemas(&registry);
		for schema in [by_id, by_document] {
			schema
				.get_field_schema_in(resolver, &[FieldSegment::key("depth")])
				.unwrap()
				.matches(&ValueSchema::of::<i64>())
				.xpect_true();
		}
	}
}
