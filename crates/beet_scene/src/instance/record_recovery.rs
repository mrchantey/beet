//! A record's recovery, both verbs explicit: [`ResetRecord`] removes what is
//! stored so it reads its default again, and [`ExportRecord`] answers the
//! stored row as written, with its failure, for its owner to keep or repair.
use super::inline_record::LayeredRecord;
use super::named_record::PackageCollections;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Answers [`ResetRecord`] and [`ExportRecord`] for the record an entity is
/// bound to, named or inline, the nearest as [`DeleteRecord`] finds it.
pub(crate) struct RecordRecovery;

impl RecordRecovery {
	/// Remove what is stored of the record a [`ResetRecord`] reaches, then read
	/// it again: a listed row goes with its record, a bound one reads its
	/// default, a failed one's edit made meanwhile laid over it. Beneath a [`Draft`]
	/// nothing is removed: the working value is set to its default, an edit
	/// the draft holds like any other.
	pub(crate) fn reset(
		ev: On<ResetRecord>,
		records: AncestorQuery<&Record>,
		drafts: AncestorQuery<&Draft>,
		mut commands: Commands,
	) -> Result {
		let (bound, id) = Self::bound(&records, ev.entity)?;
		if drafts.contains(bound) {
			commands.queue(move |world: &mut World| {
				let Some(default) = world.get::<RecordDefault>(bound).cloned()
				else {
					return;
				};
				if let Some(mut record) = world.get_mut::<Record>(bound) {
					record.value = default.0;
				}
			});
			return OK;
		}
		commands.queue(move |world: &mut World| {
			let Ok(mut bound) = world.get_entity_mut(bound) else {
				return;
			};
			bound.run_async_local(async move |entity: AsyncEntity| -> Result {
				Self::records(&entity, &id).await?.remove(&id).await?;
				if let RecordId::Named { collection, .. } = id {
					entity
						.world()
						.with(move |world: &mut World| {
							CollectionRows::list_all(world, &collection)
						})
						.await;
				}
				entity
					.with_world(|world, entity| {
						LayeredRecord::read_again(world, entity)
					})
					.await
			});
		});
		OK
	}

	/// Answer an [`ExportRecord`] with the stored row of the record it
	/// reaches, as written, and its failure.
	pub(crate) fn export(
		ev: On<ExportRecord>,
		records: AncestorQuery<&Record>,
		failures: Query<&RecordFailure>,
		mut commands: Commands,
	) {
		let Some(reply) = ev.reply.claim() else {
			return;
		};
		let (bound, id) = match Self::bound(&records, ev.entity) {
			Ok(found) => found,
			Err(err) => return reply.signal(Err(err)),
		};
		let failure = failures.get(bound).ok().map_or(Value::Null, |failure| {
			value!({
				"kind": failure.kind.as_str(),
				"message": failure.message.as_str()
			})
		});
		commands.queue(move |world: &mut World| {
			let Ok(mut bound) = world.get_entity_mut(bound) else {
				return reply.signal(Err(bevyhow!(
					"{bound} was despawned before its export"
				)));
			};
			bound.run_async_local(async move |entity: AsyncEntity| {
				let row = async {
					Self::records(&entity, &id)
						.await?
						.row(&id)
						.await?
						.unwrap_or(Value::Null)
						.xok()
				}
				.await;
				reply.signal(
					row.map(|row| value!({ "row": row, "failure": failure })),
				);
			});
		});
	}

	/// The entity holding the record `entity` is bound to, and its id.
	fn bound(
		records: &AncestorQuery<&Record>,
		entity: Entity,
	) -> Result<(Entity, RecordId)> {
		let bound = records.get_entity(entity)?;
		let id = records.get(bound)?.id.clone().ok_or_else(|| {
			bevyhow!(
				"entity {entity} is bound to a record kept nowhere, which \
				 has nothing stored to reset or export"
			)
		})?;
		(bound, id).xok()
	}

	/// The records `id` on `entity` is kept in: an inline record's its
	/// [`LayeredRecord`]'s, a named one's its package's.
	async fn records(entity: &AsyncEntity, id: &RecordId) -> Result<Records> {
		if id.is_inline() {
			return entity
				.get(|layered: &LayeredRecord| layered.records().clone())
				.await
				.map_err(|_| {
					bevyhow!(
						"the inline record `{id}` is kept in memory, with \
						 nothing stored"
					)
				});
		}
		PackageCollections::of(entity).await?.records.xok()
	}
}
