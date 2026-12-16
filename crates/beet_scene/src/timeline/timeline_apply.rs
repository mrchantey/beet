//! [`TimelineSampler::apply`], one instant of a timeline shown in the world
//! as a scene load shows a body.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use core::time::Duration;

/// The body a timeline last showed at a site, what the next instant shown
/// there is planned from while the site shows the scene it was planned over.
#[derive(Debug, Clone, Component)]
struct TimelineShown {
	/// The scene the body was planned over, so a reload plans afresh.
	cid: Cid,
	body: SceneBody,
}

impl TimelineSampler {
	/// Shows the timeline at `time` in `world`, its scene being the one
	/// built at `site`, an activation or a page: a scene load of the sample's
	/// body from the body last shown there, the scene's own before the first,
	/// so hooks run and an inserted [`Instance`] builds as on any load. Each instance the timeline enters is shown at
	/// its own site.
	///
	/// ```
	/// # use beet_scene::prelude::*;
	/// # use beet_core::prelude::*;
	/// # use core::time::Duration;
	/// let mut world = <(ScenePlugin, TimelinePlugin)>::world();
	/// let leaf = world.spawn(Element::new("rect")).id();
	/// let site = TransientScene::hold(
	/// 	&mut world,
	/// 	PackageKey::parse("did:web:beetmania.beet.org/beetmania#main").unwrap(),
	/// 	fwd_path!("garden.bsx"),
	/// 	[(EntityKey::parse("leaf").unwrap(), leaf)],
	/// )
	/// .unwrap();
	/// let width = SceneAddress::parse("leaf/@width", AddressRoot::Compiled).unwrap();
	/// let mut timeline = Timeline::default();
	/// timeline.push(Duration::from_secs(1), TimelineEdit::Patch {
	/// 	target: width,
	/// 	op: PatchOp::Set(Value::str("10")),
	/// });
	/// let sampler = TimelineSampler::new(
	/// 	&timeline,
	/// 	&TimelineSampler::bodies(&mut world, site).unwrap(),
	/// 	&SampleTypes::of(&world),
	/// )
	/// .unwrap();
	/// sampler.apply(&mut world, site, Duration::from_secs(1)).unwrap();
	/// ElementWorldMut::new(world.entity_mut(leaf))
	/// 	.attribute("width")
	/// 	.unwrap()
	/// 	.xpect_eq(Value::str("10"));
	/// ```
	///
	/// # Errors
	/// Errors where the scene at `site` is not held, the sample cannot be
	/// planned against the body last shown there, or an instance it enters
	/// is not built.
	pub fn apply(
		&self,
		world: &mut World,
		site: Entity,
		time: Duration,
	) -> Result {
		let sample = self.sample(time)?;
		Self::show(world, site, sample)
	}

	/// Records that `world` shows the timeline at `time` at `site` without
	/// showing it, as the run that made it leaves the world at its end, so
	/// the next [`Self::apply`] there is planned from that instant.
	///
	/// # Errors
	/// Errors where an instance it enters is not built.
	pub fn mark_shown(
		&self,
		world: &mut World,
		site: Entity,
		time: Duration,
	) -> Result {
		Self::mark(world, site, self.sample(time)?)
	}

	/// Holds `sample` as shown at `site`, and each instance it enters at its
	/// own.
	fn mark(world: &mut World, site: Entity, sample: TimelineSample) -> Result {
		let cid = Self::held(world, site)?.cid().clone();
		world.entity_mut(site).insert(TimelineShown {
			cid,
			body: sample.body,
		});
		for (key, instance) in sample.instances {
			let nested = Self::nested(world, site, &key)?;
			Self::mark(world, nested, instance)?;
		}
		Ok(())
	}

	/// The site of the instance at `key` of the scene built at `site`.
	///
	/// # Errors
	/// Errors where it is not built.
	fn nested(world: &World, site: Entity, key: &EntityKey) -> Result<Entity> {
		ScenePlan::built(world, site)
			.and_then(|(_, keys)| keys.world(key))
			.ok_or_else(|| {
				bevyhow!(
					"the instance at `{key}` of the scene at {site} is not built"
				)
			})
	}

	/// Shows `sample` at `site`, then each instance it enters at its own.
	fn show(world: &mut World, site: Entity, sample: TimelineSample) -> Result {
		let prefab = Self::held(world, site)?;
		let from = world
			.get::<TimelineShown>(site)
			.filter(|shown| shown.cid == *prefab.cid())
			.map(|shown| shown.body.clone())
			.unwrap_or_else(|| prefab.body().clone());
		let body = Arc::new(sample.body);
		let to = Arc::new(prefab.with_body(body.clone()));
		ScenePlan::show(world, site, &from, &to)?;
		world.entity_mut(site).insert(TimelineShown {
			cid: prefab.cid().clone(),
			body: body.as_ref().clone(),
		});
		// an instance the sample inserted activates as its queue applies
		world.flush();
		for (key, instance) in sample.instances {
			let nested = Self::nested(world, site, &key)?;
			Self::show(world, nested, instance)?;
		}
		Ok(())
	}

	/// The place of each entity the timeline holds at `time` that `world`,
	/// its scene built at `site`, no longer does: one its scene keyed whose
	/// entity is gone, ie despawned by a run through no edit the timeline
	/// records. Each instance the timeline enters is asked at its own site.
	///
	/// # Errors
	/// Errors where an eased value has no stored form.
	pub fn gone(
		&self,
		world: &World,
		site: Entity,
		time: Duration,
	) -> Result<Vec<SceneAddress>> {
		let mut gone = Vec::new();
		Self::gone_in(world, site, &self.sample(time)?, &[], &mut gone);
		gone.xok()
	}

	/// Each entity of `sample` gone from the scene at `site`, its place
	/// entered through `within`, added to `gone`.
	fn gone_in(
		world: &World,
		site: Entity,
		sample: &TimelineSample,
		within: &[EntityKey],
		gone: &mut Vec<SceneAddress>,
	) {
		let Some((_, keys)) = ScenePlan::built(world, site) else {
			return;
		};
		let live = |key: &EntityKey| {
			keys.world(key)
				.map(|entity| (entity, world.get_entity(entity).is_ok()))
		};
		let place = |key: &EntityKey| {
			within
				.iter()
				.cloned()
				.chain([key.clone()])
				.collect::<Vec<_>>()
		};
		for key in sample.body.entities.keys() {
			if let Some((_, false)) = live(key) {
				gone.push(SceneAddress::of_place(place(key)));
			}
		}
		for (key, instance) in &sample.instances {
			if let Some((nested, true)) = live(key) {
				Self::gone_in(world, nested, instance, &place(key), gone);
			}
		}
	}

	/// The prefab the scene built at `site` shows.
	///
	/// # Errors
	/// Errors where `site` built no scene, or its scene is not held.
	fn held(world: &World, site: Entity) -> Result<Arc<InstancePrefab>> {
		let site_ref = world.get_entity(site)?;
		let (package, path, cid) = match (
			site_ref.get::<Activation>(),
			site_ref.get::<TransientScene>(),
		) {
			(Some(scene), _) => (&scene.package, &scene.path, &scene.cid),
			(None, Some(scene)) => (&scene.package, &scene.path, &scene.cid),
			(None, None) => bevybail!("{site} built no scene"),
		};
		world
			.get_resource::<PrefabCache>()
			.and_then(|cache| cache.get(package, path, cid))
			.ok_or_else(|| {
				bevyhow!("the scene of `{path}` at {site} is not held")
			})
	}

	/// The bodies a timeline of the scene built at `site` is sampled over:
	/// that scene's, and the scene of every instance built within it, each
	/// by the document the instance names.
	///
	/// # Errors
	/// Errors where the scene at `site`, or one within it, is not held.
	pub fn bodies(world: &mut World, site: Entity) -> Result<TimelineBodies> {
		let mut bodies =
			TimelineBodies::new(Self::held(world, site)?.body().clone());
		let nested = world
			.with_state::<(Query<&Children>, Query<&Activation>), _>(
				|(children, activations)| {
					children
						.iter_descendants(site)
						.filter_map(|entity| {
							activations.get(entity).ok().map(|activation| {
								(entity, activation.instance.document.clone())
							})
						})
						.collect::<Vec<_>>()
				},
			);
		for (entity, document) in nested {
			bodies.insert_document(
				document,
				Self::held(world, entity)?.body().clone(),
			);
		}
		bodies.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use core::time::Duration;

	fn millis(millis: u64) -> Duration { Duration::from_millis(millis) }

	fn key(text: &str) -> EntityKey { EntityKey::parse(text).unwrap() }

	/// A world registering `Transform`.
	fn world() -> World {
		let world = <(ScenePlugin, TimelinePlugin)>::world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Transform>();
		world
	}

	/// The scene of `garden.bsx` held from `pairs` as they stand, and its
	/// site.
	fn hold<'a>(
		world: &mut World,
		pairs: impl IntoIterator<Item = (&'a str, Entity)>,
	) -> Entity {
		TransientScene::hold(
			world,
			PackageKey::parse("did:web:beetmania.beet.org/beetmania#main")
				.unwrap(),
			fwd_path!("garden.bsx"),
			pairs.into_iter().map(|(text, entity)| (key(text), entity)),
		)
		.unwrap()
	}

	/// A sampler of `timeline` over the scene at `site`.
	fn sampler(
		world: &mut World,
		site: Entity,
		timeline: &Timeline,
	) -> TimelineSampler {
		let bodies = TimelineSampler::bodies(world, site).unwrap();
		TimelineSampler::new(timeline, &bodies, &SampleTypes::of(world))
			.unwrap()
	}

	/// A second's growth of `leaf`'s scale from nothing to one.
	fn growing(world: &World) -> Timeline {
		let scale = world
			.resource::<DefIds>()
			.of(
				&world.resource::<AppTypeRegistry>().read(),
				core::any::TypeId::of::<Transform>(),
			)
			.unwrap()
			.xmap(SceneAddress::of_component)
			.with_place([key("leaf")])
			.with_field(FieldPath::parse("scale"));
		let mut timeline = Timeline::default();
		timeline.push_ease(
			scale,
			Segment::new(value!([0., 0., 0.]), value!([1., 1., 1.])),
		);
		timeline
	}

	fn scale(world: &World, entity: Entity) -> Vec3 {
		world.get::<Transform>(entity).unwrap().scale
	}

	#[beet_core::test]
	fn writes_a_field_by_its_def_id() {
		let mut world = world();
		let leaf = world.spawn(Transform::default()).id();
		let site = hold(&mut world, [("leaf", leaf)]);
		let timeline = growing(&world);
		let sampler = sampler(&mut world, site, &timeline);
		sampler.apply(&mut world, site, millis(250)).unwrap();
		scale(&world, leaf).xpect_eq(Vec3::splat(0.25));
		// and seeks back
		sampler.apply(&mut world, site, millis(1000)).unwrap();
		sampler.apply(&mut world, site, millis(500)).unwrap();
		scale(&world, leaf).xpect_eq(Vec3::splat(0.5));
	}

	/// A reload keys the document's entities afresh, and the next apply
	/// writes the new ones over the reloaded scene, never the old.
	#[beet_core::test]
	fn follows_a_reload() {
		let mut world = world();
		let before = world.spawn(Transform::default()).id();
		let site = hold(&mut world, [("leaf", before)]);
		let timeline = growing(&world);
		let sampler = sampler(&mut world, site, &timeline);
		sampler.apply(&mut world, site, millis(250)).unwrap();
		let after = world
			.spawn(Transform::default().with_translation(Vec3::X))
			.id();
		let reloaded = hold(&mut world, [("leaf", after)]);
		let scene =
			world.entity_mut(reloaded).take::<TransientScene>().unwrap();
		world.entity_mut(site).insert(scene);
		sampler.apply(&mut world, site, millis(500)).unwrap();
		scale(&world, after).xpect_eq(Vec3::splat(0.5));
		scale(&world, before).xpect_eq(Vec3::splat(0.25));
	}

	/// An entity a timeline inserts is spawned as it is shown, and
	/// despawned again once a seek goes back before it.
	#[beet_core::test]
	fn spawns_and_despawns_as_it_seeks() {
		let mut world = world();
		let leaf = world.spawn(Transform::default()).id();
		let site = hold(&mut world, [("leaf", leaf)]);
		let mut timeline = Timeline::default();
		timeline.push(millis(100), TimelineEdit::Patch {
			target: SceneAddress::parse(
				"leaf/+3lf2a7kq3xc2a",
				AddressRoot::Compiled,
			)
			.unwrap(),
			op: PatchOp::Insert {
				after: None,
				components: default(),
			},
		});
		let sampler = sampler(&mut world, site, &timeline);
		let children = |world: &World| {
			world
				.get::<Children>(leaf)
				.map_or(0, |children| children.len())
		};
		sampler.apply(&mut world, site, millis(100)).unwrap();
		children(&world).xpect_eq(1);
		sampler.apply(&mut world, site, millis(0)).unwrap();
		children(&world).xpect_eq(0);
	}
}
