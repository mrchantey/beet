//! [`LayeredRecord`]: a record kept through [`Records`], an inline one
//! named by its place in the scene.
use super::scene_target::PlaceState;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::change_detection::Tick;

/// An inline [`Record`] its scene authored ([`AuthoredRecord`]) is named by
/// its place ([`SceneTarget::place`], [`RecordId::Inline`]) as it lands, and
/// where its user's records are stored ([`Records`]) this lays it over what
/// is stored under that name, so it is read back on the next build of the
/// scene: a reload, a restart, another session of the same user.
///
/// What is stored is what the user set over the default its scene declares
/// ([`RecordDefault`], a binding's `=init` or a spread's value), so an
/// author's changed default reaches every field nobody wrote and none that
/// was, and a record nobody wrote stores nothing, however often it is read.
/// An edit outlives the page it was made on ([`RecordWrites`]).
///
/// A [`Record`] its scene did not author, one with no place and one whose
/// user's records are kept in memory stay on their entity, gone with it.
///
/// A named record ([`RecordId::Named`]) is kept the same way, what is stored
/// being the whole record rather than what was set over its default, since
/// it is a record of its collection anyone reads (`NamedRecords`). Its write
/// lays the edited value over what is stored, so a key its collection's
/// fields do not declare, a removed field's or a newer release's, survives.
///
/// A record whose read fails is never loaded: its entity keeps the default
/// and carries the [`RecordFailure`] and its classes, the failure is raised
/// once and listed in [`RecordFailures`], and an edit made meanwhile stays on
/// the entity, never sent. The next build of the scene reads it again, as
/// does a [`ResetRecord`].
///
/// Beneath a [`Draft`] a write lands in the draft's session layer, an inline
/// record's as its whole value so a field set back to its default hides what
/// the user's space holds, and the record and each element it is shown by carry
/// [`UnsavedRecord`] until the draft is saved or discarded.
#[derive(Debug, Component)]
pub struct LayeredRecord {
	/// The layers it is kept in.
	records: Records,
	/// Whether what is stored has been laid over the default.
	loaded: bool,
	/// What was last read or sent to be stored as it is written, so a change
	/// equal to it writes nothing: for an inline record what was set over its
	/// default, for a named one the whole row.
	stored: Option<Value>,
	/// Whether a layer held it when it was last read or sent, false of a named
	/// one shown by its defaults alone, whose `stored` is those.
	is_held: bool,
}

/// On a row just listed, what its list read of its record, until the record is
/// read by itself: what it shows is then told from an edit of its user's, which
/// alone is laid over what is read.
#[derive(Debug, Component)]
#[component(clone_behavior = Ignore)]
pub(super) struct ListedValue(pub(super) Value);

/// How many times a [`Record`] was read from its layers, so only its latest
/// read lands, never one begun before its user signed in, and never cloned, so
/// a record cloned from a prefab counts its own.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
#[component(clone_behavior = Ignore)]
pub(super) struct RecordReads(u64);

impl RecordReads {
	/// Begin a read of the record on `entity`, overtaking any in flight, its
	/// surface held until it lands ([`Loading::hold`]). What the record shows
	/// is set aside, so it shows its default until then, while an edit not yet
	/// stored, made before it was ever read or since its last read began, is
	/// laid over what is read.
	pub(super) fn begin(entity: &mut EntityWorldMut) -> Self {
		if let Some(mut layered) = entity.get_mut::<LayeredRecord>()
			&& core::mem::take(&mut layered.loaded)
		{
			let default =
				entity.get::<RecordDefault>().cloned().unwrap_or_default().0;
			if let Some(mut record) = entity.get_mut::<Record>() {
				// no edit, so nothing writes it
				record.bypass_change_detection().value = default;
			}
		}
		let read = Self(entity.get::<Self>().map_or(0, |reads| reads.0 + 1));
		entity.insert(read);
		Loading::hold::<LayeredRecord>(entity);
		read
	}

	/// Whether no later read of the record on `entity` has begun.
	pub(super) fn is_latest(self, world: &World, entity: Entity) -> bool {
		world.get::<Self>(entity) == Some(&self)
	}

	/// End this read, its surface released unless a later one holds it.
	pub(super) fn end(self, entity: &mut EntityWorldMut) {
		if entity.get::<Self>() == Some(&self) {
			Loading::release::<LayeredRecord>(entity);
		}
	}
}

impl LayeredRecord {
	/// Whether the stored value has been read over the default. Nothing is
	/// stored before it, what the user set meanwhile kept over what is read.
	pub fn is_loaded(&self) -> bool { self.loaded }

	/// The layers it is kept in.
	pub fn records(&self) -> &Records { &self.records }

	/// A named record kept in `records`, `stored` its row as read, not laid
	/// over its default yet.
	pub(super) fn named(records: Records, stored: Option<Value>) -> Self {
		Self {
			records,
			loaded: false,
			is_held: stored.is_some(),
			stored,
		}
	}

	/// What `record` stores over `default`: an inline record what was set
	/// over it, or in a draft its whole value, a named one the whole record
	/// laid over its stored row.
	fn written(&self, record: &Record, default: &Value) -> Option<Value> {
		match &record.id {
			Some(RecordId::Named { .. }) => {
				Self::over(self.stored.clone(), record.value.clone()).xsome()
			}
			Some(id) if self.in_draft(id) => record.value.clone().xsome(),
			_ => record.value.diff(default),
		}
	}

	/// Whether a write of `id` lands in a session layer, a draft's.
	fn in_draft(&self, id: &RecordId) -> bool {
		matches!(self.records.layer(id), Ok(Layer::Session))
	}

	/// `value` laid over the row `stored`, keeping each key only the row has.
	fn over(stored: Option<Value>, value: Value) -> Value {
		match stored {
			Some(mut stored @ Value::Map(_)) => {
				stored.merge(value);
				stored
			}
			_ => value,
		}
	}

	/// Place every inline record a scene authored that landed since the last
	/// run, the build that made it having recorded its key map by now.
	pub(crate) fn place_added(
		added: Populated<
			(Entity, &Record),
			// an unselected params-bound record is held on its entity, while
			// an open listed row's url binding is its list's, the row placed
			// as any
			(
				Added<Record>,
				With<AuthoredRecord>,
				Or<(Without<RecordParams>, With<RecordRow>)>,
			),
		>,
		mut commands: Commands,
	) {
		for (entity, _) in added.iter().filter(|(_, record)| record.is_inline())
		{
			commands.queue(move |world: &mut World| Self::place(world, entity));
		}
	}

	/// The id the inline record on `entity` is placed under, placed or not:
	/// a seed file's record is named by its file, a patch over it wherever
	/// the file is read, every other by its place. `None` where it has no
	/// place yet.
	pub(super) fn inline_id(world: &World, entity: Entity) -> Option<RecordId> {
		let entity_ref = world.get_entity(entity).ok()?;
		match (
			entity_ref.contains::<SeedFile>(),
			entity_ref
				.get::<Record>()
				.and_then(|record| record.id.clone()),
		) {
			(true, Some(id @ RecordId::Inline { .. })) => id.xsome(),
			_ => {
				let place = SceneTarget::place(world, entity).ok()?;
				let scene = place.scene().clone()?;
				RecordId::inline(scene, place.place().clone()).xsome()
			}
		}
	}

	/// Name the inline record on `entity` by its place, and read what is
	/// stored over its default where its user's records are stored.
	pub(super) fn place(world: &mut World, entity: Entity) {
		let Some((id, records)) = Self::placement(world, entity) else {
			// a read this ends the wait for has nowhere to land either
			if let Ok(mut entity) = world.get_entity_mut(entity) {
				Loading::release::<LayeredRecord>(&mut entity);
			}
			return;
		};
		if let RecordId::Inline { scene, .. } = &id {
			world
				.resource_mut::<RecordOrphans>()
				.recheck(scene.clone(), &records);
		}
		// its surface's first paint waits for the read, past a seed file's
		// own clear, so a server never paints the default under an edit
		let mut entity_mut = world.entity_mut(entity);
		let reading = RecordReads::begin(&mut entity_mut);
		entity_mut.insert(Self {
			records: records.clone(),
			loaded: false,
			stored: None,
			is_held: false,
		});
		entity_mut.run_async_local(
			async move |entity: AsyncEntity| -> Result {
				// another user's by now
				if !entity
					.with_world(move |world, entity| {
						reading.is_latest(world, entity)
					})
					.await?
				{
					return OK;
				}
				let read = async {
					Ok::<_, RecordFailure>((
						records.stored(&id).await?,
						records.is_drafted(&id).await?,
					))
				}
				.await;
				entity
					.with_world(move |world, entity| {
						// a later read asked the layers after this one did
						if !reading.is_latest(world, entity) {
							return;
						}
						match read {
							Ok((stored, drafted)) => {
								Self::load(world, entity, &id, stored);
								Self::mark_unsaved(world, entity, drafted);
							}
							Err(failure) => Self::fail(world, entity, failure),
						}
						if let Ok(mut entity) = world.get_entity_mut(entity) {
							reading.end(&mut entity);
						}
					})
					.await
			},
		);
	}

	/// The id the inline record on `entity` is named by, now that it is, and
	/// the records storing it, `None` where it has no place or nothing stores
	/// it.
	fn placement(
		world: &mut World,
		entity: Entity,
	) -> Option<(RecordId, Records)> {
		let id = Self::inline_id(world, entity)?;
		// naming it is no edit, so nothing bound to it syncs again
		world
			.get_mut::<Record>(entity)?
			.bypass_change_detection()
			.id = Some(id.clone());
		let records =
			world.with_state::<RecordsQuery, _>(|query| query.of(entity))?;
		(!records.in_memory(&id)).then_some((id, records))
	}

	/// Read the record on `entity` again from its layers, inline or named, so
	/// it shows what they hold ([`RecordReads::begin`]).
	pub(super) fn read_again(world: &mut World, entity: Entity) {
		let Some(id) = world
			.get::<Record>(entity)
			.and_then(|record| record.id.clone())
		else {
			return;
		};
		RecordReads::begin(&mut world.entity_mut(entity));
		match id {
			RecordId::Inline { .. } => Self::place(world, entity),
			RecordId::Named { .. } => {
				world.entity_mut(entity).run_async_local(
					async move |entity: AsyncEntity| -> Result {
						super::named_record::NamedRecords::place(&entity, id)
							.await
					},
				);
			}
		}
	}

	/// Read every record shown again from its layers, for a write another
	/// runtime of this browser made. What one shows changes only where what is
	/// stored did, so a runtime hearing its own write moves nothing, and an
	/// edit of its own, yet to land or landed as this read, stays: it is the
	/// newer, and is what the others read next. One with an edit on its way is
	/// read once that has landed.
	pub(crate) fn follow(world: &mut World) {
		let shown = Self::shown(world, |_, _| true);
		Self::read_shown(world, shown);
	}

	/// Read each record shown on one of `entities` again, as
	/// [`follow`](Self::follow) does every one.
	pub(super) fn follow_only(world: &mut World, entities: &HashSet<Entity>) {
		let mut shown = Self::shown(world, |_, _| true);
		shown.retain(|shown| entities.contains(&shown.entity));
		Self::read_shown(world, shown);
	}

	/// Read every copy of the record `id` of `records`' user shown in this
	/// world again, ie one page open in two sessions, now a write of it made
	/// through one has landed: nothing where it is shown once, unless it
	/// `is_awaited`, a read having been asked while the write was on its way.
	/// A copy whose last edit, `unsent`, failed to land keeps it.
	///
	/// A copy still [being read](Self::reading), which may have begun before
	/// the write landed, is read again.
	fn follow_copies(
		world: &mut World,
		id: &RecordId,
		records: &Records,
		unsent: Option<Option<Value>>,
		is_awaited: bool,
	) {
		for entity in Self::reading(world, id, records) {
			Self::read_again(world, entity);
		}
		let is_copy = |shown_id: &RecordId, layered: &Self| {
			shown_id == id && layered.records.same_place(id, records)
		};
		if !is_awaited && Self::shown(world, is_copy).len() < 2 {
			return;
		}
		let shown = Self::shown(world, |id, layered| {
			is_copy(id, layered) && unsent.as_ref() != Some(&layered.stored)
		});
		Self::read_shown(world, shown);
	}

	/// Each entity whose read of the record `id` of `records`' user has yet to
	/// land, showing its default until it does.
	fn reading(
		world: &mut World,
		id: &RecordId,
		records: &Records,
	) -> Vec<Entity> {
		world
			.query_filtered_once::<(Entity, &Record, Option<&Self>), (
				With<RecordReads>,
				With<LoadingHold>,
				Without<RecordFailure>,
			)>()
			.into_iter()
			.filter(|(_, record, layered)| {
				record.id.as_ref() == Some(id)
					&& layered.is_none_or(|layered| {
						!layered.loaded && layered.records.same_place(id, records)
					})
			})
			.map(|(entity, ..)| entity)
			.collect()
	}

	/// Each record shown that has loaded and is in no draft, where `filter`
	/// keeps it.
	fn shown(
		world: &mut World,
		filter: impl Fn(&RecordId, &Self) -> bool,
	) -> Vec<ShownRecord> {
		world
			.query_once::<(Entity, &Record, &RecordDefault, Ref<Self>)>()
			.into_iter()
			.filter(|(_, _, _, layered)| layered.loaded)
			.filter_map(|(entity, record, default, layered)| {
				let id = record.id.clone()?;
				(!layered.in_draft(&id) && filter(&id, &layered)).then(|| {
					ShownRecord {
						entity,
						id,
						default: default.0.clone(),
						records: layered.records.clone(),
						since: layered.last_changed(),
					}
				})
			})
			.collect()
	}

	/// Read each of `shown` from its layers and show what it reads
	/// ([`show_stored`](Self::show_stored)), one with a write on its way once
	/// that has landed: a read beside it may answer what was there before, and
	/// take the edit back.
	fn read_shown(world: &mut World, shown: Vec<ShownRecord>) {
		for ShownRecord {
			entity,
			id,
			default,
			records,
			since,
		} in shown
		{
			if world.resource_mut::<RecordWrites>().awaits(&id, &records) {
				continue;
			}
			world.entity_mut(entity).run_async_local(
				async move |entity: AsyncEntity| -> Result {
					// read from its start meanwhile, maybe for another user
					if !entity
						.get(|layered: &Self| layered.loaded)
						.await
						.unwrap_or_default()
					{
						return OK;
					}
					let stored = records.stored(&id).await?;
					let shown =
						records.complete(&id, default, stored.clone()).await?;
					entity
						.with_world(move |world, entity| {
							Self::show_stored(
								world, entity, &id, since, stored, shown,
							)
						})
						.await
				},
			);
		}
	}

	/// When what the record on `entity` shows last changed, `None` before it
	/// has loaded, and while a write of it is on its way, which once landed
	/// has it read again.
	pub(super) fn shown_since(
		world: &mut World,
		entity: Entity,
	) -> Option<Tick> {
		let entity = world.get_entity(entity).ok()?;
		let layered =
			entity.get_ref::<Self>().filter(|layered| layered.loaded)?;
		let since = layered.last_changed();
		let records = layered.records.clone();
		let id = entity.get::<Record>()?.id.clone()?;
		(!world.resource_mut::<RecordWrites>().awaits(&id, &records))
			.then_some(since)
	}

	/// Show `listed`, the record `id` as its list read it over its default,
	/// which showed what it did `since` before the list was read
	/// ([`show_stored`](Self::show_stored)). One in a draft keeps the draft.
	pub(super) fn show_listed(
		world: &mut World,
		entity: Entity,
		id: &RecordId,
		since: Tick,
		listed: Value,
	) {
		let is_drafted = world
			.get::<Self>(entity)
			.is_none_or(|layered| layered.in_draft(id));
		if !is_drafted {
			let stored = listed.clone().xsome();
			Self::show_stored(world, entity, id, since, stored, listed);
		}
	}

	/// Show `shown`, the record `id` over its default now its layers hold
	/// `stored`, unless an edit made here has yet to be stored, or was sent
	/// after `since`, when they were read: hearing that write reads them again.
	fn show_stored(
		world: &mut World,
		entity: Entity,
		id: &RecordId,
		since: Tick,
		stored: Option<Value>,
		shown: Value,
	) {
		let (Some(record), Some(default), Some(layered)) = (
			world.get::<Record>(entity),
			world.get::<RecordDefault>(entity),
			world
				.get_entity(entity)
				.ok()
				.and_then(|entity| entity.get_ref::<Self>()),
		) else {
			return;
		};
		let is_edited = layered.last_changed() != since
			|| layered.written(record, &default.0) != layered.stored
			|| world
				.resource::<RecordWrites>()
				.latest(id, &layered.records)
				.is_some();
		if is_edited || !layered.loaded || record.value == shown {
			return;
		}
		let is_held = stored.is_some();
		let stored = match id.is_inline() {
			true => stored,
			false => Self::over(stored, shown.clone()).xsome(),
		};
		let mut entity = world.entity_mut(entity);
		if let Some(mut layered) = entity.get_mut::<Self>() {
			layered.stored = stored;
			layered.is_held = is_held;
		}
		if let Some(mut record) = entity.get_mut::<Record>() {
			record.value = shown;
		}
	}

	/// Lay `read` over the default, and over both what the user set since
	/// the record was built, clearing any failure it was marked with.
	pub(super) fn load(
		world: &mut World,
		entity: Entity,
		id: &RecordId,
		read: Option<Value>,
	) {
		let Some(layered) = world.get::<Self>(entity) else {
			return;
		};
		// a write still on its way is newer than what the store answered
		let records = layered.records.clone();
		let mut writes = world.resource_mut::<RecordWrites>();
		let read = match writes.latest(id, &records) {
			Some(mut sent) => {
				if let Some(sent) = &mut sent {
					records.hide_undeclared(id, sent);
				}
				sent
			}
			None => read,
		};
		// and one that failed is no part of it, so what is written next
		// changes what was read now
		writes.forget_failed(id, &records);
		let default = world
			.get::<RecordDefault>(entity)
			.cloned()
			.unwrap_or_default()
			.0;
		RecordFailures::clear(world, entity, id);
		let mut entity = world.entity_mut(entity);
		let Some(record) = entity.get::<Record>() else {
			return;
		};
		let shown = record.value.clone();
		// what was listed of it is what it was read as, and no edit
		let listed = entity.take::<ListedValue>();
		let is_listed = listed.is_some();
		let mut base = default.clone();
		if let Some(listed) = listed {
			base.merge(listed.0);
		}
		let set = shown.diff(&base);
		let mut unset = default.clone();
		for over in read.iter().cloned() {
			unset.merge(over);
		}
		// what is stored before the edits made meanwhile, which a draft and a
		// named record hold whole
		let value = match set {
			Some(set) => records
				.rebased(id, &base, &shown, &unset)
				.unwrap_or_else(|| {
					let mut value = unset.clone();
					value.merge(set);
					value
				}),
			None => unset.clone(),
		};
		if let Some(mut record) = entity.get_mut::<Record>() {
			record.value = value;
		}
		if let Some(mut layered) = entity.get_mut::<Self>() {
			layered.loaded = true;
			// one removed since is brought back by no edit of it
			layered.is_held |= is_listed;
			if id.is_inline() {
				layered.is_held = read.is_some();
			}
			layered.stored = match id.is_inline() {
				true if layered.in_draft(id) => unset.xsome(),
				true => read,
				// reading one is no write of it
				false => Self::over(layered.stored.take(), unset).xsome(),
			};
		}
	}

	/// Mark the record on `entity` unsaved, or no longer, and each element
	/// it is shown by: a draft holds an edit of it its owner's layer does not.
	pub(super) fn mark_unsaved(
		world: &mut World,
		entity: Entity,
		unsaved: bool,
	) {
		for marked in Self::marked(world, entity) {
			let mut marked = world.entity_mut(marked);
			match unsaved {
				true => marked.insert(UnsavedRecord),
				false => marked.remove::<UnsavedRecord>(),
			};
		}
	}

	/// Mark the record on `entity` failed, its default kept and nothing sent:
	/// `entity` and each element it holds carry the failure.
	pub(super) fn fail(
		world: &mut World,
		entity: Entity,
		failure: RecordFailure,
	) {
		for marked in Self::marked(world, entity) {
			world.entity_mut(marked).insert(failure.clone());
		}
		RecordFailures::raise(world, entity, failure);
	}

	/// `entity` and the elements its record is shown by: itself where it is
	/// one, else each element directly under it, as a listed row's cloned
	/// `<template>` holds its `<li>`, and the element of each field bound to
	/// it from beyond those, ie in an instance passed the record. What a mark
	/// of the record lands on.
	pub fn marked(world: &World, entity: Entity) -> Vec<Entity> {
		let Ok(holder) = world.get_entity(entity) else {
			return default();
		};
		let is_element =
			|entity: Entity| world.get::<Element>(entity).is_some();
		let mut marked = vec![entity];
		if !is_element(entity) {
			marked.extend(
				holder
					.get::<Children>()
					.into_iter()
					.flat_map(|children| children.iter())
					.filter(|child| is_element(*child)),
			);
		}
		let bound = holder
			.get::<Fields>()
			.into_iter()
			.flat_map(|fields| fields.iter())
			.filter_map(|field| Self::showing(world, field, &marked))
			.collect::<HashSet<_>>();
		marked.extend(bound);
		marked
	}

	/// The element showing `field`, itself or the nearest above it: `None`
	/// where an element of `marked` holds it, whose mark covers it, or where
	/// it has a record of its own, whose marks it carries.
	fn showing(
		world: &World,
		field: Entity,
		marked: &[Entity],
	) -> Option<Entity> {
		let mut above = core::iter::successors(Some(field), |entity| {
			world.get::<ChildOf>(*entity).map(ChildOf::parent)
		})
		.filter(|entity| world.get::<Element>(*entity).is_some())
		.peekable();
		let showing = *above.peek()?;
		let is_covered = above.any(|element| marked.contains(&element));
		(!is_covered && world.get::<Record>(showing).is_none())
			.then_some(showing)
	}

	/// Observer: a field bound to a record already marked, ie in an instance
	/// built since, carries its marks.
	pub(crate) fn mark_bound(
		ev: On<Insert<FieldOf>>,
		fields: Query<&FieldOf>,
		marks: Query<
			(
				Option<&RecordFailure>,
				Option<&UnsavedRecord>,
				Option<&RecordParamsFault>,
				Option<&RecordParamsStale>,
			),
			AnyRecordMark,
		>,
		mut commands: Commands,
	) {
		let Ok(record) = fields.get(ev.entity).map(|field| field.record) else {
			return;
		};
		let Ok((failure, unsaved, fault, stale)) = marks.get(record) else {
			return;
		};
		let field = ev.entity;
		let marks = (
			OnSpawn::insert_option(failure.cloned()),
			OnSpawn::insert_option(unsaved.cloned()),
			OnSpawn::insert_option(fault.cloned()),
			OnSpawn::insert_option(stale.cloned()),
		);
		commands.queue(move |world: &mut World| {
			let marked = Self::marked(world, record);
			let Some(showing) = Self::showing(world, field, &[])
				.filter(|showing| marked.contains(showing))
			else {
				return;
			};
			world.entity_mut(showing).insert(marks);
		});
	}

	/// Observer: an element whose field leaves a marked record, ie bound to
	/// another, loses the marks it carried for it.
	pub(crate) fn unmark_unbound(
		ev: On<Discard<FieldOf>>,
		fields: Query<&FieldOf>,
		marks: Query<(), AnyRecordMark>,
		mut commands: Commands,
	) {
		let Ok(record) = fields.get(ev.entity).map(|field| field.record) else {
			return;
		};
		if !marks.contains(record) {
			return;
		}
		let field = ev.entity;
		commands.queue(move |world: &mut World| {
			// covered or still bound through another field, it keeps them
			let Some(showing) = Self::showing(world, field, &[]) else {
				return;
			};
			if !Self::marked(world, record).contains(&showing) {
				world.entity_mut(showing).remove::<RecordMarks>();
			}
		});
	}

	/// [`store_changed`](Self::store_changed) now, for what reads after it.
	///
	/// The commands waiting are applied first: a cached system is looked up in
	/// a resource scope, which applies them itself once the resource is out, so
	/// one of them storing edits too would register the system under it.
	#[cfg(feature = "records")]
	pub(crate) fn store_edits(world: &mut World) {
		world.flush();
		// skipped where nothing changed, so there is nothing to send
		world.run_system_cached(Self::store_changed).ok();
	}

	/// Store what each changed layered record now sets over its default, or
	/// remove it once it sets nothing.
	pub(crate) fn store_changed(
		mut changed: Populated<
			(Entity, &Record, &RecordDefault, &mut Self),
			Changed<Record>,
		>,
		mut commands: Commands,
	) {
		for (entity, record, default, mut layered) in changed.iter_mut() {
			let Some(id) = record.id.clone() else {
				continue;
			};
			let set = layered.written(record, &default.0);
			if !layered.loaded || set == layered.stored {
				continue;
			}
			let read = RecordRead {
				is_held: core::mem::replace(
					&mut layered.is_held,
					set.is_some(),
				),
				value: core::mem::replace(&mut layered.stored, set.clone()),
			};
			let records = layered.records.clone();
			let (entity, drafted) = (entity, layered.in_draft(&id));
			commands.queue(move |world: &mut World| {
				if drafted {
					Self::mark_unsaved(world, entity, true);
				}
				RecordWrites::send(world, entity, id, records, read, set)
			});
		}
	}
}

/// Every mark of a record's state that the elements showing it carry
/// ([`LayeredRecord::marked`]).
type RecordMarks = (
	RecordFailure,
	UnsavedRecord,
	RecordParamsFault,
	RecordParamsStale,
);

/// A record carrying any of [`RecordMarks`].
type AnyRecordMark = Or<(
	With<RecordFailure>,
	With<UnsavedRecord>,
	With<RecordParamsFault>,
	With<RecordParamsStale>,
)>;

/// A record shown, as it was when it is to be read again.
struct ShownRecord {
	entity: Entity,
	id: RecordId,
	default: Value,
	records: Records,
	/// When what it shows last changed.
	since: Tick,
}

/// The inline records on their way to their stores, one write in flight per
/// record and the latest behind it, so a burst of edits ends on the last, and
/// none of them an entity's, so an edit outlives the page it was made on and
/// a page built again meanwhile reads it ([`LayeredRecord`]).
#[derive(Debug, Default, Resource)]
pub struct RecordWrites {
	/// Those on their way.
	writing: Vec<RecordWriting>,
	/// Those whose last write failed, each what its page last knew to be
	/// stored, so the next write of it sends what the last did not.
	failed: Vec<(RecordId, Records, RecordRead)>,
}

/// One record being stored.
#[derive(Debug)]
struct RecordWriting {
	id: RecordId,
	records: Records,
	/// What its page last knew to be stored, which `set` changes.
	read: RecordRead,
	/// What the record sets over its default, `None` to remove it.
	set: Option<Value>,
	/// Whether `set` has yet to be sent.
	waiting: bool,
	/// Whether the record is to be read again once every edit of it has
	/// landed ([`RecordWrites::awaits`]).
	is_awaited: bool,
	/// Dropped with the write once every edit of the record has landed.
	#[cfg(feature = "records")]
	landed: Vec<OnceValue<()>>,
}

impl RecordWrites {
	/// Send every edit made so far, answering whether each write has landed,
	/// or failed.
	#[cfg(all(
		feature = "records",
		feature = "std",
		not(target_arch = "wasm32")
	))]
	pub(crate) fn have_landed(world: &mut World) -> bool {
		LayeredRecord::store_edits(world);
		world.resource::<Self>().writing.is_empty()
	}

	fn find(
		&mut self,
		id: &RecordId,
		records: &Records,
	) -> Option<&mut RecordWriting> {
		self.writing.iter_mut().find(|write| {
			write.id == *id && write.records.same_place(id, records)
		})
	}

	/// Whether a write of the record `id` is on its way, which then has each
	/// copy of it read again once it has landed, in place of the read asked
	/// for now.
	fn awaits(&mut self, id: &RecordId, records: &Records) -> bool {
		self.find(id, records)
			.map(|write| write.is_awaited = true)
			.is_some()
	}

	/// What the record `id` will hold once every write has landed, `None`
	/// when none is on its way.
	fn latest(
		&self,
		id: &RecordId,
		records: &Records,
	) -> Option<Option<Value>> {
		self.writing
			.iter()
			.find(|write| {
				write.id == *id && write.records.same_place(id, records)
			})
			.map(|write| write.set.clone())
	}

	/// Store `set` as the record `id`, last known to be stored as `read`,
	/// behind any write of it in flight, saying `entity` saved it once it
	/// lands.
	fn send(
		world: &mut World,
		entity: Entity,
		id: RecordId,
		records: Records,
		read: RecordRead,
		set: Option<Value>,
	) {
		let mut writes = world.resource_mut::<Self>();
		let read = writes.forget_failed(&id, &records).unwrap_or(read);
		if let Some(write) = writes.find(&id, &records) {
			if !write.waiting {
				write.read = read;
			}
			write.set = set;
			write.waiting = true;
			return;
		}
		writes.writing.push(RecordWriting {
			id: id.clone(),
			records: records.clone(),
			read,
			set,
			waiting: true,
			is_awaited: false,
			#[cfg(feature = "records")]
			landed: default(),
		});
		world.run_async_local(async move |world: AsyncWorld| {
			// whether any write landed, and what the last to fail held
			let (mut landed, mut unsent) = (false, None);
			let is_awaited = loop {
				let (read, set) = match Self::next(&world, &id, &records).await
				{
					ControlFlow::Continue(write) => write,
					ControlFlow::Break(is_awaited) => break is_awaited,
				};
				let place = set.is_some().then(|| records.save_place(&id));
				let stored =
					records.change_from(&id, read.clone(), set.clone()).await;
				landed |= stored.is_ok();
				unsent = stored.is_err().then_some(set);
				match stored {
					Ok(()) => {
						let (id, records) = (id.clone(), records.clone());
						world
							.with(move |world: &mut World| {
								Self::mark_failed(world, &id, &records, false)
							})
							.await;
						UserSaved::tell(&world.entity(entity), place.flatten())
							.await
					}
					Err(err) => {
						let (id, records) = (id.clone(), records.clone());
						world
							.with(move |world: &mut World| {
								Self::mark_failed(world, &id, &records, true);
								world
									.resource_mut::<Self>()
									.keep_failed(id, records, read);
								UserSaveFailed::raise(world, entity, err)
							})
							.await;
					}
				}
			};
			// no longer on its way, so what each copy reads is what it is,
			// while an edit that failed stays where it was made
			if !landed && !is_awaited {
				return;
			}
			world
				.with(move |world: &mut World| {
					LayeredRecord::follow_copies(
						world, &id, &records, unsent, is_awaited,
					)
				})
				.await;
		});
	}

	/// Mark each record showing `id` unsaved while its last write failed, a
	/// draft's own mark left to the draft.
	fn mark_failed(
		world: &mut World,
		id: &RecordId,
		records: &Records,
		is_failed: bool,
	) {
		let showing = world
			.query_once::<(Entity, &Record, &LayeredRecord)>()
			.into_iter()
			.filter(|(_, record, layered)| {
				record.id.as_ref() == Some(id)
					&& layered.records.same_place(id, records)
					&& !layered.in_draft(id)
			})
			.map(|(entity, ..)| entity)
			.collect::<Vec<_>>();
		for entity in showing {
			LayeredRecord::mark_unsaved(world, entity, is_failed);
		}
	}

	/// Note that the record `id`, last known to be stored as `read`, is so
	/// still.
	fn keep_failed(
		&mut self,
		id: RecordId,
		records: Records,
		read: RecordRead,
	) {
		match self.find(&id, &records) {
			Some(write) if write.waiting => write.read = read,
			_ => self.failed.push((id, records, read)),
		}
	}

	/// Forget that the last write of `id` failed, answering what it is still
	/// known to be stored as where it did.
	fn forget_failed(
		&mut self,
		id: &RecordId,
		records: &Records,
	) -> Option<RecordRead> {
		self.failed
			.extract_if(.., |(failed, by, _)| {
				failed == id && by.same_place(id, records)
			})
			.last()
			.map(|(.., read)| read)
	}

	/// Send every edit made of a record `records` keeps, then wait for each
	/// write of one to land, or fail.
	#[cfg(feature = "records")]
	pub(super) async fn land(world: &AsyncWorld, records: &Records) {
		let records = records.clone();
		let landing = world
			.with(move |world: &mut World| {
				LayeredRecord::store_edits(world);
				world
					.resource_mut::<Self>()
					.writing
					.iter_mut()
					.filter(|write| {
						write.records.same_place(&write.id, &records)
					})
					.map(|write| {
						let (landed, landing) = OnceValue::oneshot();
						write.landed.push(landed);
						landing
					})
					.collect::<Vec<_>>()
			})
			.await;
		for landing in landing {
			landing.answer().await;
		}
	}

	/// Take the write of `id` waiting to be sent, forgetting the record once
	/// none is, and breaking with whether it is awaited.
	async fn next(
		world: &AsyncWorld,
		id: &RecordId,
		records: &Records,
	) -> ControlFlow<bool, (RecordRead, Option<Value>)> {
		let (id, records) = (id.clone(), records.clone());
		world
			.with(move |world: &mut World| {
				let mut writes = world.resource_mut::<Self>();
				let Some(write) = writes.find(&id, &records) else {
					return ControlFlow::Break(false);
				};
				if core::mem::take(&mut write.waiting) {
					return ControlFlow::Continue((
						write.read.clone(),
						write.set.clone(),
					));
				}
				let is_awaited = write.is_awaited;
				writes.writing.retain(|write| {
					write.id != id || !write.records.same_place(&id, &records)
				});
				ControlFlow::Break(is_awaited)
			})
			.await
	}
}

/// The stored inline records whose place their scene no longer has: an
/// orphan, kept in its layer untouched and applied again once its place
/// returns, reported as a warning naming it and listed here, never shown on
/// the page. A restructure orphans the records below what it moved, unless a
/// `bx:ref` names the entity, which keeps its key wherever it moves.
///
/// A scene is checked as its records are placed, and as it is laid where a
/// row names it, so one left with no record still says what it lost.
#[derive(Debug, Default, Resource)]
pub struct RecordOrphans {
	/// Every orphan, by name.
	found: Vec<RecordId>,
	/// The scenes to check, and the layers keeping their records.
	unchecked: Vec<(DocPath, Records)>,
}

impl RecordOrphans {
	/// Every orphan of the scenes checked so far.
	pub fn found(&self) -> &[RecordId] { &self.found }

	/// Check what `records` store of `scene` once the placements have landed.
	pub(super) fn recheck(&mut self, scene: DocPath, records: &Records) {
		if !self
			.unchecked
			.iter()
			.any(|(doc, other)| *doc == scene && other.same_user(records))
		{
			self.unchecked.push((scene, records.clone()));
		}
	}

	/// Whether a scene is waiting to be checked.
	pub(crate) fn is_waiting(orphans: Res<Self>) -> bool {
		!orphans.unchecked.is_empty()
	}

	/// Check each scene with records placed since the last run against what
	/// its layer stores.
	pub(crate) fn check(world: &mut World) {
		for (scene, records) in
			core::mem::take(&mut world.resource_mut::<Self>().unchecked)
		{
			world.run_async_local(async move |world: AsyncWorld| -> Result {
				// a layer with no store was refused as its record was read
				let Ok(stored) = records.list_inline().await else {
					return OK;
				};
				world
					.with(move |world: &mut World| {
						Self::report(world, &scene, stored)
					})
					.await;
				OK
			});
		}
	}

	/// List each record of `scene` among `stored` whose place it no longer
	/// has, warning of one not listed before, and drop one whose place
	/// returned.
	fn report(world: &mut World, scene: &DocPath, stored: Vec<RecordId>) {
		for id in stored {
			let RecordId::Inline { scene: doc, place } = &id else {
				continue;
			};
			if doc != scene {
				continue;
			}
			let state = PlaceState::of(world, scene, place);
			let mut orphans = world.resource_mut::<Self>();
			let listed = orphans.found.contains(&id);
			match state {
				PlaceState::Missing if !listed => {
					warn!(
						"the inline record `{id}` names a place its scene no \
						 longer has: it is kept, and applies again once the \
						 place returns"
					);
					orphans.found.push(id);
				}
				PlaceState::Present if listed => {
					orphans.found.retain(|found| *found != id);
				}
				_ => {}
			}
		}
	}
}

/// Every record whose read failed, as its [`RecordFailure`], each raised once
/// as a warning and dropped once a read of it succeeds, as [`RecordOrphans`] lists
/// orphans: the world's list, where the page shows only each marked element.
#[derive(Debug, Default, Resource)]
pub struct RecordFailures(Vec<RecordFailure>);

impl RecordFailures {
	/// Every failure not yet read again successfully.
	pub fn found(&self) -> &[RecordFailure] { &self.0 }

	/// List `failure` of the record on `entity`, raising it unless it is
	/// listed already.
	fn raise(world: &mut World, entity: Entity, failure: RecordFailure) {
		let mut failures = world.resource_mut::<Self>();
		if failures.0.contains(&failure) {
			return;
		}
		failures.0.retain(|listed| listed.id != failure.id);
		failures.0.push(failure.clone());
		// a warning: one record that fails is its own element's problem,
		// never the runtime's, and no fault at all where it is not its
		// reader's to see: a served page's caller, or the user of a runtime
		// reading its package from an origin
		let is_expected = failure.kind == RecordFailureKind::Refused
			&& (world.contains_resource::<OriginRecords>()
				|| AncestorQuery::world_get::<PageCaller>(world, entity)
					.is_some_and(|caller| *caller != PageCaller::PACKAGE));
		world.handle_command_error::<Self>(
			BevyError::from(failure).with_severity(match is_expected {
				true => bevy::ecs::error::Severity::Debug,
				false => bevy::ecs::error::Severity::Warning,
			}),
		);
	}

	/// Clear the failure of `id`, and its mark on `entity`.
	pub(super) fn clear(world: &mut World, entity: Entity, id: &RecordId) {
		world
			.resource_mut::<Self>()
			.0
			.retain(|listed| listed.id != *id);
		for marked in LayeredRecord::marked(world, entity) {
			world.entity_mut(marked).remove::<RecordFailure>();
		}
	}
}

#[cfg(all(test, feature = "records", feature = "compile", feature = "bsx"))]
pub(super) mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A counter, its count an inline record on its root.
	const COUNTER: &str = "<p>{$record:count=0}</p>";

	/// A user's device, their records kept across boots.
	#[derive(Clone, Default)]
	pub(in crate::instance) struct Device(pub InMemoryTableStore);

	impl Device {
		/// Every inline record stored on the device.
		async fn stored(&self) -> Vec<String> {
			let mut ids = Records::user(TableStore::new(self.0.clone()))
				.list_inline()
				.await
				.unwrap()
				.into_iter()
				.map(|id| id.to_string())
				.collect::<Vec<_>>();
			ids.sort();
			ids
		}
	}

	/// `documents` booted as [`unsettled`] boots them, then settled until
	/// every record has loaded.
	pub(in crate::instance) async fn try_boot(
		documents: &[(&str, &str)],
		launch: impl Bundle,
	) -> Result<World> {
		let mut world = unsettled(documents, launch).await?;
		settle(&mut world).await;
		world.xok()
	}

	/// `documents` compiled and their entry, `main.bsx`, booted onto the
	/// root of the runtime's package carrying `launch`, nothing run since.
	pub(in crate::instance) async fn unsettled(
		documents: &[(&str, &str)],
		launch: impl Bundle,
	) -> Result<World> {
		unsettled_with(documents, launch, |_| {}).await
	}

	/// As [`unsettled`], `setup` run on the world before the entry is built,
	/// ie standing in for what the runtime above the package provides.
	pub(in crate::instance) async fn unsettled_with(
		documents: &[(&str, &str)],
		launch: impl Bundle,
		setup: impl FnOnce(&mut World),
	) -> Result<World> {
		let mut world = (
			AsyncPlugin,
			RecordPlugin,
			StorePlugin,
			SceneStorePlugin,
			AtprotoPlugin,
		)
			.into_world();
		RaisedErrors::record(&mut world);
		setup(&mut world);
		let source = BlobStore::temp();
		for (path, text) in documents {
			source
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		// the runtime's own package, which its user tables are found in
		let root = world
			.spawn((PackageStore::root(source.clone()), launch))
			.id();
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::compile(
					&world,
					&source,
					&fwd_path!("main.bsx"),
					BlobCache::new(BlobStore::temp()),
				)
				.await?
				.build_entry(&world, root)
				.await
			})
			.await?;
		world.xok()
	}

	/// `documents` booted on `device`.
	pub(in crate::instance) async fn boot(
		documents: &[(&str, &str)],
		device: &Device,
	) -> World {
		try_boot(documents, (UserTableStore, device.0.clone()))
			.await
			.unwrap()
	}

	pub(in crate::instance) async fn settle(world: &mut World) {
		for _ in 0..4 {
			AsyncRunner::settle_async_tasks(world).await;
			world.update_local();
		}
	}

	/// Each layered record's name and count, by name.
	fn counts(world: &mut World) -> Vec<(String, i64)> {
		let mut counts = world
			.query_once::<(&LayeredRecord, &Record)>()
			.into_iter()
			.map(|(_, record)| {
				(
					record.id.as_ref().unwrap().to_string(),
					record
						.read_field::<i64>(&FieldPath::parse("count"))
						.unwrap(),
				)
			})
			.collect::<Vec<_>>();
		counts.sort();
		counts
	}

	/// The entity of the layered record named `id`.
	fn layered(world: &mut World, id: &str) -> Entity {
		world
			.query_once::<(Entity, &LayeredRecord, &Record)>()
			.into_iter()
			.find(|(_, _, record)| {
				record.id.as_ref().unwrap().to_string() == id
			})
			.map(|(entity, ..)| entity)
			.unwrap()
	}

	/// Set the count of the record named `id`, as a user's click does.
	async fn set_count(world: &mut World, id: &str, count: i64) {
		let entity = layered(world, id);
		world
			.get_mut::<Record>(entity)
			.unwrap()
			.value
			.set_path(&[FieldSegment::key("count")], count)
			.unwrap();
		settle(world).await;
	}

	/// The text the one element of each of `tags` shows.
	fn shown(world: &mut World, tags: [&str; 2]) -> [String; 2] {
		tags.map(|tag| {
			let element = world
				.query_once::<(Entity, &Element)>()
				.into_iter()
				.find(|(_, element)| element.tag() == tag)
				.map(|(entity, _)| entity)
				.unwrap();
			let text = world.get::<Children>(element).unwrap()[0];
			world.get::<Value>(text).unwrap().to_string()
		})
	}

	const FIRST: &str = "main.bsx#0/Instance.0>0/org.beet.core#value";
	const SECOND: &str = "main.bsx#0/Instance.1>0/org.beet.core#value";

	/// One document placed twice holds two records, named by the chain of
	/// instances down to it, each surviving a restart, and nothing is
	/// stored until its user writes.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn two_instances_hold_two_records() {
		let device = Device::default();
		let documents = [
			("Counter.bsx", COUNTER),
			(
				"main.bsx",
				r#"<main><Instance document="./Counter"/><Instance document="./Counter"/></main>"#,
			),
		];
		let mut world = boot(&documents, &device).await;
		counts(&mut world)
			.xpect_eq(vec![(FIRST.into(), 0), (SECOND.into(), 0)]);
		device.stored().await.xpect_empty();
		set_count(&mut world, FIRST, 3).await;
		device.stored().await.xpect_eq(vec![FIRST.to_string()]);

		let mut world = boot(&documents, &device).await;
		counts(&mut world)
			.xpect_eq(vec![(FIRST.into(), 3), (SECOND.into(), 0)]);
		// a paragraph inserted above them renames neither
		let mut world = boot(
			&[
				("Counter.bsx", COUNTER),
				(
					"main.bsx",
					r#"<main><p>intro</p><Instance document="./Counter"/><Instance document="./Counter"/></main>"#,
				),
			],
			&device,
		)
		.await;
		counts(&mut world)
			.xpect_eq(vec![(FIRST.into(), 3), (SECOND.into(), 0)]);
		world.resource::<RecordOrphans>().found().len().xpect_eq(0);
	}

	/// A restructure orphans the record of an instance it moved, reported
	/// and kept, while a `bx:ref` names its entity wherever it moves.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_restructure_orphans_and_a_ref_survives() {
		let device = Device::default();
		let mut world = boot(
			&[
				("Counter.bsx", COUNTER),
				(
					"main.bsx",
					r#"<main><Instance bx:ref="kept" document="./Counter"/><Instance document="./Counter"/></main>"#,
				),
			],
			&device,
		)
		.await;
		let kept = "main.bsx#kept>0/org.beet.core#value";
		counts(&mut world)
			.into_iter()
			.map(|(id, _)| id)
			.collect::<Vec<_>>()
			.xpect_eq(vec![FIRST.to_string(), kept.to_string()]);
		set_count(&mut world, kept, 1).await;
		set_count(&mut world, FIRST, 2).await;

		let mut world = boot(
			&[
				("Counter.bsx", COUNTER),
				(
					"main.bsx",
					r#"<main><section><Instance bx:ref="kept" document="./Counter"/><Instance document="./Counter"/></section></main>"#,
				),
			],
			&device,
		)
		.await;
		counts(&mut world).xpect_eq(vec![
			(
				"main.bsx#0/section.0/Instance.0>0/org.beet.core#value".into(),
				0,
			),
			(kept.into(), 1),
		]);
		world
			.resource::<RecordOrphans>()
			.found()
			.iter()
			.map(|id| id.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec![FIRST.to_string()]);
		// kept, not removed
		device
			.stored()
			.await
			.contains(&FIRST.to_string())
			.xpect_true();
	}

	/// An author's changed default reaches a user who never wrote the
	/// field and not one who did.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_changed_default_reaches_who_never_wrote() {
		let main = r#"<main><Instance document="./Counter"/></main>"#;
		let first = "main.bsx#0/Instance.0>0/org.beet.core#value";
		let (wrote, never) = (Device::default(), Device::default());
		let mut world =
			boot(&[("Counter.bsx", COUNTER), ("main.bsx", main)], &wrote).await;
		set_count(&mut world, first, 4).await;
		let changed = [
			("Counter.bsx", "<p>{$record:count=7}</p>"),
			("main.bsx", main),
		];
		counts(&mut boot(&changed, &wrote).await)
			.xpect_eq(vec![(first.into(), 4)]);
		counts(&mut boot(&changed, &never).await)
			.xpect_eq(vec![(first.into(), 7)]);
		never.stored().await.xpect_empty();
	}

	/// Content an instance's author passes into its slot keeps its record in
	/// the author's scene, never the instance's.
	#[beet_core::test]
	async fn a_slot_childs_record_is_its_authors() {
		let mut world = boot(
			&[
				("Card.bsx", "<section><slot/></section>"),
				(
					"main.bsx",
					r#"<main><Instance document="./Card"><p>{$record:count=0}</p></Instance></main>"#,
				),
			],
			&Device::default(),
		)
		.await;
		counts(&mut world)
			.xpect_eq(vec![("main.bsx#0/org.beet.core#value".into(), 0)]);
	}

	/// A document whose root is itself an instance holds that instance's
	/// props and its own inline record on one entity, and each binding reads
	/// and writes the one it names, whatever their fields are called.
	#[beet_core::test]
	async fn props_and_a_record_share_an_entity() {
		let device = Device::default();
		let mut world = boot(
			&[
				(
					"Card.bsx",
					r#"<I64Field name="count"/><section><b>{$prop:count}</b><slot/></section>"#,
				),
				(
					"Page.bsx",
					r#"<Instance document="./Card" props={count:5}><i>{$record:count=0}</i></Instance>"#,
				),
				("main.bsx", r#"<main><Instance document="./Page"/></main>"#),
			],
			&device,
		)
		.await;
		counts(&mut world).xpect_eq(vec![(FIRST.into(), 0)]);
		shown(&mut world, ["b", "i"]).xpect_eq(["5", "0"].map(String::from));
		set_count(&mut world, FIRST, 3).await;
		shown(&mut world, ["b", "i"]).xpect_eq(["5", "3"].map(String::from));
		// the props are the instance's still
		world
			.query_once::<(&Props, &Record)>()
			.into_iter()
			.map(|(props, _)| props.0.clone())
			.collect::<Vec<_>>()
			.xpect_eq(vec![value!({ "count": 5 })]);
		device.stored().await.xpect_eq(vec![FIRST.to_string()]);
	}

	/// A package keeping its users' records in its space repo
	/// ([`PackageSpaceStore`]) writes a user's set as a record there.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn keeps_a_users_records_in_the_package_space() {
		let mut world = try_boot(
			&[
				("Counter.bsx", COUNTER),
				(
					"main.bsx",
					r#"<PackageSpaceStore {UserTableStore}/><main><Instance document="./Counter"/></main>"#,
				),
			],
			(),
		)
		.await
		.unwrap();
		let id = counts(&mut world).remove(0).0;
		set_count(&mut world, &id, 3).await;
		let pds = world.query_once::<&LinkedPackage>()[0]
			.loader()
			.pds()
			.clone();
		pds.list_records(&PatchRecord::COLLECTION)
			.await
			.unwrap()
			.into_iter()
			.map(|entry| {
				Value::from(entry.value).field("target").unwrap().clone()
			})
			.collect::<Vec<_>>()
			.xpect_eq(vec![Value::str(&id)]);
	}

	/// An entry whose one root is an instance holds two activations, the
	/// entry's on the launch root and the instance's beneath it, so a reload
	/// finds the entry, and the instance's inline record is named by its
	/// place in the entry and read back across a restart.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_entry_rooted_in_an_instance_activates_twice() {
		const PLACED: &str = "main.bsx#0>0/org.beet.core#value";
		let device = Device::default();
		let documents = [
			("Counter.bsx", COUNTER),
			("main.bsx", r#"<Instance document="./Counter"/>"#),
		];
		let mut world = boot(&documents, &device).await;
		let mut activations = world
			.query_once::<&Activation>()
			.into_iter()
			.map(|activation| (activation.path.to_string(), activation.entry))
			.collect::<Vec<_>>();
		activations.sort();
		activations.xpect_eq(vec![
			("Counter.bsx".to_string(), false),
			("main.bsx".to_string(), true),
		]);
		counts(&mut world).xpect_eq(vec![(PLACED.into(), 0)]);
		set_count(&mut world, PLACED, 4).await;
		device.stored().await.xpect_eq(vec![PLACED.to_string()]);

		let mut world = boot(&documents, &device).await;
		counts(&mut world).xpect_eq(vec![(PLACED.into(), 4)]);
	}

	/// An instance with a record of its own keeps it from the content passed
	/// into its slot, whose record stays its author's, for a binding and for
	/// what a handler beside it writes.
	#[beet_core::test]
	async fn a_slot_child_passes_by_the_instances_record() {
		let mut world = boot(
			&[
				(
					"Card.bsx",
					"<section><b>{$record:count=1}</b><slot/></section>",
				),
				(
					"main.bsx",
					r#"<main><Instance document="./Card"><i>{$record:count=0}</i></Instance></main>"#,
				),
			],
			&Device::default(),
		)
		.await;
		const AUTHORS: &str = "main.bsx#0/org.beet.core#value";
		let expected = |count| {
			let mut counts = vec![(AUTHORS.into(), count), (FIRST.into(), 1)];
			counts.sort();
			counts
		};
		counts(&mut world).xpect_eq(expected(0));
		set_count(&mut world, AUTHORS, 3).await;
		counts(&mut world).xpect_eq(expected(3));
		shown(&mut world, ["b", "i"]).xpect_eq(["1", "3"].map(String::from));
		// the element around the binding, as its handler writes
		let element = world
			.query_once::<(Entity, &Element)>()
			.into_iter()
			.find(|(_, element)| element.tag() == "i")
			.map(|(entity, _)| entity)
			.unwrap();
		world
			.with_state::<RecordQuery, _>(|mut records| {
				records.with_field(element, &FieldRef::new("count"), |count| {
					*count = Value::from(4)
				})
			})
			.unwrap();
		settle(&mut world).await;
		counts(&mut world).xpect_eq(expected(4));
		shown(&mut world, ["b", "i"]).xpect_eq(["1", "4"].map(String::from));
	}

	/// A `UserTableStore` that never attached a store refuses an inline
	/// record by name, and with none designated the record is named by its
	/// place all the same and kept in memory.
	#[beet_core::test]
	async fn an_unattached_user_store_is_refused() {
		let documents = [("main.bsx", COUNTER)];
		try_boot(&documents, UserTableStore).await.unwrap();
		RaisedErrors::take()
			.xfmt_debug()
			.xpect_contains("main.bsx#0/org.beet.core#value")
			.xpect_contains("never attached a table store");
		let mut world = try_boot(&documents, ()).await.unwrap();
		world.query_once::<&LayeredRecord>().len().xpect_eq(0);
		world
			.query_once::<&Record>()
			.into_iter()
			.map(|record| record.id.clone())
			.collect::<Vec<_>>()
			.xpect_eq(vec![Some(RecordId::parse(ROOT).unwrap())]);
	}

	/// A `$record` binding in a list's row template no record reaches is
	/// refused at compile, and a row of a record list is its item.
	#[beet_core::test]
	async fn a_rows_inline_record_is_refused() {
		try_boot(
			&[(
				"main.bsx",
				r#"<ListField name="items"><AnyField/></ListField><ul bx:for="$prop:items"><li>{$record:done=false}</li></ul>"#,
			)],
			(),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("rows clone one template");
		// one the row authors is as placeless
		try_boot(
			&[(
				"main.bsx",
				r#"<ul {Record{value: {items: [1]}}} bx:for="items"><li {Record{value: {open: false}}}/></ul>"#,
			)],
			(),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("rows clone one template");
		try_boot(
			&[(
				"main.bsx",
				r#"<ul {Record{value: {items: [{done: false}]}}} bx:for="items"><li>{$record:done=false}</li></ul>"#,
			)],
			(),
		)
		.await
		.unwrap();
	}

	/// What is stored for the one placed record of `device`.
	async fn stored_value(device: &Device, id: &str) -> Option<Value> {
		Records::user(TableStore::new(device.0.clone()))
			.stored(&RecordId::parse(id).unwrap())
			.await
			.unwrap()
	}

	const ROOT: &str = "main.bsx#0/org.beet.core#value";

	/// A read that fails is never absence: the record keeps its default and
	/// is marked, listed and raised once, an edit made meanwhile is never sent,
	/// and a reset removes the bytes and reads it again, the edit kept over
	/// what it reads.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_failed_record_keeps_its_edit_until_reset() {
		let device = Device::default();
		let store = TableStore::new(device.0.clone());
		let id = RecordId::parse(ROOT).unwrap();
		// an inline row naming another target
		store
			.apply(vec![TableWrite::Put {
				table: PatchRecord::COLLECTION.as_str().into(),
				row: StoredRow::new(
					PatchRecord::rkey_of(&id.target().unwrap(), &None),
					Row::from_value(value!({
						"$type": "org.beet.patch",
						"target": "elsewhere",
						"set": { "count": 9 }
					}))
					.unwrap(),
				)
				.unwrap(),
				precondition: Precondition::Any,
			}])
			.await
			.unwrap();
		let planted = Records::user(store.clone()).row(&id).await.unwrap();
		let mut world = boot(&[("main.bsx", COUNTER)], &device).await;
		let root = layered(&mut world, ROOT);
		world
			.get::<RecordFailure>(root)
			.unwrap()
			.kind
			.xpect_eq(RecordFailureKind::Unreadable);
		world
			.get::<Classes>(root)
			.unwrap()
			.contains_selector("record-unreadable")
			.xpect_true();
		world.resource::<RecordFailures>().found().len().xpect_eq(1);
		RaisedErrors::take().len().xpect_eq(1);
		counts(&mut world).xpect_eq(vec![(ROOT.into(), 0)]);

		set_count(&mut world, ROOT, 5).await;
		Records::user(store.clone())
			.row(&id)
			.await
			.unwrap()
			.xpect_eq(planted);

		world
			.entity_mut(root)
			.trigger(|entity| ResetRecord { entity });
		settle(&mut world).await;
		world.get::<RecordFailure>(root).xpect_none();
		world.resource::<RecordFailures>().found().len().xpect_eq(0);
		counts(&mut world).xpect_eq(vec![(ROOT.into(), 5)]);
		stored_value(&device, ROOT)
			.await
			.xpect_eq(Some(value!({ "count": 5 })));
	}

	/// A scene left with no record at all still reports what was stored for
	/// the ones it had, kept.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_scene_left_with_no_record_reports_its_orphans() {
		let device = Device::default();
		let mut world = boot(
			&[
				("Counter.bsx", COUNTER),
				(
					"main.bsx",
					r#"<main><Instance document="./Counter"/><Instance document="./Counter"/></main>"#,
				),
			],
			&device,
		)
		.await;
		set_count(&mut world, FIRST, 3).await;
		let world =
			boot(&[("main.bsx", "<main><p>rewritten</p></main>")], &device)
				.await;
		world
			.resource::<RecordOrphans>()
			.found()
			.iter()
			.map(|id| id.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec![FIRST.to_string()]);
		device.stored().await.xpect_eq(vec![FIRST.to_string()]);
	}

	/// One page open twice in a world, ie in two terminal sessions, is one
	/// user's: an edit through either shows on both.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn two_copies_of_a_record_follow_each_other() {
		let tables = FaultyTableStore::new(InMemoryTableStore::new());
		let mut world = try_boot(
			&[("main.bsx", COUNTER)],
			(UserTableStore, TableStore::new(tables.clone())),
		)
		.await
		.unwrap();
		let linked = world.query_once::<&LinkedPackage>()[0].clone();
		// a session's page sits beneath the package it shows
		let root =
			world.query_filtered_once::<Entity, With<LinkedPackage>>()[0];
		let other = world.spawn(ChildOf(root)).id();
		world
			.run_async_local_then(async move |world| {
				linked.build_entry(&world, other).await
			})
			.await
			.unwrap();
		settle(&mut world).await;
		let both = |count: i64| vec![(ROOT.to_string(), count); 2];
		counts(&mut world).xpect_eq(both(0));

		let edit = |world: &mut World, copy: usize, count: i64| {
			let entity = world
				.query_filtered::<Entity, With<LayeredRecord>>()
				.iter(world)
				.nth(copy)
				.unwrap();
			world
				.get_mut::<Record>(entity)
				.unwrap()
				.value
				.set_path(&[FieldSegment::key("count")], count)
				.unwrap();
		};
		// either copy, the other following
		for (copy, count) in [(0, 3), (1, 5)] {
			edit(&mut world, copy, count);
			settle(&mut world).await;
			counts(&mut world).xpect_eq(both(count));
		}

		// an edit that landed is followed, one behind it that did not kept
		// where it was made
		let held = tables.hold();
		for count in [7, 9] {
			edit(&mut world, 0, count);
			world.update_local();
		}
		// a save is a put, or a batch where a sync's ledger is kept with it
		for op in [TableOp::Put, TableOp::Apply] {
			let landing = tables.calls(op) + 1;
			tables.clone().with_fault_after(
				op,
				landing,
				TableFault::Unavailable,
			);
		}
		drop(held);
		settle(&mut world).await;
		counts(&mut world)
			.xpect_eq(vec![(ROOT.to_string(), 7), (ROOT.to_string(), 9)]);
		RaisedErrors::take().len().xpect_eq(1);
	}

	/// Every mark of a record leaves an element with its binding, ie a list's
	/// editor taken to another row.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_rebound_field_leaves_every_mark() {
		let mut world =
			boot(&[("main.bsx", COUNTER)], &Device::default()).await;
		let marked = layered(&mut world, ROOT);
		let clean = world.spawn(Record::default()).id();
		let bound_to = |record: Entity| FieldRef {
			record: RecordPath::Entity(record),
			field_path: FieldPath::parse("count"),
			..default()
		};
		world.entity_mut(marked).insert((
			UnsavedRecord,
			RecordFailure::new(
				RecordId::parse(ROOT).unwrap(),
				Owner::User,
				RecordFailureKind::Unreachable,
				"gone",
			),
			RecordParamsFault::new(RecordParamsFaultKind::Malformed, "wide"),
			RecordParamsStale::new(RecordParamsStaleKind::Overflow, "long"),
		));
		let element = world.spawn(Element::new("p")).id();
		let field = world.spawn((ChildOf(element), bound_to(marked))).id();
		world.flush();
		let marks = |world: &World| {
			let element = world.entity(element);
			[
				element.contains::<UnsavedRecord>(),
				element.contains::<RecordFailure>(),
				element.contains::<RecordParamsFault>(),
				element.contains::<RecordParamsStale>(),
			]
		};
		marks(&world).xpect_eq([true; 4]);
		world.entity_mut(field).insert(bound_to(clean));
		world.flush();
		marks(&world).xpect_eq([false; 4]);
	}

	/// An element beyond a record's own that a field binds to it carries its
	/// marks, whether bound before or after, and loses them with either.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_field_bound_from_beyond_carries_the_marks() {
		let mut world =
			boot(&[("main.bsx", COUNTER)], &Device::default()).await;
		let root = layered(&mut world, ROOT);
		let bind = |world: &mut World| {
			let element = world.spawn(Element::new("p")).id();
			let field = world
				.spawn((ChildOf(element), FieldRef {
					record: RecordPath::Entity(root),
					field_path: FieldPath::parse("count"),
					..default()
				}))
				.id();
			world.flush();
			(element, field)
		};
		let is_marked = |world: &World, element: Entity| {
			let element = world.entity(element);
			element.contains::<UnsavedRecord>()
				&& element.get::<Classes>().is_some_and(|classes| {
					classes.contains_name(&UnsavedRecord::CLASS)
				})
		};
		let (before, field) = bind(&mut world);
		is_marked(&world, before).xpect_false();
		LayeredRecord::mark_unsaved(&mut world, root, true);
		world.flush();
		let (after, _) = bind(&mut world);
		is_marked(&world, before).xpect_true();
		is_marked(&world, after).xpect_true();

		world.entity_mut(field).remove::<FieldRef>();
		world.flush();
		world
			.entity(before)
			.contains::<UnsavedRecord>()
			.xpect_false();
		// bound to another record instead, rather than to none
		let (moved, field) = bind(&mut world);
		let other = world.spawn(Record::default()).id();
		world.entity_mut(field).insert(FieldRef {
			record: RecordPath::Entity(other),
			field_path: FieldPath::parse("count"),
			..default()
		});
		world.flush();
		world
			.entity(moved)
			.contains::<UnsavedRecord>()
			.xpect_false();
		LayeredRecord::mark_unsaved(&mut world, root, false);
		world.flush();
		world
			.entity(after)
			.contains::<UnsavedRecord>()
			.xpect_false();
	}

	/// A write another runtime made is shown as it is heard of, and one read
	/// before an edit made here was stored never takes the edit back.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_late_read_keeps_a_stored_edit() {
		let device = Device::default();
		let documents = [("main.bsx", COUNTER)];
		let mut world = boot(&documents, &device).await;
		let mut other = boot(&documents, &device).await;
		set_count(&mut other, ROOT, 3).await;
		LayeredRecord::follow(&mut world);
		settle(&mut world).await;
		counts(&mut world).xpect_eq(vec![(ROOT.into(), 3)]);

		let root = layered(&mut world, ROOT);
		let id = world.get::<Record>(root).unwrap().id.clone().unwrap();
		let since = world
			.entity(root)
			.get_ref::<LayeredRecord>()
			.unwrap()
			.last_changed();
		set_count(&mut world, ROOT, 4).await;
		LayeredRecord::show_stored(
			&mut world,
			root,
			&id,
			since,
			Some(value!({ "count": 3 })),
			value!({ "count": 3 }),
		);
		settle(&mut world).await;
		counts(&mut world).xpect_eq(vec![(ROOT.into(), 4)]);
		stored_value(&device, ROOT)
			.await
			.xpect_eq(Some(value!({ "count": 4 })));
	}

	/// A read begun while an edit was on its way to the store, and answered
	/// after it landed with what was there before, never takes it back, of a
	/// record shown or of one built again meanwhile.
	///
	/// REGRESSION: of many clicks on a counter one was lost, the page hearing
	/// of its own write reading the count from before the next.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_read_begun_before_an_edit_landed_keeps_it() {
		for read in [LayeredRecord::follow, |world: &mut World| {
			let root = layered(world, ROOT);
			LayeredRecord::read_again(world, root);
		}] {
			let tables = FaultyTableStore::new(InMemoryTableStore::new());
			let mut world = try_boot(
				&[("main.bsx", COUNTER)],
				(UserTableStore, TableStore::new(tables.clone())),
			)
			.await
			.unwrap();
			set_count(&mut world, ROOT, 3).await;

			// the edit waits at the store while the read is answered
			let held = tables.hold();
			let root = layered(&mut world, ROOT);
			world
				.get_mut::<Record>(root)
				.unwrap()
				.value
				.set_path(&[FieldSegment::key("count")], 4)
				.unwrap();
			step(&mut world).await;
			let late = tables.answer_late(TableOp::Get);
			read(&mut world);
			step(&mut world).await;
			// the edit lands, and then the read does
			drop(held);
			step(&mut world).await;
			drop(late);
			settle(&mut world).await;
			counts(&mut world).xpect_eq(vec![(ROOT.into(), 4)]);

			// so the next click counts from it
			set_count(&mut world, ROOT, 5).await;
			Records::user(TableStore::new(tables))
				.stored(&RecordId::parse(ROOT).unwrap())
				.await
				.unwrap()
				.xpect_eq(Some(value!({ "count": 5 })));
		}
	}

	/// What another device saved as an edit here was on its way is shown once
	/// that has ended, landed or not, one that did not kept where it was made.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_read_asked_during_an_edit_is_made_after_it() {
		const STEPPED: &str =
			"<div><p>{$record:count=0}</p><i>{$record:step=1}</i></div>";
		for lands in [true, false] {
			let device = Device::default();
			let tables = FaultyTableStore::new(device.0.clone());
			let mut world = try_boot(
				&[("main.bsx", STEPPED)],
				(UserTableStore, TableStore::new(tables.clone())),
			)
			.await
			.unwrap();
			set_count(&mut world, ROOT, 3).await;
			// a second session's page where the edit's own keeps it
			if !lands {
				let linked = world.query_once::<&LinkedPackage>()[0].clone();
				let root = world
					.query_filtered_once::<Entity, With<LinkedPackage>>()[0];
				let other = world.spawn(ChildOf(root)).id();
				world
					.run_async_local_then(async move |world| {
						linked.build_entry(&world, other).await
					})
					.await
					.unwrap();
				settle(&mut world).await;
			}
			let held = tables.hold();
			let edited = layered(&mut world, ROOT);
			world
				.get_mut::<Record>(edited)
				.unwrap()
				.value
				.set_path(&[FieldSegment::key("count")], 4)
				.unwrap();
			step(&mut world).await;

			Records::user(TableStore::new(device.0.clone()))
				.change(&RecordId::parse(ROOT).unwrap(), vec![RecordOp::Set {
					value: value!({ "step": 2 }),
				}])
				.await
				.unwrap();
			LayeredRecord::follow(&mut world);
			if !lands {
				for op in [TableOp::Put, TableOp::Apply] {
					tables.set_fault(op, Some(TableFault::Unavailable));
				}
			}
			drop(held);
			settle(&mut world).await;
			RaisedErrors::take();
			let mut steps = world
				.query_once::<(Entity, &LayeredRecord, &Record)>()
				.into_iter()
				.map(|(entity, _, record)| {
					let field = |name: &str| {
						record
							.read_field::<i64>(&FieldPath::parse(name))
							.unwrap()
					};
					(entity == edited, field("count"), field("step"))
				})
				.collect::<Vec<_>>();
			// the edit's own first, in whichever order the world lists them
			steps.sort_by_key(|(is_edited, ..)| !is_edited);
			match lands {
				true => steps.xpect_eq(vec![(true, 4, 2)]),
				false => steps.xpect_eq(vec![(true, 4, 1), (false, 3, 2)]),
			};
		}
	}

	/// Run every task as far as it goes, one waiting on a held store left
	/// where it is.
	pub(in crate::instance) async fn step(world: &mut World) {
		for _ in 0..16 {
			world.update_local();
			async_ext::yield_now().await;
		}
	}

	/// What another process of this machine saves is shown, and is what the
	/// next edit here is made over.
	///
	/// REGRESSION: a command saving beside a running server was undone by the
	/// server's next save, neither having heard of the other.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test(timeout_ms = 30_000)]
	async fn follows_another_process() {
		let dir = TempDir::new().unwrap();
		let tables = || {
			(
				FsStore::new(dir.path().clone()),
				JsonTableStore::default(),
				UserTableStore,
			)
		};
		let documents = [("main.bsx", COUNTER)];
		let mut server = try_boot(&documents, tables()).await.unwrap();
		let mut command = try_boot(&documents, tables()).await.unwrap();
		set_count(&mut command, ROOT, 3).await;
		// the watcher tells of it in its own time
		while counts(&mut server) != vec![(ROOT.into(), 3)] {
			time_ext::sleep_millis(10).await;
			settle(&mut command).await;
			settle(&mut server).await;
		}
	}

	/// Every binding's `=init` is the record's default, one landing after the
	/// record loaded too, so a read stores nothing and an edit its own field
	/// alone.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_later_default_is_no_write() {
		let device = Device::default();
		let mut world = boot(
			&[(
				"main.bsx",
				"<main>{$record:count=0}{$record:other=1}</main>",
			)],
			&device,
		)
		.await;
		let root = layered(&mut world, ROOT);
		world.spawn((
			ChildOf(root),
			InlineHome(root),
			FieldRef::new("late").with_init(5),
		));
		settle(&mut world).await;
		world
			.get::<Record>(root)
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "count": 0, "other": 1, "late": 5 }));
		device.stored().await.len().xpect_eq(0);
		set_count(&mut world, ROOT, 2).await;
		stored_value(&device, ROOT)
			.await
			.xpect_eq(Some(value!({ "count": 2 })));
	}

	/// A script's first write to a field nothing declares is an edit and is
	/// stored, its value never taken for the field's default.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_first_write_to_an_undeclared_field_is_stored() {
		let device = Device::default();
		let mut world =
			boot(&[("main.bsx", "<main>{$record:count=0}</main>")], &device)
				.await;
		let root = layered(&mut world, ROOT);
		for (value, stored) in [
			(value!(1), value!({ "late": 1 })),
			(value!(2), value!({ "late": 2 })),
		] {
			WorldWrite::set_field(
				&mut world,
				root,
				FieldPath::parse("late"),
				value,
				&ScriptConfig::default(),
			)
			.unwrap();
			settle(&mut world).await;
			stored_value(&device, ROOT).await.xpect_eq(Some(stored));
		}
	}

	/// An edit made before the stored value has been read is the user's
	/// latest word, kept over it and stored.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_edit_before_the_load_is_kept() {
		let device = Device::default();
		Records::user(TableStore::new(device.0.clone()))
			.put(
				&RecordId::parse(ROOT).unwrap(),
				value!({ "count": 3, "other": 4 }),
			)
			.await
			.unwrap();
		let slow = FaultyTableStore::new(device.0.clone());
		let held = slow.hold();
		let mut world = unsettled(
			&[(
				"main.bsx",
				"<main>{$record:count=0}{$record:other=1}</main>",
			)],
			(UserTableStore, TableStore::new(slow.clone())),
		)
		.await
		.unwrap();
		for _ in 0..3 {
			world.update_local();
		}
		let root = layered(&mut world, ROOT);
		world
			.get::<LayeredRecord>(root)
			.unwrap()
			.is_loaded()
			.xpect_false();
		world
			.get_mut::<Record>(root)
			.unwrap()
			.value
			.set_path(&[FieldSegment::key("count")], 9)
			.unwrap();
		world.update_local();
		drop(held);
		settle(&mut world).await;
		world
			.get::<Record>(root)
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "count": 9, "other": 4 }));
		stored_value(&device, ROOT)
			.await
			.xpect_eq(Some(value!({ "count": 9, "other": 4 })));
	}

	/// A record whose store goes as it is read again is waited for no longer.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_store_gone_mid_read_is_not_waited_for() {
		let slow = FaultyTableStore::new(Device::default().0);
		let mut world = try_boot(
			&[("main.bsx", COUNTER)],
			(UserTableStore, TableStore::new(slow.clone())),
		)
		.await
		.unwrap();
		let root = layered(&mut world, ROOT);
		let held = slow.hold();
		LayeredRecord::read_again(&mut world, root);
		world.get::<Loading>(root).xpect_some();
		let user = world
			.query_filtered::<Entity, With<UserTableStore>>()
			.single(&world)
			.unwrap();
		world.entity_mut(user).remove::<UserTableStore>();
		LayeredRecord::read_again(&mut world, root);
		drop(held);
		settle(&mut world).await;
		world.get::<Loading>(root).xpect_none();
	}

	/// An edit outlives the page it was made on, as a click then a
	/// navigation leaves it, and a burst ends on its last, sent behind the
	/// one in flight.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_edit_outlives_its_entity() {
		let device = Device::default();
		let slow = FaultyTableStore::new(device.0.clone());
		let mut world = try_boot(
			&[("main.bsx", COUNTER)],
			(UserTableStore, TableStore::new(slow.clone())),
		)
		.await
		.unwrap();
		let root = layered(&mut world, ROOT);
		let held = slow.hold();
		for count in 1..=5 {
			world
				.get_mut::<Record>(root)
				.unwrap()
				.value
				.set_path(&[FieldSegment::key("count")], count)
				.unwrap();
			world.update_local();
		}
		world.entity_mut(root).despawn();
		world.update_local();
		drop(held);
		settle(&mut world).await;
		stored_value(&device, ROOT)
			.await
			.xpect_eq(Some(value!({ "count": 5 })));
		// made with what is noted beside it, then rewritten alone
		(slow.calls(TableOp::Apply) + slow.calls(TableOp::Put)).xpect_eq(2);
	}

	/// REGRESSION: an edit made as its runtime ended was dropped on its way to
	/// the store: one typed into a page, then `Ctrl+C`.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_edit_is_stored_before_an_exit() {
		let device = Device::default();
		let slow = FaultyTableStore::new(device.0.clone());
		let mut world = try_boot(
			&[("main.bsx", COUNTER)],
			(UserTableStore, TableStore::new(slow.clone())),
		)
		.await
		.unwrap();
		let root = layered(&mut world, ROOT);
		let held = slow.hold();
		world.run_async_local(async move |_: AsyncWorld| {
			time_ext::sleep(Duration::from_millis(50)).await;
			drop(held);
		});
		world
			.get_mut::<Record>(root)
			.unwrap()
			.value
			.set_path(&[FieldSegment::key("count")], 5)
			.unwrap();
		world.write_message(AppExit::Success);
		// the update the exit is seen in, and none after it
		world.update_local();
		stored_value(&device, ROOT)
			.await
			.xpect_eq(Some(value!({ "count": 5 })));
	}

	/// A named record read back while its write is in flight hides what its
	/// fields no longer declare, as a settled read does, the row keeping it.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_write_in_flight_reads_as_declared() {
		const SETTINGS: &str = "org.beet.beetmania.settings";
		const ENTRY: &str = r#"<main>
	<Collection name="org.beet.beetmania.settings">
		<StringField name="motto" default="beets"/>
	</Collection>
	<p {Record{id:"org.beet.beetmania.settings"}}>{$record:motto}</p>
</main>"#;
		let id = RecordId::parse(SETTINGS).unwrap();
		let device = Device::default();
		// a row written while the collection still declared `era`
		let row = Records::user(TableStore::new(device.0.clone()))
			.with_collection(Nsid::parse(SETTINGS).unwrap(), Owner::User);
		row.put(&id, value!({ "motto": "carrots", "era": "old" }))
			.await
			.unwrap();
		let slow = FaultyTableStore::new(device.0.clone());
		let mut world = try_boot(
			&[("main.bsx", ENTRY)],
			(UserTableStore, TableStore::new(slow.clone())),
		)
		.await
		.unwrap();
		let entity = world
			.query_once::<(Entity, &Record)>()
			.into_iter()
			.find(|(_, record)| record.id.as_ref() == Some(&id))
			.map(|(entity, _)| entity)
			.unwrap();
		let held = slow.hold();
		world.get_mut::<Record>(entity).unwrap().value =
			value!({ "motto": "leeks" });
		world.update_local();
		LayeredRecord::load(&mut world, entity, &id, None);
		world
			.get::<Record>(entity)
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "motto": "leeks" }));
		drop(held);
		settle(&mut world).await;
		row.stored(&id)
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "motto": "leeks", "era": "old" })));
	}

	/// A record no scene authored is no inline record of it, though the
	/// entity code put it on has a place: a seed's, which its file keeps, or
	/// a template's own.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_record_code_built_is_not_stored() {
		let device = Device::default();
		let mut world =
			boot(&[("main.bsx", "<main><p/></main>")], &device).await;
		let entity = world
			.query_once::<(Entity, &Element)>()
			.into_iter()
			.find(|(_, element)| element.tag() == "p")
			.map(|(entity, _)| entity)
			.unwrap();
		SceneTarget::place(&world, entity).unwrap();
		world
			.entity_mut(entity)
			.insert(Record::inline(value!({ "draft": "" })));
		settle(&mut world).await;
		world
			.entity(entity)
			.contains::<LayeredRecord>()
			.xpect_false();
	}
}
