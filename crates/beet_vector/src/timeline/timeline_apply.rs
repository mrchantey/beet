//! [`TimelineSampler::apply`], one instant of a timeline written into the
//! scene it changes.
use crate::prelude::*;
use beet_core::prelude::reflect_value_ext;
use beet_scene::prelude::*;
use core::time::Duration;

impl TimelineSampler<SceneAddress> {
	/// Writes the value of every address at `time` into `world`, each
	/// address resolved from the scene of the document activated at `site`
	/// ([`AddressTarget::resolve`]), whatever instance its place enters: an
	/// attribute set on its element, added where absent and removed where
	/// the timeline has it absent, and a component or a field within one
	/// applied by reflection, a whole component inserted where the entity
	/// lacks it. The keys are read as it writes, so a reloaded document is
	/// written as it is now.
	///
	/// ```
	/// # use beet_vector::prelude::*;
	/// # use beet_core::prelude::*;
	/// # use beet_scene::prelude::*;
	/// # use core::time::Duration;
	/// let mut world = (MinimalPlugins, VectorPlugin).into_world();
	/// let rect = world.spawn(Element::new("rect")).id();
	/// let site = world
	/// 	.spawn(TransientScene {
	/// 		package: PackageKey::parse("did:web:beetmania.beet.org/beetmania#main").unwrap(),
	/// 		path: FwdPath::new("logo.bsx").unwrap(),
	/// 		cid: Cid::raw(b"logo"),
	/// 		keys: TemplateEntityMap::from_pairs([(EntityKey::parse("bottom").unwrap(), rect)]),
	/// 	})
	/// 	.id();
	/// let width = SceneAddress::parse("bottom/@width", AddressRoot::Compiled).unwrap();
	/// let mut timeline = Timeline::default();
	/// timeline
	/// 	.insert_base(width.clone(), TimelineValue::Value(Value::str("0")))
	/// 	.push_change(width, Segment::new(Value::str("0").into(), Value::str("10").into()))
	/// 	.unwrap();
	/// let sampler = {
	/// 	let registry = world.resource::<AppTypeRegistry>().read();
	/// 	TimelineSampler::new(&timeline, &registry, world.resource::<DefIds>()).unwrap()
	/// };
	/// sampler.apply(&mut world, site, Duration::from_millis(500)).unwrap();
	/// ElementWorldMut::new(world.entity_mut(rect))
	/// 	.attribute("width")
	/// 	.unwrap()
	/// 	.xpect_eq(Value::str("5"));
	/// ```
	///
	/// # Errors
	/// Errors naming every address that resolves to nothing, or whose value
	/// cannot be written there, all at once.
	pub fn apply(
		&self,
		world: &mut World,
		site: Entity,
		time: Duration,
	) -> Result {
		let registry = world.resource::<AppTypeRegistry>().clone();
		let def_ids = world.resource::<DefIds>().clone();
		let samples = self
			.sample(time)
			.map(|(address, value)| (address.clone(), value))
			.collect::<Vec<_>>();
		let writer = ValueWriter {
			registry: &registry,
			def_ids: &def_ids,
		};
		let failures = samples
			.into_iter()
			.filter_map(|(address, value)| {
				match AddressTarget::resolve(world, site, &address) {
					Ok(target) => writer
						.write(world, target, value)
						.err()
						.map(|err| format!("`{address}` {err}")),
					Err(err) => Some(err.to_string()),
				}
			})
			.collect::<Vec<_>>();
		if !failures.is_empty() {
			bevybail!(
				"the timeline cannot be written at {time:?}:\n{}",
				failures.join("\n")
			);
		}
		Ok(())
	}
}

/// Writes a sampled value where an address resolved.
struct ValueWriter<'a> {
	registry: &'a AppTypeRegistry,
	def_ids: &'a DefIds,
}

impl ValueWriter<'_> {
	fn write(
		&self,
		world: &mut World,
		target: AddressTarget,
		value: SampledValue,
	) -> Result {
		match (target, value) {
			(
				AddressTarget::Attribute(attribute),
				SampledValue::Attribute(value),
			) => match attribute.entity {
				Some(entity) => {
					if let Some(mut current) = world.get_mut::<Value>(entity) {
						current.set_if_neq(value);
					}
				}
				None => {
					ElementWorldMut::new(world.entity_mut(attribute.element))
						.set_attribute(attribute.name, value);
				}
			},
			(AddressTarget::Attribute(attribute), SampledValue::Absent) => {
				if let Some(entity) = attribute.entity {
					world.despawn(entity);
				}
			}
			(
				AddressTarget::Component {
					entity,
					component: AddressComponent::Def(def),
					field,
				},
				SampledValue::Field(value),
			) => {
				let registry = self.registry.read();
				let Some(registration) =
					self.def_ids.registration(&registry, &def)?
				else {
					bevybail!("names a component nothing registers");
				};
				let Some(reflect) = registration.data::<ReflectComponent>()
				else {
					bevybail!("names a type that is no component");
				};
				let mut entity = world.entity_mut(entity);
				let value = value.as_ref().as_partial_reflect();
				match (field.is_empty(), reflect.reflect_mut(&mut entity)) {
					(true, Some(mut component)) => {
						component.try_apply(value)?
					}
					(true, None) => {
						reflect.insert(&mut entity, value, &registry)
					}
					(false, Some(mut component)) => {
						let access =
							reflect_value_ext::field_access(&field.to_string());
						let Ok(field_mut) =
							component.reflect_path_mut(access.as_str())
						else {
							bevybail!(
								"names `{field}`, which the component has not"
							);
						};
						field_mut.try_apply(value)?;
					}
					(false, None) => {
						bevybail!(
							"names a field of a component the entity lacks"
						)
					}
				}
			}
			(target, value) => {
				bevybail!("cannot write {value:?} at {target:?}")
			}
		}
		Ok(())
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_scene::prelude::*;
	use core::time::Duration;

	/// A document's scene, activated per request, keying `pairs`.
	fn scene<'a>(
		world: &mut World,
		pairs: impl IntoIterator<Item = (&'a str, Entity)>,
	) -> Entity {
		let keys = TemplateEntityMap::from_pairs(
			pairs
				.into_iter()
				.map(|(key, entity)| (EntityKey::parse(key).unwrap(), entity)),
		);
		world
			.spawn(TransientScene {
				package: PackageKey::parse(
					"did:web:beetmania.beet.org/beetmania#main",
				)
				.unwrap(),
				path: fwd_path!("logo.bsx"),
				cid: Cid::raw(b"logo"),
				keys,
			})
			.id()
	}

	/// A world holding `Transform` and a sampler growing `leaf`'s scale from
	/// nothing to one over a second.
	fn growing_leaf() -> (World, TimelineSampler) {
		let mut world = (MinimalPlugins, VectorPlugin).into_world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Transform>();
		let registry = world.resource::<AppTypeRegistry>().read();
		let def_ids = world.resource::<DefIds>();
		let scale = def_ids
			.of(&registry, core::any::TypeId::of::<Transform>())
			.unwrap()
			.xmap(SceneAddress::of_component)
			.with_place([EntityKey::parse("leaf").unwrap()])
			.with_field(FieldPath::new(["scale"]));
		let mut timeline = Timeline::default();
		timeline
			.insert_base(
				scale.clone(),
				TimelineValue::Value(value!([0., 0., 0.])),
			)
			.push_change(
				scale,
				Segment::new(
					value!([0., 0., 0.]).into(),
					value!([1., 1., 1.]).into(),
				),
			)
			.unwrap();
		let sampler =
			TimelineSampler::new(&timeline, &registry, def_ids).unwrap();
		drop(registry);
		(world, sampler)
	}

	#[beet_core::test]
	fn writes_a_field_by_its_def_id() {
		let (mut world, sampler) = growing_leaf();
		let leaf = world.spawn(Transform::default()).id();
		let site = scene(&mut world, [("leaf", leaf)]);
		sampler
			.apply(&mut world, site, Duration::from_millis(250))
			.unwrap();
		world
			.get::<Transform>(leaf)
			.unwrap()
			.scale
			.xpect_eq(Vec3::splat(0.25));
	}

	/// A reload keys the document's entities afresh, and the next apply
	/// writes the new ones, never the old.
	#[beet_core::test]
	fn follows_a_reload() {
		let (mut world, sampler) = growing_leaf();
		let before = world.spawn(Transform::default()).id();
		let site = scene(&mut world, [("leaf", before)]);
		sampler
			.apply(&mut world, site, Duration::from_millis(250))
			.unwrap();
		let after = world.spawn(Transform::default()).id();
		let reloaded = scene(&mut world, [("leaf", after)]);
		let scene =
			world.entity_mut(reloaded).take::<TransientScene>().unwrap();
		world.entity_mut(site).insert(scene);
		sampler
			.apply(&mut world, site, Duration::from_millis(500))
			.unwrap();
		let scale = |entity| world.get::<Transform>(entity).unwrap().scale;
		scale(after).xpect_eq(Vec3::splat(0.5));
		scale(before).xpect_eq(Vec3::splat(0.25));
	}

	#[beet_core::test]
	fn names_every_address_it_cannot_write() {
		let mut world = (MinimalPlugins, VectorPlugin).into_world();
		let mut timeline = Timeline::default();
		for name in ["first", "second"] {
			let address = SceneAddress::parse(
				&format!("{name}/@fill"),
				AddressRoot::Compiled,
			)
			.unwrap();
			timeline
				.insert_base(address, TimelineValue::Value(Value::str("red")));
		}
		let sampler = {
			let registry = world.resource::<AppTypeRegistry>().read();
			TimelineSampler::new(
				&timeline,
				&registry,
				world.resource::<DefIds>(),
			)
			.unwrap()
		};
		let site = scene(&mut world, []);
		sampler
			.apply(&mut world, site, Duration::ZERO)
			.unwrap_err()
			.to_string()
			.xpect_contains("`first/@fill`")
			.xpect_contains("`second/@fill`");
	}
}
