//! Automerge documents as beet [`Value`]s: [`MediaType::Automerge`]'s reader
//! and writer, and the two operations a sync performs on one, a value applied
//! as a change on the heads it was last synced at ([`apply`]) and two copies
//! merged ([`merge`]).
//!
//! An Automerge document is a structured format like json: its root object is a [`Value::Map`], read with a
//! map's keys in order, a string a scalar and never merged by character, and
//! a list replaced whole when it changes, so what two devices merge is the
//! fields each set. A new document is written deterministically, its one
//! change by an actor derived from its content at time zero, so the same
//! value always writes the same bytes and a record over it the same cid; a
//! change applied on top is a fresh actor's, as a device's edit is.
//!
//! ```
//! # use beet_core::prelude::*;
//! let doc = automerge_ext::create(&value!({ "hue": 10, "contrast": 1 })).unwrap();
//! let heads = automerge_ext::heads(&doc).unwrap();
//! // two devices change different fields of the copy they synced
//! let left = automerge_ext::apply(&doc, &heads, &value!({ "hue": 20, "contrast": 1 })).unwrap();
//! let right = automerge_ext::apply(&doc, &heads, &value!({ "hue": 10, "contrast": 2 })).unwrap();
//! let merged = automerge_ext::merge(&left.bytes, &right.bytes).unwrap();
//! automerge_ext::read(&merged, None)
//! 	.unwrap()
//! 	.xpect_eq(value!({ "contrast": 2, "hue": 20 }));
//! ```
use crate::prelude::*;
use automerge::AutoCommit;
use automerge::ObjId;
use automerge::ObjType;
use automerge::ROOT;
use automerge::ReadDoc;
use automerge::ScalarValue;
use automerge::transaction::CommitOptions;
use automerge::transaction::Transactable;

/// A document after a change: its bytes and its heads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomergeUpdate {
	/// The saved document.
	pub bytes: Vec<u8>,
	/// Its heads once the change landed, what a sync records.
	pub heads: Vec<ChangeHash>,
}

/// The value of the document `bytes` hold, at `heads` or at its own.
///
/// ## Errors
/// Errors on bytes that are no Automerge document, or heads it lacks.
pub fn read(bytes: &[u8], heads: Option<&[ChangeHash]>) -> Result<Value> {
	let mut doc = load(bytes)?;
	let heads = heads.map(to_automerge_heads).transpose()?;
	doc.document()
		.hydrate(heads.as_deref())
		.xmap(from_hydrate)
		.xok()
}

/// A new document holding `value`, whose root must be a map, written
/// deterministically: the same value always writes the same bytes.
///
/// ## Errors
/// Errors when `value` is not a map.
pub fn create(value: &Value) -> Result<Vec<u8>> {
	let Value::Map(map) = value else {
		bevybail!(
			"an Automerge document's root is a map, not {}",
			value.kind()
		);
	};
	let actor = automerge::ActorId::from(
		digest_ext::stable_u64(value.to_string().as_bytes())
			.to_be_bytes()
			.to_vec(),
	);
	let mut doc = AutoCommit::new().with_actor(actor);
	write_map(&mut doc, &ROOT, &Map::default(), map)?;
	doc.commit_with(CommitOptions::default().with_time(0));
	doc.save().xok()
}

/// The heads of the document `bytes` hold.
///
/// ## Errors
/// Errors on bytes that are no Automerge document.
pub fn heads(bytes: &[u8]) -> Result<Vec<ChangeHash>> {
	load(bytes)?
		.get_heads()
		.iter()
		.map(from_automerge_hash)
		.collect()
}

/// `value` applied to the document `bytes` hold as one change on top of
/// `heads`, the version the writer last synced, then merged with everything
/// the document gained since, so an edit made meanwhile elsewhere merges
/// rather than being reverted by a stale copy. Empty `heads` apply on the
/// document's own. Only what differs from the value at `heads` is written,
/// so an unchanged value writes no change.
///
/// ## Errors
/// Errors on bytes that are no Automerge document, heads it lacks, or a
/// value whose root is not a map.
pub fn apply(
	bytes: &[u8],
	heads: &[ChangeHash],
	value: &Value,
) -> Result<AutomergeUpdate> {
	let Value::Map(map) = value else {
		bevybail!(
			"an Automerge document's root is a map, not {}",
			value.kind()
		);
	};
	let mut doc = load(bytes)?;
	let mut fork = match heads.is_empty() {
		true => doc.fork(),
		false => doc.fork_at(&to_automerge_heads(heads)?)?,
	}
	.with_actor(automerge::ActorId::random());
	let before = match fork.document().hydrate(None).xmap(from_hydrate) {
		Value::Map(before) => before,
		_ => Map::default(),
	};
	write_map(&mut fork, &ROOT, &before, map)?;
	fork.commit_with(CommitOptions::default().with_time(0));
	doc.merge(&mut fork)?;
	AutomergeUpdate {
		heads: doc
			.get_heads()
			.iter()
			.map(from_automerge_hash)
			.collect::<Result<_>>()?,
		bytes: doc.save(),
	}
	.xok()
}

/// The two documents merged, every change of each in one.
///
/// ## Errors
/// Errors on bytes that are no Automerge document.
pub fn merge(left: &[u8], right: &[u8]) -> Result<Vec<u8>> {
	let mut left = load(left)?;
	left.merge(&mut load(right)?)?;
	left.save().xok()
}

/// Whether `bytes` hold an Automerge document.
pub fn is_document(bytes: &[u8]) -> bool { load(bytes).is_ok() }

/// The document `bytes` hold.
fn load(bytes: &[u8]) -> Result<AutoCommit> {
	AutoCommit::load(bytes)
		.map_err(|err| bevyhow!("not an Automerge document: {err}"))
}

/// Write `map` over the object `obj`, which holds `before`: each key whose
/// value differs is put, a nested map written field by field, and each key
/// `before` holds and `map` lacks deleted.
fn write_map(
	doc: &mut AutoCommit,
	obj: &ObjId,
	before: &Map,
	map: &Map,
) -> Result {
	for (key, prior) in before.iter() {
		if !map.contains(key) {
			let _ = prior;
			doc.delete(obj, key.as_str())?;
		}
	}
	for (key, value) in map.iter() {
		let prior = before.get(key).ok();
		if prior == Some(value) {
			continue;
		}
		match (value, prior) {
			(Value::Map(map), Some(Value::Map(prior))) => {
				let Some((_, child)) = doc.get(obj, key.as_str())? else {
					bevybail!("the map at `{key}` vanished as it was written");
				};
				write_map(doc, &child, prior, map)?;
			}
			(Value::Map(map), _) => {
				let child = doc.put_object(obj, key.as_str(), ObjType::Map)?;
				write_map(doc, &child, &Map::default(), map)?;
			}
			(Value::List(items), _) => {
				let child = doc.put_object(obj, key.as_str(), ObjType::List)?;
				write_list(doc, &child, items)?;
			}
			(value, _) => doc.put(obj, key.as_str(), to_scalar(value)?)?,
		}
	}
	OK
}

/// Write `items` into the empty list `obj`.
fn write_list(doc: &mut AutoCommit, obj: &ObjId, items: &[Value]) -> Result {
	for (index, item) in items.iter().enumerate() {
		match item {
			Value::Map(map) => {
				let child = doc.insert_object(obj, index, ObjType::Map)?;
				write_map(doc, &child, &Map::default(), map)?;
			}
			Value::List(items) => {
				let child = doc.insert_object(obj, index, ObjType::List)?;
				write_list(doc, &child, items)?;
			}
			value => doc.insert(obj, index, to_scalar(value)?)?,
		}
	}
	OK
}

/// A scalar [`Value`] as Automerge's.
fn to_scalar(value: &Value) -> Result<ScalarValue> {
	match value {
		Value::Null => ScalarValue::Null,
		Value::Bool(val) => ScalarValue::Boolean(*val),
		Value::Int(val) => ScalarValue::Int(*val),
		Value::Uint(val) => ScalarValue::Uint(*val),
		Value::Float(val) => ScalarValue::F64(*val),
		Value::Bytes(val) => ScalarValue::Bytes(val.clone()),
		Value::Str(val) => ScalarValue::Str(val.as_str().into()),
		Value::Map(_) | Value::List(_) => {
			bevybail!("a map or a list is an object, not a scalar")
		}
	}
	.xok()
}

/// A hydrated Automerge value as a beet [`Value`], a map's keys in order.
fn from_hydrate(value: automerge::hydrate::Value) -> Value {
	use automerge::hydrate::Value as Hydrated;
	match value {
		Hydrated::Scalar(scalar) => match scalar {
			ScalarValue::Null => Value::Null,
			ScalarValue::Boolean(val) => Value::Bool(val),
			ScalarValue::Int(val) | ScalarValue::Timestamp(val) => {
				Value::Int(val)
			}
			ScalarValue::Uint(val) => Value::Uint(val),
			ScalarValue::F64(val) => Value::Float(val),
			ScalarValue::Counter(counter) => Value::Int(i64::from(&counter)),
			ScalarValue::Bytes(val) => Value::Bytes(val),
			ScalarValue::Str(val) => Value::Str(val.as_str().into()),
			ScalarValue::Unknown { bytes, .. } => Value::Bytes(bytes),
		},
		Hydrated::Text(text) => Value::Str(String::from(&text).into()),
		Hydrated::List(list) => list
			.iter()
			.map(|item| from_hydrate(item.value.clone()))
			.collect::<Vec<_>>()
			.xmap(Value::List),
		Hydrated::Map(map) => {
			let mut entries = map
				.iter()
				.map(|(key, item)| {
					(
						SmolStr::from(key.as_str()),
						from_hydrate(item.value.clone()),
					)
				})
				.collect::<Vec<_>>();
			entries.sort_by(|(left, _), (right, _)| left.cmp(right));
			Value::Map(entries.into_iter().collect())
		}
	}
}

/// Beet's hex hashes as Automerge's.
fn to_automerge_heads(
	heads: &[ChangeHash],
) -> Result<Vec<automerge::ChangeHash>> {
	heads
		.iter()
		.map(|hash| {
			hash.as_str()
				.parse::<automerge::ChangeHash>()
				.map_err(|err| {
					bevyhow!("`{}` is no change hash: {err}", hash.as_str())
				})
		})
		.collect()
}

/// An Automerge hash as beet's hex.
fn from_automerge_hash(hash: &automerge::ChangeHash) -> Result<ChangeHash> {
	ChangeHash::parse(&hash.to_string())
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// The same value always writes the same document.
	#[crate::test]
	fn creates_deterministically() {
		let value = value!({ "a": 1, "b": [1, 2], "c": { "d": "e" } });
		let doc = automerge_ext::create(&value).unwrap();
		automerge_ext::create(&value).unwrap().xpect_eq(doc.clone());
		automerge_ext::read(&doc, None).unwrap().xpect_eq(value);
	}

	/// Applying an unchanged value writes no change, and a stale writer's
	/// edit merges with what landed since rather than reverting it.
	#[crate::test]
	fn applies_on_the_synced_heads() {
		let doc =
			automerge_ext::create(&value!({ "hue": 10, "name": "a" })).unwrap();
		let heads = automerge_ext::heads(&doc).unwrap();
		automerge_ext::apply(&doc, &heads, &value!({ "hue": 10, "name": "a" }))
			.unwrap()
			.heads
			.xpect_eq(heads.clone());
		// another device renamed it meanwhile
		let renamed = automerge_ext::apply(
			&doc,
			&heads,
			&value!({ "hue": 10, "name": "b" }),
		)
		.unwrap();
		// this writer, synced at the old heads, changes the hue
		let both = automerge_ext::apply(
			&renamed.bytes,
			&heads,
			&value!({ "hue": 20, "name": "a" }),
		)
		.unwrap();
		automerge_ext::read(&both.bytes, None)
			.unwrap()
			.xpect_eq(value!({ "hue": 20, "name": "b" }));
		// and the value at the old heads is still readable
		automerge_ext::read(&both.bytes, Some(&heads))
			.unwrap()
			.xpect_eq(value!({ "hue": 10, "name": "a" }));
	}

	/// A removed key is deleted, and a non-map root refused.
	#[crate::test]
	fn removes_keys_and_refuses_a_scalar_root() {
		let doc = automerge_ext::create(&value!({ "a": 1, "b": 2 })).unwrap();
		let heads = automerge_ext::heads(&doc).unwrap();
		let update =
			automerge_ext::apply(&doc, &heads, &value!({ "a": 1 })).unwrap();
		automerge_ext::read(&update.bytes, None)
			.unwrap()
			.xpect_eq(value!({ "a": 1 }));
		automerge_ext::create(&Value::Int(1)).unwrap_err();
		automerge_ext::is_document(b"{}").xpect_false();
	}
}
