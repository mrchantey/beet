//! [`Change`], one change a timeline makes to a picture as written, and
//! [`ChangeReader`], which reads each from the timeline's tracks.
use super::*;
use crate::prelude::*;
use core::any::TypeId;
use core::time::Duration;

/// One change of one thing a picture writes, from one set or ease of its
/// timeline: an attribute or the text of an element, or one level of a
/// shape's transform.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Change {
	/// The element changed.
	pub element: ChangedElement,
	/// What of it changes.
	pub level: ChangeLevel,
	/// When the change begins.
	pub start: Duration,
	/// How long it runs, zero for a set.
	pub duration: Duration,
	/// What it passes through.
	pub curve: ChangeCurve,
}

/// The element a [`Change`] is of, matched against a picture's elements by
/// its place where the scene keys it, else by its identity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChangedElement {
	/// Its identity as the change begins ([`PictureElement::identity`]).
	pub identity: SmolStr,
	/// Its place in the scene, `None` for one the scene never keyed.
	pub place: Option<SceneAddress>,
}

/// What of an element a [`Change`] changes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ChangeLevel {
	/// An attribute, by name.
	Attribute(SmolStr),
	/// Its text.
	Text,
	/// A shape's translation, its placement included.
	Translate,
	/// A shape's turn about Z in degrees.
	Rotate,
	/// A shape's skew along X in degrees, where a turn off Z is sampled
	/// densely.
	Skew,
	/// A shape's scale.
	Scale,
}

/// The values a [`Change`] passes through, each as svg writes it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ChangeCurve {
	/// The value from the change's start on.
	Set(String),
	/// Eased through `values`, one at each of `times`, a share of the
	/// change's duration from zero to one, a bezier between each two where
	/// `splines` holds one, else straight.
	Ease {
		times: Vec<f32>,
		values: Vec<String>,
		splines: Option<Vec<[Vec2; 2]>>,
	},
	/// Each of `values` from its share of `times` until the next, the last
	/// held at the end.
	Steps {
		times: Vec<f32>,
		values: Vec<String>,
	},
	/// From `from` to `to`, its progress `ease` whole, a jump css says as one
	/// `steps()`: only for a value moving as its progress does, ie a level of
	/// a shape's transform.
	Timed {
		from: String,
		to: String,
		ease: EaseFunction,
	},
}

impl ChangeCurve {
	/// This curve with each value `map` answers for it, in order.
	///
	/// # Errors
	/// Errors where `map` errors for a value.
	pub fn try_map(
		&self,
		mut map: impl FnMut(&str) -> Result<String>,
	) -> Result<Self> {
		let mut values = |values: &[String]| {
			values
				.iter()
				.map(|value| map(value))
				.collect::<Result<Vec<_>>>()
		};
		match self {
			Self::Set(value) => {
				Self::Set(values(core::slice::from_ref(value))?.remove(0))
			}
			Self::Ease {
				times,
				values: held,
				splines,
			} => Self::Ease {
				times: times.clone(),
				values: values(held)?,
				splines: splines.clone(),
			},
			Self::Steps {
				times,
				values: held,
			} => Self::Steps {
				times: times.clone(),
				values: values(held)?,
			},
			Self::Timed { from, to, ease } => {
				let mut mapped = values(&[from.clone(), to.clone()])?;
				let to = mapped.remove(1);
				Self::Timed {
					from: mapped.remove(0),
					to,
					ease: *ease,
				}
			}
		}
		.xok()
	}
}

impl Change {
	/// When it is over.
	pub fn end(&self) -> Duration { self.start + self.duration }

	/// Whether it changes anything between `start` and `end`, the span an
	/// element is shown for, `None` for the end of the timeline. A change over
	/// by `start` is held in the element as first shown.
	pub fn overlaps(&self, start: Duration, end: Option<Duration>) -> bool {
		let before_end = end.is_none_or(|end| self.start < end);
		let after_start = match self.duration.is_zero() {
			true => self.start >= start,
			false => self.end() > start,
		};
		before_end && after_start
	}

	/// Whether it changes `element`, by its place where the scene keys it.
	pub fn is_of(&self, element: &PictureElement) -> bool {
		match &element.place {
			Some(place) => self.element.place.as_ref() == Some(place),
			None => self.element.identity == element.identity,
		}
	}
}

/// Every change of a picture in the order they begin, read by the element
/// each changes, which each form's writer shares.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChangeList<'a>(pub &'a [Change]);

impl<'a> ChangeList<'a> {
	/// Whether it holds no change.
	pub fn is_empty(self) -> bool { self.0.is_empty() }

	/// Each change of `element` between `start` and `end`.
	pub fn of(
		self,
		element: &'a PictureElement,
		start: Duration,
		end: Option<Duration>,
	) -> impl Iterator<Item = &'a Change> {
		self.0.iter().filter(move |change| {
			change.is_of(element) && change.overlaps(start, end)
		})
	}

	/// The texts `element` shows, each with the span it is shown for: its
	/// own alone where no change sets its text, since neither SMIL nor css
	/// changes text.
	pub fn texts(
		self,
		element: &UnionElement,
	) -> Vec<(Option<SmolStr>, Duration, Option<Duration>)> {
		let mut texts = vec![(None, element.start, element.end)];
		for change in self
			.of(&element.element, element.start, element.end)
			.filter(|change| change.level == ChangeLevel::Text)
		{
			let ChangeCurve::Set(text) = &change.curve else {
				continue;
			};
			let Some(last) = texts.last_mut() else {
				continue;
			};
			match last.1 == change.start {
				// a text set as the element is first shown replaces it
				true => last.0 = Some(text.as_str().into()),
				false => {
					last.2 = Some(change.start);
					texts.push((
						Some(text.as_str().into()),
						change.start,
						element.end,
					));
				}
			}
		}
		texts
	}
}

/// Where a change is read from the picture as written: the shares of its
/// duration it is read at, and how it is shaped between them.
#[derive(Debug, Clone, PartialEq)]
enum Knots {
	/// A set, read at its start.
	Set,
	/// An ease, read at each knot of its spline.
	Ease {
		times: Vec<f32>,
		splines: Option<Vec<[Vec2; 2]>>,
	},
	/// An ease that jumps, read within each step and at its end.
	Steps { times: Vec<f32>, reads: Vec<f32> },
	/// An ease that jumps read at its ends alone, its progress the ease
	/// whole.
	Timed(EaseFunction),
}

impl Knots {
	/// The knots of `segment` as `animation` reads a level of a shape's
	/// transform, which moves as its progress does: as a derived value's,
	/// except a jump in css, which says it whole as one `steps()`.
	///
	/// # Errors
	/// Errors where the ease is a step count of zero.
	fn of_level(
		segment: &Segment<Value>,
		animation: SvgAnimation,
	) -> Result<Self> {
		let jumps = Self::steps_of(segment.ease)?.is_some();
		match (animation, jumps && !segment.duration.is_zero()) {
			(SvgAnimation::Css, true) => Self::Timed(segment.ease).xok(),
			_ => Self::of_derived(segment, animation),
		}
	}

	/// The knots of `segment` as `animation` reads a value the picture
	/// derives from it, which need not move as its progress does: its ease
	/// as bezier pieces, each control within zero to one for SMIL and free
	/// for css.
	///
	/// # Errors
	/// Errors where the ease is a step count of zero.
	fn of_derived(
		segment: &Segment<Value>,
		animation: SvgAnimation,
	) -> Result<Self> {
		let fit = match animation {
			SvgAnimation::Smil => EaseFit::unit(),
			SvgAnimation::Css => EaseFit::free(),
		};
		Self::of(segment, &fit)
	}

	/// The count of steps `ease` jumps in, `None` for an ease that does not.
	///
	/// # Errors
	/// Errors where the ease is a step count of zero.
	fn steps_of(ease: EaseFunction) -> Result<Option<usize>> {
		match ease {
			EaseFunction::Steps(0, _) => {
				bevybail!("eases in no steps, which says no value")
			}
			EaseFunction::Steps(count, _) => Some(count).xok(),
			_ => None.xok(),
		}
	}

	/// The knots of `segment`: its ease as bezier pieces fitted by `fit`, a
	/// straight ease as no spline, and an ease that jumps as its steps.
	///
	/// # Errors
	/// Errors where the ease is a step count of zero.
	fn of(segment: &Segment<Value>, fit: &EaseFit) -> Result<Self> {
		if segment.duration.is_zero() {
			return Self::Set.xok();
		}
		if let Some(count) = Self::steps_of(segment.ease)? {
			let count = count as f32;
			let times = (0..count as usize)
				.map(|step| step as f32 / count)
				.chain([1.])
				.collect::<Vec<_>>();
			// the value within each step, then at the end
			let reads = (0..count as usize)
				.map(|step| (step as f32 + 0.5) / count)
				.chain([1.])
				.collect();
			return Self::Steps { times, reads }.xok();
		}
		let spline = EaseSpline::of_ease(segment.ease, fit)?;
		match spline.is_linear() {
			true => Self::Ease {
				times: vec![0., 1.],
				splines: None,
			},
			false => Self::Ease {
				times: spline.knots().map(|knot| knot.time).collect(),
				splines: Some(
					spline
						.pieces()
						.iter()
						.map(|piece| piece.controls)
						.collect(),
				),
			},
		}
		.xok()
	}

	/// The shares of the duration the change is read at.
	fn reads(&self) -> Vec<f32> {
		match self {
			Self::Set => vec![0.],
			Self::Ease { times, .. } => times.clone(),
			Self::Steps { reads, .. } => reads.clone(),
			Self::Timed(_) => vec![0., 1.],
		}
	}

	/// The curve through `values`, one read at each of [`Self::reads`], a
	/// set where they never change.
	fn curve(&self, values: Vec<String>) -> ChangeCurve {
		let last = values.last().cloned().unwrap_or_default();
		if values.iter().all(|value| *value == last) {
			return ChangeCurve::Set(last);
		}
		match self {
			Self::Set => ChangeCurve::Set(last),
			Self::Ease { times, splines } => ChangeCurve::Ease {
				times: times.clone(),
				values,
				splines: splines.clone(),
			},
			Self::Steps { times, .. } => ChangeCurve::Steps {
				times: times.clone(),
				values,
			},
			Self::Timed(ease) => ChangeCurve::Timed {
				from: values.first().cloned().unwrap_or_default(),
				to: last,
				ease: *ease,
			},
		}
	}
}

/// Reads every change a timeline makes to a picture as written, from each
/// set and ease of its tracks. A shape's transform is read as arithmetic, a
/// level of it at a time, so a turn passes a full turn. Anything else is
/// read by showing the picture as the change begins and writing the changed
/// value at each knot of its ease, so whatever an attribute is derived from
/// it, ie a radius into `r`, is read as written, then the value there before
/// is written back.
pub(crate) struct ChangeReader<'a> {
	picture: &'a TimelinePicture,
	baked: &'a BakedSite,
	/// The form the changes are written in.
	animation: SvgAnimation,
	types: SampleTypes,
	/// Each shape whose turn or scale changes, read densely once every
	/// change is read where it turns off Z.
	off_z: Vec<OffZ>,
}

/// One segment of a track being read.
struct TrackSegment<'s> {
	/// The track's address, a part of a value where it names one.
	address: &'s SceneAddress,
	/// The address of the whole value, ie `Transform` for `Transform.rotation:z`.
	whole: SceneAddress,
	/// The segment.
	segment: &'s Segment<Value>,
}

/// A shape turning off Z, or one that may: its transform's address and the
/// spans its turn or scale changes over.
struct OffZ {
	element: ChangedElement,
	/// Its `Transform`, whole.
	address: SceneAddress,
	/// When its turn or scale changes, each a start and an end.
	spans: Vec<(Duration, Duration)>,
	/// Whether a turn of it leaves Z.
	is_off_z: bool,
}

impl<'a> ChangeReader<'a> {
	/// The longest step between two dense reads, near a frame.
	const DENSE_STEP: Duration = Duration::from_millis(16);

	/// Every change `picture`'s timeline makes to it as `animation` writes
	/// it, `world` left showing whatever instant it last read.
	///
	/// # Errors
	/// Errors naming the change where its target cannot be found or written,
	/// an ease runs between theme tones in SMIL, or it removes an attribute.
	pub fn read(
		picture: &TimelinePicture,
		world: &mut World,
		animation: SvgAnimation,
	) -> Result<Vec<Change>> {
		let Some(baked) = picture.baked() else {
			return Ok(Vec::new());
		};
		let mut reader = ChangeReader {
			picture,
			baked,
			animation,
			types: SampleTypes::of(world),
			off_z: default(),
		};
		let mut tracks = Vec::new();
		Self::tracks(&baked.sampler, &[], &mut tracks);
		let mut changes = Vec::new();
		for (address, segments) in tracks {
			for segment in segments {
				reader
					.segment(world, &address, &segment, &mut changes)
					.map_err(|err| {
						bevyhow!(
							"the change of `{address}` at {:?} cannot be \
							 animated: {err}",
							segment.start
						)
					})?;
			}
		}
		reader.read_off_z(&mut changes)?;
		changes.sort_by_key(|change| change.start);
		changes.xok()
	}

	/// Every track of `sampler` and the instances it enters, each address
	/// placed from the scene's root, `prefix` the instances entered.
	fn tracks(
		sampler: &TimelineSampler,
		prefix: &[EntityKey],
		out: &mut Vec<(SceneAddress, Vec<Segment<Value>>)>,
	) {
		for (address, segments) in sampler.tracks() {
			let place = prefix
				.iter()
				.chain(address.place().iter())
				.cloned()
				.collect::<Vec<_>>();
			out.push((address.clone().with_place(place), segments.to_vec()));
		}
		for (key, instance) in sampler.instances() {
			let prefix =
				prefix.iter().chain([key]).cloned().collect::<Vec<_>>();
			Self::tracks(instance, &prefix, out);
		}
	}

	/// The changes `segment` of `address` makes, into `out`.
	fn segment(
		&mut self,
		world: &mut World,
		address: &SceneAddress,
		segment: &Segment<Value>,
		out: &mut Vec<Change>,
	) -> Result {
		let track = TrackSegment {
			address,
			whole: address.clone().without_view_part(),
			segment,
		};
		self.picture.show(world, segment.start)?;
		let target =
			AddressTarget::resolve(world, self.baked.site, &track.whole)?;
		let entity = target.entity();
		let view = self.picture.view();
		let tree = PictureTree::read(
			world,
			view,
			Some(self.baked.site),
			self.animation.paints(),
		)?;
		// a change to what the picture does not draw, ie a sound's gain
		let Some(element) = tree.find(entity) else {
			return Ok(());
		};
		let changed = ChangedElement {
			identity: element.identity.clone(),
			place: element.place.clone(),
		};
		if self.is_transform(&track.whole)? {
			let Some(transform) = element.transform else {
				// only a shape writes its transform
				return Ok(());
			};
			if entity == view {
				bevybail!("turns the outermost `<svg>`, which never moves");
			}
			return self.transform(&track, transform, changed, out);
		}
		self.probe(world, &track, target, changed, out)
	}

	/// Whether `address` names a [`Transform`] or a field of one.
	fn is_transform(&self, address: &SceneAddress) -> Result<bool> {
		let Some(component) = address.component() else {
			return Ok(false);
		};
		let registry = self.types.registry();
		let registration = AddressTarget::registration(
			component,
			&registry,
			self.types.def_ids(),
		)?;
		(registration.type_id() == TypeId::of::<Transform>()).xok()
	}

	/// The changes `segment` makes to a shape's transform, each level read as
	/// arithmetic: its translation with its placement, its turn about Z as an
	/// angle passing a full turn, and its scale. A turn off Z is read densely
	/// once every change is read.
	fn transform(
		&mut self,
		track: &TrackSegment,
		transform: ShapeTransform,
		changed: ChangedElement,
		out: &mut Vec<Change>,
	) -> Result {
		let (address, whole, segment) =
			(track.address, &track.whole, track.segment);
		let knots = Knots::of_level(segment, self.animation)?;
		// an ease timed whole is read at its ends unshaped, its writer
		// shaping it, so a jump at its start is never taken twice
		let tracks = match knots {
			Knots::Timed(_) => self.tracks_of(&TrackSegment {
				address,
				whole: whole.clone(),
				segment: &Segment {
					ease: EaseFunction::Linear,
					..segment.clone()
				},
			})?,
			_ => self.tracks_of(track)?,
		};
		let field = address.field().to_string();
		let levels: &[ChangeLevel] = match field.as_str() {
			"" => &[
				ChangeLevel::Translate,
				ChangeLevel::Rotate,
				ChangeLevel::Scale,
			],
			"translation" => &[ChangeLevel::Translate],
			"rotation" => &[ChangeLevel::Rotate],
			"scale" => &[ChangeLevel::Scale],
			other => {
				bevybail!("names `Transform.{other}`, which draws nothing")
			}
		};
		let times = knots
			.reads()
			.into_iter()
			.map(|share| segment.start + segment.duration.mul_f32(share))
			.collect::<Vec<_>>();
		// the whole transform at each read
		let reads = times
			.iter()
			.map(|time| {
				Self::transform_at(
					&field,
					tracks.sample_address(whole, *time),
					transform.transform,
				)
				.ok_or_else(|| bevyhow!("holds no transform part way"))
			})
			.collect::<Result<Vec<_>>>()?;
		let turns_or_scales = levels.iter().any(|level| {
			matches!(level, ChangeLevel::Rotate | ChangeLevel::Scale)
		});
		if turns_or_scales {
			let index = match self
				.off_z
				.iter()
				.position(|held| held.element.identity == changed.identity)
			{
				Some(index) => index,
				None => {
					self.off_z.push(OffZ {
						element: changed.clone(),
						address: whole.clone().with_field(FieldPath::default()),
						spans: Vec::new(),
						is_off_z: false,
					});
					self.off_z.len() - 1
				}
			};
			let entry = &mut self.off_z[index];
			entry.spans.push((segment.start, segment.end()));
			let off_z =
				reads.iter().chain([&transform.transform]).any(|read| {
					ShapeElement::angle_about_z(read.rotation).is_none()
				});
			entry.is_off_z |= off_z;
		}
		for level in levels {
			let values = match level {
				ChangeLevel::Translate => reads
					.iter()
					.map(|read| {
						SvgNumber::pair(
							transform.placed + read.translation.truncate(),
						)
					})
					.collect(),
				ChangeLevel::Scale => reads
					.iter()
					.map(|read| SvgNumber::scale(read.scale.truncate()))
					.collect(),
				_ => match self.angles(address, &tracks, &times, &reads) {
					Some(angles) => {
						angles.into_iter().map(SvgNumber::of).collect()
					}
					// a turn off Z is read densely
					None => continue,
				},
			};
			out.push(Change {
				element: changed.clone(),
				level: level.clone(),
				start: segment.start,
				duration: segment.duration,
				curve: match knots.curve(values) {
					// a level always takes over another change of it
					ChangeCurve::Set(value) if !segment.duration.is_zero() => {
						ChangeCurve::Ease {
							times: vec![0., 1.],
							values: vec![value.clone(), value],
							splines: None,
						}
					}
					curve => curve,
				},
			});
		}
		Ok(())
	}

	/// `field` of a transform holding `value`, the rest of it `held`.
	fn transform_at(
		field: &str,
		value: Option<SampledValue>,
		held: Transform,
	) -> Option<Transform> {
		let value = value?;
		let mut read = held;
		match field {
			"" => return value.field::<Transform>(),
			"translation" => read.translation = value.field::<Vec3>()?,
			"rotation" => read.rotation = value.field::<Quat>()?,
			_ => read.scale = value.field::<Vec3>()?,
		}
		Some(read)
	}

	/// The turn about Z at each of `times` in degrees, each as near the one
	/// before as a turn allows, a part's angle as eased so it passes a full
	/// turn: `None` where any read turns off Z.
	fn angles(
		&self,
		address: &SceneAddress,
		tracks: &TrackMap<SceneAddress>,
		times: &[Duration],
		reads: &[Transform],
	) -> Option<Vec<f32>> {
		let mut angles = Vec::with_capacity(reads.len());
		for (time, read) in times.iter().zip(reads) {
			let about_z = ShapeElement::angle_about_z(read.rotation)?;
			let angle = match address.view_part().as_deref() {
				Some("z") => tracks
					.sample_address(address, *time)
					.and_then(|value| value.field::<f32>())
					.unwrap_or(about_z),
				_ => match angles.last() {
					Some(last) => Self::nearest_turn(about_z, *last),
					None => about_z,
				},
			};
			angles.push(angle);
		}
		angles.xsome()
	}

	/// `angle` plus whole turns, as near `to` as it can be.
	fn nearest_turn(angle: f32, to: f32) -> f32 {
		angle + 360. * bevy::math::ops::round((to - angle) / 360.)
	}

	/// The changes `segment` makes to what an element writes, read by
	/// writing the changed value at each knot and reading the element, then
	/// writing back the value there before.
	fn probe(
		&self,
		world: &mut World,
		track: &TrackSegment,
		target: AddressTarget,
		changed: ChangedElement,
		out: &mut Vec<Change>,
	) -> Result {
		let (whole, segment) = (&track.whole, track.segment);
		let entity = target.entity();
		if self.animation == SvgAnimation::Smil
			&& !segment.duration.is_zero()
			&& [&segment.from, &segment.to]
				.into_iter()
				.any(Self::is_themed)
		{
			bevybail!(
				"eases between theme tones, `{}` to `{}`, which SMIL cannot \
				 follow, Chromium painting such a tween black: write the css \
				 form (`SvgAnimation::Css`), which follows a theme",
				segment.from,
				segment.to
			);
		}
		let knots = Knots::of_derived(segment, self.animation)?;
		let tracks = self.tracks_of(track)?;
		let before = target.read(world)?;
		// the value just before the change, then at each knot
		let mut values = Vec::new();
		if !segment.start.is_zero() {
			let previous = segment.start - Duration::from_nanos(1);
			let held = self.baked.sampler.sample(previous)?.value(whole);
			values.push(self.sampled(whole, held.as_ref())?);
		}
		for share in knots.reads() {
			let time = segment.start + segment.duration.mul_f32(share);
			values.push(
				tracks
					.sample_address(whole, time)
					.ok_or_else(|| bevyhow!("holds no value part way"))?,
			);
		}
		let is_root = entity == self.picture.view();
		let mut written = Vec::with_capacity(values.len());
		for value in values {
			// an attribute absent is read by leaving it out, since removing
			// it would despawn the entity the shown body keys
			let absent = match (&target, &value) {
				(AddressTarget::Attribute(attribute), SampledValue::Absent) => {
					Some(attribute.name.clone())
				}
				_ => {
					target.write(world, value)?;
					self.picture.sync(world);
					None
				}
			};
			let mut element = PictureTree::element(
				world,
				entity,
				is_root,
				self.animation.paints(),
			)?;
			if let Some(name) = absent {
				element.attributes.retain(|(key, _)| *key != name);
			}
			written.push(element);
		}
		target.write(world, self.sampled(whole, before.as_ref())?)?;
		self.picture.sync(world);

		// each attribute and the text the change moves
		let is_shape = written[0].transform.is_some();
		let mut names = Vec::<SmolStr>::new();
		for (name, _) in written.iter().flat_map(|element| &element.attributes)
		{
			let skipped = name == "class" || (is_shape && name == "transform");
			if !skipped && !names.contains(name) {
				names.push(name.clone());
			}
		}
		let reads = match segment.start.is_zero() {
			true => &written[..],
			false => &written[1..],
		};
		for name in names {
			let held = written
				.iter()
				.map(|element| {
					element
						.attributes
						.iter()
						.find(|(key, _)| *key == name)
						.map(|(_, value)| value.clone())
				})
				.collect::<Vec<_>>();
			if held.iter().all(|value| *value == held[0]) {
				continue;
			}
			let values = reads
				.iter()
				.map(|element| {
					element
						.attributes
						.iter()
						.find(|(key, _)| *key == name)
						.map(|(_, value)| value.clone())
				})
				.collect::<Option<Vec<_>>>()
				.ok_or_else(|| {
					bevyhow!("removes `{name}`, which an animated svg cannot")
				})?;
			out.push(Change {
				element: changed.clone(),
				level: ChangeLevel::Attribute(name),
				start: segment.start,
				duration: segment.duration,
				curve: knots.curve(values),
			});
		}
		let texts =
			written.iter().map(PictureElement::text).collect::<Vec<_>>();
		if texts.iter().any(|text| *text != texts[0]) {
			out.push(Change {
				element: changed,
				level: ChangeLevel::Text,
				start: segment.start,
				duration: Duration::ZERO,
				curve: ChangeCurve::Set(
					texts.last().cloned().unwrap_or_default(),
				),
			});
		}
		Ok(())
	}

	/// Whether `value` names a theme's tone, a design token or a css
	/// variable, which only the page it is shown on knows.
	fn is_themed(value: &Value) -> bool {
		let text = value.to_string();
		["$token:", "var(", "color-mix("]
			.iter()
			.any(|marker| text.contains(marker))
	}

	/// A track of `track`'s whole value, from its value as the segment begins,
	/// with the segment on it as the change of its address.
	fn tracks_of(
		&self,
		track: &TrackSegment,
	) -> Result<TrackMap<SceneAddress>> {
		let TrackSegment {
			address,
			whole,
			segment,
		} = track;
		let base = self.baked.sampler.sample(segment.start)?.value(whole);
		let mut tracks = TrackMap::default();
		tracks
			.insert_base(whole.clone(), base.as_ref(), &self.types)?
			.push(address, (*segment).clone(), &self.types)?;
		tracks.xok()
	}

	/// `value`, the stored form of `whole`, as its type reads it.
	fn sampled(
		&self,
		whole: &SceneAddress,
		value: Option<&Value>,
	) -> Result<SampledValue> {
		let mut tracks = TrackMap::default();
		tracks.insert_base(whole.clone(), value, &self.types)?;
		tracks
			.sample_address(whole, Duration::ZERO)
			.ok_or_else(|| bevyhow!("holds no value"))
	}

	/// Replaces the turn and scale of each shape turning off Z with its
	/// transform read densely over each span they change in, as a turn, a
	/// skew and a scale, since SMIL has no matrix to ease.
	fn read_off_z(&self, changes: &mut Vec<Change>) -> Result {
		for off_z in self.off_z.iter().filter(|off_z| off_z.is_off_z) {
			changes.retain(|change| {
				change.element.identity != off_z.element.identity
					|| !matches!(
						change.level,
						ChangeLevel::Rotate | ChangeLevel::Scale
					)
			});
			for (start, end) in Self::merged(&off_z.spans) {
				changes.extend(self.dense(off_z, start, end)?);
			}
		}
		Ok(())
	}

	/// `spans` sorted, those touching merged.
	fn merged(spans: &[(Duration, Duration)]) -> Vec<(Duration, Duration)> {
		let mut spans = spans.to_vec();
		spans.sort();
		let mut merged = Vec::<(Duration, Duration)>::new();
		for (start, end) in spans {
			match merged.last_mut() {
				Some(last) if start <= last.1 => last.1 = last.1.max(end),
				_ => merged.push((start, end)),
			}
		}
		merged
	}

	/// The turn, skew and scale of `off_z` from `start` to `end`, read every
	/// [`Self::DENSE_STEP`] at most.
	fn dense(
		&self,
		off_z: &OffZ,
		start: Duration,
		end: Duration,
	) -> Result<Vec<Change>> {
		let span = end - start;
		let steps =
			span.as_nanos().div_ceil(Self::DENSE_STEP.as_nanos()).max(1) as u32;
		let mut times = Vec::new();
		let (mut angles, mut skews, mut scales) =
			(Vec::<f32>::new(), Vec::new(), Vec::new());
		for step in 0..=steps {
			let share = step as f32 / steps as f32;
			let transform = self
				.baked
				.sampler
				.sample(start + span.mul_f32(share))?
				.read::<Transform>(&off_z.address, &self.types)?
				.unwrap_or_default();
			let parts = LinearParts::of(ShapeElement::projection(&transform));
			let angle = match angles.last() {
				Some(last) => Self::nearest_turn(parts.angle, *last),
				None => parts.angle,
			};
			times.push(share);
			angles.push(angle);
			skews.push(SvgNumber::of(parts.skew));
			scales.push(SvgNumber::scale(parts.scale));
			if span.is_zero() {
				break;
			}
		}
		let curve = |values: Vec<String>| match span.is_zero() {
			true => {
				ChangeCurve::Set(values.last().cloned().unwrap_or_default())
			}
			false => ChangeCurve::Ease {
				times: times.clone(),
				values,
				splines: None,
			},
		};
		[
			(
				ChangeLevel::Rotate,
				angles.into_iter().map(SvgNumber::of).collect(),
			),
			(ChangeLevel::Skew, skews),
			(ChangeLevel::Scale, scales),
		]
		.into_iter()
		.map(|(level, values)| Change {
			element: off_z.element.clone(),
			level,
			start,
			duration: span,
			curve: curve(values),
		})
		.collect::<Vec<_>>()
		.xok()
	}
}

/// A plane's linear map as a turn, then a skew along X, then a scale, the
/// three levels SMIL eases a turn off Z by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LinearParts {
	/// The turn in degrees.
	pub angle: f32,
	/// The skew along X in degrees.
	pub skew: f32,
	/// The scale along each axis.
	pub scale: Vec2,
}

impl LinearParts {
	/// Below this an axis has collapsed.
	const EPSILON: f32 = 1e-6;

	/// `linear` as `rotate(angle) skewX(skew) scale(scale)`.
	pub fn of(linear: Mat2) -> Self {
		let (x_axis, y_axis) = (linear.x_axis, linear.y_axis);
		let scale_x = x_axis.length();
		if scale_x < Self::EPSILON {
			// the x axis collapsed: no turn, the y axis a skew and a scale
			let skew = match y_axis.y.abs() > Self::EPSILON {
				true => (y_axis.x / y_axis.y).atan().to_degrees(),
				false => 0.,
			};
			return Self {
				angle: 0.,
				skew,
				scale: Vec2::new(0., y_axis.y),
			};
		}
		let (cos, sin) = (x_axis.x / scale_x, x_axis.y / scale_x);
		// the y axis with the turn undone
		let along = cos * y_axis.x + sin * y_axis.y;
		let scale_y = -sin * y_axis.x + cos * y_axis.y;
		let skew = match scale_y.abs() > Self::EPSILON {
			true => (along / scale_y).atan().to_degrees(),
			false => 0.,
		};
		Self {
			angle: sin.atan2(cos).to_degrees(),
			skew,
			scale: Vec2::new(scale_x, scale_y),
		}
	}
}
