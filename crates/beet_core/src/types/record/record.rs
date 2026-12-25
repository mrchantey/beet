//! [`Record`] and [`Props`], the two values a [`FieldRef`] binds.
//!
//! A document is its author's, structured data named by its path and written
//! by hand or through an editor: a scene document (`.bsx`, markdown, a
//! structured file carrying a scene body, [`DocParser`]) is strictly upstream
//! of its scene, edited as its source and recompiled.
//!
//! What a running world writes for its user is a **record**, a value with a
//! schema laid over the defaults its documents declare, never a document.
//! Which record it is, its [`RecordId`]:
//!
//! - A **named record** belongs to a collection under a record key,
//!   `org.beet.beetmania.visits/self`.
//! - An **inline record** belongs to no collection and is named by its place in
//!   the scene, `routes/index.md#0/Instance.0>0/org.beet.core#value`: what an
//!   `$record:field=init` binding with no record in reach creates on its
//!   document's root.
//!
//! [`Props`] are what an instance of a document passed, scene data frozen by
//! its release and never stored as a record.
//!
//! This is the one statement of the pair; every other page cites it.
use crate::prelude::*;

/// A record on its entity: a [`Value`] widgets bind to and edit, and which
/// record it is (see the [module docs](self)).
///
/// Fields are read and written through [`FieldSegment`] paths into nested
/// structures ([`FieldHost`]).
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash, Component, Reflect)]
#[reflect(Component, Default)]
pub struct Record {
	/// Which record it is, `None` for an inline record not placed in a
	/// scene, which stays in memory with its entity.
	pub id: Option<RecordId>,
	/// What the record holds, the default and then what was written.
	pub value: Value,
	/// Who created it, read only: a package collection's record keeps the
	/// account its server stamped at create, which the `author` grantee
	/// compares with the caller, never a field a caller writes. `None` for
	/// a user's record, always theirs, an inline one, and one the package
	/// created itself.
	pub author: Option<Did>,
}

impl Record {
	/// The type of an inline record, a plain value with no collection of its
	/// own: [`Value`]'s own def id.
	pub fn inline_def() -> DefId { DefId::of::<Value>() }

	/// Whether a patch of [`inline_def`](Self::inline_def) at `key` in
	/// `body` is an inline record's row rather than a scene patch: a text
	/// node holds its own value there and is patched as any other
	/// component, while a record's home holds none, its record authored or
	/// made by a binding as it builds.
	pub fn is_row_at(body: &SceneBody, key: &EntityKey) -> bool {
		!body.entities.get(key).is_some_and(|components| {
			components.contains(Self::inline_def().as_str())
		})
	}

	/// An inline record holding `value`, named once its scene places it.
	pub fn inline(value: impl Into<Value>) -> Self {
		Self {
			value: value.into(),
			..default()
		}
	}

	/// The record keyed `key` of `collection`, holding no value yet.
	pub fn named(collection: Nsid, key: Rkey) -> Self {
		Self {
			id: Some(RecordId::named(collection, key)),
			..default()
		}
	}

	/// An inline record holding a serializable value.
	///
	/// ## Errors
	///
	/// Returns an error if serialization conversion fails.
	#[cfg(feature = "serde")]
	pub fn from_serde<T: serde::Serialize>(value: &T) -> Result<Self> {
		Value::from_serde(value).map(Self::inline)
	}

	/// Whether it belongs to no collection, placed or not.
	pub fn is_inline(&self) -> bool {
		self.id.as_ref().is_none_or(RecordId::is_inline)
	}
}

/// Who a collection's records belong to, which decides the layer a record is
/// read from and written to behind `Records`, `beet_net`'s seam.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
#[reflect(@ValueSchema::unit_enum("Owner", ["user", "package"]))]
pub enum Owner {
	/// The user's, the person the runtime serves, each keeping their own:
	/// what an inline record is.
	#[default]
	User,
	/// The package's, shared by every user and kept in its tables.
	Package,
}

/// What an instance of a document passed it, on the instance's entity
/// ([`Instance`]): scene data frozen by its release, never stored as a
/// record. [`RecordPath::Props`] resolves to the nearest, while
/// [`RecordPath::Ancestor`] passes it by, so the records inside the instance
/// are unaffected by its props.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Hash, Deref, Component, Reflect,
)]
#[reflect(Component, Default)]
pub struct Props(pub Value);

/// What holds the [`Value`] a [`FieldRef`] binds: a [`Record`], the [`Props`]
/// of an instance, or a bare [`Value`] read out of either.
pub trait FieldHost: 'static + Send + Sync {
	/// The value bound into.
	fn value(&self) -> &Value;
	/// The value bound into, mutably.
	fn value_mut(&mut self) -> &mut Value;

	/// Initialize a nested field unless there is a type clash. Arrays and
	/// objects are initialized with fields and items, as required by the path.
	/// An array or object will only be initialized if the current value is
	/// [`Null`](Value::Null).
	///
	/// ## Errors
	///
	/// Errors if an array or object is expected, and the actual type is not
	/// the expected, nor empty.
	fn init_field(
		&mut self,
		path: &[FieldSegment],
		init_value: &Value,
	) -> Result<&mut Value> {
		let mut current = self.value_mut();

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
						RecordError::ValueError {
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
						RecordError::ValueError {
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

	/// Leave nothing of its own at `path`, over `base`, what is under it: what
	/// `base` holds there, and where it holds nothing the key gone, with each
	/// map that leaves empty. A field that is not there is left as it is.
	///
	/// ## Errors
	/// Errors at an item of a list, which has no key to unset.
	fn unset_field(
		&mut self,
		path: &[FieldSegment],
		base: Option<&Value>,
	) -> Result {
		/// Whether anything of `value` is left once unset.
		fn unset(
			value: &mut Value,
			path: &[FieldSegment],
			base: Option<&Value>,
		) -> Result<bool> {
			let Some((segment, rest)) = path.split_first() else {
				if let Some(base) = base {
					*value = base.clone();
				}
				return base.is_some().xok();
			};
			let FieldSegment::ObjectKey(key) = segment else {
				bevybail!(
					"`{segment}` is an item of a list, which is no field to unset"
				);
			};
			let Ok(map) = value.as_map_mut() else {
				return true.xok();
			};
			let under = base.and_then(|base| base.get(key.as_str()));
			if let Some(field) = map.get_mut(key)
				&& !unset(field, rest, under)?
			{
				map.remove(key.as_str());
			}
			(base.is_some() || !map.is_empty()).xok()
		}
		if !unset(self.value_mut(), path, base)? {
			*self.value_mut() = default();
		}
		Ok(())
	}

	/// Get a field by path, converting to type `T`.
	///
	/// ## Errors
	///
	/// Returns an error if the path doesn't exist, the type is incorrect,
	/// or conversion fails.
	#[cfg(feature = "serde")]
	fn read_field<T>(&self, path: &[FieldSegment]) -> Result<T, RecordError>
	where
		T: 'static + Send + Sync + DeserializeOwned + bevy::reflect::Typed,
	{
		let value = self.field_ref(path)?;
		value.clone().into_serde().map_err(|err| {
			RecordError::FailedToDeserialize {
				error: err.to_string(),
				path: path.into_field_path(),
			}
		})
	}

	/// Get a reference to a field by path.
	///
	/// ## Errors
	///
	/// Returns an error if the path doesn't exist or encounters a type mismatch.
	fn field_ref(&self, path: &[FieldSegment]) -> Result<&Value, RecordError> {
		let mut current = self.value();

		for segment in path {
			match segment {
				FieldSegment::ArrayIndex(idx) => {
					current = current
						.as_list()
						.map_err(|error| RecordError::ValueError {
							path: path.into_field_path(),
							error,
						})?
						.get(*idx)
						.ok_or_else(|| RecordError::ArrayIndexOutOfBounds {
							index: *idx,
							path: path.into_field_path(),
						})?;
				}
				FieldSegment::ObjectKey(key) => {
					current = current
						.as_map()
						.map_err(|error| RecordError::ValueError {
							path: path.into_field_path(),
							error,
						})?
						.get(key)
						.map_err(|_| RecordError::ObjectKeyNotFound {
							key: key.to_string(),
							path: path.into_field_path(),
						})?;
				}
			}
		}
		current.xok()
	}

	/// Get a mutable reference to a field by path.
	///
	/// ## Errors
	///
	/// Returns an error if the path doesn't exist or encounters a type mismatch.
	fn field_ref_mut(
		&mut self,
		path: &[FieldSegment],
	) -> Result<&mut Value, RecordError> {
		let mut current = self.value_mut();

		for segment in path {
			match segment {
				FieldSegment::ArrayIndex(idx) => {
					let idx_val = *idx;
					let array = current.as_list_mut().map_err(|error| {
						RecordError::ValueError {
							path: path.into_field_path(),
							error,
						}
					})?;
					if idx_val >= array.len() {
						return Err(RecordError::ArrayIndexOutOfBounds {
							index: idx_val,
							path: path.to_vec().into(),
						});
					}
					current = &mut array[idx_val];
				}
				FieldSegment::ObjectKey(key) => {
					let object = current.as_map_mut().map_err(|error| {
						RecordError::ValueError {
							path: path.into_field_path(),
							error,
						}
					})?;
					if !object.contains_key(key) {
						return Err(RecordError::ObjectKeyNotFound {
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

impl FieldHost for Record {
	fn value(&self) -> &Value { &self.value }
	fn value_mut(&mut self) -> &mut Value { &mut self.value }
}

impl FieldHost for Props {
	fn value(&self) -> &Value { &self.0 }
	fn value_mut(&mut self) -> &mut Value { &mut self.0 }
}

impl FieldHost for Value {
	fn value(&self) -> &Value { self }
	fn value_mut(&mut self) -> &mut Value { self }
}

/// A component a [`FieldRef`] binds. An instance at the root of a document
/// holds both, its [`Props`] and the document's inline [`Record`], so the
/// [`RecordPath`] names which as well as where.
pub trait BoundHost: FieldHost + Component {
	/// Whether a binding to `path` is to this component.
	fn binds(path: &RecordPath) -> bool;
}

impl BoundHost for Record {
	fn binds(path: &RecordPath) -> bool { !path.is_props() }
}

impl BoundHost for Props {
	fn binds(path: &RecordPath) -> bool { path.is_props() }
}

/// Reads the [`BoundHost`]s of an entity, at least one.
pub(crate) type HostRef = AnyOf<(Ref<'static, Record>, Ref<'static, Props>)>;

/// The value of the one a binding to `path` is to, keeping the component's
/// change ticks.
pub(crate) fn host_value<'a>(
	path: &RecordPath,
	(record, props): (Option<Ref<'a, Record>>, Option<Ref<'a, Props>>),
) -> Option<Ref<'a, Value>> {
	match path.is_props() {
		true => props.map(|props| props.map(|props| &props.0)),
		false => record.map(|record| record.map(|record| &record.value)),
	}
}

/// Errors that can occur when working with records.
#[derive(Debug, thiserror::Error)]
pub enum RecordError {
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
}

/// Which record a [`FieldRef`] binds.
///
/// Records can be attached to ancestors, the root entity, or any specific
/// entity.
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
pub enum RecordPath {
	/// The nearest ancestor (inclusive) with a [`Record`], else the root of
	/// the document that wrote the binding, where an initializing
	/// [`FieldRef`] places an inline one ([`InlineHome`]). One placed so is
	/// its own document's, passed by from any other ([`ImpliedRecord`]).
	///
	/// A [`RecordRef`] on that walk ends it, redirecting the subtree at the
	/// record it targets.
	#[default]
	Ancestor,
	/// This entity only, do not traverse.
	This,
	/// The root entity.
	Root,
	/// The nearest ancestor (inclusive) [`Props`], what an instance of a
	/// document passed it.
	///
	/// A document building under an instance settles its own to that instance
	/// ([`PropsOf`](Self::PropsOf)), so content it passes to another document's
	/// slot still reads the props of the document that wrote it. One built under
	/// no instance settles to its own props completed from no value, its fields'
	/// defaults ([`DocumentSchema::complete_unused`]).
	Props,
	/// The [`Props`] on a specific instance, as [`Entity`](Self::Entity) is a
	/// record's.
	PropsOf(#[entities] Entity),
	/// A specific record by entity id.
	///
	/// Resolution's output, not an authored input: an entity id means nothing in
	/// a file, which holds its key. Markup names a foreign record with a
	/// [`RecordRef`], which resolves to this for the whole subtree beneath it.
	Entity(#[entities] Entity),
}

impl RecordPath {
	/// Whether this names an instance's [`Props`] rather than a [`Record`].
	pub fn is_props(&self) -> bool {
		matches!(self, Self::Props | Self::PropsOf(_))
	}
}

impl core::fmt::Display for RecordPath {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			RecordPath::Ancestor => write!(f, "Ancestor"),
			RecordPath::This => write!(f, "This"),
			RecordPath::Root => write!(f, "Root"),
			RecordPath::Props => write!(f, "Props"),
			RecordPath::PropsOf(entity) => write!(f, "PropsOf({entity:?})"),
			RecordPath::Entity(entity) => write!(f, "Entity({entity:?})"),
		}
	}
}

/// The entity a [`RecordPath::Ancestor`] binding falls back to when no
/// [`Record`] is in reach: the root of the document that wrote it, settled on
/// each entity of a document holding such a binding as it builds, so an
/// inline record is its document's and a slot child's is its author's. An
/// entity without one, ie what a template built inside, takes the nearest
/// above it, and a tree with none falls back to its root. Resolution's
/// output, never authored nor saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub struct InlineHome(#[entities] pub Entity);

/// Marks a [`Record`] no one authored, which an initializing [`FieldRef`]
/// made where none was in reach. It is the state of the document at home
/// there ([`InlineHome`]) and of no other: a binding of another document
/// passes it by, whichever of the two was built first. State documents share
/// is a `Record` authored above both. Never authored nor saved.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
pub struct ImpliedRecord;

/// Marks an entity whose [`Record`] a component on it produces from inputs
/// of its own, ie a script's answer (`ScriptRecord`): a binding valuing one
/// of the entity's own fields reads the record it was authored under, never
/// the one it produces, as an instance's props read the caller's, while
/// what sits beneath it reads the produced one.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
pub struct RecordProducer;

/// Marks an entity whose inline [`Record`] is its scene's: one a document
/// authored there, the root its bindings are at home on ([`InlineHome`]), or
/// the one a seed is read into, its seed the default. What tells it from a
/// record code put on an entity that has a place, ie a template's own.
/// Settled as the document builds or its seed lands, never authored nor
/// saved.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
pub struct AuthoredRecord;

/// What a [`Record`] on this entity holds where nobody wrote: the value its
/// scene authored, and each binding's `=init` as it lands, however late. What
/// its user set is the record's [`diff`](Value::diff) over it. Derived, never
/// authored nor saved.
#[derive(Debug, Default, Clone, PartialEq, Component)]
pub struct RecordDefault(pub Value);

#[cfg(all(test, feature = "json"))]
mod test {
	use super::*;

	#[crate::test]
	fn record_get_field_ref() {
		let doc = Record::inline(value!({
			"name": "Test",
			"count": 42i64,
			"nested": { "value": "deep" }
		}));

		doc.field_ref(&[FieldSegment::key("name")])
			.unwrap()
			.as_str()
			.unwrap()
			.xpect_eq("Test");

		doc.field_ref(&[FieldSegment::key("count")])
			.unwrap()
			.as_i64()
			.unwrap()
			.xpect_eq(42);

		doc.field_ref(&[
			FieldSegment::key("nested"),
			FieldSegment::key("value"),
		])
		.unwrap()
		.as_str()
		.unwrap()
		.xpect_eq("deep");
	}

	#[crate::test]
	fn record_get_field() {
		let doc = Record::inline(value!({
			"name": "Test",
			"count": 42i64
		}));

		doc.read_field::<String>(&[FieldSegment::key("name")])
			.unwrap()
			.xpect_eq("Test");

		doc.read_field::<i64>(&[FieldSegment::key("count")])
			.unwrap()
			.xpect_eq(42);
	}

	#[crate::test]
	fn record_get_field_array() {
		let doc = Record::inline(value!({
			"items": [1i64, 2i64, 3i64, 4i64, 5i64]
		}));

		doc.field_ref(&[
			FieldSegment::key("items"),
			FieldSegment::ArrayIndex(2),
		])
		.unwrap()
		.as_i64()
		.unwrap()
		.xpect_eq(3);
	}

	#[crate::test]
	fn record_get_field_mut() {
		let mut doc = Record::inline(value!({ "count": 10i64 }));

		let value = doc.field_ref_mut(&[FieldSegment::key("count")]).unwrap();
		*value = Value::Int(20);

		doc.read_field::<i64>(&[FieldSegment::key("count")])
			.unwrap()
			.xpect_eq(20);
	}

	#[crate::test]
	fn record_try_init_field_object() {
		let mut doc = Record::default();

		let value = doc
			.init_field(
				&[FieldSegment::key("nested"), FieldSegment::key("value")],
				&Value::Null,
			)
			.unwrap();

		*value = Value::Str("initialized".into());

		doc.read_field::<String>(&[
			FieldSegment::key("nested"),
			FieldSegment::key("value"),
		])
		.unwrap()
		.xpect_eq("initialized");
	}

	/// A nested init must seed intermediate segments as containers, never with
	/// the leaf init value (regression: `init_field(["scope","count"], 0)` used to
	/// write `{scope: 0}` and then fail navigating `scope.count`).
	#[crate::test]
	fn record_init_nested_leaf() {
		let mut doc = Record::default();
		doc.init_field(
			&[FieldSegment::key("scope"), FieldSegment::key("count")],
			&Value::Uint(0),
		)
		.unwrap();

		doc.read_field::<u64>(&[
			FieldSegment::key("scope"),
			FieldSegment::key("count"),
		])
		.unwrap()
		.xpect_eq(0);
	}

	#[crate::test]
	fn record_try_init_field_array() {
		let mut doc = Record::default();

		let value = doc
			.init_field(
				&[FieldSegment::key("items"), FieldSegment::ArrayIndex(2)],
				&Value::Null,
			)
			.unwrap();

		*value = Value::Int(42);

		doc.read_field::<i64>(&[
			FieldSegment::key("items"),
			FieldSegment::ArrayIndex(2),
		])
		.unwrap()
		.xpect_eq(42);
	}
}
