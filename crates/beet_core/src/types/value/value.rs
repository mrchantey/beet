//! Module for the [`Value`] type
use crate::prelude::*;
use alloc::borrow::Cow;

/// A json-like value type suitable for application level operations.
///
/// ## Equality
///
/// [`PartialEq`], [`Hash`] and [`Ord`] agree, so a `Value` is a sound map
/// key and set member:
/// - **Integers are numbers.** [`Int`](Self::Int) and [`Uint`](Self::Uint)
///   are two storage forms of one integer, so `Int(3) == Uint(3)`. A decoder
///   picks the form (json and DAG-CBOR read a non-negative number unsigned),
///   so a value equals its own round trip whatever type wrote it.
/// - **Floats compare by bits**, so `NaN == NaN` and `0.0 != -0.0`, which is
///   what makes `Value` [`Eq`]. A float never equals an integer: the
///   distinction is real in every format beet writes.
///
/// So `==` means *the same data*: two values that write the same bytes and
/// read back into the same types. A comparison of user facing numbers, as
/// javascript makes, is [`numeric_eq`](Self::numeric_eq).
#[derive(Debug, Default, Clone, Reflect, Component)]
#[reflect(Default, Component)]
// a `Value` is json by nature, so a scene writes it through its own json-native
// serde rather than the reflect-structural `{"Map": ..}` form, which is what
// keeps a saved document hand-editable.
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub enum Value {
	/// A null value
	#[default]
	Null,
	/// A boolean value.
	Bool(bool),
	/// A signed integer value.
	Int(i64),
	/// An unsigned integer value.
	Uint(u64),
	/// A floating point value.
	Float(f64),
	/// A byte slice value.
	Bytes(Vec<u8>),
	/// A string value.
	Str(SmolStr),
	/// A map of string keys to values.
	Map(Map),
	/// An ordered list of values.
	List(Vec<Value>),
}

impl Eq for Value {}

/// The kind/type of a [`Value`], used in error reporting.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ValueKind {
	/// No value.
	Null,
	/// Boolean.
	Bool,
	/// Signed integer.
	Int,
	/// Unsigned integer.
	Uint,
	/// Floating point.
	Float,
	/// Byte slice.
	Bytes,
	/// String.
	Str,
	/// Key-value map.
	Map,
	/// Ordered list.
	List,
}

impl core::fmt::Display for ValueKind {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Null => write!(f, "null"),
			Self::Bool => write!(f, "bool"),
			Self::Int => write!(f, "int"),
			Self::Uint => write!(f, "uint"),
			Self::Float => write!(f, "float"),
			Self::Bytes => write!(f, "bytes"),
			Self::Str => write!(f, "str"),
			Self::Map => write!(f, "map"),
			Self::List => write!(f, "list"),
		}
	}
}

/// Error returned by [`Value`] accessor methods when the kind doesn't match.
#[derive(Debug, thiserror::Error)]
pub enum ValueError {
	/// The value was a different kind than expected.
	#[error("expected {expected}, got {actual}")]
	KindMismatch {
		/// The expected kind.
		expected: ValueKind,
		/// The actual kind.
		actual: ValueKind,
	},
}

impl Value {
	/// Creates a new value from anything convertible.
	pub fn new(value: impl Into<Self>) -> Self { value.into() }
	/// Creates a new string value.
	pub fn str(value: impl Into<SmolStr>) -> Self { Self::Str(value.into()) }

	/// Creates a new list value from an iterable of key-value pairs.
	pub fn new_list<T: Into<Value>>(
		values: impl IntoIterator<Item = T>,
	) -> Self {
		Self::List(values.into_iter().map(Into::into).collect())
	}

	/// Creates a new null value.
	pub fn null() -> Self { Self::Null }

	/// Creates a new empty map value.
	pub fn map() -> Self { Self::Map(Map::default()) }

	/// Creates a new empty list value.
	pub fn list() -> Self { Self::List(Vec::new()) }

	/// Returns `true` if this value is null.
	pub fn is_null(&self) -> bool { matches!(self, Self::Null) }

	/// Whether a condition reading this value holds: false for null, `false`,
	/// `""` and an empty list, true for anything else, a zero included.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// assert!(Value::str("beets").is_truthy());
	/// assert!(Value::Int(0).is_truthy());
	/// assert!(!Value::str("").is_truthy());
	/// assert!(!Value::list().is_truthy());
	/// ```
	pub fn is_truthy(&self) -> bool {
		match self {
			Self::Null | Self::Bool(false) => false,
			Self::Str(text) => !text.is_empty(),
			Self::List(items) => !items.is_empty(),
			_ => true,
		}
	}

	/// Returns `true` if this value is a map.
	pub fn is_map(&self) -> bool { matches!(self, Self::Map(_)) }

	/// Returns `true` if this value is a list.
	pub fn is_list(&self) -> bool { matches!(self, Self::List(_)) }

	/// Returns the kind of this value.
	pub fn kind(&self) -> ValueKind {
		match self {
			Self::Null => ValueKind::Null,
			Self::Bool(_) => ValueKind::Bool,
			Self::Int(_) => ValueKind::Int,
			Self::Uint(_) => ValueKind::Uint,
			Self::Float(_) => ValueKind::Float,
			Self::Bytes(_) => ValueKind::Bytes,
			Self::Str(_) => ValueKind::Str,
			Self::Map(_) => ValueKind::Map,
			Self::List(_) => ValueKind::List,
		}
	}

	/// This value's kind in an author's words with its article, an integer
	/// whatever its sign: what a diagnostic says a value is, ie `an integer`.
	pub fn describe(&self) -> &'static str {
		match self {
			Self::Null => "null",
			Self::Bool(_) => "a bool",
			Self::Int(_) | Self::Uint(_) => "an integer",
			Self::Float(_) => "a float",
			Self::Bytes(_) => "bytes",
			Self::Str(_) => "a string",
			Self::Map(_) => "a map",
			Self::List(_) => "a list",
		}
	}

	/// Returns this value as a map reference.
	pub fn as_map(&self) -> Result<&Map, ValueError> {
		match self {
			Self::Map(map) => Ok(map),
			other => Err(ValueError::KindMismatch {
				expected: ValueKind::Map,
				actual: other.kind(),
			}),
		}
	}

	/// This value as the map it is.
	pub fn into_map(self) -> Result<Map, ValueError> {
		match self {
			Self::Map(map) => Ok(map),
			other => Err(ValueError::KindMismatch {
				expected: ValueKind::Map,
				actual: other.kind(),
			}),
		}
	}

	/// Returns this value as a mutable map reference.
	pub fn as_map_mut(&mut self) -> Result<&mut Map, ValueError> {
		match self {
			Self::Map(map) => Ok(map),
			other => Err(ValueError::KindMismatch {
				expected: ValueKind::Map,
				actual: other.kind(),
			}),
		}
	}

	/// Returns this value as a list reference.
	pub fn as_list(&self) -> Result<&Vec<Value>, ValueError> {
		match self {
			Self::List(list) => Ok(list),
			other => Err(ValueError::KindMismatch {
				expected: ValueKind::List,
				actual: other.kind(),
			}),
		}
	}

	/// Returns this value as a mutable list reference.
	pub fn as_list_mut(&mut self) -> Result<&mut Vec<Value>, ValueError> {
		match self {
			Self::List(list) => Ok(list),
			other => Err(ValueError::KindMismatch {
				expected: ValueKind::List,
				actual: other.kind(),
			}),
		}
	}

	/// Returns this value as a mutable list, treating null as an empty list.
	///
	/// The append path: a field a document has never held is null rather than an
	/// empty list, and a caller about to push wants the list either way.
	pub fn as_list_mut_or_init(
		&mut self,
	) -> Result<&mut Vec<Value>, ValueError> {
		if self.is_null() {
			*self = Self::List(Vec::new());
		}
		self.as_list_mut()
	}

	/// Returns this value as a bool.
	///
	/// ## Errors
	/// Returns an error if the value is not a [`Bool`](Value::Bool).
	pub fn as_bool(&self) -> Result<bool> {
		match self {
			Value::Bool(val) => Ok(*val),
			_ => bevybail!("Expected bool, got {:?}", self),
		}
	}

	/// Returns this value as an i64, with cross-numeric coercion.
	///
	/// ## Errors
	/// Returns an error if the value cannot be represented as i64.
	pub fn as_i64(&self) -> Result<i64> {
		match self {
			Value::Int(val) => Ok(*val),
			Value::Uint(val) => i64::try_from(*val)
				.map_err(|_| bevyhow!("u64 {} overflows i64", val)),
			_ => bevybail!("Expected i64, got {:?}", self),
		}
	}

	/// Returns this value as a u64, with cross-numeric coercion.
	///
	/// ## Errors
	/// Returns an error if the value cannot be represented as u64.
	pub fn as_u64(&self) -> Result<u64> {
		match self {
			Value::Uint(val) => Ok(*val),
			Value::Int(val) => u64::try_from(*val)
				.map_err(|_| bevyhow!("i64 {} is negative", val)),
			_ => bevybail!("Expected u64, got {:?}", self),
		}
	}

	/// Returns this value as an f64, with numeric coercion.
	///
	/// ## Errors
	/// Returns an error if the value is not numeric.
	pub fn as_f64(&self) -> Result<f64> {
		match self {
			Value::Float(val) => Ok(*val),
			Value::Int(val) => Ok(*val as f64),
			Value::Uint(val) => Ok(*val as f64),
			_ => bevybail!("Expected f64, got {:?}", self),
		}
	}

	/// Returns this value as a string reference.
	///
	/// ## Errors
	/// Returns an error if the value is not a [`Str`](Value::Str).
	pub fn as_str(&self) -> Result<&str> {
		match self {
			Value::Str(val) => Ok(val.as_str()),
			_ => bevybail!("Expected str, got {:?}", self),
		}
	}

	/// Apply a text edit, returning whether the value actually changed.
	///
	/// The variant is preserved: `Str` stays `Str`, and each numeric variant
	/// (`Int`, `Uint`, `Float`) stringifies, edits, then re-parses into its own
	/// type, so typing into a number field keeps that exact numeric kind. An edit
	/// that no longer parses as the original type is rejected with an error and
	/// leaves the value untouched. `Null` is the sole exception, promoting to
	/// `Str`. Non-textual variants (`Bool`, `Bytes`, `Map`, `List`) are not
	/// editable and return an error.
	///
	/// A no-op edit on an existing `Str` or number (eg backspace at the start)
	/// returns `Ok(false)`.
	pub fn edit_text(
		&mut self,
		func: impl FnOnce(&mut String),
	) -> Result<bool> {
		let mut text = match self {
			Value::Str(text) => text.to_string(),
			Value::Null => String::new(),
			Value::Int(num) => num.to_string(),
			Value::Uint(num) => num.to_string(),
			Value::Float(num) => num.to_string(),
			other => bevybail!("{} is not editable as text", other.kind()),
		};
		let before = text.clone();
		func(&mut text);
		// promotion from Null always counts; an unchanged Str/number does not
		if text == before && !self.is_null() {
			return Ok(false);
		}
		// each variant re-parses into its own type, so the kind is preserved;
		// Null is the sole exception, promoting to Str
		*self = match self {
			Value::Int(_) => Value::Int(parse_number(&text)?),
			Value::Uint(_) => Value::Uint(parse_number(&text)?),
			Value::Float(_) => Value::Float(parse_number(&text)?),
			_ => Value::Str(text.into()),
		};
		Ok(true)
	}

	/// Returns this value as a byte slice.
	///
	/// ## Errors
	/// Returns an error if the value is not [`Bytes`](Value::Bytes).
	pub fn as_bytes(&self) -> Result<&[u8]> {
		match self {
			Value::Bytes(val) => Ok(val),
			_ => bevybail!("Expected bytes, got {:?}", self),
		}
	}

	/// Inserts a key-value pair into this map value.
	///
	/// Returns the previous value if the key existed.
	pub fn insert(
		&mut self,
		key: impl Into<SmolStr>,
		value: impl Into<Value>,
	) -> Result<Option<Value>> {
		self.as_map_mut()?.insert(key, value).xok()
	}

	/// Gets a value from a map by key.
	pub fn get(&self, key: &str) -> Option<&Value> {
		match self {
			Self::Map(map) => map.get(key).ok(),
			_ => None,
		}
	}

	/// Gets a mutable value from a map by key.
	pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
		match self {
			Self::Map(map) => map.0.get_mut(key),
			_ => None,
		}
	}

	/// Replace each value `func` answers for, at every depth, the outermost
	/// first and nothing within a replacement: in place, since few values hold
	/// one and a map rebuilt hashes every key again.
	pub fn replace_with(&mut self, func: &impl Fn(&Value) -> Option<Value>) {
		if let Some(value) = func(self) {
			*self = value;
			return;
		}
		match self {
			Value::List(items) => {
				for item in items {
					item.replace_with(func);
				}
			}
			Value::Map(map) => {
				for value in map.0.values_mut() {
					value.replace_with(func);
				}
			}
			_ => {}
		}
	}

	/// Sort every map's entries by key, at every depth: the canonical order,
	/// so values equal by content write the same text, see
	/// [`to_json_string`](Self::to_json_string).
	pub fn sort_maps(&mut self) {
		match self {
			Value::Map(map) => {
				// sorting one rebuilds its table
				if !map.0.keys().is_sorted() {
					map.0.sort_unstable_keys();
				}
				for value in map.0.values_mut() {
					value.sort_maps();
				}
			}
			Value::List(items) => {
				for item in items {
					item.sort_maps();
				}
			}
			_ => {}
		}
	}

	/// The value at `key` of this map, for a fallible chain:
	/// `value.field("name")?.as_str()?`.
	///
	/// ## Errors
	/// Errors naming `key` where this is not a map or it has no such entry.
	pub fn field(&self, key: &str) -> Result<&Value> {
		self.as_map()?
			.0
			.get(key)
			.ok_or_else(|| bevyhow!("missing field `{key}`"))
	}

	/// The path of the first `value` held here, itself where it is one.
	pub fn path_of(&self, value: &Value) -> Option<FieldPath> {
		if self == value {
			return Some(default());
		}
		let (segment, mut rest) = match self {
			Self::Map(map) => map.0.iter().find_map(|(key, held)| {
				held.path_of(value)
					.map(|rest| (FieldSegment::from(key.clone()), rest))
			}),
			Self::List(items) => {
				items.iter().enumerate().find_map(|(index, held)| {
					held.path_of(value)
						.map(|rest| (FieldSegment::from(index), rest))
				})
			}
			_ => None,
		}?;
		rest.insert(0, segment);
		Some(rest)
	}

	/// The value at `path`, descending maps by key and lists by index; `None`
	/// where the path leaves the value.
	pub fn get_path(&self, path: &[FieldSegment]) -> Option<&Value> {
		path.iter()
			.try_fold(self, |current, segment| match segment {
				FieldSegment::ObjectKey(key) => current.get(key),
				FieldSegment::ArrayIndex(index) => current.get_index(*index),
			})
	}

	/// The mutable value at `path`, the twin of [`get_path`](Self::get_path).
	pub fn get_path_mut(
		&mut self,
		path: &[FieldSegment],
	) -> Option<&mut Value> {
		path.iter()
			.try_fold(self, |current, segment| match segment {
				FieldSegment::ObjectKey(key) => current.get_mut(key),
				FieldSegment::ArrayIndex(index) => {
					current.get_index_mut(*index)
				}
			})
	}

	/// Assign `value` at a path of map keys, replacing what is there, a missing
	/// or null parent becoming a map: a dotted field assignment.
	///
	/// ## Errors
	/// Errors where a parent is neither a map nor null, or the path holds a
	/// list index, since an assignment never invents a list element.
	pub fn set_path(
		&mut self,
		path: &[FieldSegment],
		value: impl Into<Value>,
	) -> Result {
		let slot = path.iter().try_fold(self, |current, segment| {
			let FieldSegment::ObjectKey(key) = segment else {
				bevybail!(
					"`{}` assigns a list element, assign the whole list instead",
					path.into_field_path()
				);
			};
			if current.is_null() {
				*current = Value::Map(default());
			}
			let map = current.as_map_mut().map_err(|_| {
				bevyhow!(
					"`{}` assigns into `{key}`'s parent, which is no map",
					path.into_field_path()
				)
			})?;
			map.entry(key.clone()).or_insert(Value::Null).xok()
		})?;
		*slot = value.into();
		Ok(())
	}

	/// Lay `over` onto this value as a patch sets it: maps merged by key,
	/// recursively, and a list, a scalar or a null replaced whole.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let mut value = value!({ "count": 0, "user": { "name": "Ada", "age": 36 } });
	/// value.merge(value!({ "user": { "age": 37 } }));
	/// value.xpect_eq(value!({ "count": 0, "user": { "name": "Ada", "age": 37 } }));
	/// ```
	pub fn merge(&mut self, over: Value) {
		match (self, over) {
			(Value::Map(map), Value::Map(over)) => {
				for (key, over) in over {
					match map.get_mut(&key) {
						Some(value) => value.merge(over),
						None => {
							map.insert(key, over);
						}
					}
				}
			}
			(this, over) => *this = over,
		}
	}

	/// What this value sets over `base`, the patch [`merge`](Self::merge)
	/// lays back: each map key whose value differs, recursively, and the
	/// whole value where either side is no map. `None` when the two agree. A
	/// patch sets and never removes, so a key only `base` holds is kept.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let base = value!({ "count": 0, "user": { "name": "Ada", "age": 36 } });
	/// let value = value!({ "count": 0, "user": { "name": "Ada", "age": 37 } });
	/// value.diff(&base).unwrap().xpect_eq(value!({ "user": { "age": 37 } }));
	/// base.diff(&base).xpect_none();
	/// ```
	pub fn diff(&self, base: &Value) -> Option<Value> {
		match (self, base) {
			(Value::Map(map), Value::Map(base)) => {
				let mut set = Map::default();
				for (key, value) in map.iter() {
					let changed = match base.get(key).ok() {
						Some(base) => value.diff(base),
						None => Some(value.clone()),
					};
					if let Some(changed) = changed {
						set.insert(key.clone(), changed);
					}
				}
				(!set.is_empty()).then(|| Value::Map(set))
			}
			(value, base) => (value != base).then(|| value.clone()),
		}
	}

	/// Pushes a value onto this list.
	pub fn push(&mut self, value: impl Into<Value>) -> Result {
		self.as_list_mut()?.push(value.into()).xok()
	}

	/// Gets a value from a list by index.
	pub fn get_index(&self, index: usize) -> Option<&Value> {
		match self {
			Self::List(list) => list.get(index),
			_ => None,
		}
	}

	/// Gets a mutable value from a list by index.
	pub fn get_index_mut(&mut self, index: usize) -> Option<&mut Value> {
		match self {
			Self::List(list) => list.get_mut(index),
			_ => None,
		}
	}

	/// Optimistically parse a string into the most specific [`Value`] variant.
	///
	/// Attempts trimmed conversions in order:
	/// bool → uint → int → float (<18 chars) → string fallback (untrimmed).
	pub fn parse_string(input: &str) -> Self {
		let trimmed = input.trim();
		// strings greater than this in length will start
		// to lose precision, in that case parse as a string
		const MAX_F64_PRECISION: usize = 18;
		if let Ok(val) = trimmed.parse::<bool>() {
			Value::new(val)
		} else if let Ok(val) = trimmed.parse::<u64>() {
			Value::new(val)
		} else if let Ok(val) = trimmed.parse::<i64>() {
			Value::new(val)
		} else if trimmed.len() < MAX_F64_PRECISION
			&& let Ok(val) = trimmed.parse::<f64>()
		{
			Value::new(val)
		} else {
			Value::new(input)
		}
	}


	/// Convert from any serializable type.
	#[cfg(feature = "serde")]
	pub fn from_serde<T: ::serde::Serialize>(foo: T) -> Result<Self> {
		crate::types::value::serde::ValueSerializer::write(&foo)
			.map_err(|e| bevyhow!("failed to serialize into Value: {e}"))
	}

	/// Convert into any deserializable type.
	#[cfg(feature = "serde")]
	pub fn into_serde<T: ::serde::de::DeserializeOwned>(self) -> Result<T> {
		crate::types::value::serde::ValueDeserializer::new(self)
			.read()
			.map_err(|e| bevyhow!("failed to deserialize from Value: {e}"))
	}

	/// [`into_serde`](Self::into_serde) for a `T` whose registration also
	/// reads it, through that one reader, so a binary holds no second of a
	/// large type, ie `Color`.
	#[cfg(feature = "serde")]
	pub fn into_registered<T: ::serde::de::DeserializeOwned>(
		self,
	) -> Result<T> {
		crate::types::value::serde::ValueDeserializer::new(self)
			.read_seed(core::marker::PhantomData::<T>)
			.map_err(|e| bevyhow!("failed to deserialize from Value: {e}"))
	}
}


/// Parse the trimmed text into a number `T`, erroring with the original text.
fn parse_number<T: core::str::FromStr>(text: &str) -> Result<T> {
	text.trim()
		.parse()
		.map_err(|_| bevyhow!("'{text}' is not a valid number"))
}

/// The `Null` an index past a value answers.
static NULL: Value = Value::Null;

/// `value["key"]`, a map's entry, or `Null` where it has none or is not a
/// map, as `serde_json` indexes: a chain into data of unknown shape needs no
/// check at each step. A fallible lookup is [`Value::field`].
impl core::ops::Index<&str> for Value {
	type Output = Value;
	fn index(&self, key: &str) -> &Value { self.get(key).unwrap_or(&NULL) }
}

/// `value[0]`, a list's item, or `Null` where it has none or is not a list.
impl core::ops::Index<usize> for Value {
	type Output = Value;
	fn index(&self, index: usize) -> &Value {
		self.get_index(index).unwrap_or(&NULL)
	}
}

impl core::fmt::Display for Value {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Value::Null => write!(f, "null"),
			Value::Bool(val) => write!(f, "{}", val),
			Value::Int(val) => write!(f, "{}", val),
			Value::Uint(val) => write!(f, "{}", val),
			Value::Float(val) => write!(f, "{}", val),
			Value::Str(val) => write!(f, "{}", val),
			Value::Bytes(bytes) => {
				write!(
					f,
					"[{}]",
					bytes
						.iter()
						.map(|b| b.to_string())
						.collect::<Vec<_>>()
						.join(", ")
				)
			}
			Value::List(list) => {
				write!(
					f,
					"[{}]",
					list.iter()
						.map(|v| v.to_string())
						.collect::<Vec<_>>()
						.join(", ")
				)
			}
			Value::Map(map) => map.fmt(f),
		}
	}
}

impl PartialEq for Value {
	fn eq(&self, other: &Self) -> bool {
		match (self, other) {
			(Value::Null, Value::Null) => true,
			(Value::Bool(a), Value::Bool(b)) => a == b,
			(Value::Float(a), Value::Float(b)) => a.to_bits() == b.to_bits(),
			(Value::Bytes(a), Value::Bytes(b)) => a == b,
			(Value::Str(a), Value::Str(b)) => a == b,
			(Value::List(a), Value::List(b)) => a == b,
			(Value::Map(a), Value::Map(b)) => a == b,
			_ => match (self.integer(), other.integer()) {
				(Some(a), Some(b)) => a == b,
				_ => false,
			},
		}
	}
}

impl core::hash::Hash for Value {
	fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
		// one tag for both integer forms, so `Int(3)` and `Uint(3)` hash alike
		match self.integer() {
			Some(integer) => {
				ValueKind::Int.hash(state);
				integer.hash(state);
			}
			None => {
				self.kind().hash(state);
				match self {
					Value::Bool(val) => val.hash(state),
					Value::Float(val) => val.to_bits().hash(state),
					Value::Bytes(val) => val.hash(state),
					Value::Str(val) => val.hash(state),
					Value::Map(map) => map.hash(state),
					Value::List(list) => list.hash(state),
					Value::Null | Value::Int(_) | Value::Uint(_) => {}
				}
			}
		}
	}
}

impl PartialOrd for Value {
	fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
		Some(self.cmp(other))
	}
}

impl Ord for Value {
	fn cmp(&self, other: &Self) -> core::cmp::Ordering {
		use core::cmp::Ordering;
		if let (Some(a), Some(b)) = (self.integer(), other.integer()) {
			return a.cmp(&b);
		}
		match (self, other) {
			(Value::Null, Value::Null) => Ordering::Equal,
			(Value::Bool(a), Value::Bool(b)) => a.cmp(b),
			(Value::Float(a), Value::Float(b)) => a.to_bits().cmp(&b.to_bits()),
			(Value::Str(a), Value::Str(b)) => a.cmp(b),
			(Value::Bytes(a), Value::Bytes(b)) => a.cmp(b),
			(Value::List(a), Value::List(b)) => a.cmp(b),
			(Value::Map(a), Value::Map(b)) => a.cmp(b),
			// different kinds order by kind, both integer forms ranking as one
			_ => self.order_kind().cmp(&other.order_kind()),
		}
	}
}

impl Value {
	/// Whether `self` and `other` are the same number, as javascript compares
	/// them: `Int(3)`, `Uint(3)` and `Float(3.0)` all match, `0.0` matches
	/// `-0.0` and `NaN` matches nothing. Any other kind compares by `==`.
	///
	/// Not [`PartialEq`], which means *the same data*: `Float(3.0)` and
	/// `Int(3)` write different bytes (json `3.0` and `3`, distinct DAG-CBOR
	/// major types, an `org.beet.core#float` object in a record) and only one
	/// reads back into an `i32`, so treating them as equal would hide a real
	/// change from a document sync or a converge. Numeric equality also
	/// cannot be transitive alongside bitwise floats (`0.0 == Int(0) ==
	/// -0.0`), which [`Hash`] and [`Eq`] require. Use this where a person's
	/// idea of a number is what matters: a script, a query, a filter.
	///
	/// An integer and a float compare exactly, never through a cast, so an
	/// integer past what an `f64` holds matches no float it would round to.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// Value::Int(3).numeric_eq(&Value::Float(3.0)).xpect_true();
	/// (Value::Int(3) == Value::Float(3.0)).xpect_false();
	/// ```
	pub fn numeric_eq(&self, other: &Self) -> bool {
		match (self, other) {
			(Value::Float(a), Value::Float(b)) => a == b,
			(Value::Float(float), other) | (other, Value::Float(float)) => {
				match other.integer() {
					Some(integer) => Self::float_is_integer(*float, integer),
					None => false,
				}
			}
			_ => self == other,
		}
	}

	/// Whether `float` is exactly `integer`.
	fn float_is_integer(float: f64, integer: i128) -> bool {
		// every finite integral f64 within the i64 and u64 ranges converts
		// exactly; anything beyond them is no integer a `Value` holds
		// `float as i128` truncates, so equality with its own truncation is
		// integrality, with no `fract` (std only) needed
		float.is_finite()
			&& float == (float as i128) as f64
			&& float >= i64::MIN as f64
			&& float <= u64::MAX as f64
			&& float as i128 == integer
	}

	/// The integer this value holds in either form, `None` for any other kind.
	fn integer(&self) -> Option<i128> {
		match self {
			Value::Int(int) => Some(*int as i128),
			Value::Uint(uint) => Some(*uint as i128),
			_ => None,
		}
	}

	/// The rank of this value's kind among kinds, both integer forms sharing
	/// one, so the order between kinds agrees with equality.
	fn order_kind(&self) -> u8 {
		match self {
			Value::Null => 0,
			Value::Bool(_) => 1,
			Value::Int(_) | Value::Uint(_) => 2,
			Value::Float(_) => 3,
			Value::Bytes(_) => 4,
			Value::Str(_) => 5,
			Value::List(_) => 6,
			Value::Map(_) => 7,
		}
	}
}

impl From<bool> for Value {
	fn from(value: bool) -> Self { Value::Bool(value) }
}
impl From<i8> for Value {
	fn from(value: i8) -> Self { Value::Int(value as i64) }
}
impl From<i16> for Value {
	fn from(value: i16) -> Self { Value::Int(value as i64) }
}
impl From<i32> for Value {
	fn from(value: i32) -> Self { Value::Int(value as i64) }
}
impl From<i64> for Value {
	fn from(value: i64) -> Self { Value::Int(value) }
}
impl From<isize> for Value {
	fn from(value: isize) -> Self { Value::Int(value as i64) }
}
impl From<u8> for Value {
	fn from(value: u8) -> Self { Value::Uint(value as u64) }
}
impl From<u16> for Value {
	fn from(value: u16) -> Self { Value::Uint(value as u64) }
}
impl From<u32> for Value {
	fn from(value: u32) -> Self { Value::Uint(value as u64) }
}
impl From<u64> for Value {
	fn from(value: u64) -> Self { Value::Uint(value) }
}
impl From<usize> for Value {
	fn from(value: usize) -> Self { Value::Uint(value as u64) }
}
impl From<f32> for Value {
	fn from(value: f32) -> Self { Value::Float(value as f64) }
}
impl From<f64> for Value {
	fn from(value: f64) -> Self { Value::Float(value) }
}
impl From<&str> for Value {
	fn from(value: &str) -> Self { Value::str(value) }
}
impl From<String> for Value {
	fn from(value: String) -> Self { Value::str(value) }
}
impl From<&String> for Value {
	fn from(value: &String) -> Self { Value::str(value.as_str()) }
}
impl From<SmolStr> for Value {
	fn from(value: SmolStr) -> Self { Value::Str(value) }
}
impl From<&SmolStr> for Value {
	fn from(value: &SmolStr) -> Self { Value::Str(value.clone()) }
}
impl<'a> From<Cow<'a, str>> for Value {
	fn from(value: Cow<'a, str>) -> Self { Value::str(value.as_ref()) }
}
impl From<&[u8]> for Value {
	fn from(value: &[u8]) -> Self { Value::Bytes(value.to_vec()) }
}
impl From<Vec<u8>> for Value {
	fn from(value: Vec<u8>) -> Self { Value::Bytes(value) }
}
impl From<Vec<Value>> for Value {
	fn from(value: Vec<Value>) -> Self { Value::List(value) }
}
impl<T: Into<Value>> From<Option<T>> for Value {
	fn from(value: Option<T>) -> Self {
		match value {
			Some(val) => val.into(),
			None => Self::Null,
		}
	}
}
impl From<Map> for Value {
	fn from(map: Map) -> Self { Value::Map(map) }
}
impl<V: Into<Value>> From<HashMap<String, V>> for Value {
	fn from(value: HashMap<String, V>) -> Self {
		Self::Map(
			value
				.into_iter()
				.map(|(key, val)| (SmolStr::from(key), val.into()))
				.collect(),
		)
	}
}
impl<V: Into<Value>> From<HashMap<SmolStr, V>> for Value {
	fn from(value: HashMap<SmolStr, V>) -> Self {
		Self::Map(
			value
				.into_iter()
				.map(|(key, val)| (key, val.into()))
				.collect(),
		)
	}
}

// ── value! macro ──────────────────────────────────────────────────────

/// Creates a [`Value`] from JSON-shaped tokens, as `serde_json::json!` does:
/// `null`, `[..]` and `{..}` are themselves, and any other expression is
/// converted with [`Value::from`]. A key is a string literal or any single
/// token tree convertible to a [`SmolStr`], ie a variable or `(expr)`.
///
/// ```
/// # use beet_core::prelude::*;
/// let name = "Alice";
/// let value = value!({
/// 	"name": name,
/// 	"score": 50 * 2,
/// 	"items": [1, -2, [], {}],
/// 	(format!("{name}_active")): true,
/// 	"none": null,
/// });
/// value["items"][1].clone().xpect_eq(Value::Int(-2));
/// value["Alice_active"].clone().xpect_eq(Value::Bool(true));
/// ```
#[macro_export]
macro_rules! value {
	(null) => {
		$crate::prelude::Value::Null
	};
	([]) => {
		$crate::prelude::Value::List($crate::prelude::Vec::new())
	};
	([ $($tt:tt)+ ]) => {{
		let mut list = $crate::prelude::Vec::new();
		$crate::value_internal!(@list list $($tt)+);
		$crate::prelude::Value::List(list)
	}};
	({}) => {
		$crate::prelude::Value::Map($crate::prelude::Map::default())
	};
	({ $($tt:tt)+ }) => {{
		let mut map = $crate::prelude::Map::default();
		$crate::value_internal!(@map map $($tt)+);
		$crate::prelude::Value::Map(map)
	}};
	($other:expr) => {
		$crate::prelude::Value::from($other)
	};
}

/// The list and map arms of [`value!`], each item matched whole: `null`,
/// `[..]` and `{..}` by their tokens, anything else as one expression up to
/// its comma.
#[doc(hidden)]
#[macro_export]
macro_rules! value_internal {
	(@list $list:ident) => {};
	(@list $list:ident null $(, $($rest:tt)*)?) => {
		$list.push($crate::prelude::Value::Null);
		$crate::value_internal!(@list $list $($($rest)*)?);
	};
	(@list $list:ident [ $($inner:tt)* ] $(, $($rest:tt)*)?) => {
		$list.push($crate::value!([ $($inner)* ]));
		$crate::value_internal!(@list $list $($($rest)*)?);
	};
	(@list $list:ident { $($inner:tt)* } $(, $($rest:tt)*)?) => {
		$list.push($crate::value!({ $($inner)* }));
		$crate::value_internal!(@list $list $($($rest)*)?);
	};
	(@list $list:ident $item:expr $(, $($rest:tt)*)?) => {
		$list.push($crate::prelude::Value::from($item));
		$crate::value_internal!(@list $list $($($rest)*)?);
	};
	(@map $map:ident) => {};
	(@map $map:ident $key:tt : null $(, $($rest:tt)*)?) => {
		$map.insert($key, $crate::prelude::Value::Null);
		$crate::value_internal!(@map $map $($($rest)*)?);
	};
	(@map $map:ident $key:tt : [ $($inner:tt)* ] $(, $($rest:tt)*)?) => {
		$map.insert($key, $crate::value!([ $($inner)* ]));
		$crate::value_internal!(@map $map $($($rest)*)?);
	};
	(@map $map:ident $key:tt : { $($inner:tt)* } $(, $($rest:tt)*)?) => {
		$map.insert($key, $crate::value!({ $($inner)* }));
		$crate::value_internal!(@map $map $($($rest)*)?);
	};
	(@map $map:ident $key:tt : $value:expr $(, $($rest:tt)*)?) => {
		$map.insert($key, $crate::prelude::Value::from($value));
		$crate::value_internal!(@map $map $($($rest)*)?);
	};
}

#[cfg(test)]
mod test {
	use super::*;

	fn hash(value: &Value) -> u64 {
		use core::hash::BuildHasher;
		FixedHasher.hash_one(value)
	}

	#[crate::test]
	fn set_path_assigns_through_missing_parents() {
		let mut value = value!({ "gap": 1, "stem": null });
		value
			.set_path(&FieldPath::parse("stem.height").into_inner(), 0.5)
			.unwrap();
		value
			.set_path(&FieldPath::parse("gap").into_inner(), 0)
			.unwrap();
		value
			.set_path(&FieldPath::parse("leaf.color.tone").into_inner(), 40)
			.unwrap();
		value.xpect_eq(value!({
			"gap": 0,
			"stem": { "height": 0.5 },
			"leaf": { "color": { "tone": 40 } }
		}));
	}

	#[crate::test]
	fn set_path_refuses_a_scalar_parent_and_an_index() {
		let mut value = value!({ "gap": 1, "items": [1] });
		value
			.set_path(&FieldPath::parse("gap.at").into_inner(), 0)
			.unwrap_err()
			.to_string()
			.xpect_contains("no map");
		value
			.set_path(&FieldPath::parse("items.[0]").into_inner(), 0)
			.unwrap_err()
			.to_string()
			.xpect_contains("list element");
		value.xpect_eq(value!({ "gap": 1, "items": [1] }));
	}

	/// Equality, hashing and ordering agree on every pair: both integer
	/// forms are one number, floats compare by bits, and a float is never an
	/// integer.
	#[crate::test]
	fn equality_hash_and_order_agree() {
		let equal = [
			(Value::Int(3), Value::Uint(3)),
			(Value::Int(0), Value::Uint(0)),
			(Value::Float(f64::NAN), Value::Float(f64::NAN)),
			(
				Value::Map(Map::new([("count", Value::Int(2))])),
				Value::Map(Map::new([("count", Value::Uint(2))])),
			),
			(
				Value::new_list([Value::Int(1)]),
				Value::new_list([Value::Uint(1)]),
			),
		];
		for (left, right) in equal {
			(left == right).xpect_true();
			hash(&left).xpect_eq(hash(&right));
			left.cmp(&right).xpect_eq(core::cmp::Ordering::Equal);
		}
		let unequal = [
			(Value::Int(-1), Value::Uint(u64::MAX)),
			(Value::Float(0.0), Value::Float(-0.0)),
			(Value::Float(3.0), Value::Int(3)),
			(Value::Str("3".into()), Value::Uint(3)),
		];
		for (left, right) in unequal {
			(left == right).xpect_false();
			left.cmp(&right).xpect_not_eq(core::cmp::Ordering::Equal);
		}
		// integers order as numbers across both forms
		(Value::Int(-1) < Value::Uint(0)).xpect_true();
		(Value::Uint(2) < Value::Int(3)).xpect_true();
	}

	/// Numbers compare as javascript compares them, exactly, while `==` keeps
	/// them distinct.
	#[crate::test]
	fn numeric_eq_compares_numbers() {
		let numeric = |left: Value, right: Value| left.numeric_eq(&right);
		numeric(Value::Int(3), Value::Float(3.0)).xpect_true();
		numeric(Value::Float(3.0), Value::Uint(3)).xpect_true();
		numeric(Value::Float(0.0), Value::Float(-0.0)).xpect_true();
		numeric(Value::Float(-0.0), Value::Int(0)).xpect_true();
		numeric(Value::Float(f64::NAN), Value::Float(f64::NAN)).xpect_false();
		numeric(Value::Float(3.5), Value::Int(3)).xpect_false();
		numeric(Value::Float(f64::INFINITY), Value::Uint(u64::MAX))
			.xpect_false();
		// 2^53 + 1 has no f64, so it matches neither neighbour it would round to
		numeric(Value::Int((1 << 53) + 1), Value::Float((1u64 << 53) as f64))
			.xpect_false();
		numeric(Value::Int(1 << 53), Value::Float((1u64 << 53) as f64))
			.xpect_true();
		// other kinds compare as data
		numeric(Value::str("3"), Value::Int(3)).xpect_false();
		numeric(Value::str("a"), Value::str("a")).xpect_true();
	}

	#[crate::test]
	fn parse_string_bool() {
		Value::parse_string("true").xpect_eq(Value::Bool(true));
		Value::parse_string("false").xpect_eq(Value::Bool(false));
	}

	#[crate::test]
	fn parse_string_uint() {
		Value::parse_string("42").xpect_eq(Value::Uint(42));
		Value::parse_string("0").xpect_eq(Value::Uint(0));
		Value::parse_string("007").xpect_eq(Value::Uint(7));
	}

	#[crate::test]
	fn parse_string_int() {
		Value::parse_string("-7").xpect_eq(Value::Int(-7));
		Value::parse_string("-383").xpect_eq(Value::Int(-383));
	}

	#[crate::test]
	fn parse_string_float() {
		Value::parse_string("3.14").xpect_eq(Value::Float(3.14));
		Value::parse_string("-383.484").xpect_eq(Value::Float(-383.484));
		Value::parse_string("0.0").xpect_eq(Value::Float(0.0));
	}

	#[crate::test]
	fn parse_string_fallback() {
		for test_case in [
			"",
			"hello",
			"True",
			"-",
			".",
			"12abc",
			// too long number
			"2938297884738974328908",
		] {
			Value::parse_string(test_case).xpect_eq(Value::new(test_case));
		}
	}

	#[crate::test]
	fn edit_text_coercion() {
		// Str is editable and reports the change
		let mut value = Value::str("hi");
		value.edit_text(|text| text.push('!')).unwrap().xpect_true();
		value.xpect_eq(Value::str("hi!"));

		// Null promotes to Str, even when the edit leaves it empty
		let mut value = Value::Null;
		value.edit_text(|_| {}).unwrap().xpect_true();
		value.xpect_eq(Value::str(""));

		// a no-op edit on an existing Str returns false
		let mut value = Value::str("hi");
		value.edit_text(|_| {}).unwrap().xpect_false();
		value.xpect_eq(Value::str("hi"));

		// numbers stringify, edit, and parse back, preserving the exact variant
		let mut value = Value::Int(-5);
		value.edit_text(|text| text.push('3')).unwrap().xpect_true();
		value.xpect_eq(Value::Int(-53));

		// an Int stays Int even when the text would otherwise parse as a Uint
		let mut value = Value::Int(5);
		value.edit_text(|text| text.push('0')).unwrap().xpect_true();
		value.xpect_eq(Value::Int(50));

		// a Float stays Float even when the text would otherwise parse as an int
		let mut value = Value::Float(1.5);
		value
			.edit_text(|text| text.truncate(1))
			.unwrap()
			.xpect_true();
		value.xpect_eq(Value::Float(1.0));

		// an edit that no longer parses as the original type errors, untouched
		let mut value = Value::Int(5);
		value.edit_text(|text| text.push('x')).is_err().xpect_true();
		value.xpect_eq(Value::Int(5));

		// non-editable variants error rather than silently no-op
		let mut value = Value::Bool(true);
		value.edit_text(|text| text.push('x')).is_err().xpect_true();
		value.xpect_eq(Value::Bool(true));

		let mut value = Value::list();
		value.edit_text(|text| text.push('x')).is_err().xpect_true();
		value.xpect_eq(Value::list());
	}

	#[crate::test]
	fn value_null_default() { Value::default().xpect_eq(Value::Null); }

	#[crate::test]
	fn value_is_methods() {
		Value::Null.is_null().xpect_true();
		Value::Map(Map::default()).is_map().xpect_true();
		Value::List(Vec::new()).is_list().xpect_true();
	}

	#[crate::test]
	fn value_from_primitives() {
		Value::from(true).xpect_eq(Value::Bool(true));
		Value::from("hello").xpect_eq(Value::Str("hello".into()));
		Value::from(42i64).xpect_eq(Value::Int(42));
		Value::from(42u64).xpect_eq(Value::Uint(42));
		Value::from(3.14f64).xpect_eq(Value::Float(3.14));
	}

	#[crate::test]
	fn value_map_operations() {
		let mut val = Value::map();
		val.insert("key", "value").unwrap();
		val.get("key").unwrap().as_str().unwrap().xpect_eq("value");
	}

	#[crate::test]
	fn value_list_operations() {
		let mut val = Value::list();
		val.push(1i64).unwrap();
		val.push(2i64).unwrap();
		val.get_index(0).unwrap().as_i64().unwrap().xpect_eq(1);
		val.get_index(1).unwrap().as_i64().unwrap().xpect_eq(2);
	}

	#[crate::test]
	fn display_map() {
		let mut val = Value::map();
		val.insert("a", 1i64).unwrap();
		val.insert("b", 2i64).unwrap();
		val.to_string().xpect_eq("{a: 1, b: 2}");
	}

	#[crate::test]
	fn display_list() {
		let mut val = Value::list();
		val.push(1i64).unwrap();
		val.push(2i64).unwrap();
		val.push(3i64).unwrap();
		val.to_string().xpect_eq("[1, 2, 3]");
	}

	#[crate::test]
	fn value_macro_null() { value!(null).xpect_eq(Value::Null); }

	#[crate::test]
	fn value_macro_bool() {
		value!(true).xpect_eq(Value::Bool(true));
		value!(false).xpect_eq(Value::Bool(false));
	}

	#[crate::test]
	fn value_macro_string() {
		value!("hello").xpect_eq(Value::Str("hello".into()));
	}

	#[crate::test]
	fn value_macro_number() { value!(42).xpect_eq(Value::Int(42)); }

	#[crate::test]
	fn value_macro_array() {
		let value = value!([1, 2, 3]);
		let list = value.as_list().unwrap();
		list.len().xpect_eq(3);
	}

	#[crate::test]
	fn value_macro_object() {
		let value = value!({
			"name": "Alice",
			"score": 100
		});
		let map = value.as_map().unwrap();
		map.get("name").unwrap().as_str().unwrap().xpect_eq("Alice");
		map.get("score").unwrap().as_i64().unwrap().xpect_eq(100);
	}

	#[crate::test]
	fn value_macro_nested() {
		let value = value!({
			"user": {
				"name": "Bob"
			},
			"items": [1, 2, 3]
		});
		let map = value.as_map().unwrap();
		let user = map.get("user").unwrap().as_map().unwrap();
		user.get("name").unwrap().as_str().unwrap().xpect_eq("Bob");
	}

	#[cfg(feature = "std")]
	#[crate::test]
	fn value_hash_consistency() {
		use std::hash::DefaultHasher;
		use std::hash::Hash;
		use std::hash::Hasher;

		let val1 = value!({"a": 1, "b": 2});
		let val2 = value!({"a": 1, "b": 2});

		let mut hasher1 = DefaultHasher::new();
		let mut hasher2 = DefaultHasher::new();

		val1.hash(&mut hasher1);
		val2.hash(&mut hasher2);

		hasher1.finish().xpect_eq(hasher2.finish());
	}

	#[derive(Debug, Reflect, Default, PartialEq)]
	#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
	#[reflect(Default)]
	struct AllNumericTypes {
		signed_8: i8,
		signed_16: i16,
		signed_32: i32,
		signed_64: i64,
		unsigned_8: u8,
		unsigned_16: u16,
		unsigned_32: u32,
		unsigned_64: u64,
		float_32: f32,
		float_64: f64,
	}

	#[crate::test]
	fn from_option_impls() {
		Value::from(Some(42i64)).xpect_eq(Value::Int(42));
		Value::from(None::<i64>).xpect_eq(Value::Null);
	}

	#[crate::test]
	fn from_hashmap_impl() {
		let mut input: HashMap<String, i64> = HashMap::default();
		input.insert("key".to_string(), 42i64);
		let value = Value::from(input);
		value.is_map().xpect_true();
		value.get("key").unwrap().as_i64().unwrap().xpect_eq(42);
	}

	#[cfg(feature = "serde")]
	mod serde_tests {
		use super::*;
		use bevy::math::Vec3;
		use bevy::transform::components::Transform;

		/// Tests serde roundtrip path: serde→serde.
		fn roundtrip_for<T>(val: T)
		where
			T: Clone
				+ core::fmt::Debug
				+ PartialEq
				+ ::serde::Serialize
				+ ::serde::de::DeserializeOwned,
		{
			let v = Value::from_serde(&val).unwrap();
			v.into_serde::<T>().unwrap().xpect_eq(val);
		}

		#[crate::test]
		fn roundtrip_all_numeric_types() {
			let original = AllNumericTypes {
				signed_8: -8,
				signed_16: -16,
				signed_32: -32,
				signed_64: -64,
				unsigned_8: 8,
				unsigned_16: 16,
				unsigned_32: 32,
				unsigned_64: 64,
				float_32: 3.14,
				float_64: 2.718,
			};

			let value = Value::from_serde(&original).unwrap();
			let result: AllNumericTypes = value.into_serde().unwrap();

			result.signed_8.xpect_eq(original.signed_8);
			result.signed_16.xpect_eq(original.signed_16);
			result.signed_32.xpect_eq(original.signed_32);
			result.signed_64.xpect_eq(original.signed_64);
			result.unsigned_8.xpect_eq(original.unsigned_8);
			result.unsigned_16.xpect_eq(original.unsigned_16);
			result.unsigned_32.xpect_eq(original.unsigned_32);
			result.unsigned_64.xpect_eq(original.unsigned_64);
			((result.float_32 - original.float_32).abs() < 0.001).xpect_true();
			((result.float_64 - original.float_64).abs() < 0.001).xpect_true();
		}

		#[crate::test]
		fn roundtrip_string() { roundtrip_for("hello world".to_string()); }

		#[crate::test]
		fn roundtrip_u32() { roundtrip_for(389_u32); }

		#[crate::test]
		fn roundtrip_vec3() { roundtrip_for(Vec3::new(0., 1., 2.)); }

		#[crate::test]
		fn roundtrip_transform() {
			roundtrip_for(Transform::from_translation(Vec3::new(1., 2., 3.)));
		}

		#[cfg(feature = "bevy_color")]
		#[crate::test]
		fn roundtrip_color() {
			use bevy::color::Color;
			use bevy::color::palettes;
			roundtrip_for(palettes::basic::GREEN.xinto::<Color>());
		}

		// Custom enum to test all variant types
		#[derive(
			Debug,
			Clone,
			Default,
			PartialEq,
			bevy::reflect::Reflect,
			::serde::Serialize,
			::serde::Deserialize,
		)]
		#[reflect(Default)]
		enum TestEnum {
			#[default]
			Unit,
			Newtype(u32),
			Tuple(u32, u32),
			Struct {
				x: u32,
				y: u32,
			},
		}

		#[crate::test]
		fn roundtrip_enum_unit() { roundtrip_for(TestEnum::Unit); }

		#[crate::test]
		fn roundtrip_enum_newtype() { roundtrip_for(TestEnum::Newtype(42)); }

		#[crate::test]
		fn roundtrip_enum_tuple() { roundtrip_for(TestEnum::Tuple(1, 2)); }

		#[crate::test]
		fn roundtrip_enum_struct() {
			roundtrip_for(TestEnum::Struct { x: 3, y: 4 });
		}
	}
}
