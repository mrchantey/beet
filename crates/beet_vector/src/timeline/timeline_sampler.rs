use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::reflect_value_ext;
use bevy::math::TryStableInterpolate;
use bevy::platform::hash::FixedHasher;
use bevy::reflect::PartialReflect;
use bevy::reflect::ReflectFromReflect;
use bevy::reflect::TypeInfo;
use bevy::reflect::TypeRegistry;
use core::any::TypeId;
use core::fmt::Display;
use core::hash::Hash;
use core::time::Duration;
use indexmap::IndexMap;

/// The value of every address in a [`Timeline`] at any instant.
///
/// Every change is read once, as the type of the value it changes, into one
/// [`Track`] for each address, so a sample is arithmetic. A type with no
/// [`ReflectInterpolate`] steps, its value the change's end from its start.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// # use core::time::Duration;
/// let mut app = App::new();
/// app.add_plugins(VectorPlugin).register_type::<Transform>();
/// let registry = app.world().resource::<AppTypeRegistry>().read();
/// let def_ids = DefIds::default();
/// let transform = def_ids
/// 	.of(&registry, core::any::TypeId::of::<Transform>())
/// 	.unwrap();
/// let scale = SceneAddress::of_component(transform)
/// 	.with_field(FieldPath::new(["scale"]));
///
/// let mut timeline = Timeline::default();
/// timeline
/// 	.insert_base(scale.clone(), TimelineValue::Value(value!([0., 0., 0.])))
/// 	.push_change(
/// 		scale.clone(),
/// 		Segment::new(value!([0., 0., 0.]).into(), value!([1., 1., 1.]).into()),
/// 	)
/// 	.unwrap();
///
/// TimelineSampler::new(&timeline, &registry, &def_ids)
/// 	.unwrap()
/// 	.sample_address(&scale, Duration::from_millis(500))
/// 	.unwrap()
/// 	.field::<Vec3>()
/// 	.unwrap()
/// 	.xpect_eq(Vec3::splat(0.5));
/// ```
pub struct TimelineSampler<K = SceneAddress> {
	tracks: IndexMap<K, SampledTrack, FixedHasher>,
}

/// One address's changes, read as the type it points at.
struct SampledTrack {
	/// What the address points at.
	target: TimelineTarget,
	/// Its changes, every value read.
	track: Track<TrackValue>,
}

impl<K> Default for TimelineSampler<K> {
	fn default() -> Self { Self { tracks: default() } }
}

/// The value of one address at one instant.
#[derive(Debug, Clone)]
pub enum SampledValue {
	/// An attribute not there yet.
	Absent,
	/// An attribute's value, as markup holds it.
	Attribute(Value),
	/// A component's, or one of its fields', as its own type.
	Field(Arc<dyn Reflect>),
}

/// What an address points at, which decides how its values are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineTarget {
	/// An element's attribute, read by the table of [`SvgValue`].
	Attribute,
	/// A component, or a field within one, of this type.
	Field(TypeId),
}

/// An address a [`TimelineSampler`] can read the values of.
pub trait TimelineAddress: Clone + Eq + Hash + Display {
	/// What this points at.
	///
	/// # Errors
	/// Errors where it points at nothing holding a value, or at a type
	/// `registry` does not hold.
	fn target(
		&self,
		registry: &TypeRegistry,
		def_ids: &DefIds,
	) -> Result<TimelineTarget>;
}

impl<K: TimelineAddress> TimelineSampler<K> {
	/// Reads every change of `timeline` as the type it changes.
	///
	/// # Errors
	/// Errors naming every address that points at no value, every value its
	/// type cannot read, and every change with nothing between its two ends,
	/// ie a length in pixels to one in percent.
	pub fn new(
		timeline: &Timeline<K>,
		registry: &TypeRegistry,
		def_ids: &DefIds,
	) -> Result<Self> {
		let mut sampler = Self::default();
		// 1. a track from each base, then every change onto its address's
		// track, one whose base failed having been named already
		let mut failures = timeline
			.base()
			.filter_map(|(address, base)| {
				sampler
					.insert_base(address.clone(), base, registry, def_ids)
					.err()
					.map(|err| format!("`{address}` {err}"))
			})
			.collect::<Vec<_>>();
		for (start, edit) in
			timeline.edits().iter().flat_map(|(start, edits)| {
				edits.iter().map(move |edit| (*start, edit))
			}) {
			let TimelineEdit::Change {
				address,
				from,
				to,
				duration,
				ease,
			} = edit
			else {
				continue;
			};
			if !sampler.tracks.contains_key(address) {
				continue;
			}
			let segment = Segment {
				start,
				duration: *duration,
				from: from.clone(),
				to: to.clone(),
				ease: *ease,
			};
			if let Err(err) = sampler.push_change(address, segment, registry) {
				failures.push(format!("`{address}` at {start:?} {err}"));
			}
		}

		if !failures.is_empty() {
			bevybail!(
				"the timeline cannot be sampled:\n{}",
				failures.join("\n")
			);
		}
		sampler.xok()
	}

	/// Begins the track of `address` at `base`, `None` for an attribute not
	/// there, unless it already has one.
	///
	/// # Errors
	/// Errors where the address points at no value, or its type cannot read
	/// `base`.
	pub fn insert_base(
		&mut self,
		address: K,
		base: Option<&TimelineValue>,
		registry: &TypeRegistry,
		def_ids: &DefIds,
	) -> Result<&mut Self> {
		if self.tracks.contains_key(&address) {
			return self.xok();
		}
		let target = address.target(registry, def_ids)?;
		let base = TrackReader { registry, target }.read_base(base)?;
		self.tracks.insert(address, SampledTrack {
			target,
			track: Track::new(base),
		});
		self.xok()
	}

	/// Adds `segment` as a change of `address`, read as its type.
	///
	/// # Errors
	/// Errors where `address` has no track yet ([`Self::insert_base`]), its
	/// type cannot read either end, or nothing lies between them, ie a length
	/// in pixels to one in percent.
	pub fn push_change(
		&mut self,
		address: &K,
		segment: Segment<TimelineValue>,
		registry: &TypeRegistry,
	) -> Result<&mut Self> {
		let Some(sampled) = self.tracks.get_mut(address) else {
			bevybail!("changes with no base, its value before any change");
		};
		let reader = TrackReader {
			registry,
			target: sampled.target,
		};
		let (from, to) = reader.read_ends(&segment.from, &segment.to)?;
		sampled.track.push(Segment {
			start: segment.start,
			duration: segment.duration,
			from,
			to,
			ease: segment.ease,
		});
		self.xok()
	}
}

impl<K: Eq + Hash> TimelineSampler<K> {
	/// The value of every address at `time`.
	pub fn sample(
		&self,
		time: Duration,
	) -> impl ExactSizeIterator<Item = (&K, SampledValue)> {
		self.tracks.iter().map(move |(address, sampled)| {
			(address, Self::value(&sampled.track, time))
		})
	}

	/// The value at `time` of every address changing since `since`: each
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
			.map(move |(address, sampled)| {
				(address, Self::value(&sampled.track, time))
			})
	}

	/// Drops every address whose changes are all over by `time`, so the
	/// value there holds alone and a loop never grows the sampler.
	pub fn remove_finished(&mut self, time: Duration) -> &mut Self {
		self.tracks
			.retain(|_, sampled| sampled.track.duration() > time);
		self
	}

	/// When the change of `address` in effect at `time` began, `None` where
	/// none has.
	pub fn active_start(
		&self,
		address: &K,
		time: Duration,
	) -> Option<Duration> {
		self.tracks
			.get(address)?
			.track
			.active(time)
			.map(|segment| segment.start)
	}

	/// The value of `address` at `time`, `None` where the timeline never
	/// changes it.
	pub fn sample_address(
		&self,
		address: &K,
		time: Duration,
	) -> Option<SampledValue> {
		self.tracks
			.get(address)
			.map(|sampled| Self::value(&sampled.track, time))
	}

	fn value(track: &Track<TrackValue>, time: Duration) -> SampledValue {
		match track.sample(time) {
			Ok(value) => value.into(),
			Err(never) => match never {},
		}
	}
}

impl SampledValue {
	/// The value of a component or a field of type `T`.
	pub fn field<T: Clone + Reflect>(&self) -> Option<T> {
		match self {
			Self::Field(value) => value.downcast_ref::<T>().cloned(),
			_ => None,
		}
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
		field_type(registration.type_info(), self.field())
			.map(TimelineTarget::Field)
	}
}

/// The type at `path` within `info`, reached as
/// [`GetPath`](bevy::reflect::GetPath) reaches a value: a field by its name,
/// or by its number where it has none, and an item by its index.
pub(crate) fn field_type(
	info: &'static TypeInfo,
	path: &FieldPath,
) -> Result<TypeId> {
	let mut info = info;
	let mut type_id = info.type_id();
	for (index, segment) in path.iter().enumerate() {
		let field = match (info, segment) {
			(TypeInfo::Struct(info), FieldSegment::ObjectKey(key)) => info
				.field(key)
				.map(|field| (field.type_id(), field.type_info())),
			(TypeInfo::TupleStruct(info), FieldSegment::ObjectKey(key)) => key
				.parse::<usize>()
				.ok()
				.and_then(|index| info.field_at(index))
				.map(|field| (field.type_id(), field.type_info())),
			(TypeInfo::List(info), FieldSegment::ArrayIndex(_)) => {
				Some((info.item_ty().id(), info.item_info()))
			}
			(TypeInfo::Array(info), FieldSegment::ArrayIndex(index)) => (*index
				< info.capacity())
			.then(|| (info.item_ty().id(), info.item_info())),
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
				bevybail!("points within `{segment}`, whose type is dynamic")
			}
		}
	}
	type_id.xok()
}

/// A value on a track, read as its type.
#[derive(Clone)]
enum TrackValue {
	Absent,
	Attribute(SvgValue),
	/// An angle about Z in degrees.
	Angle(f32),
	Field(Arc<dyn Reflect>, Option<ReflectInterpolate>),
}

impl TrackValue {
	/// The value at `share` of the way to `other`, `None` where there is
	/// nothing between them.
	fn between(&self, other: &Self, share: f32) -> Option<Self> {
		match (self, other) {
			(Self::Attribute(from), Self::Attribute(to)) => from
				.try_interpolate_stable(to, share)
				.ok()
				.map(Self::Attribute),
			(Self::Angle(from), Self::Angle(to)) => {
				Some(Self::Angle(from + (to - from) * share))
			}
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
			TrackValue::Attribute(value) => Self::Attribute(value.into()),
			TrackValue::Angle(degrees) => Self::Field(Arc::new(
				Quat::from_rotation_z(degrees.to_radians()),
			)),
			TrackValue::Field(value, _) => Self::Field(value),
		}
	}
}

/// Reads the values of one address.
struct TrackReader<'a> {
	registry: &'a TypeRegistry,
	target: TimelineTarget,
}

impl TrackReader<'_> {
	fn read_base(&self, base: Option<&TimelineValue>) -> Result<TrackValue> {
		match (base, self.target) {
			(Some(value), _) => self.read(value),
			(None, TimelineTarget::Attribute) => TrackValue::Absent.xok(),
			(None, TimelineTarget::Field(_)) => {
				bevybail!("has no base, and only an attribute may be absent")
			}
		}
	}

	/// Both ends of a change, tried half way so that a failure is found here
	/// and never at a frame.
	fn read_ends(
		&self,
		from: &TimelineValue,
		to: &TimelineValue,
	) -> Result<(TrackValue, TrackValue)> {
		let ends = (self.read(from)?, self.read(to)?);
		if ends.0.between(&ends.1, 0.5).is_none() {
			bevybail!("has nothing between {from} and {to}");
		}
		ends.xok()
	}

	fn read(&self, value: &TimelineValue) -> Result<TrackValue> {
		match (value, self.target) {
			(TimelineValue::Value(value), TimelineTarget::Attribute) => {
				SvgValue::new(value.clone())
					.xmap(TrackValue::Attribute)
					.xok()
			}
			(TimelineValue::Angle(degrees), TimelineTarget::Field(type_id))
				if type_id == TypeId::of::<Quat>() =>
			{
				TrackValue::Angle(*degrees).xok()
			}
			(TimelineValue::Angle(_), _) => {
				bevybail!("is no rotation, so it cannot be {value}")
			}
			(TimelineValue::Value(inner), TimelineTarget::Field(type_id)) => {
				let reflected = reflect_value_ext::value_to_reflect(
					inner,
					Some(type_id),
					self.registry,
				)?
				.and_then(|value| self.concrete(type_id, value));
				let Some(reflected) = reflected else {
					let name = self
						.registry
						.get_type_info(type_id)
						.map(|info| info.type_path_table().short_path())
						.unwrap_or("an unregistered type");
					bevybail!("is `{name}`, which cannot be read from {value}");
				};
				TrackValue::Field(
					Arc::from(reflected),
					self.registry
						.get_type_data::<ReflectInterpolate>(type_id)
						.copied(),
				)
				.xok()
			}
		}
	}

	/// `value` as the type itself, where it was read as its parts.
	fn concrete(
		&self,
		type_id: TypeId,
		value: Box<dyn PartialReflect>,
	) -> Option<Box<dyn Reflect>> {
		match value.try_into_reflect() {
			Ok(value) => Some(value),
			Err(parts) => self
				.registry
				.get_type_data::<ReflectFromReflect>(type_id)?
				.from_reflect(parts.as_ref()),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use bevy::math::MismatchedUnitsError;
	use bevy::math::TryStableInterpolate;
	use core::any::TypeId;
	use core::f32::consts::FRAC_PI_2;
	use core::time::Duration;

	/// A value of every kind a timeline may change.
	#[derive(Default, Component, Reflect)]
	#[reflect(Default, Component)]
	struct Plant {
		number: f32,
		vec2: Vec2,
		vec3: Vec3,
		vec4: Vec4,
		quat: Quat,
		rot2: Rot2,
		color: Color,
		srgba: Srgba,
		linear: LinearRgba,
		laba: Laba,
		oklaba: Oklaba,
		okhsla: Okhsla,
		xyza: Xyza,
		#[cfg(feature = "ui")]
		paint: Paint,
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

	fn app() -> App {
		let mut app = App::new();
		app.add_plugins(VectorPlugin).register_type::<Plant>();
		app
	}

	/// The address of `path` within a [`Plant`].
	fn field(app: &App, path: &str) -> SceneAddress {
		let registry = app.world().resource::<AppTypeRegistry>().read();
		DefIds::default()
			.of(&registry, TypeId::of::<Plant>())
			.unwrap()
			.xmap(SceneAddress::of_component)
			.with_field(FieldPath::parse(path))
	}

	fn sampler(app: &App, timeline: &Timeline) -> Result<TimelineSampler> {
		TimelineSampler::new(
			timeline,
			&app.world().resource::<AppTypeRegistry>().read(),
			&DefIds::default(),
		)
	}

	/// `address` based on `from` and changed to `to` over a second.
	fn change(
		address: &SceneAddress,
		from: impl Into<TimelineValue>,
		to: impl Into<TimelineValue>,
	) -> Timeline {
		let from = from.into();
		let mut timeline = Timeline::default();
		timeline
			.insert_base(address.clone(), from.clone())
			.push_change(address.clone(), Segment::new(from, to.into()))
			.unwrap();
		timeline
	}

	/// A quarter of the way from `from` to `to` at a [`Plant`]'s `path`,
	/// each through the serde form a timeline stores.
	fn quarter<T: Clone + Reflect>(path: &str, from: T, to: T) -> T {
		let app = app();
		let address = field(&app, path);
		let store = |value: &T| {
			beet_core::prelude::reflect_value_ext::reflect_to_value(
				value,
				&app.world().resource::<AppTypeRegistry>().read(),
			)
			.unwrap()
		};
		sampler(&app, &change(&address, store(&from), store(&to)))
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
		quarter("color", Color::BLACK, Color::WHITE)
			.xpect_eq(Color::BLACK.mix(&Color::WHITE, 0.25));
		quarter("srgba", Srgba::BLACK, Srgba::WHITE)
			.red
			.xpect_close(0.25);
		quarter("linear", LinearRgba::BLACK, LinearRgba::WHITE)
			.red
			.xpect_close(0.25);
		quarter("laba", Laba::BLACK, Laba::WHITE)
			.lightness
			.xpect_close(0.25);
		quarter("oklaba", Oklaba::BLACK, Oklaba::WHITE)
			.lightness
			.xpect_close(0.25);
		quarter(
			"okhsla",
			Okhsla::new(0., 0., 0., 1.),
			Okhsla::new(0., 0., 1., 1.),
		)
		.lightness
		.xpect_close(0.25);
		quarter("xyza", Xyza::xyz(0., 0., 0.), Xyza::xyz(4., 0., 0.))
			.x
			.xpect_close(1.);
		#[cfg(feature = "ui")]
		quarter(
			"paint",
			Paint::parse("#000000").unwrap(),
			Paint::parse("#CCCCCC").unwrap(),
		)
		.to_string()
		.xpect_eq("#333333");
	}

	#[beet_core::test]
	fn steps_with_no_interpolation() {
		quarter("count", 1u32, 5).xpect_eq(5);
		quarter("name", "leaf".to_string(), "root".to_string())
			.xpect_eq("root");
		quarter("is_ripe", false, true).xpect_true();
	}

	#[beet_core::test]
	fn reaches_within_a_field() {
		quarter("vec3.y", 0f32, 4.).xpect_close(1.);
		quarter("seed.0", 0f32, 4.).xpect_close(1.);
		quarter("points.[1].x", 0f32, 4.).xpect_close(1.);
	}

	/// Before, within, between and after edits, two of them at one
	/// timestamp and one taking over from another.
	#[beet_core::test]
	fn samples_any_instant() {
		let app = app();
		let address = field(&app, "number");
		let number = |value: f32| TimelineValue::Value(value.into());
		let mut timeline = Timeline::default();
		timeline.insert_base(address.clone(), number(9.));
		for segment in [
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
		] {
			timeline.push_change(address.clone(), segment).unwrap();
		}
		let sampler = sampler(&app, &timeline).unwrap();
		// out of order, since a timeline seeks either way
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
			sampler
				.sample_address(&address, secs(time))
				.unwrap()
				.field::<f32>()
				.unwrap()
				.xpect_close(expected);
		}
	}

	#[beet_core::test]
	fn an_angle_passes_a_full_turn() {
		let app = app();
		let address = field(&app, "quat");
		let timeline = change(
			&address,
			TimelineValue::Angle(0.),
			TimelineValue::Angle(720.),
		);
		sampler(&app, &timeline)
			.unwrap()
			.sample_address(&address, secs(0.625))
			.unwrap()
			.field::<Quat>()
			.unwrap()
			// 450 degrees, a turn and a quarter
			.angle_between(Quat::from_rotation_z(450f32.to_radians()))
			.xpect_close_within(0., 1e-3);
	}

	#[beet_core::test]
	fn attributes_follow_their_table() {
		let address = SceneAddress::of_attribute("width");
		let mut timeline = Timeline::default();
		timeline
			.insert_base(address.clone(), None)
			.push_change(
				address.clone(),
				Segment::new(
					Value::str("0px").into(),
					Value::str("10px").into(),
				)
				.starting(secs(1.)),
			)
			.unwrap();
		let sampler = sampler(&app(), &timeline).unwrap();
		let sample = |time| match sampler.sample(secs(time)).next() {
			Some((_, SampledValue::Attribute(value))) => Some(value),
			_ => None,
		};
		sample(0.5).xpect_none();
		sample(1.5).xpect_eq(Some(Value::str("5px")));
		sample(2.).xpect_eq(Some(Value::str("10px")));
	}

	/// Everything wrong is named at once, with its address.
	#[beet_core::test]
	fn reports_every_failure() {
		let app = app();
		let mut timeline = Timeline::default();
		let mut add = |address: SceneAddress, from: TimelineValue, to| {
			timeline
				.insert_base(address.clone(), from.clone())
				.push_change(address, Segment::new(from, to))
				.unwrap();
		};
		add(
			field(&app, "depth"),
			value!({"Pixels": 1.}).into(),
			value!({"Percent": 2.}).into(),
		);
		add(
			SceneAddress::of_attribute("width"),
			Value::str("12px").into(),
			Value::str("50%").into(),
		);
		add(
			field(&app, "number"),
			TimelineValue::Angle(0.),
			TimelineValue::Angle(90.),
		);
		add(
			SceneAddress::of_attribute("rotate"),
			TimelineValue::Angle(0.),
			TimelineValue::Angle(90.),
		);
		add(
			field(&app, "vec2"),
			value!([0., 0.]).into(),
			Value::str("far").into(),
		);
		add(
			field(&app, "flower.petals"),
			Value::from(0.).into(),
			Value::from(1.).into(),
		);
		add(
			SceneAddress::of_component(
				DefId::parse("com.example.garden#weed").unwrap(),
			),
			Value::from(0.).into(),
			Value::from(1.).into(),
		);
		let error = sampler(&app, &timeline).err().unwrap().to_string();
		for expected in [
			"#plant.depth` at 0ns has nothing between",
			"`@width` at 0ns has nothing between `12px` and `50%`",
			"#plant.number` is no rotation, so it cannot be `0` degrees",
			"`@rotate` is no rotation",
			"#plant.vec2` at 0ns is `Vec2`, which cannot be read from `far`",
			"points at `flower`, which `Plant` has not",
			"#weed` points at a component nothing registers",
		] {
			error.as_str().xpect_contains(expected);
		}
	}

	#[beet_core::test]
	fn only_an_attribute_may_be_absent() {
		let app = app();
		let mut timeline = Timeline::default();
		timeline.insert_base(field(&app, "number"), None);
		sampler(&app, &timeline)
			.err()
			.unwrap()
			.to_string()
			.xpect_contains("only an attribute may be absent");
	}
}
