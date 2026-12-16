//! [`TimelineSampler`], a [`Timeline`] at any instant over the scene it was
//! made against, and [`TimelineSample`], one instant of it.
use super::track_map::TrackReader;
use super::track_map::TrackValue;
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::platform::hash::FixedHasher;
use bevy::prelude::ReflectDefault;
use bevy::reflect::FromReflect;
use bevy::reflect::TypeRegistry;
use core::time::Duration;
use indexmap::IndexMap;

/// The scene bodies a [`Timeline`] is sampled over: the body of its
/// document, and of every document an instance it enters shows, by the
/// document that instance names. A bake collects them as it runs, and an
/// edit history holds the one it edits.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct TimelineBodies {
	/// The body of the timeline's document.
	scene: SceneBody,
	/// The body of each document an instance it enters shows.
	documents: HashMap<DocPath, SceneBody>,
}

impl TimelineBodies {
	/// A timeline over `scene` alone, entering no instance.
	pub fn new(scene: SceneBody) -> Self {
		Self {
			scene,
			documents: default(),
		}
	}

	/// These bodies with `body`, the scene of `document`, which an
	/// instance the timeline enters shows.
	pub fn with_document(mut self, document: DocPath, body: SceneBody) -> Self {
		self.insert_document(document, body);
		self
	}

	/// Holds `body` as the scene of `document`.
	pub fn insert_document(
		&mut self,
		document: DocPath,
		body: SceneBody,
	) -> &mut Self {
		self.documents.insert(document, body);
		self
	}

	/// Holds `bodies`, those of an instance showing `document` the timeline
	/// enters, ie one a run spawned: its scene as `document`'s, and every
	/// document it enters in turn.
	pub fn insert_instance(
		&mut self,
		document: DocPath,
		bodies: TimelineBodies,
	) -> &mut Self {
		self.documents.extend(bodies.documents);
		self.insert_document(document, bodies.scene)
	}

	/// The body of the timeline's document.
	pub fn scene(&self) -> &SceneBody { &self.scene }

	/// The body of `document`, where held.
	pub fn document(&self, document: &DocPath) -> Option<&SceneBody> {
		self.documents.get(document)
	}
}

/// A [`Timeline`] at one instant: its scene with every edit begun by then
/// applied, a value eased that far.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineSample {
	/// The scene's body at that instant.
	pub body: SceneBody,
	/// Each instance the body shows that the timeline enters, by its key,
	/// sampled over its own document.
	pub instances: Vec<(EntityKey, TimelineSample)>,
}

/// A [`Timeline`] sampled at any instant over the scene it was made against,
/// as [`TimelineBodies`] hold it, computed with no world and nothing run.
///
/// Every edit is read once as it is built: an ease's ends as the type of its
/// target into a [`Segment`], so a value is arithmetic, and every target
/// checked against the scene as the edits before it leave it, so a sample
/// never fails on what the timeline holds. A sample is the scene with each
/// edit begun by its instant applied in the order it was made, a patch as
/// [`ResolvedScene`] applies its op, a set merged into its component by the
/// component's schema, a component the entity lacks created as a patch
/// creates one, and an ease set to its value at that instant. So seeking
/// back is computing forward from the scene, and a body is kept every
/// [`Self::KEEP_EVERY`] edits, so a seek replays at most that many.
///
/// An attribute, `place/@name`, is that element's attribute entity, inserted
/// where absent and removed by a remove. A field view's part, ie
/// `Transform.rotation:z`, is eased as its own angle, never wrapped, and
/// composed with the whole field as the body holds it then. An edit whose
/// place enters an instance, `logo/Instance.0>bottom/..`, is sampled over the
/// document that instance shows, a level at a time. A call means nothing to
/// sampling, which calls nothing.
///
/// ```
/// # use beet_scene::prelude::*;
/// # use beet_core::prelude::*;
/// # use core::time::Duration;
/// let world = TimelinePlugin::world();
/// let width = SceneAddress::parse("leaf/@width", AddressRoot::Compiled).unwrap();
/// let mut scene = SceneBody::default();
/// scene.entities.insert(EntityKey::parse("leaf").unwrap(), default());
/// let mut timeline = Timeline::default();
/// timeline.push(Duration::from_secs(1), TimelineEdit::Patch {
/// 	target: width.clone(),
/// 	op: PatchOp::Set(Value::str("10")),
/// });
/// let sampler = TimelineSampler::new(
/// 	&timeline,
/// 	&TimelineBodies::new(scene),
/// 	&SampleTypes::of(&world),
/// )
/// .unwrap();
/// let value = |secs| sampler.sample(Duration::from_secs(secs)).unwrap().value(&width);
/// value(0).xpect_none();
/// value(1).xpect_eq(Some(Value::str("10")));
/// ```
pub struct TimelineSampler {
	/// The body sampled over.
	scene: SceneBody,
	/// What its values are read as.
	types: SampleTypes,
	/// Its edits within the scene, in the order they were made.
	edits: Vec<SampledEdit>,
	/// Bodies kept part way, each with every edit before its own applied.
	kept: Vec<KeptBody>,
	/// The edits entering each instance, by its key, over its document.
	instances: Vec<(EntityKey, TimelineSampler)>,
	/// Each value's sets and eases, in order.
	tracks: IndexMap<SceneAddress, Vec<Segment<Value>>, FixedHasher>,
}

/// One edit of a [`TimelineSampler`], read and lowered to the body.
struct SampledEdit {
	/// When it begins.
	start: Duration,
	op: SampledOp,
}

/// What a [`SampledEdit`] does to a body.
enum SampledOp {
	/// A patch op, its target a place of one step at most.
	Patch { target: SceneAddress, op: PatchOp },
	/// An attribute set, inserted where absent, or removed for `None`.
	Attribute {
		owner: EntityKey,
		name: SmolStr,
		value: Option<Value>,
	},
	/// A value eased.
	Ease {
		target: EaseTarget,
		segment: Segment<TrackValue>,
	},
}

/// What an ease changes.
enum EaseTarget {
	/// A component or a field within one, set whole.
	Field(SceneAddress),
	/// A part of a field through its type's field view.
	Part {
		/// The whole field.
		target: SceneAddress,
		/// What the whole field is.
		whole: TimelineTarget,
		/// How its type sees it as parts.
		view: ReflectFieldView,
		/// The part eased.
		part: usize,
		/// The whole field's default, where the body holds none.
		default: Option<Value>,
	},
	/// An element's attribute.
	Attribute { owner: EntityKey, name: SmolStr },
}

/// A body with the edits before `next` applied, each over.
struct KeptBody {
	next: usize,
	body: SceneBody,
}

impl TimelineSampler {
	/// How many edits a sample replays at most, a body kept between.
	pub const KEEP_EVERY: usize = 128;

	/// Reads every edit of `timeline` over `bodies`, its values as `types`
	/// read them.
	///
	/// # Errors
	/// Errors naming, with its time, every edit at a target the scene does
	/// not hold as the edits before it leave it, every ease whose values
	/// its type cannot read or with nothing between them, ie a length in
	/// pixels to one in percent, and every op its target cannot take, all
	/// at once.
	pub fn new(
		timeline: &Timeline,
		bodies: &TimelineBodies,
		types: &SampleTypes,
	) -> Result<Self> {
		let mut failures = Vec::new();
		let edits = timeline
			.iter()
			.map(|(start, edit)| (start, edit.clone()))
			.collect::<Vec<_>>();
		let sampler = Self::build(
			edits,
			bodies.scene(),
			bodies,
			types,
			&[],
			&mut failures,
		);
		if !failures.is_empty() {
			bevybail!(
				"the timeline cannot be sampled:\n{}",
				failures.join("\n")
			);
		}
		sampler.xok()
	}

	/// The sampler of `edits` over `scene`, entered through `within`, each
	/// failure added to `failures`.
	fn build(
		edits: Vec<(Duration, TimelineEdit)>,
		scene: &SceneBody,
		bodies: &TimelineBodies,
		types: &SampleTypes,
		within: &[EntityKey],
		failures: &mut Vec<String>,
	) -> Self {
		let mut sampler = Self {
			scene: scene.clone(),
			types: types.clone(),
			edits: default(),
			kept: default(),
			instances: default(),
			tracks: default(),
		};
		let registry = types.registry();
		let resolver = Self::resolver(&registry, types);
		// the scene as the edits so far leave it, each over
		let mut body = scene.clone();
		let mut entering =
			IndexMap::<EntityKey, (DocPath, Vec<_>), FixedHasher>::default();
		let (mut since_kept, mut quiet_from) = (0, Duration::ZERO);
		for (start, edit) in edits {
			let named = |err: &dyn core::fmt::Display| {
				let target = edit.target();
				match within {
					[] => format!("`{target}` at {start:?} {err}"),
					within => format!(
						"`{}>{target}` at {start:?} {err}",
						within
							.iter()
							.map(EntityKey::as_str)
							.collect::<Vec<_>>()
							.join(">")
					),
				}
			};
			if matches!(edit, TimelineEdit::Call { .. }) {
				continue;
			}
			// 1. an edit entering an instance, held for its document
			if let [first, _, ..] = edit.target().place().as_slice() {
				let first = first.clone();
				if !entering.contains_key(&first) {
					match ResolvedScene::instance_in(&body, scene, &first) {
						Ok(document) => {
							entering
								.insert(first.clone(), (document, default()));
						}
						Err(_) => {
							failures.push(named(&format_args!(
								"enters `{first}`, which shows no document then"
							)));
							continue;
						}
					}
				}
				entering[&first].1.push((start, Self::entered(edit)));
				continue;
			}
			// 2. an edit within the scene, read, checked and applied at its
			// end
			let sampled = match sampler.lower(&body, start, &edit, &registry) {
				Ok(sampled) => sampled,
				Err(err) => {
					failures.push(named(&err));
					continue;
				}
			};
			let end = start + edit.duration().unwrap_or_default();
			if let Err(err) = sampled.apply(&mut body, end, &registry, resolver)
			{
				failures.push(named(&err));
				continue;
			}
			sampler.track(&edit, start);
			sampler.edits.push(sampled);
			// 3. a body kept once enough edits replay and none is running
			quiet_from = quiet_from.max(end);
			since_kept += 1;
			if since_kept >= Self::KEEP_EVERY && quiet_from <= start {
				sampler.kept.push(KeptBody {
					next: sampler.edits.len(),
					body: body.clone(),
				});
				since_kept = 0;
			}
		}
		drop(registry);
		// 4. each instance entered, sampled over the document it shows
		for (key, (document, edits)) in entering {
			let within = within
				.iter()
				.cloned()
				.chain([key.clone()])
				.collect::<Vec<_>>();
			let Some(document_body) = bodies.document(&document) else {
				failures.push(format!(
					"`{}` shows `{document}`, whose scene the timeline was not \
					 given",
					within
						.iter()
						.map(EntityKey::as_str)
						.collect::<Vec<_>>()
						.join(">")
				));
				continue;
			};
			let instance = Self::build(
				edits,
				document_body,
				bodies,
				types,
				&within,
				failures,
			);
			sampler.instances.push((key, instance));
		}
		sampler
	}

	/// The timeline at `time`: the scene with every edit begun by then
	/// applied, each instance it enters sampled over its own document.
	///
	/// # Errors
	/// Errors where an eased value has no stored form.
	pub fn sample(&self, time: Duration) -> Result<TimelineSample> {
		let begun = self.edits.partition_point(|edit| edit.start <= time);
		let (next, mut body) = self
			.kept
			.iter()
			.rev()
			.find(|kept| kept.next <= begun)
			.map_or_else(
				|| (0, self.scene.clone()),
				|kept| (kept.next, kept.body.clone()),
			);
		let registry = self.types.registry();
		let resolver = Self::resolver(&registry, &self.types);
		for edit in &self.edits[next..begun] {
			edit.apply(&mut body, time, &registry, resolver)?;
		}
		drop(registry);
		let instances = self
			.instances
			.iter()
			.filter(|(key, _)| body.entities.contains_key(key))
			.map(|(key, instance)| (key.clone(), instance.sample(time)?).xok())
			.collect::<Result<Vec<_>>>()?;
		TimelineSample { body, instances }.xok()
	}

	/// Each value's sets and eases in the order they were made, its target
	/// within the scene, in its type's stored form: what an animated svg
	/// writes as its own animation. An instance's are its own
	/// ([`Self::instances`]).
	pub fn tracks(
		&self,
	) -> impl ExactSizeIterator<Item = (&SceneAddress, &[Segment<Value>])> {
		self.tracks
			.iter()
			.map(|(target, segments)| (target, segments.as_slice()))
	}

	/// The edits entering each instance, by its key, each sampled over the
	/// document that instance shows.
	pub fn instances(
		&self,
	) -> impl ExactSizeIterator<Item = (&EntityKey, &TimelineSampler)> {
		self.instances.iter().map(|(key, sampler)| (key, sampler))
	}

	/// The schema a set merges by: the registry's, by def id.
	fn resolver<'a>(
		registry: &'a TypeRegistry,
		types: &'a SampleTypes,
	) -> SchemaResolver<'a> {
		SchemaResolver::default()
			.with_types(registry)
			.with_def_ids(types.def_ids())
	}

	/// `edit` with the first step of its place stripped, as the document
	/// the instance there shows holds it.
	fn entered(edit: TimelineEdit) -> TimelineEdit {
		let strip = |target: SceneAddress| {
			let place = target.place()[1..].to_vec();
			target.with_place(place)
		};
		match edit {
			TimelineEdit::Patch { target, op } => TimelineEdit::Patch {
				target: strip(target),
				op,
			},
			TimelineEdit::Ease {
				target,
				from,
				to,
				duration,
				ease,
			} => TimelineEdit::Ease {
				target: strip(target),
				from,
				to,
				duration,
				ease,
			},
			TimelineEdit::Call { target, duration } => TimelineEdit::Call {
				target: strip(target),
				duration,
			},
		}
	}

	/// Holds a set or an ease of `edit` beginning at `start` on its value's
	/// track.
	fn track(&mut self, edit: &TimelineEdit, start: Duration) {
		let (target, segment) = match edit {
			TimelineEdit::Patch {
				target,
				op: PatchOp::Set(value),
			} => (
				target,
				Segment::new(value.clone(), value.clone())
					.starting(start)
					.lasting(Duration::ZERO),
			),
			TimelineEdit::Ease {
				target,
				from,
				to,
				duration,
				ease,
			} => (target, Segment {
				start,
				duration: *duration,
				from: from.clone(),
				to: to.clone(),
				ease: *ease,
			}),
			_ => return,
		};
		self.tracks.entry(target.clone()).or_default().push(segment);
	}

	/// `edit` beginning at `start` read and lowered to `body`, the scene as
	/// the edits before it leave it.
	///
	/// # Errors
	/// Errors where its target is not in `body`, it is an op its target
	/// cannot take, or its values cannot be read as its target's type.
	fn lower(
		&self,
		body: &SceneBody,
		start: Duration,
		edit: &TimelineEdit,
		registry: &TypeRegistry,
	) -> Result<SampledEdit> {
		let op = match edit {
			TimelineEdit::Patch { target, op } => {
				Self::lower_patch(body, target, op)?
			}
			TimelineEdit::Ease {
				target,
				from,
				to,
				duration,
				ease,
			} => {
				let (target, reader) =
					self.lower_ease(body, target, registry)?;
				let (from, to) = reader.read_ends(from, to)?;
				SampledOp::Ease {
					target,
					segment: Segment {
						start,
						duration: *duration,
						from,
						to,
						ease: *ease,
					},
				}
			}
			TimelineEdit::Call { .. } => {
				unreachable!("a call is never lowered, sampling none")
			}
		};
		SampledEdit { start, op }.xok()
	}

	/// A patch op at `target` lowered to `body`, an attribute's to its
	/// entity.
	fn lower_patch(
		body: &SceneBody,
		target: &SceneAddress,
		op: &PatchOp,
	) -> Result<SampledOp> {
		if let Some(name) = target.attribute() {
			let owner = Self::owner(body, target)?;
			return match op {
				PatchOp::Set(value) => SampledOp::Attribute {
					owner,
					name: name.clone(),
					value: Some(value.clone()),
				}
				.xok(),
				PatchOp::Remove => {
					if body.attribute(&owner, name).is_none() {
						bevybail!(
							"removes an attribute the scene does not hold then"
						);
					}
					SampledOp::Attribute {
						owner,
						name: name.clone(),
						value: None,
					}
					.xok()
				}
				_ => bevybail!(
					"inserts or moves an attribute, which is only set or removed"
				),
			};
		}
		ScenePatch::check_op(target, op)
			.map_err(|reason| bevyhow!("{reason}"))?;
		let holds = |key: &EntityKey| body.entities.contains_key(key);
		let missing = |key: &EntityKey| {
			bevyhow!("is at `{key}`, which the scene does not hold then")
		};
		match (op, target.entity()) {
			(PatchOp::Insert { .. }, Some(key)) => {
				match ScenePatch::inserted_parent(key) {
					Some(parent) if !holds(&parent) => {
						return Err(missing(&parent));
					}
					_ => {}
				}
			}
			(
				PatchOp::Move {
					parent: Some(parent),
					..
				},
				_,
			) if !holds(parent) => {
				return Err(missing(parent));
			}
			(_, Some(key)) if !holds(key) => return Err(missing(key)),
			_ => {}
		}
		if let (PatchOp::Remove, Some(def)) = (op, target.def()) {
			let components = match target.entity() {
				Some(key) => &body.entities[key],
				None => &body.resources,
			};
			if !components.contains(def.as_str()) {
				bevybail!(
					"removes `{def}`, which the scene does not hold then"
				);
			}
		}
		SampledOp::Patch {
			target: target.clone(),
			op: op.clone(),
		}
		.xok()
	}

	/// What an ease of `target` changes in `body`, and the reader of its
	/// values.
	fn lower_ease<'a>(
		&self,
		body: &SceneBody,
		target: &SceneAddress,
		registry: &'a TypeRegistry,
	) -> Result<(EaseTarget, TrackReader<'a>)> {
		let attributes = self.types.attributes();
		let reader = |target| TrackReader::new(registry, attributes, target);
		if let Some(name) = target.attribute() {
			let owner = Self::owner(body, target)?;
			return (
				EaseTarget::Attribute {
					owner,
					name: name.clone(),
				},
				reader(TimelineTarget::Attribute),
			)
				.xok();
		}
		let whole = target.clone().without_view_part();
		ScenePatch::check_op(&whole, &PatchOp::Set(Value::Null))
			.map_err(|reason| bevyhow!("{reason}"))?;
		if let Some(key) = target.entity()
			&& !body.entities.contains_key(key)
		{
			bevybail!("is at `{key}`, which the scene does not hold then");
		}
		let def_ids = self.types.def_ids();
		let value = target.target(registry, def_ids)?;
		let Some(part) = target.view_part() else {
			return (EaseTarget::Field(whole), reader(value)).xok();
		};
		let whole_target = whole.target(registry, def_ids)?;
		let Some(view) = whole_target.view(registry) else {
			bevybail!("names the view part `{part}` of a value with no view");
		};
		let index = view.part_index(part).ok_or_else(|| {
			bevyhow!("names the view part `{part}`, which its view has not")
		})?;
		let default = Self::field_default(&whole, registry, def_ids);
		(
			EaseTarget::Part {
				target: whole,
				whole: whole_target,
				view,
				part: index,
				default,
			},
			reader(value),
		)
			.xok()
	}

	/// The element an attribute target is of, which `body` must hold.
	fn owner(body: &SceneBody, target: &SceneAddress) -> Result<EntityKey> {
		let Some(owner) = target.entity() else {
			bevybail!("names an attribute of no element");
		};
		if !body.entities.contains_key(owner) {
			bevybail!("is at `{owner}`, which the scene does not hold then");
		}
		owner.clone().xok()
	}

	/// The stored form of the field `target` names within its component's
	/// default, `None` where the component has none.
	fn field_default(
		target: &SceneAddress,
		registry: &TypeRegistry,
		def_ids: &DefIds,
	) -> Option<Value> {
		let registration =
			def_ids.registration(registry, target.def()?).ok()??;
		let default = registration.data::<ReflectDefault>()?.default();
		reflect_value_ext::reflect_to_value(
			default.as_partial_reflect(),
			registry,
		)?
		.xmap(|value| Self::within(&value, target.field()).cloned())
	}

	/// The value at `field` within `value`, a map by each segment's name.
	fn within<'a>(value: &'a Value, field: &FieldPath) -> Option<&'a Value> {
		field.iter().try_fold(value, |value, segment| {
			value.as_map().ok()?.get(segment.to_string().as_str()).ok()
		})
	}
}

impl SampledEdit {
	/// Applies this edit to `body` at `time`, an ease at its value then.
	///
	/// # Errors
	/// Errors where an eased value has no stored form.
	fn apply(
		&self,
		body: &mut SceneBody,
		time: Duration,
		registry: &TypeRegistry,
		resolver: SchemaResolver,
	) -> Result {
		match &self.op {
			SampledOp::Patch { target, op } => {
				ResolvedScene::apply_op(body, target, op, resolver);
			}
			SampledOp::Attribute {
				owner,
				name,
				value: Some(value),
			} => {
				Self::set_attribute(body, owner, name, value.clone())?;
			}
			SampledOp::Attribute {
				owner,
				name,
				value: None,
			} => {
				// an attribute's entity holds no children
				if let Some(key) = body.attribute(owner, name) {
					body.entities.shift_remove(&key);
				}
			}
			SampledOp::Ease { target, segment } => {
				let value = match segment.sample(time) {
					Ok(value) => value,
					Err(never) => match never {},
				};
				let stored = |value: TrackValue| {
					SampledValue::from(value).to_value(registry)
				};
				match target {
					EaseTarget::Field(target) => {
						if let Some(value) = stored(value)? {
							ResolvedScene::apply_op(
								body,
								target,
								&PatchOp::Set(value),
								resolver,
							);
						}
					}
					EaseTarget::Part {
						target,
						whole,
						view,
						part,
						default,
					} => {
						let current = Self::field_value(body, target)
							.or(default.as_ref())
							.cloned();
						let Some(current) = current else {
							bevybail!(
								"has no value to lay its part over, its \
								 component having no default"
							);
						};
						let mut parts = vec![None; view.part_names().len()];
						parts[*part] = Some(value);
						let composed = TrackReader::new(registry, None, *whole)
							.read(&current)?
							.composed(view, &parts);
						if let Some(value) = stored(composed)? {
							ResolvedScene::apply_op(
								body,
								target,
								&PatchOp::Set(value),
								resolver,
							);
						}
					}
					EaseTarget::Attribute { owner, name } => {
						if let Some(value) = stored(value)? {
							Self::set_attribute(body, owner, name, value)?;
						}
					}
				}
			}
		}
		Ok(())
	}

	/// Sets the attribute `name` of `owner` to `value`, inserting its entity
	/// where absent.
	fn set_attribute(
		body: &mut SceneBody,
		owner: &EntityKey,
		name: &str,
		value: Value,
	) -> Result {
		let def = DefId::of::<Value>();
		match body.attribute(owner, name) {
			Some(key) => {
				body.entities[&key].insert(def.as_str(), value);
			}
			None => {
				let components = EntityBody::default()
					.with_typed(&Attribute::new(name))?
					.with_typed(&value)?;
				body.insert_attribute(owner, name, components)?;
			}
		}
		Ok(())
	}

	/// The value `target` names in `body`, `None` where the body holds
	/// none.
	fn field_value<'a>(
		body: &'a SceneBody,
		target: &SceneAddress,
	) -> Option<&'a Value> {
		let components = match target.entity() {
			Some(key) => body.entities.get(key)?,
			None => &body.resources,
		};
		let component = components.get(target.def()?.as_str()).ok()?;
		TimelineSampler::within(component, target.field())
	}
}

impl TimelineSample {
	/// The value `address` names in this sample in its type's stored form,
	/// `None` where the sample holds none or it names a field view's part,
	/// which only [`Self::read`] reads: a component or a field within one as
	/// the body holds it, an attribute's value, and a place entering an
	/// instance read from that instance's sample.
	pub fn value(&self, address: &SceneAddress) -> Option<Value> {
		if address.view_part().is_some() {
			return None;
		}
		if let [first, _, ..] = address.place().as_slice() {
			let (_, instance) =
				self.instances.iter().find(|(key, _)| key == first)?;
			let place = address.place()[1..].to_vec();
			return instance.value(&address.clone().with_place(place));
		}
		if let Some(name) = address.attribute() {
			let key = self.body.attribute(address.entity()?, name)?;
			return self.body.entities[&key]
				.get(DefId::of::<Value>().as_str())
				.ok()
				.cloned();
		}
		SampledEdit::field_value(&self.body, address).cloned()
	}

	/// The value `address` names read as `T`, a field view's part read
	/// through its whole field's view, `None` where the sample holds none.
	///
	/// # Errors
	/// Errors where the value is not the stored form of a `T`, or a part's
	/// field has no such part.
	pub fn read<T: 'static + FromReflect>(
		&self,
		address: &SceneAddress,
		types: &SampleTypes,
	) -> Result<Option<T>> {
		let whole = address.clone().without_view_part();
		let Some(value) = self.value(&whole) else {
			return Ok(None);
		};
		let registry = types.registry();
		let refused = || {
			bevyhow!(
				"`{address}` holds `{value}`, which is no `{}`",
				core::any::type_name::<T>()
			)
		};
		let Some(part) = address.view_part() else {
			return reflect_value_ext::value_to_reflect(
				&value,
				Some(core::any::TypeId::of::<T>()),
				&registry,
			)?
			.and_then(|reflected| T::from_reflect(reflected.as_ref()))
			.ok_or_else(refused)?
			.xsome()
			.xok();
		};
		let target = whole.target(&registry, types.def_ids())?;
		let Some((view, index)) = target
			.view(&registry)
			.and_then(|view| Some((view, view.part_index(part)?)))
		else {
			bevybail!("`{address}` names a part its field's view has not");
		};
		let TrackValue::Field(field, _) =
			TrackReader::new(&registry, None, target).read(&value)?
		else {
			return Err(refused());
		};
		view.part(field.as_ref(), index)
			.and_then(|part| T::from_reflect(part.as_partial_reflect()))
			.ok_or_else(refused)?
			.xsome()
			.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use core::any::TypeId;
	use core::time::Duration;

	fn secs(secs: u64) -> Duration { Duration::from_secs(secs) }

	fn key(text: &str) -> EntityKey { EntityKey::parse(text).unwrap() }

	/// The types of a world registering `Transform`, attributes eased as
	/// numbers.
	fn types() -> SampleTypes {
		let mut app = App::new();
		app.add_plugins(TimelinePlugin).register_type::<Transform>();
		SampleTypes::of(app.world()).with_attributes(
			AttributeInterpolation::new(|from, to, share| {
				let (from, to) = (from.as_f64().ok()?, to.as_f64().ok()?);
				Some(Value::from(from + (to - from) * share as f64))
			}),
		)
	}

	/// `Transform`'s def id.
	fn transform(types: &SampleTypes) -> DefId {
		types
			.def_ids()
			.of(&types.registry(), TypeId::of::<Transform>())
			.unwrap()
	}

	/// The address of `field` of `Transform` at `place`.
	fn field(types: &SampleTypes, place: &str, field: &str) -> SceneAddress {
		SceneAddress::of_component(transform(types))
			.with_place(place.split('>').map(key))
			.with_field(FieldPath::parse(field))
	}

	fn place(text: &str) -> SceneAddress {
		SceneAddress::parse(text, AddressRoot::Compiled).unwrap()
	}

	/// A root holding a list of two items, `0/ul.0/li.0` and `0/ul.0/li.1`.
	fn list() -> SceneBody {
		let child = |parent: &str| {
			let mut body = EntityBody::default();
			body.insert(
				DefId::of::<ChildOf>().as_str(),
				key(parent).reference(),
			);
			body
		};
		let mut body = SceneBody::root(default());
		body.entities.insert(key("0/ul.0"), child("0"));
		body.entities.insert(key("0/ul.0/li.0"), child("0/ul.0"));
		body.entities.insert(key("0/ul.0/li.1"), child("0/ul.0"));
		body
	}

	fn sampler(
		timeline: &Timeline,
		bodies: &TimelineBodies,
		types: &SampleTypes,
	) -> TimelineSampler {
		TimelineSampler::new(timeline, bodies, types).unwrap()
	}

	/// The parent of `entity` in `body`, `None` for a root or no entity.
	fn parent(body: &SceneBody, entity: &str) -> Option<EntityKey> {
		body.entities
			.get(&key(entity))?
			.get(DefId::of::<ChildOf>().as_str())
			.ok()
			.and_then(EntityKey::of_reference)
	}

	/// An insert, a move, a set, a component removed and an entity removed,
	/// each sampled after it and before it, in any order.
	#[beet_core::test]
	fn samples_each_op_forward_and_back() {
		let types = types();
		let inserted = "0/ul.0/+3lf2a7kq3xc2a";
		let height = field(&types, "0/ul.0/li.0", "scale");
		let component = field(&types, "0/ul.0/li.0", "");
		let mut timeline = Timeline::default();
		timeline
			.push(secs(1), TimelineEdit::Patch {
				target: place(inserted),
				op: PatchOp::Insert {
					after: None,
					components: default(),
				},
			})
			.push(secs(2), TimelineEdit::Patch {
				target: place("0/ul.0/li.0"),
				op: PatchOp::Move {
					parent: Some(key("0")),
					after: None,
				},
			})
			.push(secs(3), TimelineEdit::Patch {
				target: height.clone(),
				op: PatchOp::Set(value!([2., 2., 2.])),
			})
			.push(secs(4), TimelineEdit::Patch {
				target: component.clone(),
				op: PatchOp::Remove,
			})
			.push(secs(5), TimelineEdit::Patch {
				target: place("0/ul.0"),
				op: PatchOp::Remove,
			});
		let sampler = sampler(&timeline, &TimelineBodies::new(list()), &types);
		let body = |time| sampler.sample(secs(time)).unwrap().body;
		for time in [5, 0, 3, 1, 4, 2] {
			let body = body(time);
			body.entities
				.contains_key(&key(inserted))
				.xpect_eq((1..5).contains(&time));
			parent(&body, "0/ul.0/li.0").xpect_eq(Some(match time {
				0 | 1 => key("0/ul.0"),
				_ => key("0"),
			}));
			let sample = TimelineSample {
				body,
				instances: default(),
			};
			sample
				.value(&height)
				.xpect_eq((time == 3).then(|| value!([2., 2., 2.])));
			sample
				.body
				.entities
				.contains_key(&key("0/ul.0/li.1"))
				.xpect_eq(time < 5);
		}
	}

	/// An ease of one field of a component the body lacks merges the field
	/// alone, the rest completed from its default as it spawns.
	#[beet_core::test]
	fn merges_an_ease_into_a_component_the_body_lacks() {
		let types = types();
		let scale = field(&types, "0", "scale");
		let mut timeline = Timeline::default();
		timeline.push_ease(
			scale.clone(),
			Segment::new(value!([0., 0., 0.]), value!([1., 1., 1.])),
		);
		let sample = sampler(
			&timeline,
			&TimelineBodies::new(SceneBody::root(default())),
			&types,
		)
		.sample(Duration::from_millis(500))
		.unwrap();
		sample.value(&scale).xpect_eq(Some(value!([0.5, 0.5, 0.5])));
		sample.body.entities[&key("0")]
			.get(transform(&types).as_str())
			.unwrap()
			.clone()
			.xpect_eq(value!({ "scale": [0.5, 0.5, 0.5] }));
	}

	/// An attribute absent before its ease is inserted by it, and gone
	/// again once removed.
	#[beet_core::test]
	fn eases_an_attribute_from_absent_and_removes_it() {
		let width = place("0/@width");
		let mut timeline = Timeline::default();
		timeline
			.push_ease(
				width.clone(),
				Segment::new(Value::from(0.), Value::from(10.))
					.starting(secs(1)),
			)
			.push(secs(3), TimelineEdit::Patch {
				target: width.clone(),
				op: PatchOp::Remove,
			});
		let sampler = sampler(
			&timeline,
			&TimelineBodies::new(SceneBody::root(default())),
			&types(),
		);
		let value = |millis| {
			sampler
				.sample(Duration::from_millis(millis))
				.unwrap()
				.value(&width)
		};
		value(500).xpect_none();
		value(1500).xpect_eq(Some(Value::from(5.)));
		value(2500).xpect_eq(Some(Value::from(10.)));
		value(3500).xpect_none();
		value(1500).xpect_eq(Some(Value::from(5.)));
	}

	/// An edit whose place enters an instance is sampled over the document
	/// the instance shows, the instance's body beside the scene's.
	#[beet_core::test]
	fn samples_an_edit_entering_an_instance() {
		let types = types();
		let mut scene = SceneBody::root(default());
		let mut instance = EntityBody::default();
		instance.insert(DefId::of::<ChildOf>().as_str(), key("0").reference());
		instance.insert(
			DefId::of::<Instance>().as_str(),
			value!({ "document": "card.bsx" }),
		);
		scene.entities.insert(key("0/Instance.0"), instance);
		let mut card = SceneBody::default();
		card.entities.insert(key("title"), default());
		let scale = field(&types, "0/Instance.0>title", "scale");
		let mut timeline = Timeline::default();
		timeline.push_ease(
			scale.clone(),
			Segment::new(value!([0., 0., 0.]), value!([2., 2., 2.])),
		);
		let bodies = TimelineBodies::new(scene)
			.with_document(DocPath::parse("card.bsx").unwrap(), card);
		let sample = sampler(&timeline, &bodies, &types)
			.sample(Duration::from_millis(500))
			.unwrap();
		sample.instances.len().xpect_eq(1);
		sample.instances[0].0.xpect_eq(key("0/Instance.0"));
		sample.value(&scale).xpect_eq(Some(value!([1., 1., 1.])));
		// the scene itself is unchanged
		sample.body.entities[&key("0/Instance.0")]
			.contains(transform(&types).as_str())
			.xpect_false();
	}

	/// An edit at a place neither the scene nor an edit before it holds is
	/// refused naming it and its time, every one at once, as is an entered
	/// document never given.
	#[beet_core::test]
	fn refuses_a_target_the_scene_never_held() {
		let types = types();
		let mut timeline = Timeline::default();
		timeline
			.push(secs(2), TimelineEdit::Patch {
				target: field(&types, "ghost", "scale"),
				op: PatchOp::Set(value!([1., 1., 1.])),
			})
			.push(secs(3), TimelineEdit::Patch {
				target: place("0/ul.0"),
				op: PatchOp::Remove,
			})
			.push(secs(4), TimelineEdit::Patch {
				target: place("0/ul.0/li.0"),
				op: PatchOp::Remove,
			})
			.push_ease(
				field(&types, "0/ul.0>title", "scale"),
				Segment::new(value!([0., 0., 0.]), value!([1., 1., 1.]))
					.starting(secs(1)),
			);
		TimelineSampler::new(&timeline, &TimelineBodies::new(list()), &types)
			.err()
			.unwrap()
			.to_string()
			.xpect_contains("#transform.scale` at 2s is at `ghost`, which the scene does not hold then")
			.xpect_contains("`0/ul.0/li.0` at 4s is at `0/ul.0/li.0`, which the scene does not hold then")
			.xpect_contains("at 1s enters `0/ul.0`, which shows no document then");
	}

	/// A long history keeps bodies part way, and samples its start and end
	/// as replaying every edit would.
	#[beet_core::test]
	fn samples_a_long_structural_history() {
		let mut timeline = Timeline::default();
		for index in 0..200 {
			let parent = match index % 2 {
				0 => "0",
				_ => "0/ul.0",
			};
			timeline.push(Duration::from_millis(index), TimelineEdit::Patch {
				target: place("0/ul.0/li.0"),
				op: PatchOp::Move {
					parent: Some(key(parent)),
					after: None,
				},
			});
		}
		let sampler =
			sampler(&timeline, &TimelineBodies::new(list()), &types());
		sampler.kept.len().xpect_eq(1);
		let parent_at = |millis| {
			parent(
				&sampler.sample(Duration::from_millis(millis)).unwrap().body,
				"0/ul.0/li.0",
			)
		};
		parent_at(0).xpect_eq(Some(key("0")));
		parent_at(150).xpect_eq(Some(key("0")));
		parent_at(151).xpect_eq(Some(key("0/ul.0")));
		parent_at(1000).xpect_eq(Some(key("0/ul.0")));
	}

	/// A timeline's end over its scene is the patches of its sets, an ease
	/// collapsed to the set of its end and a call to nothing.
	#[beet_core::test]
	fn collapses_its_end_into_patches() {
		let types = types();
		let scale = field(&types, "0/ul.0/li.0", "scale");
		let mut timeline = Timeline::default();
		timeline
			.push_ease(
				scale.clone(),
				Segment::new(value!([0., 0., 0.]), value!([1., 1., 1.])),
			)
			.push(secs(1), TimelineEdit::Call {
				target: place("0/ul.0"),
				duration: Some(secs(1)),
			});
		let end = sampler(&timeline, &TimelineBodies::new(list()), &types)
			.sample(timeline.duration())
			.unwrap()
			.body;
		let patches = SceneDiff::new(&list(), &end).patches("main.bsx");
		patches.unspellable.xpect_empty();
		patches
			.patches
			.iter()
			.map(|patch| (patch.target().to_string(), patch.op().clone()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![(
				format!("main.bsx#0/ul.0/li.0/{}", transform(&types)),
				PatchOp::Set(value!({ "scale": [1., 1., 1.] })),
			)]);
	}
}
