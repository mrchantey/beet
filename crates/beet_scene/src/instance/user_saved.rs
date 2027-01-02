//! [`UserSaved`]: what a user saved landed where their runtime keeps it, and
//! [`UserSaveFailed`], that it did not.
use beet_core::prelude::*;
use beet_net::prelude::*;

/// What `entity`'s user saved landed at `place`, which a page tells them, a
/// package designating no [`UserTableStore`] having said nothing of where
/// that is. Never triggered of a designated store, the package's own choice,
/// nor of an edit waiting in a [`Draft`](crate::prelude::Draft).
#[derive(Debug, Clone, Copy, Event)]
pub struct UserSaved {
	/// The entity that saved, on the surface it was saved from.
	pub entity: Entity,
	/// Where it is kept.
	pub place: SavePlace,
}

impl UserSaved {
	/// Say `entity` saved to `place`, nothing said of `None`.
	pub(crate) async fn tell(entity: &AsyncEntity, place: Option<SavePlace>) {
		let Some(place) = place else {
			return;
		};
		let entity_id = entity.id();
		entity
			.world()
			.with(move |world: &mut World| {
				world.trigger(Self {
					entity: entity_id,
					place,
				});
			})
			.await;
	}
}

/// What `entity`'s user made was not saved, which a page tells them: a change
/// of a record, a new one or a removal its layer refused, or could not be
/// reached for. What they made stays where they made it.
#[derive(Debug, Clone, Event)]
pub struct UserSaveFailed {
	/// The entity that saved, on the surface it was saved from.
	pub entity: Entity,
	/// Why, ie a [`GrantRefusal`] or a [`RemovedMeanwhile`]
	/// ([`CloneError::find`]).
	pub error: CloneError,
}

impl UserSaveFailed {
	/// Say `entity`'s save failed as `error`, and hand `error` to the world's
	/// error handler as a warning: its user is told, and the runtime goes on, a
	/// panic taking a terminal from whoever is at it.
	pub(crate) fn raise(world: &mut World, entity: Entity, error: BevyError) {
		let error = CloneError::new(error);
		world.trigger(Self {
			entity,
			error: error.clone(),
		});
		Self::warn(world, error);
	}

	/// Hand `error`, which its user is told, to the world's error handler.
	pub(crate) fn warn(world: &World, error: CloneError) {
		world.handle_command_error::<Self>(
			BevyError::from(error)
				.with_severity(bevy::ecs::error::Severity::Warning),
		);
	}

	/// `save`, its failure raised as one of `entity`'s user's.
	#[cfg(feature = "records")]
	pub(crate) async fn raising(
		entity: &AsyncEntity,
		save: impl Future<Output = Result>,
	) -> Result {
		if let Err(error) = save.await {
			let id = entity.id();
			entity
				.world()
				.with(move |world: &mut World| Self::raise(world, id, error))
				.await;
		}
		OK
	}
}

#[cfg(all(test, feature = "records", feature = "compile", feature = "bsx"))]
mod test {
	use super::super::held_verb::test::*;
	use super::super::inline_record::test::*;
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A save that failed ends nothing else, in a runtime with the handler it
	/// has by default.
	///
	/// REGRESSION: it was raised as a panic, which gave the terminal of whoever
	/// made it back to their shell, the page on it dead.
	#[beet_core::test]
	fn a_failed_save_is_no_panic() {
		let mut world = World::new();
		UserSaveFailed::raise(
			&mut world,
			Entity::PLACEHOLDER,
			bevyhow!("refused"),
		);
	}

	/// A change, a new record and a removal the server refuses are each told
	/// as the refusal, what was typed still shown.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn tells_each_refusal() {
		let mut world = visit(ENTRY, None).await;
		let refused = Store::<Vec<bool>>::default();
		world.add_observer(move |ev: On<UserSaveFailed>| {
			refused.push(CloneError::find::<GrantRefusal>(&ev.error).is_some());
		});
		let list = world.query_once::<(Entity, &RecordRows)>()[0].0;
		let row = world.query_once::<(Entity, &RecordRow)>()[0].0;

		world
			.get_mut::<Record>(row)
			.unwrap()
			.value
			.set_path(&[FieldSegment::key("text")], "hello")
			.unwrap();
		settle(&mut world).await;
		refused.get().xpect_eq(vec![true]);
		world.get::<Record>(row).unwrap().value["text"]
			.clone()
			.xpect_eq(Value::str("hello"));

		world.entity_mut(list).trigger(|entity| CreateRecord {
			entity,
			collection: nsid!("org.beet.beetmania.message"),
			value: value!({ "text": "hey" }),
			key: None,
		});
		settle(&mut world).await;
		refused.get().xpect_eq(vec![true; 2]);

		world
			.entity_mut(row)
			.trigger(|entity| DeleteRecord { entity });
		settle(&mut world).await;
		refused.get().xpect_eq(vec![true; 3]);
		world.query_once::<&RecordRow>().len().xpect_eq(1);
		RaisedErrors::take().len().xpect_eq(3);
	}
}
