//! [`TimelineSampler::apply`], one instant of a timeline written into the
//! scene it changes, and [`BakedTimeline`], the timeline a site was baked
//! into.
use crate::prelude::*;
use beet_scene::prelude::*;
use core::time::Duration;

/// The timeline the document activated at this site was baked into, its
/// addresses in that document: what a frame of any picture beneath the site
/// samples, ie a png render's `--time`.
#[derive(Debug, Clone, Deref, Component)]
pub struct BakedTimeline(pub Timeline);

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
		let samples = self
			.sample(time)
			.map(|(address, value)| (address.clone(), value))
			.collect::<Vec<_>>();
		let failures = samples
			.into_iter()
			.filter_map(|(address, value)| {
				match AddressTarget::resolve(world, site, &address)
					.and_then(ValueTarget::try_from)
				{
					Ok(target) => target
						.write(world, value)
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

/// The value an address resolved to, refusing an entity alone, which holds
/// no value.
impl TryFrom<AddressTarget> for ValueTarget {
	type Error = BevyError;

	fn try_from(target: AddressTarget) -> Result<Self> {
		match target {
			AddressTarget::Attribute(attribute) => Self::Attribute {
				element: attribute.element,
				name: attribute.name,
				entity: attribute.entity,
			}
			.xok(),
			AddressTarget::Component {
				entity,
				component,
				field,
			} => Self::Component {
				entity,
				component,
				field,
			}
			.xok(),
			AddressTarget::Entity(entity) => {
				bevybail!("{entity} is an entity alone, which holds no value")
			}
		}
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
		let world = (MinimalPlugins, VectorPlugin).into_world();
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
