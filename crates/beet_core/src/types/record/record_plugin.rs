use super::*;
use crate::prelude::*;

/// Plugin that enables record synchronization for field values.
///
/// This plugin:
/// - Links [`FieldRef`] components to their associated records
/// - Automatically updates [`Value`] when records change (read path)
/// - Writes a changed [`Value`] back into its record field (write-back)
///
/// # Example
///
/// ```
/// use beet_core::prelude::*;
///
/// let mut world = RecordPlugin::world();
///
/// // Create a record with a value child
/// world.spawn((
///     Record::inline(value!({ "name": "Alice" })),
///     children![(Value::default(), FieldRef::new("name"))],
/// ));
///
/// // After update, Value will contain Str("Alice")
/// world.update_local();
///
/// let values = world.query_once::<(&Value, &FieldRef)>();
/// let (value, _) = &values[0];
/// assert_eq!(*value, &Value::Str("Alice".into()));
/// ```
#[derive(Default)]
pub struct RecordPlugin;

impl Plugin for RecordPlugin {
	fn build(&self, app: &mut App) {
		#[cfg(feature = "serde")]
		app.register_type::<HeldVerb>()
			.register_type::<RecordVerb>();
		app
			// a binding's `$entity:Name/` target resolves by ancestry
			.install_types::<CorePlugin>()
			// Register record types
			.register_type::<Record>()
			.register_type::<RecordId>()
			.register_type::<RecordNameField>()
			.register_type::<Props>()
			.register_type::<RecordRef>()
			.register_type::<RecordRefs>()
			.register_type::<DocumentSchema>()
			.register_type::<RecordPath>()
			.register_type::<OnMissing>()
			.register_type::<WritePolicy>()
			.register_type::<FieldRef>()
			.register_type::<SourceFieldRef>()
			.register_type::<UserFieldRef>()
			.register_type::<UserFieldPin>()
			.register_type::<ContentRef>()
			.register_type::<ContentRefs>()
			.register_type::<BindingTarget>()
			.register_type::<FieldSegment>()
			.register_type::<FieldScope>()
			// a list's generator and the item template it clones
			.register_type::<ReactiveChildren>()
			.register_type::<Show>()
			.register_type::<Prefab>()
			.install_types::<Held>()
			.register_type::<ResolvedFieldPath>()
			.register_type::<Value>()
			.register_type::<Map>()
			.register_type::<ValueSchema>()
			.register_type::<RelationMeta>()
			// the shapes a reference resolves to, the intrinsic ones held
			.init_resource::<SchemaRegistry>();
		// the hierarchy is the relation bevy keeps acyclic in the world, so a
		// scene edit is checked against it before the world sees the write
		RelationMeta::acyclic().register::<ChildOf>(
			&mut app.world().resource::<AppTypeRegistry>().write(),
		);

		app
			// Add observers and systems
			.add_observer(link_field_to_record)
			.add_observer(unlink_field_from_record)
			.add_observer(resolve_field_path);

		#[cfg(feature = "serde")]
		app.register_type::<ReflectFieldRef>()
			.register_type::<ReflectSourceRef>()
			.register_type::<ResourceFieldRef>()
			.register_type::<ParamRef>();

		// the binding syncs mirror a `Value` to/from a reflected component or
		// resource field, the generalization of the `Value`-component bind. They
		// run after the record drives `Value` so the read direction lands first.
		// Launch params and resources sync before components so a chained pair
		// (eg `<ExampleComponent value=$res:Type.field>`) seeds outside-in: the
		// source fills the `Value`, which the component sync then propagates.
		#[cfg(feature = "serde")]
		let reflect_sync = (
			sync_param_bindings,
			sync_resource_field_bindings,
			sync_reflect_field_bindings,
		)
			.chain();
		#[cfg(not(feature = "serde"))]
		let reflect_sync = || {};

		// the chain lives in its own on-demand schedule so a one-shot render can
		// run it to settlement ([`RecordSync::settle`]) without driving the
		// whole main loop; the realtime path drives it from `PreUpdate`.
		app.init_schedule(RecordSync);
		app.configure_sets(
			RecordSync,
			(
				RecordSyncSet::Read,
				RecordSyncSet::Rebuild,
				RecordSyncSet::Seed,
				RecordSyncSet::Write,
				RecordSyncSet::Apply,
			)
				.chain(),
		);
		app.add_systems(
			RecordSync,
			(
				(
					update_field_bindings.run_if(field_bindings_need_update),
					sync_schema.run_if(schema_needs_sync),
					sync_record_to_local::<Record>,
					sync_record_to_local::<Props>,
					sync_rebound_fields,
					// after the read path so a same-pass conflict resolves
					// source-wins, before the write-back so the mirrored value lands
					// the same pass.
					sync_source_field_refs,
					// field bindings run between the read path and the write-back,
					// so a record change reaches the component/resource and an
					// edit there reaches the record, both within one pass.
					reflect_sync,
				)
					.chain()
					.in_set(RecordSyncSet::Read),
				(
					#[cfg(feature = "serde")]
					update_reactive_children,
					update_shows,
				)
					.in_set(RecordSyncSet::Rebuild),
				(
					update_field_bindings,
					sync_record_to_local::<Record>,
					sync_record_to_local::<Props>,
				)
					.chain()
					.run_if(rows_spawned)
					.in_set(RecordSyncSet::Seed),
				sync_local_to_record.in_set(RecordSyncSet::Write),
			),
		);
		// with `bevy_async` the per-frame run waits for the async sync point so an
		// async field write lands the same pass.
		#[cfg(feature = "bevy_async")]
		app.add_systems(
			PreUpdate,
			run_record_sync.after(async_world_sync_point::<BeetAsyncSyncPoint>),
		);
		#[cfg(not(feature = "bevy_async"))]
		app.add_systems(PreUpdate, run_record_sync);

		app.add_message::<RequestFrame>();
		#[cfg(feature = "bevy_async")]
		app.add_systems(
			Last,
			request_unsettled_frame.before(FrameWaker::wake_on_request),
		);
		#[cfg(not(feature = "bevy_async"))]
		app.add_systems(Last, request_unsettled_frame);
	}
}

/// Requests the next frame while this one changed a value or a record, the
/// live counterpart of [`RecordSync::settle`]: a pass a frame carries a
/// binding chain one hop, so a typed value reaches its record the frame after
/// and whatever else is bound to it the frame after that.
fn request_unsettled_frame(
	changed: Query<(), Or<(Changed<Value>, Changed<Record>, Changed<Props>)>>,
	mut frames: MessageWriter<RequestFrame>,
) {
	if !changed.is_empty() {
		frames.write(RequestFrame);
	}
}

/// Whether a [`ReactiveChildren`] spawned rows since the last check.
fn rows_spawned(rows: Query<(), Added<ReactiveChild>>) -> bool {
	!rows.is_empty()
}

/// Per-frame driver: one [`RecordSync`] pass.
fn run_record_sync(world: &mut World) { world.run_schedule(RecordSync); }

/// The record sync chain's schedule: one read/write pass between every
/// [`Record`], its bound [`Value`] entities, and the reflected
/// component/resource bindings, phased by [`RecordSyncSet`].
///
/// Driven from `PreUpdate` each frame, and on demand by render paths via
/// [`RecordSync::settle`].
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct RecordSync;

impl RecordSync {
	/// One sync pass may not settle a multi-hop binding chain (eg resource ->
	/// `Value` <-> props field -> body binding): each hop lands one pass later.
	/// A well-formed tree settles within a few passes; the cap only guards a
	/// pathological cycle (the inequality guards make those converge too).
	const MAX_SETTLE_PASSES: usize = 8;

	/// Run the sync chain until a pass changes no [`Value`] or [`Record`],
	/// so a one-shot render (eg HTML SSR) observes fully synced bindings.
	///
	/// A no-op when the schedule is not registered (no [`RecordPlugin`]).
	pub fn settle(world: &mut World) {
		for _ in 0..Self::MAX_SETTLE_PASSES {
			let before = world.change_tick();
			if world.try_run_schedule(RecordSync).is_err() {
				return;
			}
			let this_run = world.change_tick();
			let changed =
				world.query::<Ref<Value>>().iter(world).any(|value| {
					value.last_changed().is_newer_than(before, this_run)
				}) || world.query::<Ref<Record>>().iter(world).any(|record| {
					record.last_changed().is_newer_than(before, this_run)
				}) || world.query::<Ref<Props>>().iter(world).any(|props| {
					props.last_changed().is_newer_than(before, this_run)
				});
			if !changed {
				return;
			}
		}
		warn!(
			"record sync did not settle within {} passes",
			Self::MAX_SETTLE_PASSES
		);
	}
}

/// The phases of a [`RecordSync`] pass, in order.
///
/// A generation reconciles *between* the read path and the write-back: it is
/// rebuilt against the record as read this pass, so a control born of a
/// shape the record no longer has is despawned before it can write. Left
/// after the write-back, a list row's freshly seeded leaves outlive the row
/// for one pass whenever the list shrinks (an async revert landing at the sync
/// point) and seed their defaults back into the shorter list, recreating the
/// row as a partial object. A downstream generation (a schema form's rows,
/// entries and payloads) joins [`Rebuild`](Self::Rebuild) for the same reason.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub enum RecordSyncSet {
	/// Record → local: the read path and the mirrors it feeds.
	Read,
	/// Generations reconciled against what was just read.
	Rebuild,
	/// The read path again for the rows a rebuild just cloned, so a fresh
	/// row paints its item on the pass that spawned it.
	Seed,
	/// Local → record: the write-back.
	Write,
	/// Record → world: a record the world is built from (`beet_scene`'s
	/// `SceneDocument`) drives it, behind the write-back, so an edit reaches
	/// the live entity in the pass it reaches the record and a refused one
	/// is reverted before anything reads it.
	Apply,
}

#[cfg(test)]
mod test {
	use super::*;

	#[crate::test]
	fn text_field_syncs_on_insert() {
		let mut world = RecordPlugin::world();

		// Create record with a value child
		world.spawn((
			Record::inline(value!({ "greeting": "Hello" })),
			children![(Value::default(), FieldRef::new("greeting"))],
		));

		// Run update to trigger sync
		world.update_local();

		// Verify value was updated
		let (value, _) = &world.query_once::<(&Value, &FieldRef)>()[0];
		(*value).clone().xpect_eq(Value::Str("Hello".into()));
	}

	/// Two values bound to one field agree a few frames after either is
	/// edited, in a runtime with nothing else to wake it.
	///
	/// REGRESSION: the second followed at the runner's heartbeat, ten seconds
	/// on, and an edit quit before then was never saved.
	#[cfg(all(feature = "bevy_async", not(target_arch = "wasm32")))]
	#[crate::test]
	fn an_edit_settles_before_a_runtime_rests() {
		#[derive(Component)]
		struct Edited;

		let mut app = App::new();
		app.add_plugins((
			WakeRunnerPlugin::minimal(),
			AsyncPlugin::default(),
			RecordPlugin,
		));
		app.world_mut().spawn((
			Record::inline(value!({ "name": "old" })),
			children![
				(Edited, Value::default(), FieldRef::new("name")),
				(Value::default(), FieldRef::new("name")),
			],
		));
		let start = Instant::now();
		let resting = Duration::from_millis(300);
		app.add_systems(
			Update,
			move |mut edited: Local<bool>,
			      mut values: Query<(&mut Value, Has<Edited>)>,
			      mut exit: MessageWriter<AppExit>| {
				let new = Value::Str("new".into());
				if !*edited && start.elapsed() > resting {
					*edited = true;
					for (mut value, _) in
						values.iter_mut().filter(|(_, edited)| *edited)
					{
						*value = new.clone();
					}
				}
				if values
					.iter()
					.any(|(value, edited)| !edited && *value == new)
				{
					exit.write(AppExit::Success);
				}
			},
		);
		// the one wake: the update the edit is made in
		let waker = app.world().resource::<FrameWaker>().clone();
		std::thread::spawn(move || {
			std::thread::sleep(resting * 2);
			waker.wake();
		});
		app.run();
		(start.elapsed() < WakeRunnerPlugin::REST / 2).xpect_true();
	}

	#[crate::test]
	fn text_field_syncs_on_document_change() {
		let mut world = RecordPlugin::world();

		// Create record with a value child
		let card = world
			.spawn((Record::inline(value!({ "count": 0i64 })), children![(
				Value::default(),
				FieldRef::new("count")
			)]))
			.id();

		world.update_local();

		// Initial value
		let (value, _) = &world.query_once::<(&Value, &FieldRef)>()[0];
		(*value).clone().xpect_eq(Value::Int(0));

		// Update the record
		world.entity_mut(card).get_mut::<Record>().unwrap().value =
			value!({ "count": 42i64 });

		world.update_local();

		// Value should be updated
		let (value, _) = &world.query_once::<(&Value, &FieldRef)>()[0];
		(*value).clone().xpect_eq(Value::Int(42));
	}

	#[crate::test]
	fn text_field_with_nested_path() {
		let mut world = RecordPlugin::world();

		world.spawn((
			Record::inline(value!({ "user": { "name": "Bob" } })),
			children![(Value::default(), FieldRef::new(vec!["user", "name"]))],
		));

		world.update_local();

		let (value, _) = &world.query_once::<(&Value, &FieldRef)>()[0];
		(*value).clone().xpect_eq(Value::Str("Bob".into()));
	}

	#[crate::test]
	fn multiple_text_fields_same_document() {
		let mut world = RecordPlugin::world();

		world.spawn((
			Record::inline(value!({
				"first": "Alice",
				"second": "Bob"
			})),
			children![
				(Value::default(), FieldRef::new("first")),
				(Value::default(), FieldRef::new("second"))
			],
		));

		world.update_local();

		let results: Vec<_> = world
			.query_once::<(&Value, &FieldRef)>()
			.iter()
			.map(|(value, _)| (*value).clone())
			.collect();

		results.contains(&Value::Str("Alice".into())).xpect_true();
		results.contains(&Value::Str("Bob".into())).xpect_true();
	}

	#[crate::test]
	fn text_block_with_field_ref() {
		let mut world = RecordPlugin::world();

		world.spawn((Record::inline(value!({ "name": "World" })), children![
			Value::Str("Hello, ".into()),
			(FieldRef::new("name"), Value::default()),
		]));

		world.update_local();

		// Find the value content with field ref
		let results: Vec<_> = world
			.query_once::<(&Value, Option<&FieldRef>)>()
			.iter()
			.map(|(value, field)| ((*value).clone(), field.is_some()))
			.collect();

		// One should be static "Hello, ", one should be dynamic "World"
		results
			.iter()
			.any(|(value, has_field)| {
				*value == Value::Str("Hello, ".into()) && !has_field
			})
			.xpect_true();
		results
			.iter()
			.any(|(value, has_field)| {
				*value == Value::Str("World".into()) && *has_field
			})
			.xpect_true();
	}
}
