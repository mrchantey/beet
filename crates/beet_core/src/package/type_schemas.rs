//! [`TypeSchemas`]: the shape of every type a package's scenes are written
//! in, as a digest per type.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use bevy::reflect::TypeInfo;

/// `org.beet.core#typeSchemas`, on a package record: a digest of the schema
/// of every type its compiled scenes hold, by def id, as the compiling binary
/// reflects it.
///
/// A binary built from other source may reflect a type differently, a field
/// added, renamed or retyped, and then cannot read a scene written in it.
/// Comparing a package's digests with the ones recorded for a running binary
/// ([`read_by`](Self::read_by)) tells whether that binary reads the package
/// before it is asked to.
///
/// A digest covers what reading a value depends on, never what only
/// describes it: docs, labels, a composite's short name and a field's write
/// policy are left out, so a doc comment's edit changes no digest. Only the
/// package's own scenes count, a dependency's package record carrying its
/// own.
///
/// ```
/// # use beet_core::prelude::*;
/// # use bevy::reflect::Typed;
/// let mut compiled = TypeSchemas::default();
/// compiled.insert(DefId::of::<Name>(), Name::type_info()).unwrap();
/// compiled.read_by(&compiled).unwrap();
/// compiled.read_by(&TypeSchemas::default()).unwrap_err();
/// ```
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct TypeSchemas(pub BTreeMap<DefId, SmolStr>);

impl TypeSchemas {
	/// Record the digest of `type_info`'s schema under `def`, its def id.
	///
	/// ## Errors
	/// Errors when the schema does not serialize.
	pub fn insert(&mut self, def: DefId, type_info: &TypeInfo) -> Result {
		self.0.insert(def, Self::digest(type_info)?);
		Ok(())
	}

	/// The digest of `type_info`'s schema, what reading one of its values
	/// depends on, as sixteen hex characters.
	///
	/// ## Errors
	/// Errors when the schema does not serialize.
	pub fn digest(type_info: &TypeInfo) -> Result<SmolStr> {
		let mut schema = ValueSchema::from_type_info(type_info);
		Self::reading_shape(&mut schema);
		let text = Value::from_serde(&schema)?.to_json_string();
		format!("{:016x}", digest_ext::stable_u64(text.as_bytes()))
			.xmap(SmolStr::from)
			.xok()
	}

	/// Check that a binary whose types digest to `live` reads every type
	/// these digests name as they were compiled.
	///
	/// ## Errors
	/// Errors naming each type `live` reflects differently, and each it holds
	/// no digest of.
	pub fn read_by(&self, live: &Self) -> Result {
		let mut changed = Vec::new();
		let mut unknown = Vec::new();
		for (path, digest) in &self.0 {
			match live.0.get(path) {
				Some(live) if live == digest => {}
				Some(_) => changed.push(format!("`{path}`")),
				None => unknown.push(format!("`{path}`")),
			}
		}
		let mut reasons = Vec::new();
		if !changed.is_empty() {
			reasons
				.push(format!("reflects {} differently", changed.join(", ")));
		}
		if !unknown.is_empty() {
			reasons
				.push(format!("is not known to hold {}", unknown.join(", ")));
		}
		match reasons.is_empty() {
			true => Ok(()),
			false => bevybail!("{}", reasons.join(", and ")),
		}
	}

	/// Clear what only describes a schema, so its digest is what reading a
	/// value depends on.
	fn reading_shape(schema: &mut ValueSchema) {
		match schema {
			ValueSchema::Struct(schema) => {
				schema.name = None;
				schema.description = None;
				for field in &mut schema.fields {
					field.label = None;
					field.description = None;
					field.write = None;
					Self::reading_shape(&mut field.schema);
				}
			}
			ValueSchema::Tuple(schema) => {
				schema.name = None;
				schema.description = None;
				for field in &mut schema.fields {
					field.description = None;
					Self::reading_shape(&mut field.schema);
				}
			}
			ValueSchema::Enum(schema) => {
				schema.name = None;
				schema.description = None;
				for payload in schema
					.variants
					.iter_mut()
					.filter_map(|variant| variant.payload.as_mut())
				{
					Self::reading_shape(payload);
				}
			}
			ValueSchema::List(list) => Self::reading_shape(&mut list.item),
			ValueSchema::Map(MapSchema::Uniform { value }) => {
				Self::reading_shape(value)
			}
			ValueSchema::Optional(inner) => Self::reading_shape(inner),
			_ => {}
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use bevy::reflect::Typed;

	mod before {
		use crate::prelude::*;
		/// The old shape.
		#[derive(Reflect)]
		pub struct Runtime {
			pub name: SmolStr,
		}
	}
	mod documented {
		use crate::prelude::*;
		/// Docs differ.
		#[derive(Reflect)]
		pub struct Runtime {
			/// The name, documented.
			pub name: SmolStr,
		}
	}
	mod after {
		use crate::prelude::*;
		#[derive(Reflect)]
		pub struct Runtime {
			pub name: SmolStr,
			pub features: Vec<SmolStr>,
		}
	}

	fn digest<T: Typed>() -> SmolStr {
		TypeSchemas::digest(T::type_info()).unwrap()
	}

	#[crate::test]
	fn a_doc_edit_keeps_the_digest() {
		digest::<before::Runtime>().xpect_eq(digest::<documented::Runtime>());
	}

	#[crate::test]
	fn a_new_field_moves_the_digest() {
		(digest::<before::Runtime>() == digest::<after::Runtime>())
			.xpect_false();
	}

	#[crate::test]
	fn names_what_a_binary_reads_differently() {
		let runtime = def_id!("org.beet.core#runtime");
		let compiled = TypeSchemas(
			[
				(runtime.clone(), digest::<after::Runtime>()),
				(def_id!("org.beet.ui#theme"), "00".into()),
			]
			.into(),
		);
		let live = TypeSchemas([(runtime, digest::<before::Runtime>())].into());
		compiled
			.read_by(&live)
			.unwrap_err()
			.to_string()
			.xpect_contains("reflects `org.beet.core#runtime` differently")
			.xpect_contains("is not known to hold `org.beet.ui#theme`");
	}
}
