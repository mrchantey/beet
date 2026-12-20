//! [`TrackMap`], the values of many targets as tracks, keyed by anything
//! naming a value, and how a value is read as the type it points at.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::math::TryStableInterpolate;
use bevy::platform::hash::FixedHasher;
use bevy::prelude::ReflectDefault;
use bevy::reflect::PartialReflect;
use bevy::reflect::ReflectFromReflect;
use bevy::reflect::TypeInfo;
use bevy::reflect::TypeRegistry;
use core::any::TypeId;
use core::fmt::Display;
use core::hash::Hash;
use core::time::Duration;
use indexmap::IndexMap;

/// The value of many targets at any instant, one [`Track`] for each, every
/// change read once as the type it changes, so a value is arithmetic. What
/// a live player keeps, keyed by its entities, where a [`TimelineSampler`]
/// samples a scene.
///
/// A change of a part of a value through its type's [`FieldView`], ie
/// `Transform.rotation:z`, shares the track of the whole value, each part a
/// lane: a change of a part takes over its lane and a change of the whole
/// every lane, the newest begun winning lane by lane, so two parts eased
/// together compose. A part holds its value as eased, so an angle passes a
/// full turn.
///
/// ```
/// # use beet_scene::prelude::*;
/// # use beet_core::prelude::*;
/// # use core::time::Duration;
/// let mut app = App::new();
/// app.add_plugins(TimelinePlugin).register_type::<Transform>();
/// let types = SampleTypes::of(app.world());
/// let scale = DefIds::default()
/// 	.of(&types.registry(), core::any::TypeId::of::<Transform>())
/// 	.unwrap()
/// 	.xmap(SceneAddress::of_component)
/// 	.with_field(FieldPath::new(["scale"]));
///
/// let mut tracks = TrackMap::default();
/// tracks
/// 	.insert_base(scale.clone(), Some(&value!([0., 0., 0.])), &types)
/// 	.unwrap()
/// 	.push(
/// 		&scale,
/// 		Segment::new(value!([0., 0., 0.]), value!([1., 1., 1.])),
/// 		&types,
/// 	)
/// 	.unwrap();
/// tracks
/// 	.sample_address(&scale, Duration::from_millis(500))
/// 	.unwrap()
/// 	.field::<Vec3>()
/// 	.unwrap()
/// 	.xpect_eq(Vec3::splat(0.5));
/// ```
pub struct TrackMap<K> {
	/// One track per whole value, its parts' changes among its own.
	tracks: IndexMap<K, SampledTrack, FixedHasher>,
}

impl<K> Default for TrackMap<K> {
	fn default() -> Self { Self { tracks: default() } }
}

/// A key [`TrackMap`] holds its values by: an address, a live entity's field,
/// or in a test a name.
pub trait TimelineKey: Clone + Eq + Hash + Display {
	/// The key of the whole value this one names a part of, through its
	/// type's [`FieldView`], itself where it names a whole value. A
	/// part's changes share their whole value's base and track.
	fn whole(&self) -> Self { self.clone() }

	/// The view part this names, `None` for a whole value.
	fn view_part(&self) -> Option<&SmolStr> { None }
}

impl TimelineKey for SceneAddress {
	fn whole(&self) -> Self { self.clone().without_view_part() }

	fn view_part(&self) -> Option<&SmolStr> { self.view_part().as_ref() }
}

/// A key whose value [`TrackMap`] can read, knowing what it points at.
pub trait TimelineAddress: TimelineKey {
	/// What this points at, a part's own type where it names a view part.
	///
	/// # Errors
	/// Errors where it points at nothing holding a value, at a type
	/// `registry` does not hold, within a value stored whole, or at a part
	/// its type's field view has not.
	fn target(
		&self,
		registry: &TypeRegistry,
		def_ids: &DefIds,
	) -> Result<TimelineTarget>;
}

/// What an address points at, which decides how its values are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineTarget {
	/// An element's attribute, read by the [`AttributeInterpolation`].
	Attribute,
	/// A component, a field within one or a part of a field, of this type.
	Field(TypeId),
}

/// The value of one address at one instant.
#[derive(Debug, Clone)]
pub enum SampledValue {
	/// An attribute not there yet.
	Absent,
	/// An attribute's value, as markup holds it.
	Attribute(Value),
	/// A component's, one of its fields' or a part's, as its own type.
	Field(Arc<dyn Reflect>),
}

/// One value's changes, read as the type it points at.
struct SampledTrack {
	/// What the value is.
	target: TimelineTarget,
	/// How its type sees it as parts, where it has a field view.
	view: Option<ReflectFieldView>,
	/// Its changes and its parts', every value read.
	track: Track<TrackChange>,
}

impl<K: TimelineAddress> TrackMap<K> {
	/// Begins the track of `address` at `base`, `None` for an attribute not
	/// there, unless it already has one. Where `address` names a part,
	/// `base` is its whole value's and begins that value's track.
	///
	/// # Errors
	/// Errors where the address points at no value, or its type cannot read
	/// `base`.
	pub fn insert_base(
		&mut self,
		address: K,
		base: Option<&Value>,
		types: &SampleTypes,
	) -> Result<&mut Self> {
		let address = address.whole();
		if self.tracks.contains_key(&address) {
			return self.xok();
		}
		let registry = types.registry();
		let target = address.target(&registry, types.def_ids())?;
		let base = TrackReader::new(&registry, types.attributes(), target)
			.read_base(base)?;
		self.tracks.insert(address, SampledTrack {
			target,
			view: target.view(&registry),
			track: Track::new(TrackChange::whole(base)),
		});
		self.xok()
	}

	/// Adds `segment` as a change of `address`, read as its type, a part's
	/// on its whole value's track.
	///
	/// # Errors
	/// Errors where `address` has no track yet ([`Self::insert_base`]), names
	/// a part its type's field view has not, its type cannot read either end,
	/// or nothing lies between them, ie a length in pixels to one in percent.
	pub fn push(
		&mut self,
		address: &K,
		segment: Segment<Value>,
		types: &SampleTypes,
	) -> Result<&mut Self> {
		let Some(sampled) = self.tracks.get_mut(&address.whole()) else {
			bevybail!("changes with no base, its value before any change");
		};
		let part = match address.view_part() {
			Some(name) => Some(sampled.part_index(name)?),
			None => None,
		};
		let registry = types.registry();
		let target = match part {
			Some(_) => address.target(&registry, types.def_ids())?,
			None => sampled.target,
		};
		let (from, to) =
			TrackReader::new(&registry, types.attributes(), target)
				.read_ends(&segment.from, &segment.to)?;
		sampled.track.push(Segment {
			start: segment.start,
			duration: segment.duration,
			from: TrackChange { part, value: from },
			to: TrackChange { part, value: to },
			ease: segment.ease,
		});
		self.xok()
	}
}

impl<K: TimelineKey> TrackMap<K> {
	/// The value of every whole value at `time`, keyed by its address.
	pub fn sample(
		&self,
		time: Duration,
	) -> impl ExactSizeIterator<Item = (&K, SampledValue)> {
		self.tracks
			.iter()
			.map(move |(address, sampled)| (address, sampled.value(time)))
	}

	/// The value at `time` of every whole value changing since `since`: each
	/// with a change begun by `time` and not over before `since`, so a
	/// change that ended between the two is answered once more, at its end.
	pub fn changing(
		&self,
		since: Duration,
		time: Duration,
	) -> impl Iterator<Item = (&K, SampledValue)> {
		self.tracks
			.iter()
			.filter(move |(_, sampled)| {
				sampled.track.segments().iter().any(|segment| {
					segment.start <= time && segment.end() >= since
				})
			})
			.map(move |(address, sampled)| (address, sampled.value(time)))
	}

	/// Drops every value whose changes are all over by `time`, so the value
	/// there holds alone and a loop never grows these tracks.
	pub fn remove_finished(&mut self, time: Duration) -> &mut Self {
		self.tracks
			.retain(|_, sampled| sampled.track.duration() > time);
		self
	}

	/// Drops each change of `address` beginning after `time` at a start
	/// `scheduled` names, ie a fade scheduled for the end of a sound that was
	/// cut, leaving what others scheduled: a part's own changes for a part,
	/// every change for a whole value.
	pub fn withdraw_after(
		&mut self,
		address: &K,
		time: Duration,
		scheduled: impl Fn(Duration) -> bool,
	) -> &mut Self {
		if let Some(sampled) = self.tracks.get_mut(&address.whole()) {
			let part = sampled.part_of(address);
			sampled.track.withdraw_after(time, |segment| {
				scheduled(segment.start)
					&& match part {
						Some(part) => segment.from.part == Some(part),
						None => true,
					}
			});
		}
		self
	}

	/// When the change holding `address` at `time` began, `None` where none
	/// has: for a part the newest change of it or of its whole value, for a
	/// whole value the newest change of it or any part.
	pub fn active_start(
		&self,
		address: &K,
		time: Duration,
	) -> Option<Duration> {
		let sampled = self.tracks.get(&address.whole())?;
		let part = sampled.part_of(address);
		sampled
			.track
			.begun_by(time)
			.iter()
			.rev()
			.find(|segment| match part {
				Some(part) => segment.from.holds(part),
				None => true,
			})
			.map(|segment| segment.start)
	}

	/// The value of `address` at `time`, a part's read through its field
	/// view, `None` where these tracks never change it.
	pub fn sample_address(
		&self,
		address: &K,
		time: Duration,
	) -> Option<SampledValue> {
		let sampled = self.tracks.get(&address.whole())?;
		match sampled.part_of(address) {
			Some(part) => sampled.part_value(part, time),
			None => sampled.value(time),
		}
		.xsome()
	}
}

impl SampledTrack {
	/// The index of the part `name` of this value's field view.
	fn part_index(&self, name: &str) -> Result<usize> {
		match &self.view {
			Some(view) => view.part_index(name).ok_or_else(|| {
				bevyhow!(
					"names the view part `{name}`, where its view's parts are \
					 {}",
					TimelineTarget::part_list(view)
				)
			}),
			None => bevybail!(
				"names the view part `{name}` of a value with no view"
			),
		}
	}

	/// The index of the part `address` names, `None` for the whole value or
	/// a part this value's field view has not.
	fn part_of<K: TimelineKey>(&self, address: &K) -> Option<usize> {
		self.view?.part_index(address.view_part()?)
	}

	/// The whole value at `time`: the newest change of it, else its base,
	/// with each part changed since laid over it.
	fn value(&self, time: Duration) -> SampledValue {
		let begun = self.track.begun_by(time);
		let whole_index = begun
			.iter()
			.rposition(|segment| segment.from.part.is_none());
		let whole = match whole_index {
			Some(index) => begun[index].sample_value(time),
			None => self.track.base().value.clone(),
		};
		let Some(view) = &self.view else {
			return whole.into();
		};
		let after = &begun[whole_index.map_or(0, |index| index + 1)..];
		let parts = (0..view.part_names().len())
			.map(|part| {
				after
					.iter()
					.rev()
					.find(|segment| segment.from.part == Some(part))
					.map(|segment| segment.sample_value(time))
			})
			.collect::<Vec<_>>();
		whole.composed(view, &parts).into()
	}

	/// The part `part` at `time`: its newest change where none of the whole
	/// value is newer, else read from the whole value.
	fn part_value(&self, part: usize, time: Duration) -> SampledValue {
		let newest = self
			.track
			.begun_by(time)
			.iter()
			.rev()
			.find(|segment| segment.from.holds(part));
		if let Some(segment) = newest
			&& segment.from.part == Some(part)
		{
			return segment.sample_value(time).into();
		}
		match (self.value(time), &self.view) {
			(SampledValue::Field(value), Some(view)) => view
				.part(value.as_ref(), part)
				.map(|part| SampledValue::Field(Arc::from(part)))
				.unwrap_or(SampledValue::Field(value)),
			(value, _) => value,
		}
	}
}

impl SampledValue {
	/// The value of a component, a field or a part of type `T`.
	pub fn field<T: Clone + Reflect>(&self) -> Option<T> {
		match self {
			Self::Field(value) => value.downcast_ref::<T>().cloned(),
			_ => None,
		}
	}

	/// This value in its type's stored form, as a timeline holds one, `None`
	/// for an attribute not there.
	///
	/// # Errors
	/// Errors where a field's value has no stored form.
	pub fn to_value(&self, registry: &TypeRegistry) -> Result<Option<Value>> {
		match self {
			Self::Absent => None,
			Self::Attribute(value) => Some(value.clone()),
			// deref the `Arc`, itself reflected, to the value it holds
			Self::Field(value) => reflect_value_ext::reflect_to_value(
				value.as_ref().as_partial_reflect(),
				registry,
			)
			.ok_or_else(|| bevyhow!("holds a value with no stored form"))?
			.xsome(),
		}
		.xok()
	}
}

impl TimelineTarget {
	/// The field view of the type this points at, where it has one.
	pub fn view(&self, registry: &TypeRegistry) -> Option<ReflectFieldView> {
		match self {
			Self::Field(type_id) => registry
				.get_type_data::<ReflectFieldView>(*type_id)
				.copied(),
			Self::Attribute => None,
		}
	}

	/// What `path` within `info` points at, and `part` of it where given: a
	/// field's type, or its field view's part type.
	///
	/// # Errors
	/// Errors as [`Self::field_type`] does, or where the field's type has no
	/// field view or its field view has no such part.
	pub fn of_field(
		info: &'static TypeInfo,
		path: &FieldPath,
		part: Option<&SmolStr>,
		registry: &TypeRegistry,
	) -> Result<Self> {
		let type_id = Self::field_type(info, path, registry)?;
		let Some(part) = part else {
			return Self::Field(type_id).xok();
		};
		let name = registry
			.get_type_info(type_id)
			.map(|info| info.type_path_table().short_path())
			.unwrap_or("an unregistered type");
		let Some(view) = registry.get_type_data::<ReflectFieldView>(type_id)
		else {
			bevybail!(
				"names the view part `{part}` of `{name}`, which has no view"
			);
		};
		let Some(index) = view.part_index(part) else {
			bevybail!(
				"names the view part `{part}`, which `{name}`'s view has not, \
				 its parts {}",
				Self::part_list(view)
			);
		};
		match view.part_type(index) {
			Some(type_id) => Self::Field(type_id).xok(),
			None => {
				bevybail!("names the view part `{part}`, which has no type")
			}
		}
	}

	/// The type at `path` within `info`, reached as
	/// [`GetPath`](bevy::reflect::GetPath) reaches a value: a field by its
	/// name, or by its number where it has none, and an item by its index.
	///
	/// A value whose stored form is no map, ie a `Vec3` stored as `[x, y,
	/// z]`, is changed only whole, so a path entering it is refused, and a
	/// part of it is reached through its field view.
	///
	/// # Errors
	/// Errors where a segment names nothing in its type, or enters a value
	/// stored whole.
	pub fn field_type(
		info: &'static TypeInfo,
		path: &FieldPath,
		registry: &TypeRegistry,
	) -> Result<TypeId> {
		let mut info = info;
		let mut type_id = info.type_id();
		for (index, segment) in path.iter().enumerate() {
			if index > 0 {
				Self::refuse_entering_whole(
					info, path, index, segment, registry,
				)?;
			}
			let field = match (info, segment) {
				(TypeInfo::Struct(info), FieldSegment::ObjectKey(key)) => info
					.field(key)
					.map(|field| (field.type_id(), field.type_info())),
				(TypeInfo::TupleStruct(info), FieldSegment::ObjectKey(key)) => {
					key.parse::<usize>()
						.ok()
						.and_then(|index| info.field_at(index))
						.map(|field| (field.type_id(), field.type_info()))
				}
				(TypeInfo::List(info), FieldSegment::ArrayIndex(_)) => {
					Some((info.item_ty().id(), info.item_info()))
				}
				(TypeInfo::Array(info), FieldSegment::ArrayIndex(index)) => {
					(*index < info.capacity())
						.then(|| (info.item_ty().id(), info.item_info()))
				}
				_ => None,
			};
			let Some((field_type, field_info)) = field else {
				bevybail!(
					"points at `{segment}`, which `{}` has not",
					info.type_path_table().short_path()
				);
			};
			type_id = field_type;
			match field_info {
				Some(field_info) => info = field_info,
				None if index + 1 == path.len() => {}
				None => {
					bevybail!(
						"points within `{segment}`, whose type is dynamic"
					)
				}
			}
		}
		type_id.xok()
	}

	/// Refuses `segment` of `path` where the value it enters, of `info`, is
	/// stored as no map for a name or no list for an index, as its default
	/// is. A type with no default is taken to store its fields.
	fn refuse_entering_whole(
		info: &'static TypeInfo,
		path: &FieldPath,
		index: usize,
		segment: &FieldSegment,
		registry: &TypeRegistry,
	) -> Result {
		let Some(stored) = registry
			.get_type_data::<ReflectDefault>(info.type_id())
			.and_then(|default| {
				reflect_value_ext::reflect_to_value(
					default.default().as_partial_reflect(),
					registry,
				)
			})
		else {
			return Ok(());
		};
		match (segment, &stored) {
			(FieldSegment::ObjectKey(_), Value::Map(_))
			| (FieldSegment::ArrayIndex(_), Value::List(_)) => Ok(()),
			_ => {
				let whole = FieldPath::from(
					path.iter().take(index).cloned().collect::<Vec<_>>(),
				);
				bevybail!(
					"points within `{whole}`, a `{}` stored whole as \
					 `{stored}`, so it changes only whole, ie at `{whole}`",
					info.type_path_table().short_path()
				)
			}
		}
	}

	/// The parts of `view`, each named in backticks.
	fn part_list(view: &ReflectFieldView) -> String {
		view.part_names()
			.iter()
			.map(|part| format!("`{part}`"))
			.collect::<Vec<_>>()
			.join(", ")
	}
}

impl TimelineAddress for SceneAddress {
	fn target(
		&self,
		registry: &TypeRegistry,
		def_ids: &DefIds,
	) -> Result<TimelineTarget> {
		if self.attribute().is_some() {
			return TimelineTarget::Attribute.xok();
		}
		let Some(def) = self.def() else {
			bevybail!(
				"points at no attribute, and at no component by its def id"
			);
		};
		let Some(registration) = def_ids.registration(registry, def)? else {
			bevybail!("points at a component nothing registers");
		};
		TimelineTarget::of_field(
			registration.type_info(),
			self.field(),
			self.view_part().as_ref(),
			registry,
		)
	}
}

/// One change on a [`SampledTrack`]: a value, of the whole or of one part.
#[derive(Clone)]
pub(super) struct TrackChange {
	/// The part changed, `None` for the whole value.
	pub part: Option<usize>,
	pub value: TrackValue,
}

impl TrackChange {
	fn whole(value: TrackValue) -> Self { Self { part: None, value } }

	/// Whether this change holds `part`, being of it or of the whole value.
	fn holds(&self, part: usize) -> bool {
		self.part.is_none_or(|own| own == part)
	}
}

/// Infallible, its value's interpolation infallible too.
impl TryStableInterpolate for TrackChange {
	type Error = core::convert::Infallible;

	fn try_interpolate_stable(
		&self,
		other: &Self,
		share: f32,
	) -> Result<Self, Self::Error> {
		Ok(Self {
			part: other.part,
			value: self.value.try_interpolate_stable(&other.value, share)?,
		})
	}
}

impl Segment<TrackChange> {
	/// The value this change holds at `time`.
	fn sample_value(&self, time: Duration) -> TrackValue {
		match self.sample(time) {
			Ok(change) => change.value,
			Err(never) => match never {},
		}
	}
}

/// A value on a track, read as its type.
#[derive(Clone)]
pub(super) enum TrackValue {
	Absent,
	Attribute(Value, Option<AttributeInterpolation>),
	Field(Arc<dyn Reflect>, Option<ReflectInterpolate>),
}

impl TrackValue {
	/// The value at `share` of the way to `other`, `None` where there is
	/// nothing between them.
	pub fn between(&self, other: &Self, share: f32) -> Option<Self> {
		match (self, other) {
			(
				Self::Attribute(from, Some(interpolate)),
				Self::Attribute(to, _),
			) => interpolate
				.interpolate(from, to, share)
				.map(|value| Self::Attribute(value, Some(*interpolate))),
			(Self::Field(from, Some(interpolate)), Self::Field(to, _)) => {
				interpolate
					.interpolate(from.as_ref(), to.as_ref(), share)
					.map(|value| {
						Self::Field(Arc::from(value), Some(*interpolate))
					})
			}
			// no interpolation is a step
			_ => Some(other.clone()),
		}
	}

	/// This whole value with each of `parts` given laid over it through
	/// `view`, itself where none is given or the view composes none.
	pub fn composed(
		self,
		view: &ReflectFieldView,
		parts: &[Option<TrackValue>],
	) -> Self {
		if parts.iter().all(Option::is_none) {
			return self;
		}
		let Self::Field(value, interpolate) = &self else {
			return self;
		};
		let refs = parts
			.iter()
			.map(|part| match part {
				Some(Self::Field(part, _)) => Some(part.as_ref()),
				_ => None,
			})
			.collect::<Vec<_>>();
		match view.compose(value.as_ref(), &refs) {
			Some(composed) => Self::Field(Arc::from(composed), *interpolate),
			None => self,
		}
	}
}

/// Infallible, since [`TrackReader::read_ends`] lets no change onto a track
/// with nothing between its ends. One failing part way all the same, as no
/// type of bevy's does, is a step.
impl TryStableInterpolate for TrackValue {
	type Error = core::convert::Infallible;

	fn try_interpolate_stable(
		&self,
		other: &Self,
		share: f32,
	) -> Result<Self, Self::Error> {
		Ok(self.between(other, share).unwrap_or_else(|| other.clone()))
	}
}

impl From<TrackValue> for SampledValue {
	fn from(value: TrackValue) -> Self {
		match value {
			TrackValue::Absent => Self::Absent,
			TrackValue::Attribute(value, _) => Self::Attribute(value),
			TrackValue::Field(value, _) => Self::Field(value),
		}
	}
}

/// Reads the values of one address.
pub(super) struct TrackReader<'a> {
	registry: &'a TypeRegistry,
	attributes: Option<AttributeInterpolation>,
	target: TimelineTarget,
}

impl<'a> TrackReader<'a> {
	/// Reads values of `target` through `registry`, an attribute's eased by
	/// `attributes`.
	pub fn new(
		registry: &'a TypeRegistry,
		attributes: Option<AttributeInterpolation>,
		target: TimelineTarget,
	) -> Self {
		Self {
			registry,
			attributes,
			target,
		}
	}

	/// The value a track begins at, `base`, else an attribute absent, else
	/// the default of its type: a field of a component the scene holds no
	/// value of, ie one a component it holds requires, is the field a run
	/// begins changing.
	fn read_base(&self, base: Option<&Value>) -> Result<TrackValue> {
		match (base, self.target) {
			(Some(value), _) => self.read(value),
			(None, TimelineTarget::Attribute) => TrackValue::Absent.xok(),
			(None, TimelineTarget::Field(type_id)) => {
				let Some(default) =
					self.registry.get_type_data::<ReflectDefault>(type_id)
				else {
					bevybail!(
						"has no base, and its type no default to begin at"
					)
				};
				TrackValue::Field(
					Arc::from(default.default()),
					self.registry
						.get_type_data::<ReflectInterpolate>(type_id)
						.copied(),
				)
				.xok()
			}
		}
	}

	/// Both ends of a change, tried half way so that a failure is found here
	/// and never at a frame.
	pub fn read_ends(
		&self,
		from: &Value,
		to: &Value,
	) -> Result<(TrackValue, TrackValue)> {
		let ends = (self.read(from)?, self.read(to)?);
		if ends.0.between(&ends.1, 0.5).is_none() {
			bevybail!("has nothing between `{from}` and `{to}`");
		}
		ends.xok()
	}

	/// `value` read as the type this reader's target points at.
	///
	/// # Errors
	/// Errors where the type cannot be read from `value`.
	pub fn read(&self, value: &Value) -> Result<TrackValue> {
		match self.target {
			TimelineTarget::Attribute => {
				TrackValue::Attribute(value.clone(), self.attributes).xok()
			}
			TimelineTarget::Field(type_id) => {
				let registry = self.registry;
				let reflected = reflect_value_ext::value_to_reflect(
					value,
					Some(type_id),
					registry,
				)?
				.and_then(|value| Self::concrete(registry, type_id, value));
				let Some(reflected) = reflected else {
					let name = registry
						.get_type_info(type_id)
						.map(|info| info.type_path_table().short_path())
						.unwrap_or("an unregistered type");
					bevybail!(
						"is `{name}`, which cannot be read from `{value}`"
					);
				};
				TrackValue::Field(
					Arc::from(reflected),
					registry
						.get_type_data::<ReflectInterpolate>(type_id)
						.copied(),
				)
				.xok()
			}
		}
	}

	/// `value` as the type itself, where it was read as its parts.
	fn concrete(
		registry: &TypeRegistry,
		type_id: TypeId,
		value: Box<dyn PartialReflect>,
	) -> Option<Box<dyn Reflect>> {
		match value.try_into_reflect() {
			Ok(value) => Some(value),
			Err(parts) => registry
				.get_type_data::<ReflectFromReflect>(type_id)?
				.from_reflect(parts.as_ref()),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use bevy::math::MismatchedUnitsError;
	use bevy::math::TryStableInterpolate;
	use core::any::TypeId;
	use core::f32::consts::FRAC_PI_2;
	use core::time::Duration;

	/// A value of every kind a timeline of math types may change.
	#[derive(Default, Component, Reflect)]
	#[reflect(Default, Component)]
	struct Plant {
		number: f32,
		vec2: Vec2,
		vec3: Vec3,
		vec4: Vec4,
		quat: Quat,
		rot2: Rot2,
		count: u32,
		name: String,
		is_ripe: bool,
		depth: Depth,
		points: Vec<Vec2>,
		seed: Seed,
	}

	#[derive(Default, Reflect)]
	struct Seed(f32);

	/// A length with nothing between its units.
	#[derive(Debug, Clone, PartialEq, Reflect)]
	#[reflect(Interpolate)]
	enum Depth {
		Pixels(f32),
		Percent(f32),
	}

	impl Default for Depth {
		fn default() -> Self { Self::Pixels(0.) }
	}

	impl TryStableInterpolate for Depth {
		type Error = MismatchedUnitsError;
		fn try_interpolate_stable(
			&self,
			other: &Self,
			share: f32,
		) -> Result<Self, Self::Error> {
			match (self, other) {
				(Self::Pixels(from), Self::Pixels(to)) => {
					Ok(Self::Pixels(from + (to - from) * share))
				}
				(Self::Percent(from), Self::Percent(to)) => {
					Ok(Self::Percent(from + (to - from) * share))
				}
				_ => Err(MismatchedUnitsError),
			}
		}
	}

	fn secs(secs: f32) -> Duration { Duration::from_secs_f32(secs) }

	fn types() -> SampleTypes {
		let mut app = App::new();
		app.add_plugins(TimelinePlugin).register_type::<Plant>();
		SampleTypes::of(app.world())
	}

	/// The address of `path` within a [`Plant`].
	fn field(types: &SampleTypes, path: &str) -> SceneAddress {
		types
			.def_ids()
			.of(&types.registry(), TypeId::of::<Plant>())
			.unwrap()
			.xmap(SceneAddress::of_component)
			.with_field(FieldPath::parse(path))
	}

	/// A track map holding `address` from `base`, changed by each of `segments`.
	fn tracks(
		types: &SampleTypes,
		address: &SceneAddress,
		base: Option<Value>,
		segments: impl IntoIterator<Item = Segment<Value>>,
	) -> Result<TrackMap<SceneAddress>> {
		let mut tracks = TrackMap::default();
		tracks.insert_base(address.clone(), base.as_ref(), types)?;
		for segment in segments {
			tracks.push(address, segment, types)?;
		}
		tracks.xok()
	}

	/// A field of a component the scene holds no value of, ie one another
	/// component requires, begins at its type's default.
	#[beet_core::test]
	fn a_field_with_no_base_begins_at_its_default() {
		let types = types();
		let address = field(&types, "number");
		tracks(&types, &address, None, [])
			.unwrap()
			.sample_address(&address, secs(0.))
			.unwrap()
			.field::<f32>()
			.unwrap()
			.xpect_eq(0.);
	}

	/// A quarter of the way from `from` to `to` at a [`Plant`]'s `path`,
	/// each through the stored form a timeline holds.
	fn quarter<T: Clone + Reflect>(path: &str, from: T, to: T) -> T {
		let types = types();
		let address = field(&types, path);
		let store = |value: &T| {
			reflect_value_ext::reflect_to_value(value, &types.registry())
				.unwrap()
		};
		let (from, to) = (store(&from), store(&to));
		tracks(&types, &address, Some(from.clone()), [Segment::new(
			from, to,
		)])
		.unwrap()
		.sample_address(&address, secs(0.25))
		.unwrap()
		.field::<T>()
		.unwrap()
	}

	#[beet_core::test]
	fn samples_every_registered_type() {
		quarter("number", 0f32, 4.).xpect_close(1.);
		quarter("vec2", Vec2::ZERO, Vec2::splat(4.)).xpect_eq(Vec2::ONE);
		quarter("vec3", Vec3::ZERO, Vec3::splat(4.)).xpect_eq(Vec3::ONE);
		quarter("vec4", Vec4::ZERO, Vec4::splat(4.)).xpect_eq(Vec4::ONE);
		quarter("quat", Quat::IDENTITY, Quat::from_rotation_z(FRAC_PI_2))
			.angle_between(Quat::from_rotation_z(FRAC_PI_2 / 4.))
			.xpect_close_within(0., 1e-3);
		quarter("rot2", Rot2::IDENTITY, Rot2::radians(FRAC_PI_2))
			.as_radians()
			.xpect_close_within(FRAC_PI_2 / 4., 1e-3);
		quarter("points", vec![Vec2::ZERO], vec![Vec2::splat(4.)])
			.xpect_eq(vec![Vec2::ONE]);
	}

	#[beet_core::test]
	fn steps_with_no_interpolation() {
		quarter("count", 1u32, 5).xpect_eq(5);
		quarter("name", "leaf".to_string(), "root".to_string())
			.xpect_eq("root");
		quarter("is_ripe", false, true).xpect_true();
	}

	/// A field within a value stored as its fields is reached, one within a
	/// value stored whole is refused.
	#[beet_core::test]
	fn reaches_within_a_field_stored_as_its_fields() {
		quarter("seed.0", 0f32, 4.).xpect_close(1.);
		let types = types();
		for (path, expected) in [
			("vec3.y", "points within `vec3`, a `Vec3` stored whole as"),
			("points.[1].x", "points within `points.[1]`, a `Vec2`"),
		] {
			tracks(&types, &field(&types, path), Some(Value::from(0.)), [])
				.err()
				.unwrap()
				.to_string()
				.xpect_contains(expected);
		}
	}

	/// Before, within, between and after changes, two of them at one
	/// instant and one taking over from another.
	#[beet_core::test]
	fn samples_any_instant() {
		let types = types();
		let address = field(&types, "number");
		let number = |value: f32| Value::from(value);
		let tracks = tracks(&types, &address, Some(number(9.)), [
			Segment::new(number(0.), number(1.)).starting(secs(1.)),
			// at the same time, so it wins
			Segment::new(number(0.), number(2.)).starting(secs(1.)),
			Segment::new(number(2.), number(6.))
				.starting(secs(3.))
				.lasting(secs(2.)),
			// takes over halfway
			Segment::new(number(4.), number(0.)).starting(secs(4.)),
			Segment::new(number(0.), number(7.))
				.starting(secs(6.))
				.lasting(Duration::ZERO),
		])
		.unwrap();
		// out of order, since tracks seek either way
		for (time, expected) in [
			(9., 7.),
			(0.5, 9.),
			(1.5, 1.),
			(2.5, 2.),
			(3.5, 3.),
			(4.5, 2.),
			(5.5, 0.),
			(6., 7.),
		] {
			tracks
				.sample_address(&address, secs(time))
				.unwrap()
				.field::<f32>()
				.unwrap()
				.xpect_close(expected);
		}
	}

	/// A part's change shares its whole value's base and track, its angle
	/// unwrapped.
	#[beet_core::test]
	fn a_part_passes_a_full_turn() {
		let types = types();
		let quat = field(&types, "quat");
		let turn = quat.clone().with_view_part("z");
		let mut tracks = TrackMap::default();
		tracks
			.insert_base(turn.clone(), Some(&value!([0., 0., 0., 1.])), &types)
			.unwrap()
			.push(
				&turn,
				Segment::new(Value::from(0.), Value::from(720.)),
				&types,
			)
			.unwrap();
		tracks
			.sample_address(&quat, secs(0.625))
			.unwrap()
			.field::<Quat>()
			.unwrap()
			// 450 degrees, a turn and a quarter
			.angle_between(Quat::from_rotation_z(450f32.to_radians()))
			.xpect_close_within(0., 1e-3);
		tracks
			.sample_address(&turn, secs(0.625))
			.unwrap()
			.field::<f32>()
			.unwrap()
			.xpect_close_within(450., 1e-3);
		tracks.sample(secs(0.)).len().xpect_eq(1);
	}

	/// Of a whole change and a part's, the newest begun wins on that part
	/// alone, and a part read before any change of it is the whole value's.
	#[beet_core::test]
	fn a_part_and_the_whole_take_over_lane_by_lane() {
		let types = types();
		let quat = field(&types, "quat");
		let store = |rotation: Quat| {
			reflect_value_ext::reflect_to_value(&rotation, &types.registry())
				.unwrap()
		};
		let tilted = Quat::from_rotation_x(40f32.to_radians());
		let mut tracks = TrackMap::default();
		tracks
			.insert_base(quat.clone(), Some(&store(Quat::IDENTITY)), &types)
			.unwrap()
			// the whole value tilts, then its yaw turns over it
			.push(
				&quat,
				Segment::new(store(Quat::IDENTITY), store(tilted))
					.lasting(Duration::ZERO),
				&types,
			)
			.unwrap()
			.push(
				&quat.clone().with_view_part("y"),
				Segment::new(Value::from(0.), Value::from(90.))
					.starting(secs(1.)),
				&types,
			)
			.unwrap();
		let at = |time: f32| {
			tracks
				.sample_address(&quat, secs(time))
				.unwrap()
				.field::<Quat>()
				.unwrap()
		};
		at(0.5).angle_between(tilted).xpect_close_within(0., 1e-3);
		at(1.5).parts().x.xpect_close_within(40., 1e-3);
		at(1.5).parts().y.xpect_close_within(45., 1e-3);
		tracks
			.sample_address(&quat.clone().with_view_part("x"), secs(0.5))
			.unwrap()
			.field::<f32>()
			.unwrap()
			.xpect_close_within(40., 1e-3);
	}

	/// An attribute steps with no interpolation, and eases by the one given.
	#[beet_core::test]
	fn attributes_follow_their_interpolation() {
		let address = SceneAddress::of_attribute("width");
		let numbers = AttributeInterpolation::new(|from, to, share| {
			let (from, to) = (from.as_f64().ok()?, to.as_f64().ok()?);
			Some(Value::from(from + (to - from) * share as f64))
		});
		let sample = |types: &SampleTypes, time| {
			let tracks = tracks(types, &address, None, [Segment::new(
				Value::from(0.),
				Value::from(10.),
			)
			.starting(secs(1.))])
			.unwrap();
			match tracks.sample(secs(time)).next() {
				Some((_, SampledValue::Attribute(value))) => Some(value),
				_ => None,
			}
		};
		sample(&types(), 0.5).xpect_none();
		sample(&types(), 1.5).xpect_eq(Some(Value::from(10.)));
		let eased = types().with_attributes(numbers);
		sample(&eased, 1.5).xpect_eq(Some(Value::from(5.)));
		sample(&eased, 2.).xpect_eq(Some(Value::from(10.)));
	}

	/// Each change its type cannot read is refused naming why.
	#[beet_core::test]
	fn refuses_what_it_cannot_read() {
		let types = types();
		let refusal = |address: SceneAddress, from: Value, to: Value| {
			tracks(&types, &address, Some(from.clone()), [Segment::new(
				from, to,
			)])
			.err()
			.unwrap()
			.to_string()
		};
		refusal(
			field(&types, "depth"),
			value!({"Pixels": 1.}),
			value!({"Percent": 2.}),
		)
		.xpect_contains("has nothing between");
		refusal(
			field(&types, "number").with_view_part("z"),
			Value::from(0.),
			Value::from(90.),
		)
		.xpect_contains("names the view part `z` of a value with no view");
		refusal(field(&types, "vec2"), value!([0., 0.]), Value::str("far"))
			.xpect_contains("is `Vec2`, which cannot be read from `far`");
		refusal(
			field(&types, "flower.petals"),
			Value::from(0.),
			Value::from(1.),
		)
		.xpect_contains("points at `flower`, which `Plant` has not");
		refusal(
			SceneAddress::of_component(
				DefId::parse("com.example.garden#weed").unwrap(),
			),
			Value::from(0.),
			Value::from(1.),
		)
		.xpect_contains("points at a component nothing registers");
	}
}
