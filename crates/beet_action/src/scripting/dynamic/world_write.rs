//! The one place a script's mutations reach the world.
//!
//! The mirror of [`WorldRead`]: each operation checked against the
//! config's write filter before it touches anything, each landing the moment
//! the script asks for it. Every one tolerates a target that has gone: a
//! despawned entity is an error naming it, never a panic.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::reflect::serde::TypedReflectDeserializer;

/// The world mutations a script can express, and the schema lookup that
/// precedes one.
pub struct WorldWrite;

impl WorldWrite {
	/// Write `value` at `path` in the document `subject` is bound to.
	///
	/// The write twin of [`WorldRead::get_field`]: the same ancestor-document
	/// walk and the same [`FieldScope`] prefix, so the document sync fans the
	/// change out to every widget bound to that field. A document or field that
	/// is not there yet is created, which is what makes a first click on a
	/// freshly loaded page land.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`], or when the path names a
	/// field the document's shape cannot hold.
	pub fn set_field(
		world: &mut World,
		subject: Entity,
		path: FieldPath,
		value: Value,
		config: &ScriptConfig,
	) -> Result {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		world.with_state::<RecordQuery, _>(|mut docs| {
			docs.write_field(subject, &FieldRef::new(path), value)
		})
	}

	/// Put back what the default of the record nearest `subject` holds at
	/// `path`, nothing where it holds none, so nothing is stored there.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`], or `path` is an item of a
	/// list.
	pub fn unset_field(
		world: &mut World,
		subject: Entity,
		path: FieldPath,
		config: &ScriptConfig,
	) -> Result {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		world.with_state::<RecordQuery, _>(|mut docs| {
			docs.unset_field(subject, &FieldRef::new(path))
		})
	}

	/// Do `op` to what the user set of `path` of the nearest component `ident`
	/// names, an [`AccessUserField`] the runtime keeping the user's fields answers
	/// through the receiver returned. The reach checked is the component's own,
	/// never [`Record`]'s: a script granted the page's records may not recolor
	/// it.
	///
	/// # Errors
	/// Errors when the identifier is unknown, the config excludes it, the
	/// subject is gone, or nothing in the world keeps a user's fields.
	pub fn access_user_field(
		world: &mut World,
		subject: Entity,
		ident: &str,
		path: FieldPath,
		op: UserFieldOp,
		config: &ScriptConfig,
	) -> Result<OnceValueRx<Result<Option<Value>>>> {
		let ident = ComponentIdent::resolve(world, ident)?;
		match op {
			UserFieldOp::Get => config.assert_readable(&ident)?,
			_ => config.assert_writable(&ident)?,
		}
		let (reply, receiver) = EventReply::new();
		Self::entity_mut(world, subject)?.trigger(|entity| AccessUserField {
			entity,
			component: ident.name,
			path,
			op,
			reply: reply.clone(),
		});
		match reply.is_claimed() {
			true => receiver.xok(),
			false => {
				bevybail!(
					"nothing keeps a user's fields here to answer {subject}'s"
				)
			}
		}
	}

	/// Create a record of `collection`, `value` over its fields' defaults,
	/// under `key` where given, asked by `subject`, any entity under the
	/// package declaring it: a [`CreateRecord`] the runtime keeping the
	/// package's collections answers.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`] or the subject is gone.
	pub fn create_record(
		world: &mut World,
		subject: Entity,
		collection: Nsid,
		value: Value,
		key: Option<Rkey>,
		config: &ScriptConfig,
	) -> Result {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		Self::entity_mut(world, subject)?.trigger(|entity| CreateRecord {
			entity,
			collection,
			value,
			key,
		});
		Ok(())
	}

	/// Open the listed row `subject` is, or is in, in every editor bound to
	/// its list: an [`OpenRecord`] the runtime keeping the package's records
	/// answers.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`] or the subject is gone.
	pub fn open_record(
		world: &mut World,
		subject: Entity,
		config: &ScriptConfig,
	) -> Result {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		Self::entity_mut(world, subject)?
			.trigger(|entity| OpenRecord { entity });
		Ok(())
	}

	/// Rename the named record `subject` is bound to as `key`, else the name
	/// its list's name field holds: a [`RenameRecord`] the runtime keeping
	/// the package's records answers.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`] or the subject is gone.
	pub fn rename_record(
		world: &mut World,
		subject: Entity,
		key: Option<Rkey>,
		config: &ScriptConfig,
	) -> Result {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		Self::entity_mut(world, subject)?
			.trigger(|entity| RenameRecord { entity, key });
		Ok(())
	}

	/// Save the value of the listed record `subject` is bound to as a new
	/// record of its list's collection, under `key` where given: a
	/// [`SaveRecordAs`] the runtime keeping the package's records answers.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`] or the subject is gone.
	pub fn save_record_as(
		world: &mut World,
		subject: Entity,
		key: Option<Rkey>,
		config: &ScriptConfig,
	) -> Result {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		Self::entity_mut(world, subject)?
			.trigger(|entity| SaveRecordAs { entity, key });
		Ok(())
	}

	/// Commit the listed file `subject` is bound to as its author's, or its
	/// open value as a new file `name`: a [`CommitRecord`] the runtime
	/// keeping the package's records answers.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`] or the subject is gone.
	pub fn commit_record(
		world: &mut World,
		subject: Entity,
		name: Option<Rkey>,
		config: &ScriptConfig,
	) -> Result {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		Self::entity_mut(world, subject)?
			.trigger(|entity| CommitRecord { entity, name });
		Ok(())
	}

	/// Revert the listed file `subject` is bound to, the user's patch over
	/// it removed: a [`RevertRecord`] the runtime keeping the package's
	/// records answers.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`] or the subject is gone.
	pub fn revert_record(
		world: &mut World,
		subject: Entity,
		config: &ScriptConfig,
	) -> Result {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		Self::entity_mut(world, subject)?
			.trigger(|entity| RevertRecord { entity });
		Ok(())
	}

	/// Delete the named record `subject` is bound to, its own or its nearest
	/// ancestor's: a [`DeleteRecord`] the runtime keeping the package's
	/// collections answers.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`] or the subject is gone.
	pub fn delete_record(
		world: &mut World,
		subject: Entity,
		config: &ScriptConfig,
	) -> Result {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		Self::entity_mut(world, subject)?
			.trigger(|entity| DeleteRecord { entity });
		Ok(())
	}

	/// Reset the record `subject` is bound to, its own or its nearest
	/// ancestor's: a [`ResetRecord`] the runtime keeping the package's records
	/// answers.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`] or the subject is gone.
	pub fn reset_record(
		world: &mut World,
		subject: Entity,
		config: &ScriptConfig,
	) -> Result {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		Self::entity_mut(world, subject)?
			.trigger(|entity| ResetRecord { entity });
		Ok(())
	}

	/// Save the draft `subject` is beneath: a [`SaveDraft`] the runtime
	/// keeping the package's records answers.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`] or the subject is gone.
	pub fn save_draft(
		world: &mut World,
		subject: Entity,
		config: &ScriptConfig,
	) -> Result {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		Self::entity_mut(world, subject)?
			.trigger(|entity| SaveDraft { entity });
		Ok(())
	}

	/// Discard the draft `subject` is beneath: a [`DiscardDraft`] the
	/// runtime keeping the package's records answers.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`] or the subject is gone.
	pub fn discard_draft(
		world: &mut World,
		subject: Entity,
		config: &ScriptConfig,
	) -> Result {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		Self::entity_mut(world, subject)?
			.trigger(|entity| DiscardDraft { entity });
		Ok(())
	}

	/// Discard everything the user's space on this device holds for `subject`'s
	/// package: a [`ResetSpace`] the runtime keeping the package's records
	/// answers through the receiver returned, its refusal the caller's.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`], the subject is gone, or
	/// nothing in the world keeps records to answer.
	pub fn reset_space(
		world: &mut World,
		subject: Entity,
		config: &ScriptConfig,
	) -> Result<OnceValueRx<Result>> {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		let (event, receiver) = ResetSpace::new(subject);
		Self::answered(world, subject, event.reply.clone(), event, receiver)
	}

	/// Sync the user's space on this device for `subject`'s package: a
	/// [`SyncSpace`] the runtime keeping the package's records answers
	/// through the receiver returned, its refusal the caller's.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`], the subject is gone, or
	/// nothing in the world keeps records to answer.
	pub fn sync_space(
		world: &mut World,
		subject: Entity,
		config: &ScriptConfig,
	) -> Result<OnceValueRx<Result>> {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		let (event, receiver) = SyncSpace::new(subject);
		Self::answered(world, subject, event.reply.clone(), event, receiver)
	}

	/// Sign the runtime's user in to `account` for `subject`'s package: a
	/// [`SignIn`] the runtime keeping its user's account answers through the
	/// receiver returned, its refusal the caller's.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`], the subject is gone, or
	/// nothing in the world signs anyone in.
	pub fn sign_in(
		world: &mut World,
		subject: Entity,
		account: SmolStr,
		config: &ScriptConfig,
	) -> Result<OnceValueRx<Result>> {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		let (event, receiver) = SignIn::new(subject, account);
		Self::answered(world, subject, event.reply.clone(), event, receiver)
	}

	/// Send the runtime's user to `provider` to begin an account: a
	/// [`CreateAccount`] answered as [`sign_in`](Self::sign_in) is.
	///
	/// # Errors
	/// Errors as [`sign_in`](Self::sign_in) does.
	pub fn create_account(
		world: &mut World,
		subject: Entity,
		provider: SmolStr,
		config: &ScriptConfig,
	) -> Result<OnceValueRx<Result>> {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		let (event, receiver) = CreateAccount::new(subject, provider);
		Self::answered(world, subject, event.reply.clone(), event, receiver)
	}

	/// Sign the runtime's user out of their account: a [`SignOut`] answered as
	/// [`sign_in`](Self::sign_in) is.
	///
	/// # Errors
	/// Errors as [`sign_in`](Self::sign_in) does.
	pub fn sign_out(
		world: &mut World,
		subject: Entity,
		config: &ScriptConfig,
	) -> Result<OnceValueRx<Result>> {
		config.assert_writable(&ComponentIdent::record(world)?)?;
		let (event, receiver) = SignOut::new(subject);
		Self::answered(world, subject, event.reply.clone(), event, receiver)
	}

	/// Trigger `event` on `subject`, answering its `receiver` once
	/// something claims its `reply`, so the caller is never left waiting on
	/// a world with nothing to answer.
	fn answered<E: for<'a> EntityEvent<Trigger<'a>: Default>, T>(
		world: &mut World,
		subject: Entity,
		reply: EventReply<T>,
		event: E,
		receiver: OnceValueRx<T>,
	) -> Result<OnceValueRx<T>> {
		Self::entity_mut(world, subject)?.trigger(|_| event);
		match reply.is_claimed() {
			true => receiver.xok(),
			false => {
				bevybail!("nothing keeps records here to answer {subject}'s")
			}
		}
	}

	/// Ask for the stored row of the record `subject` is bound to: an
	/// [`ExportRecord`] the runtime keeping the package's records answers
	/// through the receiver returned, awaited with no world access held.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`] from reads, the subject is
	/// gone, or nothing in the world keeps records to answer.
	pub fn export_record(
		world: &mut World,
		subject: Entity,
		config: &ScriptConfig,
	) -> Result<OnceValueRx<Result<Value>>> {
		config.assert_readable(&ComponentIdent::record(world)?)?;
		let (reply, receiver) = EventReply::new();
		let event = ExportRecord {
			entity: subject,
			reply: reply.clone(),
		};
		Self::answered(world, subject, reply, event, receiver)
	}

	/// Ask for the share link of the record `subject` is bound to under a
	/// `RecordParams`: a [`ShareUrl`] the runtime keeping its url answers through
	/// the receiver returned.
	///
	/// # Errors
	/// Errors when the config excludes [`Record`] from reads, the subject is
	/// gone, or nothing in the world keeps a url to answer.
	pub fn share_url(
		world: &mut World,
		subject: Entity,
		config: &ScriptConfig,
	) -> Result<OnceValueRx<Result<Value>>> {
		config.assert_readable(&ComponentIdent::record(world)?)?;
		let (reply, receiver) = EventReply::new();
		Self::entity_mut(world, subject)?.trigger(|entity| ShareUrl {
			entity,
			reply: reply.clone(),
		});
		match reply.is_claimed() {
			true => receiver.xok(),
			false => bevybail!(
				"nothing keeps a url here to share {subject}'s record by"
			),
		}
	}

	/// Insert or replace `ident` on `entity`.
	///
	/// A runtime component takes the [`Value`] as it stands, so anything the
	/// wire carries reaches its storage unaltered; a registered one is
	/// deserialized into its rust type, which is its own contract. Whatever a
	/// runtime component's [`DynamicComponent`] declared is checked *before*
	/// this, in [`WorldOp`], where the check can be asynchronous.
	///
	/// # Errors
	/// Errors when the identifier is unknown, the config excludes it, the
	/// value does not deserialize into the component, or the entity is gone.
	pub fn insert(
		world: &mut World,
		entity: Entity,
		ident: &str,
		value: Value,
		config: &ScriptConfig,
	) -> Result {
		let ident = ComponentIdent::resolve(world, ident)?;
		config.assert_writable(&ident)?;
		Self::assert_not_source(world, entity, &ident)?;
		match ident.type_id {
			None => {
				DynamicComponents::insert_value(
					&mut Self::entity_mut(world, entity)?,
					ident.id,
					value,
				);
				Ok(())
			}
			Some(type_id) => {
				let registry = world.resource::<AppTypeRegistry>().clone();
				let reflected = {
					let registry = registry.read();
					let registration =
						registry.get(type_id).ok_or_else(|| {
							bevyhow!("`{}` left the registry", ident.name)
						})?;
					// straight off the `Value`, no JSON hop: `ValueDeserializer`
					// is a real serde data format, so the reflect boundary reads
					// the same currency the rest of the bridge speaks.
					ValueDeserializer::new(value.clone())
						.read_seed(TypedReflectDeserializer::new(
							registration,
							&registry,
						))
						.map_err(|err| {
							bevyhow!(
								"failed to read `{}` from {value}: {err}",
								ident.name
							)
						})?
				};
				let registry = registry.read();
				let reflect_component = registry
					.get(type_id)
					.and_then(|registration| {
						registration.data::<ReflectComponent>()
					})
					.ok_or_else(|| {
						bevyhow!("`{}` is not a component", ident.name)
					})?
					.clone();
				let mut entity = Self::entity_mut(world, entity)?;
				reflect_component.insert(&mut entity, &*reflected, &registry);
				Ok(())
			}
		}
	}

	/// Remove `ident` from `entity`, tolerating an entity that never had it.
	///
	/// # Errors
	/// Errors when the identifier is unknown, the config excludes it, or the
	/// entity is gone.
	pub fn remove(
		world: &mut World,
		entity: Entity,
		ident: &str,
		config: &ScriptConfig,
	) -> Result {
		let ident = ComponentIdent::resolve(world, ident)?;
		config.assert_writable(&ident)?;
		Self::assert_not_source(world, entity, &ident)?;
		Self::entity_mut(world, entity)?.remove_by_id(ident.id);
		Ok(())
	}

	/// Spawn an entity carrying `components`.
	///
	/// # Errors
	/// Errors on the first component that fails to insert; the entity is
	/// despawned again rather than left half built.
	pub fn spawn(
		world: &mut World,
		components: Map,
		config: &ScriptConfig,
	) -> Result<Entity> {
		let entity = world.spawn_empty().id();
		for (ident, value) in components {
			if let Err(err) = Self::insert(world, entity, &ident, value, config)
			{
				world.entity_mut(entity).despawn();
				return Err(err);
			}
		}
		entity.xok()
	}

	/// Despawn `entity`.
	///
	/// # Errors
	/// Errors naming the entity when it is already gone.
	pub fn despawn(world: &mut World, entity: Entity) -> Result {
		Self::entity_mut(world, entity)?.despawn();
		Ok(())
	}

	/// The schema `ident` declares, having checked this config may write it.
	///
	/// The read half of a write: the short exclusive section an async operation
	/// runs before validating, so the validation itself happens with no world
	/// access held. [`None`] means nothing to check: a registered component,
	/// whose contract is its rust type, or a runtime one declared
	/// [`Any`](ValueSchema::Any).
	///
	/// # Errors
	/// Errors when the identifier is unknown or the config excludes it, which
	/// is why this runs before the value is looked at rather than after.
	pub fn declared_schema(
		world: &mut World,
		ident: &str,
		config: &ScriptConfig,
	) -> Result<Option<ValueSchema>> {
		let ident = ComponentIdent::resolve(world, ident)?;
		config.assert_writable(&ident)?;
		let Some(schema) = DynamicComponents::schema_of(world, ident.id) else {
			return None.xok();
		};
		if let ValueSchema::Any = schema {
			return None.xok();
		}
		let schema = schema.clone();
		// a `Reference` names a schema the registry holds, so it is resolved
		// here, where the world is available, rather than deferred to a
		// validation that would treat it as a wildcard.
		world
			.get_resource::<SchemaRegistry>()
			.map(|registry| registry.resolve(&schema))
			.unwrap_or(schema)
			.xmap(Some)
			.xok()
	}

	/// Check `value` against `schema`, coercing it where the schema says to.
	///
	/// Async because a schema is allowed to ask something beyond the world
	/// before it will accept a value ("is this transaction id valid" can mean
	/// "is there enough money in the account"), which is why the operation that
	/// calls this is async too.
	///
	/// # Errors
	/// Errors naming the component and every failing path, as one line, so the
	/// script catches a schema failure exactly the way it catches an config
	/// refusal.
	pub async fn validate(
		schema: &ValueSchema,
		ident: &str,
		value: &mut Value,
	) -> Result {
		let errors = schema.validate(value).await;
		if errors.is_empty() {
			return Ok(());
		}
		bevybail!(
			"`{ident}` does not accept this value: {}",
			errors
				.iter()
				.map(ToString::to_string)
				.collect::<Vec<_>>()
				.join("; ")
		)
	}

	/// The entity, as an error rather than a panic when the world despawned it
	/// between the script obtaining its id and asking for this write.
	/// Refuse a write to a script's source: the [`Value`] of an entity that
	/// is a script ([`RunScript`], or a typed one carrying its
	/// [`ScriptConfig`]) or lies under a [`RunScript`], so no script rewrites
	/// what runs next time, its own or another's.
	fn assert_not_source(
		world: &World,
		entity: Entity,
		ident: &ComponentIdent,
	) -> Result {
		if ident.type_id != Some(core::any::TypeId::of::<Value>()) {
			return Ok(());
		}
		let Ok(target) = world.get_entity(entity) else {
			return Ok(());
		};
		let is_source = target.contains::<ScriptConfig>()
			|| core::iter::successors(Some(entity), |entity| {
				world.get::<ChildOf>(*entity).map(ChildOf::parent)
			})
			.any(|entity| world.get::<RunScript>(entity).is_some());
		match is_source {
			true => bevybail!(
				"no script may write the `Value` of {entity}: it is a script's \
source, so writing it would rewrite what runs"
			),
			false => Ok(()),
		}
	}

	fn entity_mut<'w>(
		world: &'w mut World,
		entity: Entity,
	) -> Result<EntityWorldMut<'w>> {
		world.get_entity_mut(entity).map_err(|_| {
			bevyhow!("{entity} was despawned before the script's write landed")
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::scripting::dynamic::test_ext::*;
	use beet_core::prelude::*;

	/// One component, as the map a spawn takes.
	fn components(ident: &str, value: impl Into<Value>) -> Map {
		let mut components = Map::default();
		components.insert(ident, value);
		components
	}

	#[beet_core::test]
	fn inserts_a_registered_component() {
		let mut world = test_world();
		let entity = world.spawn_empty().id();
		WorldWrite::insert(
			&mut world,
			entity,
			"Name",
			Value::from("ada"),
			&ScriptConfig::default(),
		)
		.unwrap();
		world
			.entity(entity)
			.get::<Name>()
			.unwrap()
			.xpect_eq(Name::new("ada"));
	}

	#[beet_core::test]
	fn removes_a_component() {
		let mut world = test_world();
		let entity = world.spawn(Name::new("ada")).id();
		WorldWrite::remove(
			&mut world,
			entity,
			"Name",
			&ScriptConfig::default(),
		)
		.unwrap();
		world.entity(entity).contains::<Name>().xpect_false();
	}

	#[beet_core::test]
	fn spawns_with_components() {
		let mut world = test_world();
		let entity = WorldWrite::spawn(
			&mut world,
			components("Name", "ada"),
			&ScriptConfig::default(),
		)
		.unwrap();
		world
			.entity(entity)
			.get::<Name>()
			.unwrap()
			.xpect_eq(Name::new("ada"));
	}

	#[beet_core::test]
	fn despawns() {
		let mut world = test_world();
		let entity = world.spawn(Name::new("ada")).id();
		WorldWrite::despawn(&mut world, entity).unwrap();
		world.get_entity(entity).is_err().xpect_true();
	}

	/// A half-built spawn is despawned rather than left behind.
	#[beet_core::test]
	fn a_failed_spawn_leaves_nothing() {
		let mut world = test_world();
		WorldWrite::spawn(
			&mut world,
			components("Nonesuch", 1u64),
			&ScriptConfig::default(),
		)
		.unwrap_err();
		entity_count(&world).xpect_eq(0);
	}

	#[beet_core::test]
	fn a_write_outside_the_config_names_the_path() {
		let mut world = test_world();
		let entity = world.spawn_empty().id();
		WorldWrite::insert(
			&mut world,
			entity,
			"Name",
			Value::from("ada"),
			&ScriptConfig::new(["com.example.game#health"]),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("may not write `org.beet.vnd.bevyecs#name`");
	}

	/// A target the world despawned between the script taking its id and the
	/// write landing reports, rather than panicking under the default error
	/// handler.
	#[beet_core::test]
	fn a_despawned_target_reports() {
		let mut world = test_world();
		let entity = world.spawn(Name::new("ada")).id();
		world.entity_mut(entity).despawn();
		WorldWrite::insert(
			&mut world,
			entity,
			"Name",
			Value::from("bob"),
			&ScriptConfig::default(),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("was despawned");
	}

	/// A registered component has no declared schema: its rust type is its
	/// contract, checked by the reflect deserializer at the insert.
	#[beet_core::test]
	fn a_registered_component_declares_no_schema() {
		let mut world = test_world();
		WorldWrite::declared_schema(
			&mut world,
			"Name",
			&ScriptConfig::default(),
		)
		.unwrap()
		.is_none()
		.xpect_true();
	}

	/// The default is inert: an undeclared runtime component has nothing to
	/// check, so the write path skips validation entirely.
	#[beet_core::test]
	fn an_any_schema_is_nothing_to_check() {
		let mut world = test_world();
		DynamicComponents::register(
			&mut world,
			"com.example.game#loot",
			ValueSchema::Any,
		)
		.unwrap();
		WorldWrite::declared_schema(
			&mut world,
			"com.example.game#loot",
			&ScriptConfig::default(),
		)
		.unwrap()
		.is_none()
		.xpect_true();
	}

	#[beet_core::test]
	async fn a_rejected_value_names_the_component() {
		WorldWrite::validate(
			&ValueSchema::U64(default()),
			"com.example.game#health",
			&mut Value::from("not a number"),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("`com.example.game#health` does not accept this value");
	}

	/// Insert a runtime component through the bridge and read it back, the round
	/// trip every script value takes.
	fn round_trip(value: Value) -> Value {
		let mut world = test_world();
		DynamicComponents::register(
			&mut world,
			"com.example.game#loot",
			ValueSchema::Any,
		)
		.unwrap();
		let entity = world.spawn_empty().id();
		WorldWrite::insert(
			&mut world,
			entity,
			"com.example.game#loot",
			value,
			&ScriptConfig::default(),
		)
		.unwrap();
		WorldRead::get(
			&mut world,
			entity,
			"com.example.game#loot",
			&ScriptConfig::default(),
		)
		.unwrap()
		.unwrap()
	}

	/// A runtime component holds anything a document field can, not just a
	/// number: the heap-allocating cases are the ones the layout's drop fn has
	/// to get right.
	#[beet_core::test]
	fn round_trips_a_string() {
		round_trip(Value::from("sword")).xpect_eq(Value::from("sword"));
	}

	#[beet_core::test]
	fn round_trips_a_list() {
		round_trip(value!(["sword", "shield"]))
			.xpect_eq(value!(["sword", "shield"]));
	}

	#[beet_core::test]
	fn round_trips_a_map() {
		round_trip(value!({ "sword": 2u64 }))
			.xpect_eq(value!({ "sword": 2u64 }));
	}

	/// The wire is [`Value`], so bytes reach a component's storage as bytes
	/// rather than as the number list JSON would have made of them.
	#[beet_core::test]
	fn round_trips_bytes() {
		round_trip(Value::Bytes(vec![1, 2, 3]))
			.xpect_eq(Value::Bytes(vec![1, 2, 3]));
	}

	/// A type-less component has nothing for the reflect clone handler to work
	/// from, so the descriptor carries its own: without it an entity clone would
	/// silently drop the runtime vocabulary.
	#[beet_core::test]
	fn cloning_an_entity_clones_the_value() {
		let mut world = test_world();
		DynamicComponents::register(
			&mut world,
			"com.example.game#loot",
			ValueSchema::Any,
		)
		.unwrap();
		let source = world.spawn_empty().id();
		WorldWrite::insert(
			&mut world,
			source,
			"com.example.game#loot",
			value!(["sword"]),
			&ScriptConfig::default(),
		)
		.unwrap();
		let target = world.entity_mut(source).clone_and_spawn();
		WorldRead::get(
			&mut world,
			target,
			"com.example.game#loot",
			&ScriptConfig::default(),
		)
		.unwrap()
		.unwrap()
		.xpect_eq(value!(["sword"]));
	}
}
