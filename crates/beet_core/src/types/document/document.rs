//! [`Document`], and the two ways a document is used.
//!
//! A document is at bottom one thing, a json-like object, used two ways:
//!
//! - A **scene document** is compiled: `.bsx`, markdown, a structured file
//!   carrying a scene body ([`DocParser`]). It is strictly upstream of its
//!   scene, edited as its source and recompiled, and nothing is ever written
//!   back into it from a running world.
//! - A **state document** is a [`Document`], always: the value widgets bind to
//!   through [`FieldRef`], created by a binding's `=init` or loaded from a
//!   file, with a file behind it or none, and written back to that file when
//!   one backs it, which is what saving state means. It round trips because a
//!   value has nothing to expand.
//!
//! This is the one statement of the pair; every other page cites it.
use crate::prelude::*;

/// A state document on its entity: a [`Value`] widgets bind to and edit
/// (see the [module docs](self)).
///
/// Structured storage for cards and other entities, similar to a document
/// database. Fields are read and written through [`FieldSegment`] paths into
/// nested structures.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Hash,
	Deref,
	// DerefMut,
	Component,
	Reflect,
)]
#[reflect(Component, Default)]
pub struct Document(pub Value);

impl Document {
	/// Create a new document from a [`Value`].
	pub fn new(value: Value) -> Self { Self(value) }

	/// Create a document from a serializable value.
	///
	/// ## Errors
	///
	/// Returns an error if serialization conversion fails.
	#[cfg(feature = "serde")]
	pub fn from_serde<T: serde::Serialize>(value: &T) -> Result<Self> {
		Value::from_serde(value).map(Self)
	}

	/// Initialize a nested field in a document unless there is a type clash.
	/// Arrays and objects are initialized with fields and items, as required by the path.
	/// An array or object will only be initialized if the current value is [`None`] or [`Null`].
	///
	/// ## Errors
	///
	/// Errors if an array or object is expected, and the actual type is not the expected, nor empty.
	pub(super) fn insert(
		&mut self,
		path: &[FieldSegment],
		init_value: &Value,
	) -> Result<&mut Value> {
		let mut current = &mut self.0;

		// missing segments are seeded Null so the next iteration coerces them
		// into the container the path requires; only the leaf takes the init.
		for segment in path {
			match segment {
				FieldSegment::ArrayIndex(idx) => {
					// initialize as array if null or empty
					if current.is_null() {
						*current = Value::List(Vec::new());
					}
					let list = current.as_list_mut().map_err(|error| {
						DocumentError::ValueError {
							path: path.into_field_path(),
							error,
						}
					})?;
					// expand array if needed
					while list.len() <= *idx {
						list.push(Value::Null);
					}
					current = &mut list[*idx];
				}
				FieldSegment::ObjectKey(key) => {
					// initialize as object if null or empty
					if current.is_null() {
						*current = Value::Map(Default::default());
					}
					let map = current.as_map_mut().map_err(|error| {
						DocumentError::ValueError {
							path: path.into_field_path(),
							error,
						}
					})?;
					if !map.contains_key(key) {
						map.insert(key.clone(), Value::Null);
					}
					current = map.get_mut(key).unwrap();
				}
			}
		}
		if current.is_null() {
			*current = init_value.clone();
		}
		current.xok()
	}

	/// Get a field from the document by path, converting to type `T`.
	///
	/// ## Errors
	///
	/// Returns an error if the path doesn't exist, the type is incorrect,
	/// or conversion fails.
	#[cfg(feature = "serde")]
	pub fn get_field<T>(
		&self,
		path: &[FieldSegment],
	) -> Result<T, DocumentError>
	where
		T: 'static + Send + Sync + DeserializeOwned + bevy::reflect::Typed,
	{
		let value = self.get_field_ref(path)?;
		value.clone().into_serde().map_err(|err| {
			DocumentError::FailedToDeserialize {
				error: err.to_string(),
				path: path.into_field_path(),
			}
		})
	}
	/// Get a reference to a field in the document by path.
	///
	/// ## Errors
	///
	/// Returns an error if the path doesn't exist or encounters a type mismatch.
	pub fn get_field_ref(
		&self,
		path: &[FieldSegment],
	) -> Result<&Value, DocumentError> {
		let mut current = &self.0;

		for segment in path {
			match segment {
				FieldSegment::ArrayIndex(idx) => {
					current = current
						.as_list()
						.map_err(|error| DocumentError::ValueError {
							path: path.into_field_path(),
							error,
						})?
						.get(*idx)
						.ok_or_else(|| {
							DocumentError::ArrayIndexOutOfBounds {
								index: *idx,
								path: path.into_field_path(),
							}
						})?;
				}
				FieldSegment::ObjectKey(key) => {
					current = current
						.as_map()
						.map_err(|error| DocumentError::ValueError {
							path: path.into_field_path(),
							error,
						})?
						.get(key)
						.map_err(|_| DocumentError::ObjectKeyNotFound {
							key: key.to_string(),
							path: path.into_field_path(),
						})?;
				}
			}
		}
		current.xok()
	}

	/// Get a mutable reference to a field in the document by path.
	///
	/// ## Errors
	///
	/// Returns an error if the path doesn't exist or encounters a type mismatch.
	pub fn get_field_mut(
		&mut self,
		path: &[FieldSegment],
	) -> Result<&mut Value, DocumentError> {
		let mut current = &mut self.0;

		for segment in path {
			match segment {
				FieldSegment::ArrayIndex(idx) => {
					let idx_val = *idx;
					let array = current.as_list_mut().map_err(|error| {
						DocumentError::ValueError {
							path: path.into_field_path(),
							error,
						}
					})?;
					if idx_val >= array.len() {
						return Err(DocumentError::ArrayIndexOutOfBounds {
							index: idx_val,
							path: path.to_vec().into(),
						});
					}
					current = &mut array[idx_val];
				}
				FieldSegment::ObjectKey(key) => {
					let object = current.as_map_mut().map_err(|error| {
						DocumentError::ValueError {
							path: path.into_field_path(),
							error,
						}
					})?;
					if !object.contains_key(key) {
						return Err(DocumentError::ObjectKeyNotFound {
							key: key.to_string(),
							path: path.into_field_path(),
						});
					}
					current = object.get_mut(key).unwrap();
				}
			}
		}
		current.xok()
	}
}

/// Errors that can occur when working with documents.
#[derive(Debug, thiserror::Error)]
pub enum DocumentError {
	/// Value type mismatch from a [`Value`] accessor.
	#[error("failed to parse value at path {path}, {error}")]
	ValueError {
		/// The path where the error occurred.
		path: FieldPath,
		/// The underlying [`Value`] accessor error.
		error: ValueError,
	},
	/// Array index was out of bounds.
	#[error("array index {index} out of bounds\nAt path {path:?}")]
	ArrayIndexOutOfBounds {
		/// The index that was out of bounds.
		index: usize,
		/// The path where the error occurred.
		path: FieldPath,
	},
	/// Object key was not found at the given path.
	#[error("object key '{key}' not found\nAt path {path:?}")]
	ObjectKeyNotFound {
		/// The key that was not found.
		key: String,
		/// The path where the error occurred.
		path: FieldPath,
	},
	/// Failed to deserialize value to the requested type.
	#[error("Failed to deserialize: '{error}'\nAt path {path:?}")]
	FailedToDeserialize {
		/// The deserialization error message.
		error: String,
		/// The path where the error occurred.
		path: FieldPath,
	},
	/// Document was not found for the specified entity.
	#[error("document not found for entity {entity:?}")]
	DocumentNotFound {
		/// The entity for which the document was not found.
		entity: Entity,
	},
}

/// Marker for a [`Document`] holding the props of an instance of a document, on the
/// instance beside it ([`Instance`]). [`DocumentPath::Props`] resolves to the
/// nearest ancestor carrying this marker, while [`DocumentPath::Ancestor`] skips
/// it, so user document scoping inside the instance is unaffected by its props.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Component, Reflect,
)]
#[reflect(Component)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PropsDocument;

/// Specifies which document to operate on.
///
/// Documents can be attached to ancestors, the root entity, or any specific entity.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Reflect,
	MapEntities,
)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum DocumentPath {
	/// The nearest ancestor (inclusive) with a [`Document`] component,
	/// skipping props stores ([`PropsDocument`]).
	///
	/// A [`DocRef`] on that walk ends it, redirecting the subtree at the
	/// document it targets.
	#[default]
	Ancestor,
	/// This entity only, do not traverse.
	This,
	/// The root entity.
	Root,
	/// The nearest ancestor (inclusive) props store, ie a [`Document`] marked
	/// with [`PropsDocument`], what an instance of a document passed it.
	///
	/// A document building under an instance settles its own to that instance
	/// ([`Entity`](Self::Entity)), so content it passes to another document's
	/// slot still reads the props of the document that wrote it. One built under
	/// no instance settles to its own props completed from no value, its fields'
	/// defaults ([`DocumentSchema::complete_unused`]).
	Props,
	/// A specific document by entity id.
	///
	/// Resolution's output, not an authored input: an entity id means nothing in
	/// a file, which holds its key. Markup names a foreign document with a
	/// [`DocRef`], which resolves to this for the whole subtree beneath it.
	Entity(#[entities] Entity),
}

impl core::fmt::Display for DocumentPath {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			DocumentPath::Ancestor => write!(f, "Ancestor"),
			DocumentPath::This => write!(f, "This"),
			DocumentPath::Root => write!(f, "Root"),
			DocumentPath::Props => write!(f, "Props"),
			DocumentPath::Entity(entity) => write!(f, "Entity({entity:?})"),
		}
	}
}

#[cfg(all(test, feature = "json"))]
mod test {
	use super::*;

	#[crate::test]
	fn document_get_field_ref() {
		let doc = Document::new(value!({
			"name": "Test",
			"count": 42i64,
			"nested": { "value": "deep" }
		}));

		doc.get_field_ref(&[FieldSegment::key("name")])
			.unwrap()
			.as_str()
			.unwrap()
			.xpect_eq("Test");

		doc.get_field_ref(&[FieldSegment::key("count")])
			.unwrap()
			.as_i64()
			.unwrap()
			.xpect_eq(42);

		doc.get_field_ref(&[
			FieldSegment::key("nested"),
			FieldSegment::key("value"),
		])
		.unwrap()
		.as_str()
		.unwrap()
		.xpect_eq("deep");
	}

	#[crate::test]
	fn document_get_field() {
		let doc = Document::new(value!({
			"name": "Test",
			"count": 42i64
		}));

		doc.get_field::<String>(&[FieldSegment::key("name")])
			.unwrap()
			.xpect_eq("Test");

		doc.get_field::<i64>(&[FieldSegment::key("count")])
			.unwrap()
			.xpect_eq(42);
	}

	#[crate::test]
	fn document_get_field_array() {
		let doc = Document::new(value!({
			"items": [1i64, 2i64, 3i64, 4i64, 5i64]
		}));

		doc.get_field_ref(&[
			FieldSegment::key("items"),
			FieldSegment::ArrayIndex(2),
		])
		.unwrap()
		.as_i64()
		.unwrap()
		.xpect_eq(3);
	}

	#[crate::test]
	fn document_get_field_mut() {
		let mut doc = Document::new(value!({ "count": 10i64 }));

		let value = doc.get_field_mut(&[FieldSegment::key("count")]).unwrap();
		*value = Value::Int(20);

		doc.get_field::<i64>(&[FieldSegment::key("count")])
			.unwrap()
			.xpect_eq(20);
	}

	#[crate::test]
	fn document_try_init_field_object() {
		let mut doc = Document::default();

		let value = doc
			.insert(
				&[FieldSegment::key("nested"), FieldSegment::key("value")],
				&Value::Null,
			)
			.unwrap();

		*value = Value::Str("initialized".into());

		doc.get_field::<String>(&[
			FieldSegment::key("nested"),
			FieldSegment::key("value"),
		])
		.unwrap()
		.xpect_eq("initialized");
	}

	/// A nested init must seed intermediate segments as containers, never with
	/// the leaf init value (regression: `insert(["scope","count"], 0)` used to
	/// write `{scope: 0}` and then fail navigating `scope.count`).
	#[crate::test]
	fn document_init_nested_leaf() {
		let mut doc = Document::default();
		doc.insert(
			&[FieldSegment::key("scope"), FieldSegment::key("count")],
			&Value::Uint(0),
		)
		.unwrap();

		doc.get_field::<u64>(&[
			FieldSegment::key("scope"),
			FieldSegment::key("count"),
		])
		.unwrap()
		.xpect_eq(0);
	}

	#[crate::test]
	fn document_try_init_field_array() {
		let mut doc = Document::default();

		let value = doc
			.insert(
				&[FieldSegment::key("items"), FieldSegment::ArrayIndex(2)],
				&Value::Null,
			)
			.unwrap();

		*value = Value::Int(42);

		doc.get_field::<i64>(&[
			FieldSegment::key("items"),
			FieldSegment::ArrayIndex(2),
		])
		.unwrap()
		.xpect_eq(42);
	}
}
