//! Structure recorded: runs inserting instances and removing entities,
//! played live and baked.
use super::test::*;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// The document a run inserts, a rect keyed `seed` of no width.
const SEED: &str = r#"<rect bx:ref="seed" width="0"/>"#;

/// A seed widening itself from load, from 0 to 10 over 100ms.
const SPROUT: &str = r#"<rect bx:ref="seed" width="0"/>
<Tween field="@width" from="0" to="10" duration="100ms" ease=EaseFunction::Linear
	{(RunOnReady, ActionOf($entity:seed))}/>"#;

fn key(text: &str) -> EntityKey { EntityKey::parse(text).unwrap() }

/// A world and the site of a run `actions` makes of a leaf, the world
/// linking the package `seed.bsx` and `sprout.bsx` are compiled into.
async fn garden<B: Bundle>(
	actions: impl FnOnce(Entity) -> B,
) -> (World, Entity, Entity, Entity) {
	let mut world = world();
	let store = BlobStore::temp();
	store.insert(&fwd_path!("seed.bsx"), SEED).await.unwrap();
	store
		.insert(&fwd_path!("sprout.bsx"), SPROUT)
		.await
		.unwrap();
	let linked = linked(&mut world, &store).await;
	world.global_mut().insert((store, linked));
	let (site, leaf, root) = picture(&mut world, actions);
	(world, site, leaf, root)
}

/// The package `store` holds, compiled and linked in `world`.
async fn linked(world: &mut World, store: &BlobStore) -> LinkedPackage {
	let store = store.clone();
	world
		.run_async_local_then(async move |world| {
			LinkedPackage::compile_documents(&world, &store).await
		})
		.await
		.unwrap()
}

/// An insert of `document` under `leaf`.
fn insert(leaf: Entity, document: &str) -> impl Bundle {
	(
		InsertInstance::new(DocPath::parse(document).unwrap()),
		ActionOf(leaf),
	)
}

/// Marks a tween [`aim`] points at the last seed inserted.
#[derive(Component)]
struct Aimed;

/// An action pointing every [`Aimed`] tween at the `seed` entity of the last
/// instance of `seed.bsx` built.
fn aim() -> impl Bundle {
	Action::<(), Outcome>::new_system(
		|_: In<ActionContext>,
		 mut commands: Commands,
		 aimed: Query<Entity, With<Aimed>>,
		 activations: Query<&Activation>| {
			let seed = activations
				.iter()
				.filter(|activation| activation.path.as_str() == "seed.bsx")
				.last()
				.and_then(|activation| activation.keys.world(key("seed")))
				.unwrap();
			for tween in aimed {
				commands.entity(tween).insert(ActionOf(seed));
			}
			Outcome::PASS
		},
	)
}

/// A tween of the aimed seed's width from 0 to 10 over 100ms, linearly.
fn widen() -> impl Bundle {
	(
		Tween::new("@width", "10")
			.unwrap()
			.from("0")
			.lasting(millis(100))
			.eased(EaseFunction::Linear),
		Aimed,
	)
}

/// The target of every insert `baked` records, in order.
fn inserts(baked: &BakedTimeline) -> Vec<SceneAddress> {
	baked
		.timeline()
		.iter()
		.filter_map(|(_, edit)| match edit {
			TimelineEdit::Patch {
				target,
				op: PatchOp::Insert { .. },
			} => Some(target.clone()),
			_ => None,
		})
		.collect()
}

/// Bakes the document at `site` and marks its end shown, as a frame's bake
/// does.
async fn bake_shown(world: &mut World, site: Entity) -> BakedTimeline {
	let baked = bake(world, site).await.unwrap();
	let end = baked.timeline().duration();
	baked
		.sampler(world)
		.unwrap()
		.mark_shown(world, site, end)
		.unwrap();
	baked
}

/// A loop's inserts are keyed by their action and their count, alike on
/// every bake.
#[beet_core::test]
async fn keys_a_loops_inserts_alike_on_every_bake() {
	let run = |leaf| (RepeatTimes::new(3), children![insert(leaf, "seed.bsx")]);
	let mut keyed = Vec::new();
	for _ in 0..2 {
		let (mut world, site, ..) = garden(run).await;
		keyed.push(inserts(&bake(&mut world, site).await.unwrap()));
	}
	keyed[0].clone().xpect_eq(keyed[1].clone());
	keyed[0]
		.iter()
		.map(|target| target.entity().unwrap().clone())
		.collect::<Vec<_>>()
		.xpect_eq(
			(0..3)
				.map(|count| {
					ScenePatch::spawn_key(&key("leaf"), &key("run.1"), count)
				})
				.collect::<Vec<_>>(),
		);
}

/// A tween of an entity an inserted instance built samples absent before the
/// insert, eased during the tween and at its end after.
#[beet_core::test]
async fn samples_a_tween_of_an_inserted_entity() {
	let (mut world, site, ..) = garden(|leaf| {
		(Sequence::new(), children![
			EndInDuration::pass(millis(100)),
			insert(leaf, "seed.bsx"),
			aim(),
			widen(),
		])
	})
	.await;
	let baked = bake(&mut world, site).await.unwrap();
	let inserted = inserts(&baked)[0].entity().unwrap().clone();
	let width = SceneAddress::of_attribute("width")
		.with_place([inserted.clone(), key("seed")]);
	let sampler = baked.sampler(&world).unwrap();
	let at = |time| sampler.sample(millis(time)).unwrap();
	at(50).body.entities.contains_key(&inserted).xpect_false();
	at(50).value(&width).xpect_none();
	at(100).value(&width).xpect_eq(Some(Value::str("0")));
	at(150).value(&width).xpect_eq(Some(Value::str("5")));
	at(250).value(&width).xpect_eq(Some(Value::str("10")));
}

/// A remove samples its entity and every action related to it gone after
/// it, and back before it, which a sample shown brings back to the world.
#[beet_core::test]
async fn samples_a_remove_after_and_then_before() {
	let (mut world, site, leaf, _) = garden(|leaf| {
		(Sequence::new(), children![
			EndInDuration::pass(millis(100)),
			(RemoveEntity, ActionOf(leaf)),
		])
	})
	.await;
	let baked = bake_shown(&mut world, site).await;
	world.get_entity(leaf).is_err().xpect_true();
	let sampler = baked.sampler(&world).unwrap();
	let holds = |time, text| {
		sampler
			.sample(millis(time))
			.unwrap()
			.body
			.entities
			.contains_key(&key(text))
	};
	holds(100, "leaf").xpect_false();
	// the remove itself, related to the leaf
	holds(100, "run.2").xpect_false();
	holds(50, "leaf").xpect_true();
	holds(50, "run.2").xpect_true();
	sampler.apply(&mut world, site, millis(50)).unwrap();
	let shown = world
		.get::<TransientScene>(site)
		.unwrap()
		.keys
		.world(key("leaf"))
		.unwrap();
	world.get::<Element>(shown).unwrap().tag().xpect_eq("rect");
}

/// A sample shows an instance the run inserted as an inserted entity holding
/// its [`Instance`], which builds as on any load.
#[beet_core::test]
async fn a_sample_shows_an_inserted_instance_that_builds() {
	let (mut world, site, ..) = garden(|leaf| {
		(Sequence::new(), children![
			EndInDuration::pass(millis(100)),
			insert(leaf, "seed.bsx"),
		])
	})
	.await;
	let baked = bake_shown(&mut world, site).await;
	let inserted = inserts(&baked)[0].entity().unwrap().clone();
	let sampler = baked.sampler(&world).unwrap();
	let shown = |world: &World| {
		world
			.get::<TransientScene>(site)
			.unwrap()
			.keys
			.world(&inserted)
			.filter(|entity| world.get_entity(*entity).is_ok())
	};
	let built = shown(&world).unwrap();
	sampler.apply(&mut world, site, millis(0)).unwrap();
	shown(&world).xpect_none();
	sampler.apply(&mut world, site, millis(100)).unwrap();
	let rebuilt = shown(&world).unwrap();
	(rebuilt != built).xpect_true();
	let activation = world.get::<Activation>(rebuilt).unwrap();
	activation.path.as_str().xpect_eq("seed.bsx");
	let seed = activation.keys.world(key("seed")).unwrap();
	world.get::<Element>(seed).unwrap().tag().xpect_eq("rect");
}

/// A remove's caller hears it pass while its entity is still there, the
/// entity going as the commands after it apply.
#[beet_core::test]
async fn a_removes_caller_hears_before_its_entity_goes() {
	let mut world = world();
	let leaf = world.spawn(Element::new("rect")).id();
	let action = world.spawn((RemoveEntity, ActionOf(leaf))).id();
	let heard = Store::<Option<(Outcome, bool)>>::default();
	let store = heard.clone();
	world.commands().entity(action).call(
		(),
		OutHandler::<Outcome>::new(move |mut commands, result| {
			let outcome = result?;
			commands.commands.queue(move |world: &mut World| {
				store.set(Some((outcome, world.get_entity(leaf).is_ok())));
			});
			Ok(())
		}),
	);
	step(&mut world, 2).await;
	heard.get().xpect_eq(Some((Outcome::PASS, true)));
	world.get_entity(leaf).is_err().xpect_true();
	world.get_entity(action).is_err().xpect_true();
}

/// A change of an entity a run spawned other than by [`InsertInstance`] is
/// refused naming the action and the way that keys an insert.
#[beet_core::test]
async fn refuses_a_change_of_an_entity_spawned_otherwise() {
	let (mut world, site, ..) = garden(|leaf| {
		(Sequence::new(), ActionOf(leaf), children![
			Action::<(), Outcome>::new_system(
				|cx: In<ActionContext>,
				 targets: ActionOfQuery,
				 mut commands: Commands,
				 aimed: Query<Entity, With<Aimed>>| {
					let stray = commands
						.spawn((
							Element::new("rect"),
							ChildOf(targets.entity(cx.caller.id())),
						))
						.id();
					for tween in aimed {
						commands.entity(tween).insert(ActionOf(stray));
					}
					Outcome::PASS
				}
			),
			widen(),
		])
	})
	.await;
	bake(&mut world, site)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("`Tween`")
		.xpect_contains("other than by `<InsertInstance>`");
}

/// A document entity a run removed other than by [`RemoveEntity`] is
/// refused naming its place.
#[beet_core::test]
async fn refuses_a_document_entity_removed_otherwise() {
	let (mut world, site, leaf, _) = garden(|leaf| {
		(Sequence::new(), children![(
			Action::<(), Outcome>::new_system(
				|cx: In<ActionContext>,
				 targets: ActionOfQuery,
				 mut commands: Commands| {
					commands.entity(targets.entity(cx.caller.id())).despawn();
					Outcome::PASS
				}
			),
			ActionOf(leaf),
		)])
	})
	.await;
	bake(&mut world, site)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("no `<RemoveEntity/>` records")
		.xpect_contains("`leaf`");
	world.get_entity(leaf).is_err().xpect_true();
}

/// Played live with no bake, a run inserts an instance and then removes the
/// entity holding it.
#[beet_core::test]
async fn inserts_and_removes_live() {
	let (mut world, _, leaf, root) = garden(|leaf| {
		(Sequence::new(), children![
			insert(leaf, "seed.bsx"),
			EndInDuration::pass(millis(48)),
			(RemoveEntity, ActionOf(leaf)),
		])
	})
	.await;
	let seeds = |world: &mut World| {
		world
			.query::<&Activation>()
			.iter(world)
			.filter(|activation| activation.path.as_str() == "seed.bsx")
			.count()
	};
	let ended = call(&mut world, root);
	let mut seen = 0;
	for _ in 0..20 {
		step(&mut world, 1).await;
		seen = seen.max(seeds(&mut world));
		if ended.get().is_some() {
			break;
		}
	}
	ended.get().xpect_eq(Some(Outcome::PASS));
	seen.xpect_eq(1);
	seeds(&mut world).xpect_eq(0);
	world.get_entity(leaf).is_err().xpect_true();
}

/// The site of `garden`, a document beside `seed.bsx` and `sprout.bsx`,
/// loaded held inert as `beet render` loads one, so only the bake calls its
/// load verbs.
async fn authored(world: &mut World, garden: &'static str) -> Entity {
	let store = BlobStore::temp();
	store.insert(&fwd_path!("seed.bsx"), SEED).await.unwrap();
	store
		.insert(&fwd_path!("sprout.bsx"), SPROUT)
		.await
		.unwrap();
	store
		.insert(&fwd_path!("garden.bsx"), garden)
		.await
		.unwrap();
	let linked = linked(world, &store).await;
	let root = world.spawn((Inert, store, linked)).id();
	let site = world
		.spawn((
			ChildOf(root),
			Instance::new(DocPath::parse("garden.bsx").unwrap()),
		))
		.id();
	TemplatePending::settle_owned(world).await;
	site
}

/// A document authoring both actions in BSX builds and bakes as `beet
/// render` bakes one.
#[beet_core::test]
async fn bakes_an_authored_document() {
	let mut world = world();
	let site = authored(
		&mut world,
		r#"<rect bx:ref="leaf"/>
<rect bx:ref="weed"/>
<Sequence {(RunOnReady, ActionOf($entity:leaf))}>
	<InsertInstance document="seed.bsx"/>
	<RemoveEntity {ActionOf($entity:weed)}/>
</Sequence>"#,
	)
	.await;
	let baked = bake(&mut world, site).await.unwrap();
	let sampler = baked.sampler(&world).unwrap();
	let end = sampler.sample(baked.timeline().duration()).unwrap();
	inserts(&baked)
		.iter()
		.map(|target| target.entity().unwrap().as_str().starts_with("leaf/~"))
		.collect::<Vec<_>>()
		.xpect_eq(vec![true]);
	end.body.entities.contains_key(&key("weed")).xpect_false();
	end.body.entities.contains_key(&key("leaf")).xpect_true();
}

/// An inserted instance's own load verbs are called as the bake inserts it,
/// as a live run runs them on its ready, the timeline ending once they end.
#[beet_core::test]
async fn calls_an_inserted_instances_load_verbs() {
	let mut world = world();
	let site = authored(
		&mut world,
		r#"<rect bx:ref="leaf"/>
<InsertInstance document="sprout.bsx" {(RunOnReady, ActionOf($entity:leaf))}/>"#,
	)
	.await;
	let baked = bake(&mut world, site).await.unwrap();
	baked.timeline().duration().xpect_eq(millis(100));
	let inserted = inserts(&baked)[0].entity().unwrap().clone();
	let width =
		SceneAddress::of_attribute("width").with_place([inserted, key("seed")]);
	let sampler = baked.sampler(&world).unwrap();
	let at = |time| sampler.sample(millis(time)).unwrap().value(&width);
	at(50).xpect_eq(Some(Value::str("5")));
	at(100).xpect_eq(Some(Value::str("10")));
}
