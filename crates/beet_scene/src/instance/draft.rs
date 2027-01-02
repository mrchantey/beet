//! [`Draft`]: a subtree whose edits wait in a session layer of its own until
//! they are saved or discarded.
#[cfg(feature = "records")]
use super::inline_record::LayeredRecord;
#[cfg(feature = "records")]
use super::inline_record::RecordWrites;
#[cfg(feature = "records")]
use super::named_record::PackageCollections;
#[cfg(feature = "records")]
use super::user_saved::UserSaveFailed;
#[cfg(feature = "records")]
use super::user_saved::UserSaved;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Spread on the subtree that edits, every record a write
/// beneath it reaches is written to its own session layer and read through
/// it over its owner's layer, so the subtree sees its edits and everything
/// else the saved value. It is the session layer scoped by ancestry, an
/// in-memory [`SessionTableStore`], gone with its entity: a draft nobody
/// saves dies with its tab. Its tables are its own, so it sits on an entity
/// declaring none.
///
/// ```html
/// <section {Draft}>
/// 	<DynamicForm/>
/// 	<button bx:event:click="target.save_draft()">Save</button>
/// 	<button bx:event:click="target.discard_draft()">Discard</button>
/// </section>
/// ```
///
/// A [`SaveDraft`] writes each record the draft holds to its owner's layer,
/// one apply per layer, and empties the draft, every element showing one of
/// them reading it again; a [`DiscardDraft`] empties it with nothing written.
/// A record the draft holds is marked unsaved ([`UnsavedRecord`]), and a
/// [`ResetRecord`] beneath it sets the working value to its default in the
/// draft rather than removing what is stored.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(InMemoryTableStore, SessionTableStore)]
pub struct Draft;

/// On a [`Draft`] whose save was tried and failed, until a save lands, it is
/// discarded, or its entity goes. What the draft holds stays in it, but its
/// records count as unsaved then, with the reason the save failed, where a
/// draft otherwise holds its edits quietly.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
pub struct DraftSaveFailed;

#[cfg(feature = "records")]
impl Draft {
	/// Save the draft a [`SaveDraft`] reaches.
	pub(crate) fn save(
		ev: On<SaveDraft>,
		drafts: AncestorQuery<&Draft>,
		mut commands: Commands,
	) -> Result {
		let draft = drafts.get_entity(ev.entity)?;
		commands.queue(move |world: &mut World| {
			if let Ok(mut draft) = world.get_entity_mut(draft) {
				draft.run_async_local(async move |draft: AsyncEntity| {
					Self::write(&draft, true).await
				});
			}
		});
		OK
	}

	/// Discard the draft a [`DiscardDraft`] reaches.
	pub(crate) fn discard(
		ev: On<DiscardDraft>,
		drafts: AncestorQuery<&Draft>,
		mut commands: Commands,
	) -> Result {
		let draft = drafts.get_entity(ev.entity)?;
		commands.queue(move |world: &mut World| {
			if let Ok(mut draft) = world.get_entity_mut(draft) {
				draft.run_async_local(async move |draft: AsyncEntity| {
					Self::write(&draft, false).await
				});
			}
		});
		OK
	}

	/// Empty `draft`, first writing what it holds to its owner's layer where
	/// it is `saved`, then read each record it held again. An edit made as
	/// late as the same frame is held by then.
	async fn write(draft: &AsyncEntity, saved: bool) -> Result {
		let records = Self::records(draft).await?;
		RecordWrites::land(draft.world(), &records).await;
		let ids = records.drafted().await?;
		if ids.is_empty() {
			return OK;
		}
		let below = records.clone().without_session();
		if saved {
			let held = draft
				.world()
				.with({
					let records = records.clone();
					move |world: &mut World| Self::held(world, &records)
				})
				.await;
			let mut writes = Vec::with_capacity(ids.len());
			for id in &ids {
				writes.extend(Self::saved(&records, &below, &held, id).await?);
			}
			if let Err(error) = below.apply(writes).await {
				// the save was tried and failed: remember it on the draft and
				// raise it, what the draft holds kept so Save is the way out
				let draft_entity = draft.id();
				draft
					.world()
					.with(move |world: &mut World| {
						if let Ok(mut entity) =
							world.get_entity_mut(draft_entity)
						{
							entity.insert(DraftSaveFailed);
						}
						UserSaveFailed::raise(world, draft_entity, error);
					})
					.await;
				return OK;
			}
			let place = ids.iter().find_map(|id| below.save_place(id));
			UserSaved::tell(draft, place).await;
		}
		// saved, or discarded: empty the draft and forget any failed save
		let draft_entity = draft.id();
		records
			.apply(ids.iter().cloned().map(LayerWrite::Remove).collect())
			.await?;
		draft
			.world()
			.with(move |world: &mut World| {
				if let Ok(mut entity) = world.get_entity_mut(draft_entity) {
					entity.remove::<DraftSaveFailed>();
				}
				Self::read_again(world, &ids, &records, &below);
				// a saved file's row is now marked changed
				super::record_rows::RecordRows::list_every(world);
			})
			.await;
		OK
	}

	/// The records `draft` reads and writes, its package's collections
	/// declared where one is linked above it.
	async fn records(draft: &AsyncEntity) -> Result<Records> {
		if let Ok(resolved) = PackageCollections::of(draft).await {
			return resolved.records.xok();
		}
		Records::of(draft).await?.ok_or_else(|| {
			bevyhow!("a draft at {} keeps no records", draft.id())
		})
	}

	/// Each record an entity beneath the draft whose records are `records`
	/// shows, by its name: its value and its default.
	fn held(
		world: &mut World,
		records: &Records,
	) -> Vec<(RecordId, Value, Value)> {
		world
			.query_once::<(&Record, &RecordDefault, &LayeredRecord)>()
			.into_iter()
			.filter(|(_, _, layered)| layered.records().same_user(records))
			.filter_map(|(record, default, _)| {
				(record.id.clone()?, record.value.clone(), default.0.clone())
					.xsome()
			})
			.collect()
	}

	/// The write saving `id` into its owner's layer `below`: what an edit
	/// outside the draft would store of the value an entity shows, an inline
	/// record what it sets over its default, else what the draft holds laid
	/// over what is stored. `None` where nothing is to be written.
	async fn saved(
		records: &Records,
		below: &Records,
		held: &[(RecordId, Value, Value)],
		id: &RecordId,
	) -> Result<Option<LayerWrite>> {
		let shown = held.iter().find(|(held, ..)| held == id);
		let mut stored = below.stored(id).await?;
		let value = match (shown, id.is_inline()) {
			(Some((_, value, default)), true) => match value.diff(default) {
				Some(set) => set,
				None if stored.is_some() => {
					return LayerWrite::Remove(id.clone()).xsome().xok();
				}
				None => return Ok(None),
			},
			(Some((_, value, _)), false) => {
				let mut saved = stored.take().unwrap_or(Value::Null);
				saved.merge(value.clone());
				saved
			}
			(None, _) => records.stored(id).await?.unwrap_or(Value::Null),
		};
		LayerWrite::Put(id.clone(), value).xsome().xok()
	}

	/// Read again each record of `ids` an entity shows, beneath the draft
	/// (`records`) or outside it (`below`), so it shows what its layers now
	/// hold.
	fn read_again(
		world: &mut World,
		ids: &[RecordId],
		records: &Records,
		below: &Records,
	) {
		let shown = world
			.query_once::<(Entity, &Record, &LayeredRecord)>()
			.into_iter()
			.filter(|(_, _, layered)| {
				layered.records().same_user(records)
					|| layered.records().same_user(below)
			})
			.filter(|(_, record, _)| {
				record.id.as_ref().is_some_and(|id| ids.contains(id))
			})
			.map(|(entity, ..)| entity)
			.collect::<Vec<_>>();
		for entity in shown {
			LayeredRecord::read_again(world, entity);
		}
	}
}

#[cfg(all(test, feature = "records", feature = "compile", feature = "bsx"))]
mod test {
	use super::super::inline_record::test::Device;
	use super::super::inline_record::test::boot;
	use super::super::inline_record::test::settle;
	use super::super::inline_record::test::try_boot;
	use super::Draft;
	use super::DraftSaveFailed;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	const SETTINGS: &str = "org.beet.beetmania.settings";

	/// A motto shown twice, once beside a draft and once beneath it.
	const ENTRY: &str = r#"<main>
	<Collection name="org.beet.beetmania.settings">
		<StringField name="motto" default="beets"/>
	</Collection>
	<p {Record{id:"org.beet.beetmania.settings"}}>{$record:motto}</p>
	<section {Draft}>
		<h2 {Record{id:"org.beet.beetmania.settings"}}>{$record:motto}</h2>
		<button>Save</button>
	</section>
</main>"#;

	/// The entity holding the record shown by the element `tag`.
	fn holder(world: &mut World, tag: &str) -> Entity {
		world
			.query_once::<(Entity, &Element, &Record)>()
			.into_iter()
			.find(|(_, element, _)| element.tag() == tag)
			.map(|(entity, ..)| entity)
			.unwrap()
	}

	/// The draft's button.
	fn button(world: &mut World) -> Entity {
		world
			.query_once::<(Entity, &Element)>()
			.into_iter()
			.find(|(_, element)| element.tag() == "button")
			.map(|(entity, _)| entity)
			.unwrap()
	}

	/// The record the element `tag` shows.
	fn shown(world: &mut World, tag: &str) -> Value {
		let entity = holder(world, tag);
		world.get::<Record>(entity).unwrap().value.clone()
	}

	/// Set the motto the element `tag` shows, as its user's edit does.
	async fn set_motto(world: &mut World, tag: &str, motto: &str) {
		let entity = holder(world, tag);
		world.get_mut::<Record>(entity).unwrap().value =
			value!({ "motto": motto });
		settle(world).await;
	}

	/// Whether the element `tag` is marked unsaved.
	fn unsaved(world: &mut World, tag: &str) -> bool {
		let entity = holder(world, tag);
		let entity = world.entity(entity);
		let classed = entity.get::<Classes>().is_some_and(|classes| {
			classes.contains_name(&UnsavedRecord::CLASS)
		});
		entity.contains::<UnsavedRecord>() && classed
	}

	/// The settings as `device` stores them.
	async fn stored(device: &Device) -> Option<Value> {
		Records::user(TableStore::new(device.0.clone()))
			.with_collection(Nsid::parse(SETTINGS).unwrap(), Owner::User)
			.stored(&RecordId::parse(SETTINGS).unwrap())
			.await
			.unwrap()
	}

	/// A draft's edit shows beneath it alone, marked unsaved and stored
	/// nowhere, until its save writes it to the user's space, where everything
	/// beside the draft reads it too.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_edit_shows_beneath_its_draft_until_saved() {
		let device = Device::default();
		let mut world = boot(&[("main.bsx", ENTRY)], &device).await;
		set_motto(&mut world, "h2", "carrots").await;
		shown(&mut world, "h2").xpect_eq(value!({ "motto": "carrots" }));
		shown(&mut world, "p").xpect_eq(value!({ "motto": "beets" }));
		unsaved(&mut world, "h2").xpect_true();
		unsaved(&mut world, "p").xpect_false();
		stored(&device).await.xpect_none();

		let button = button(&mut world);
		world
			.entity_mut(button)
			.trigger(|entity| SaveDraft { entity });
		settle(&mut world).await;
		stored(&device)
			.await
			.xpect_eq(Some(value!({ "motto": "carrots" })));
		shown(&mut world, "p").xpect_eq(value!({ "motto": "carrots" }));
		shown(&mut world, "h2").xpect_eq(value!({ "motto": "carrots" }));
		unsaved(&mut world, "h2").xpect_false();
	}

	/// An edit made in the frame of the save is saved with it, none of it left
	/// drafted.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_edit_as_it_saves_is_saved() {
		let device = Device::default();
		let mut world = boot(&[("main.bsx", ENTRY)], &device).await;
		let (edited, button) = (holder(&mut world, "h2"), button(&mut world));
		world.get_mut::<Record>(edited).unwrap().value =
			value!({ "motto": "carrots" });
		world
			.entity_mut(button)
			.trigger(|entity| SaveDraft { entity });
		settle(&mut world).await;
		stored(&device)
			.await
			.xpect_eq(Some(value!({ "motto": "carrots" })));
		shown(&mut world, "p").xpect_eq(value!({ "motto": "carrots" }));
		unsaved(&mut world, "h2").xpect_false();
	}

	/// A discarded draft writes nothing, and what it showed reads the saved
	/// value again.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_discarded_draft_writes_nothing() {
		let device = Device::default();
		let mut world = boot(&[("main.bsx", ENTRY)], &device).await;
		set_motto(&mut world, "h2", "carrots").await;
		let button = button(&mut world);
		world
			.entity_mut(button)
			.trigger(|entity| DiscardDraft { entity });
		settle(&mut world).await;
		stored(&device).await.xpect_none();
		shown(&mut world, "h2").xpect_eq(value!({ "motto": "beets" }));
		unsaved(&mut world, "h2").xpect_false();
	}

	/// A reset in a draft sets the working value to its default there, the
	/// stored one untouched until a save, and a reset beside it removes what
	/// is stored.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_reset_in_a_draft_is_an_edit() {
		let device = Device::default();
		let mut world = boot(&[("main.bsx", ENTRY)], &device).await;
		set_motto(&mut world, "p", "carrots").await;
		stored(&device)
			.await
			.xpect_eq(Some(value!({ "motto": "carrots" })));
		let mut world = boot(&[("main.bsx", ENTRY)], &device).await;

		let drafted = holder(&mut world, "h2");
		world
			.entity_mut(drafted)
			.trigger(|entity| ResetRecord { entity });
		settle(&mut world).await;
		shown(&mut world, "h2").xpect_eq(value!({ "motto": "beets" }));
		unsaved(&mut world, "h2").xpect_true();
		stored(&device)
			.await
			.xpect_eq(Some(value!({ "motto": "carrots" })));
		world
			.entity_mut(drafted)
			.trigger(|entity| DiscardDraft { entity });
		settle(&mut world).await;
		shown(&mut world, "h2").xpect_eq(value!({ "motto": "carrots" }));

		let beside = holder(&mut world, "p");
		world
			.entity_mut(beside)
			.trigger(|entity| ResetRecord { entity });
		settle(&mut world).await;
		stored(&device).await.xpect_none();
		shown(&mut world, "p").xpect_eq(value!({ "motto": "beets" }));
	}

	/// An inline record drafted back to its default hides what the user's space
	/// holds, and its save stores what it sets over its default: nothing.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_inline_record_saves_what_it_sets() {
		let documents = [
			("Counter.bsx", "<p>{$record:count=0}</p>"),
			(
				"main.bsx",
				r#"<main><section {Draft}><Instance document="./Counter"/><button>Save</button></section></main>"#,
			),
		];
		let device = Device::default();
		let mut world = boot(&documents, &device).await;
		let set = async |world: &mut World, count: i64| {
			let entity = holder(world, "p");
			world.get_mut::<Record>(entity).unwrap().value =
				value!({ "count": count });
			settle(world).await;
			let button = button(world);
			world
				.entity_mut(button)
				.trigger(|entity| SaveDraft { entity });
			settle(world).await;
		};
		let inline = async || {
			Records::user(TableStore::new(device.0.clone()))
				.list_inline()
				.await
				.unwrap()
				.len()
		};
		set(&mut world, 3).await;
		inline().await.xpect_eq(1);
		let mut world = boot(&documents, &device).await;
		shown(&mut world, "p").xpect_eq(value!({ "count": 3 }));
		set(&mut world, 0).await;
		inline().await.xpect_eq(0);
		shown(&mut world, "p").xpect_eq(value!({ "count": 0 }));
	}

	/// The entity of the one [`Draft`].
	fn draft(world: &mut World) -> Entity {
		world.query_filtered_once::<Entity, With<Draft>>()[0]
	}

	/// A save pressed with the server out of reach keeps what the draft holds
	/// and marks the draft failed so the page can tell, and a later save that
	/// lands clears the mark and stores it.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_failed_draft_save_is_kept_and_marked() {
		let device = Device::default();
		let tables = FaultyTableStore::new(device.0.clone());
		let mut world = try_boot(
			&[("main.bsx", ENTRY)],
			(UserTableStore, TableStore::new(tables.clone())),
		)
		.await
		.unwrap();
		set_motto(&mut world, "h2", "carrots").await;

		// the server is out of reach when Save is pressed
		for op in [TableOp::Put, TableOp::Apply] {
			tables.set_fault(op, Some(TableFault::Unavailable));
		}
		let button = button(&mut world);
		world
			.entity_mut(button)
			.trigger(|entity| SaveDraft { entity });
		settle(&mut world).await;
		RaisedErrors::take();

		// nothing stored, the edit kept where it was typed and still unsaved,
		// and the draft remembers the failed save
		stored(&device).await.xpect_none();
		shown(&mut world, "h2").xpect_eq(value!({ "motto": "carrots" }));
		unsaved(&mut world, "h2").xpect_true();
		let draft = draft(&mut world);
		world
			.entity(draft)
			.contains::<DraftSaveFailed>()
			.xpect_true();

		// the server comes back and Save lands: stored, the mark and the
		// unsaved state both gone
		for op in [TableOp::Put, TableOp::Apply] {
			tables.set_fault(op, None);
		}
		world
			.entity_mut(button)
			.trigger(|entity| SaveDraft { entity });
		settle(&mut world).await;
		stored(&device)
			.await
			.xpect_eq(Some(value!({ "motto": "carrots" })));
		world
			.entity(draft)
			.contains::<DraftSaveFailed>()
			.xpect_false();
		unsaved(&mut world, "h2").xpect_false();
	}

	/// Discarding a draft after a failed save lets the edit go and forgets the
	/// failed save, storing nothing.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn discarding_after_a_failed_save_forgets_it() {
		let device = Device::default();
		let tables = FaultyTableStore::new(device.0.clone());
		let mut world = try_boot(
			&[("main.bsx", ENTRY)],
			(UserTableStore, TableStore::new(tables.clone())),
		)
		.await
		.unwrap();
		set_motto(&mut world, "h2", "carrots").await;
		for op in [TableOp::Put, TableOp::Apply] {
			tables.set_fault(op, Some(TableFault::Unavailable));
		}
		let button = button(&mut world);
		world
			.entity_mut(button)
			.trigger(|entity| SaveDraft { entity });
		settle(&mut world).await;
		RaisedErrors::take();
		let draft = draft(&mut world);
		world
			.entity(draft)
			.contains::<DraftSaveFailed>()
			.xpect_true();

		// discard lets the edit go and forgets the failed save
		world
			.entity_mut(button)
			.trigger(|entity| DiscardDraft { entity });
		settle(&mut world).await;
		world
			.entity(draft)
			.contains::<DraftSaveFailed>()
			.xpect_false();
		stored(&device).await.xpect_none();
		shown(&mut world, "h2").xpect_eq(value!({ "motto": "beets" }));
	}
}
