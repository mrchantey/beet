//! Newtype wrapper around an insertion-ordered [`IndexMap`] of [`Value`]s,
//! providing ergonomic key access and a deterministic [`Hash`] implementation.
use crate::prelude::*;
use core::hash::BuildHasher;
use core::sync::atomic::AtomicUsize;
use core::sync::atomic::Ordering;
use foldhash::SharedSeed;
use foldhash::fast::FoldHasher;
use foldhash::fast::SeedableRandomState;
use indexmap::IndexMap;

/// A map of string keys to [`Value`]s.
///
/// Provides ergonomic access with `&str` keys and fallible getters for
/// use in fallible functions via `?`.
///
/// Entries keep their **insertion order**, so a map read from a file iterates
/// as the file did, and its serde form writes them in that order. A scene's
/// `entities` map relies on that: its order is child order ([`SceneBody`]),
/// a fact a hashed map or a sorted write would silently drop, so a body held
/// as a value inside another keeps its order through every format but one
/// whose data model sorts keys (DAG-CBOR). Equality and [`Hash`] ignore
/// order, so two maps holding the same entries stay equal however they were
/// built; a map whose bytes must be canonical is sorted first
/// ([`Value::sort_maps`]).
///
/// Its table is **seeded at random** ([`MapState`]) rather than with the
/// fixed seed of beet's `HashMap`: a map's keys often come from untrusted
/// text, and keys worked out against a known seed would all collide, making
/// one json object quadratic to read. Since iteration follows insertion, the
/// seed changes nothing a caller can observe.
#[derive(Debug, Default, Clone, PartialEq, Eq, Deref, DerefMut, Reflect)]
#[reflect(opaque)]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", derive(::serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(transparent))]
pub struct Map(pub IndexMap<SmolStr, Value, MapState>);

/// The hasher of every [`Map`]'s table: foldhash, its secret seed drawn once
/// per process from [`SecureRandom`] (the operating system, or a browser's
/// `crypto.getRandomValues`), so no key can be chosen ahead to collide.
///
/// Without the `rand` feature, or where the platform offers no entropy, the
/// seed is foldhash's own, mixed from addresses and the clock, which on wasm
/// has no clock to mix.
#[derive(Debug, Clone)]
pub struct MapState(SeedableRandomState);

impl MapState {
	/// The secret every table shares, drawn on first use.
	fn shared_seed() -> &'static SharedSeed {
		#[cfg(feature = "rand")]
		{
			use bevy::platform::sync::LazyLock;
			static SECURE: LazyLock<Option<SharedSeed>> = LazyLock::new(|| {
				SecureRandom::new()
					.ok()
					.map(|mut random| u64::from_le_bytes(random.bytes()))
					.map(SharedSeed::from_u64)
			});
			if let Some(seed) = SECURE.as_ref() {
				return seed;
			}
		}
		SharedSeed::global_random()
	}
}

impl Default for MapState {
	fn default() -> Self {
		// a seed per table as well, so no two tables probe alike
		static TABLES: AtomicUsize = AtomicUsize::new(0);
		Self(SeedableRandomState::with_seed(
			TABLES.fetch_add(1, Ordering::Relaxed) as u64,
			Self::shared_seed(),
		))
	}
}

impl BuildHasher for MapState {
	type Hasher = FoldHasher<'static>;
	fn build_hasher(&self) -> FoldHasher<'static> { self.0.build_hasher() }
}

/// Serializes entries in insertion order, as [`Value::to_json_string`]
/// writes them.
#[cfg(feature = "serde")]
impl ::serde::Serialize for Map {
	fn serialize<S: ::serde::Serializer>(
		&self,
		serializer: S,
	) -> core::result::Result<S::Ok, S::Error> {
		use ::serde::ser::SerializeMap;
		let mut map = serializer.serialize_map(Some(self.0.len()))?;
		for (key, value) in self.0.iter() {
			map.serialize_entry(key, value)?;
		}
		map.end()
	}
}

impl core::hash::Hash for Map {
	fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
		// sort entries for deterministic hashing regardless of insertion order
		let mut entries: Vec<_> = self.0.iter().collect();
		entries.sort_by_key(|(key, _)| key.as_str());
		for (key, value) in entries {
			key.hash(state);
			value.hash(state);
		}
	}
}

impl Ord for Map {
	fn cmp(&self, other: &Self) -> core::cmp::Ordering {
		let mut self_entries: Vec<_> = self.0.iter().collect();
		self_entries.sort_by_key(|(key, _)| key.as_str());

		let mut other_entries: Vec<_> = other.0.iter().collect();
		other_entries.sort_by_key(|(key, _)| key.as_str());

		self_entries.cmp(&other_entries)
	}
}

impl PartialOrd for Map {
	fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
		Some(self.cmp(other))
	}
}

impl Map {
	/// The heap this map takes, its entries' own included, near enough to
	/// bound a cache by.
	pub fn heap_bytes(&self) -> usize {
		// each entry beside its hash, and a slot of the table naming it
		let entry =
			size_of::<(u64, SmolStr, Value)>() + size_of::<(usize, u8)>();
		self.0.capacity() * entry
			+ self
				.0
				.iter()
				.map(|(key, value)| {
					memory_ext::text_bytes(key) + value.heap_bytes()
				})
				.sum::<usize>()
	}

	/// A map of `entries`, in order: `Map::new([("name", "ada")])`; values of
	/// mixed types go in as [`Value`].
	pub fn new<K: Into<SmolStr>, V: Into<Value>>(
		entries: impl IntoIterator<Item = (K, V)>,
	) -> Self {
		entries
			.into_iter()
			.map(|(key, value)| (key.into(), value.into()))
			.collect()
	}

	/// `local` and `other`, two versions of one map, merged three ways
	/// against `base`, the version both came from, `None` where they came
	/// from none: each key from the side that changed it, and where both
	/// changed one, `local` where `prefer_local`, else `other`. A value is
	/// taken whole, a nested map or a list among them.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let base = Map::new([("hue", 1), ("contrast", 1)]);
	/// let local = Map::new([("hue", 2), ("contrast", 1)]);
	/// let other = Map::new([("hue", 1), ("contrast", 2)]);
	/// Map::merge_three_way(Some(&base), &local, &other, true)
	/// 	.xpect_eq(Map::new([("hue", 2), ("contrast", 2)]));
	/// ```
	pub fn merge_three_way(
		base: Option<&Self>,
		local: &Self,
		other: &Self,
		prefer_local: bool,
	) -> Self {
		let mut merged = Self::default();
		for key in local.0.keys().chain(other.0.keys()) {
			let (local_value, other_value, base_value) = (
				local.0.get(key),
				other.0.get(key),
				base.and_then(|base| base.0.get(key)),
			);
			let value = match () {
				_ if local_value == other_value => local_value,
				_ if local_value == base_value => other_value,
				_ if other_value == base_value => local_value,
				_ if prefer_local => local_value,
				_ => other_value,
			};
			if let Some(value) = value {
				merged.0.insert(key.clone(), value.clone());
			}
		}
		merged
	}

	/// Gets a value by key.
	///
	/// ## Errors
	/// Returns an error if the key is not found.
	pub fn get(&self, key: &str) -> Result<&Value> {
		self.0
			.get(key)
			.ok_or_else(|| bevyhow!("key {:?} not found in Map", key))
	}

	/// Returns `true` if the map contains the given key.
	pub fn contains(&self, key: &str) -> bool { self.0.contains_key(key) }

	/// The number of entries.
	pub fn len(&self) -> usize { self.0.len() }

	/// Whether the map has no entries.
	pub fn is_empty(&self) -> bool { self.0.is_empty() }

	/// Inserts a key-value pair, overwriting any existing value. A new key lands
	/// last, an existing one keeps its position.
	///
	/// Returns the previous value if the key existed.
	pub fn insert(
		&mut self,
		key: impl Into<SmolStr>,
		value: impl Into<Value>,
	) -> Option<Value> {
		self.0.insert(key.into(), value.into())
	}

	/// Removes a key, keeping the order of the remaining entries.
	///
	/// Returns the removed value if the key existed.
	pub fn remove(&mut self, key: &str) -> Option<Value> {
		self.0.shift_remove(key)
	}

	/// Inserts a key-value pair.
	///
	/// ## Errors
	/// Returns an error if the key already exists.
	pub fn try_insert(
		&mut self,
		key: impl Into<SmolStr>,
		value: impl Into<Value>,
	) -> Result<()> {
		let key = key.into();
		if self.0.contains_key(&key) {
			bevybail!("key {:?} already exists in Map", key)
		}
		self.0.insert(key, value.into());
		Ok(())
	}
}

impl core::fmt::Display for Map {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let mut entries: Vec<_> = self.0.iter().collect();
		entries.sort_by_key(|(key, _)| key.as_str());
		write!(
			f,
			"{{{}}}",
			entries
				.iter()
				.map(|(key, val)| format!("{}: {}", key, val))
				.collect::<Vec<_>>()
				.join(", ")
		)
	}
}

impl From<HashMap<SmolStr, Value>> for Map {
	fn from(map: HashMap<SmolStr, Value>) -> Self { map.into_iter().collect() }
}

impl From<Map> for HashMap<SmolStr, Value> {
	fn from(map: Map) -> Self { map.0.into_iter().collect() }
}

impl IntoIterator for Map {
	type Item = (SmolStr, Value);
	type IntoIter = indexmap::map::IntoIter<SmolStr, Value>;
	fn into_iter(self) -> Self::IntoIter { self.0.into_iter() }
}

impl<'a> IntoIterator for &'a Map {
	type Item = (&'a SmolStr, &'a Value);
	type IntoIter = indexmap::map::Iter<'a, SmolStr, Value>;
	fn into_iter(self) -> Self::IntoIter { self.0.iter() }
}

impl<'a> IntoIterator for &'a mut Map {
	type Item = (&'a SmolStr, &'a mut Value);
	type IntoIter = indexmap::map::IterMut<'a, SmolStr, Value>;
	fn into_iter(self) -> Self::IntoIter { self.0.iter_mut() }
}

impl FromIterator<(SmolStr, Value)> for Map {
	fn from_iter<I: IntoIterator<Item = (SmolStr, Value)>>(iter: I) -> Self {
		Self(iter.into_iter().collect())
	}
}
