use crate::prelude::*;
use bevy::reflect::Typed;
use core::marker::PhantomData;
use core::sync::atomic::AtomicUsize;
use core::sync::atomic::Ordering;

/// A reference to a specific field in a record.
///
/// Used by content and actions to interact with record fields. By default,
/// fields are initialized with `null` if missing, unless configured otherwise
/// via [`on_missing`](FieldRef::on_missing).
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
	Component,
	MapEntities,
	Get,
	SetWith,
)]
// `Default` so a partial reflect literal (`{FieldRef{field_path:..}}`) completes
// over the default rather than failing `from_reflect`, which bevy raises as a
// panic inside the build task, not a `TemplateError`.
#[reflect(Component, Default, MapEntities)]
#[cfg_attr(feature = "serde", reflect(NeedsRuntime))]
#[component(immutable, on_add=on_add)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FieldRef {
	/// Which record it binds.
	#[entities]
	pub record: RecordPath,
	/// The path to the field within the record.
	pub field_path: FieldPath,
	/// Behavior when the field is missing from the record.
	pub on_missing: OnMissing,
}

fn on_add(mut world: DeferredWorld, cx: HookContext) {
	// an attribute holds a null until something fills it
	if world
		.entity(cx.entity)
		.get::<Value>()
		.is_none_or(Value::is_null)
	{
		let this = world.entity(cx.entity).get::<FieldRef>().unwrap();
		// only a literal default seeds synchronously; a computed policy is
		// resolved by the commit path, which has an executor.
		let value = match this.on_missing.clone() {
			OnMissing::Default(value) => value,
			_ => Value::default(),
		};
		world.commands().entity(cx.entity).insert(value);
	}
}

/// A binding to a record needs a runtime to follow it, a thin one enough where
/// it shows as text or an attribute. One to the props reads a value fixed per
/// instance and needs none, and the mirror of an instance's props leaves the
/// need to its source ([`SourceFieldRef`]).
#[cfg(feature = "serde")]
impl NeedsRuntime for FieldRef {
	fn need(&self) -> RuntimeNeed {
		match self.record {
			RecordPath::Props | RecordPath::PropsOf(_) => RuntimeNeed::NEVER,
			_ => RuntimeNeed::thin(BootPolicy::Immediate),
		}
	}
}

impl core::fmt::Display for FieldRef {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}#{}", self.record, self.field_path)
	}
}

impl FieldRef {
	/// Create a new field reference with the given field path.
	///
	/// Uses the default [`RecordPath::Ancestor`] for record resolution.
	/// Use [`with_record`](Self::with_record) to specify a different record.
	///
	/// By default, missing fields are initialized with [`Value::Null`].
	pub fn new<M>(field_path: impl IntoFieldPath<M>) -> Self {
		Self {
			record: RecordPath::default(),
			field_path: field_path.into_field_path(),
			on_missing: OnMissing::default(),
		}
	}

	/// Set this field reference to error if the field is missing instead of initializing it.
	pub fn error_on_missing(mut self) -> Self {
		self.on_missing = OnMissing::Error;
		self
	}

	/// Set the field to initialize with a specific value if missing.
	pub fn with_init(mut self, value: impl Into<Value>) -> Self {
		self.on_missing = OnMissing::Default(value.into());
		self
	}
}

/// A typed, keyed handle to a record field, Beet's atom.
///
/// A thin newtype over [`FieldRef`] that derefs to the inner ref, so all the
/// [`FieldRef`] builders and [`Get`] accessors work through deref. The typed
/// layer adds one behavior: the field is seeded with `T::default()` on first
/// touch (via [`OnMissing::Default`]) and reads/writes go through `T` with
/// [`FieldQuery`].
///
/// ## Placement is explicit
///
/// Widgets never auto-scope a [`Record`]. The author decides where state lives:
/// - explicit keys ([`TypedFieldRef::new`]) are shared, named atoms, one value
///   per record, ie a Recoil-style atom that other code can target by key.
/// - per-instance state uses [`TypedFieldRef::inline`] (a process-unique key)
///   **or** a dedicated ancestor [`Record`] per instance.
///
/// Two refs with the *same* explicit key in the *same* record collide; that is
/// an author error to resolve with a distinct key,
/// [`inline`](TypedFieldRef::inline), or a separate record.
#[derive(Deref, DerefMut)]
pub struct TypedFieldRef<T> {
	#[deref]
	field: FieldRef,
	/// The field's resolved schema, ie `ValueSchema::of::<T>()`, computed once at
	/// construction and co-located on the spawned field entity by [`field`](Self::field).
	schema: ValueSchema,
	_marker: PhantomData<fn() -> T>,
}

// Hand-written so `T` is never constrained: the `PhantomData<fn() -> T>` means
// the stored data is always `Clone` + `Debug` regardless of `T`.
impl<T> Clone for TypedFieldRef<T> {
	fn clone(&self) -> Self {
		Self {
			field: self.field.clone(),
			schema: self.schema.clone(),
			_marker: PhantomData,
		}
	}
}

impl<T> core::fmt::Debug for TypedFieldRef<T> {
	fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
		f.debug_struct("TypedFieldRef")
			.field("field", &self.field)
			.field("schema", &self.schema)
			.finish()
	}
}

impl<T> TypedFieldRef<T>
where
	T: Default + Serialize + Typed,
{
	/// Declare a typed field ref with an explicit, shared key, ie a named atom.
	///
	/// The field is seeded with `T::default()` on first touch. The key is the
	/// contract other code targets by name; collisions on the same key in the
	/// same record are an author error.
	pub fn new<M>(key: impl IntoFieldPath<M>) -> Self {
		Self {
			field: FieldRef::new(key).with_init(
				Value::from_serde(&T::default()).unwrap_or_default(),
			),
			schema: ValueSchema::of::<T>(),
			_marker: PhantomData,
		}
	}

	/// Declare a typed field ref with a process-unique `"inline_{N}"` key.
	///
	/// Use this for state you want tracked inside this specific context but that
	/// nothing else will ever read by name. The key is an implementation detail;
	/// no other code cares what its address is. Contrast [`new`](Self::new), a
	/// shared named atom that other code can target by key.
	pub fn inline() -> Self {
		/// Process-global counter backing [`TypedFieldRef::inline`] keys.
		static INLINE_KEY_COUNTER: AtomicUsize = AtomicUsize::new(0);
		let index = INLINE_KEY_COUNTER.fetch_add(1, Ordering::Relaxed);
		Self::new(format!("inline_{index}"))
	}
}

impl<T> TypedFieldRef<T> {
	/// The [`FieldRef`] paired with its co-located [`ValueSchema`], for places
	/// that need an owned bundle rather than a deref borrow, ie
	/// `ReactiveChildren::default().over(items.field())` or a `children![items.field()]`
	/// markup slot. The schema lets a typed write type-check locally.
	pub fn field(&self) -> (FieldRef, ValueSchema) {
		(self.field.clone(), self.schema.clone())
	}

	/// Map the inner [`FieldRef`], preserving the typed wrapper.
	///
	/// The [`FieldRef`] builders consume `self` by value, so they can't chain
	/// through `Deref`; the named builders below route through this. The `Get`
	/// accessors (`field_path()`, `record()`, `on_missing()`) take `&self` and
	/// do work through deref, so they are not duplicated.
	fn map_field(mut self, func: impl FnOnce(FieldRef) -> FieldRef) -> Self {
		self.field = func(self.field);
		self
	}

	/// Resolve against a specific [`RecordPath`] instead of the default
	/// [`RecordPath::Ancestor`].
	pub fn with_record(self, record: RecordPath) -> Self {
		self.map_field(|field| field.with_record(record))
	}

	/// Override the value seeded when the field is missing.
	pub fn with_init(self, value: impl Into<Value>) -> Self {
		self.map_field(|field| field.with_init(value))
	}

	/// Error instead of seeding when the field is missing.
	pub fn error_on_missing(self) -> Self {
		self.map_field(FieldRef::error_on_missing)
	}
}

/// Marker disambiguating the [`TypedFieldRef`] markup-read [`IntoSnippet`] impl.
///
/// Public because it appears in the `IntoSnippet` type parameter that `rsx!`
/// expansion names in downstream crates.
pub struct SnippetTypedFieldRefMarker;

/// Read a [`TypedFieldRef`] in markup, ie `rsx!{ <span>{count}</span> }`,
/// lowering to the inner [`FieldRef`] that syncs on `Changed<Record>`.
impl<T> IntoSnippet<(NotSnippetBundleMarker, SnippetTypedFieldRefMarker)>
	for TypedFieldRef<T>
{
	fn into_snippet(self) -> impl Bundle { self.field() }
}

impl<T> TypedFieldRef<T>
where
	T: Default + Serialize + DeserializeOwned + Typed,
{
	/// Read the current value against `entity`, seeding the default if missing.
	///
	/// Reads the entity's own [`Value`] when it is the self-bound field, else
	/// resolves the field's record and descends by path.
	pub fn get(&self, entity: &mut EntityWorldMut) -> Result<T> {
		entity.with_state::<FieldQuery, _>(|subject, mut fields| {
			if fields.is_local(subject) {
				fields.get_local(subject)
			} else {
				fields.get_typed(subject, self)
			}
		})
	}

	/// Write a new value against `entity`, type-checked against the schema.
	///
	/// Writes the entity's own [`Value`] when it is the self-bound field, else
	/// resolves the field's record and descends by path.
	pub fn set(&self, entity: &mut EntityWorldMut, value: T) -> Result {
		entity.with_state::<FieldQuery, _>(|subject, mut fields| {
			if fields.is_local(subject) {
				fields.set_local(subject, value)
			} else {
				fields.set_typed(subject, self, value)
			}
		})
	}

	/// Read, mutate, and write back in one step against `entity`.
	///
	/// Operates on the entity's own [`Value`] when it is the self-bound field,
	/// else resolves the field's record and descends by path.
	pub fn update(
		&self,
		entity: &mut EntityWorldMut,
		func: impl FnOnce(&mut T),
	) -> Result {
		entity.with_state::<FieldQuery, _>(|subject, mut fields| {
			if fields.is_local(subject) {
				fields.update_local(subject, func)
			} else {
				fields.update_typed(subject, self, func)
			}
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use core::ops::Deref;

	#[crate::test]
	fn field_ref_new() {
		let field = FieldRef::new("field");

		field.record.xpect_eq(RecordPath::Ancestor);
		field
			.field_path
			.deref()
			.xpect_eq(vec![FieldSegment::key("field")]);
		field.on_missing.xpect_eq(OnMissing::Default(Value::Null));
	}

	#[crate::test]
	fn inline_keys_are_unique() {
		let first = TypedFieldRef::<u32>::inline();
		let second = TypedFieldRef::<u32>::inline();
		(first.field_path != second.field_path).xpect_true();
	}

	#[cfg(feature = "json")]
	#[crate::test]
	fn seeds_default_and_round_trips() {
		let mut world = RecordPlugin::world();
		let count = TypedFieldRef::<i64>::new("count").with_init(7);
		// the field entity carries its own (Value, ValueSchema): the local fast path
		let doc = world.spawn(Record::default()).id();
		let field = world.spawn((ChildOf(doc), count.field())).id();
		// settle the seed so the record's changed flag ages out, else the read
		// path would clobber the local edits when they are mirrored back
		world.update_local();
		world.update_local();

		// the schema lands on the field entity alongside the seeded value
		world
			.entity(field)
			.get::<ValueSchema>()
			.unwrap()
			.clone()
			.xpect_eq(ValueSchema::of::<i64>());

		// reads come straight off the local Value, no record traversal
		count.get(&mut world.entity_mut(field)).unwrap().xpect_eq(7);

		// a typed write hits the local Value immediately, observable before sync
		count.set(&mut world.entity_mut(field), 10).unwrap();
		count
			.get(&mut world.entity_mut(field))
			.unwrap()
			.xpect_eq(10);

		// update reads, mutates and writes the local Value in one step
		count
			.update(&mut world.entity_mut(field), |n| *n += 1)
			.unwrap();
		count
			.get(&mut world.entity_mut(field))
			.unwrap()
			.xpect_eq(11);

		// bidi sync mirrors the local Value into the record
		world.update_local();
		world
			.entity(doc)
			.get::<Record>()
			.unwrap()
			.read_field::<i64>(&[FieldSegment::key("count")])
			.unwrap()
			.xpect_eq(11);
	}

	#[cfg(feature = "json")]
	#[crate::test]
	fn root_document_path() {
		let mut world = RecordPlugin::world();
		let count =
			TypedFieldRef::<i64>::new("count").with_record(RecordPath::Root);
		// state lives on the root, read from a nested child
		let root = world.spawn(Record::default()).id();
		let child = world.spawn(ChildOf(root)).id();
		world.update_local();

		count.set(&mut world.entity_mut(child), 42).unwrap();
		world.update_local();
		// resolves to the same root record from either entity
		count.get(&mut world.entity_mut(root)).unwrap().xpect_eq(42);
	}
}
