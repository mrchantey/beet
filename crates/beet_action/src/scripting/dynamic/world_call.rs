//! The request/response wire a bridged script speaks, and the host-side
//! executor that answers it.
//!
//! One call in, one reply out, correlated by [`WorldCall::id`]: the script
//! awaits a promise, the host performs the operation against the live
//! [`World`], and the reply settles that promise. Every operation is served the
//! moment it is asked for, so a script reads its own writes.
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// One `world` call, as it left the sandbox.
///
/// ```json
/// { "id": 3, "op": "insert", "entity": "42v1", "component": "Name", "value": "ada" }
/// ```
///
/// Each argument is typed, an entity, a component, an NSID or a field path,
/// while a value is an arbitrary [`Value`]: which values a particular component
/// accepts is that component's business, not the wire's. A call whose
/// arguments do not parse still rejects its own promise, see
/// [`WorldCall::parse`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldCall {
	/// Correlates this call with its [`WorldReply`]. Assigned by the shim,
	/// monotonic within one evaluation.
	pub id: u64,
	/// What the script asked for.
	#[serde(flatten)]
	pub op: WorldOp,
}

/// The operations a script can ask of the world.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WorldOp {
	/// `await world.get(entity, component)`, replying with the component's
	/// [`Value`] form, or with no value when the entity does not carry it.
	Get {
		/// The entity, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
		/// The component, as the script named it.
		component: ReflectName,
	},
	/// `await world.entities(component)`, replying with the ids of every entity
	/// carrying it.
	Entities {
		/// The component, as the script named it.
		component: ReflectName,
	},
	/// `await world.schema(component)`, replying with a structural description.
	Schema {
		/// The component, as the script named it.
		component: ReflectName,
	},
	/// `await world.spawn(components)`, replying with the new entity's id.
	Spawn {
		/// The components to spawn it with, keyed by identifier.
		components: Map,
	},
	/// `await world.insert(entity, component, value)`, replying with no value.
	Insert {
		/// The entity, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
		/// The component, as the script named it.
		component: ReflectName,
		/// The component's value.
		value: Value,
	},
	/// `await world.remove(entity, component)`, replying with no value.
	Remove {
		/// The entity, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
		/// The component, as the script named it.
		component: ReflectName,
	},
	/// `await world.despawn(entity)`, replying with no value.
	Despawn {
		/// The entity, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
	},
	/// `await world.get_field(entity, path)`, replying with the document field's
	/// [`Value`], or with no value when the document or field is absent.
	///
	/// Given a `component`, as `world.user(entity, component).get_field(path)`
	/// gives it, the field is the user's own of the nearest one
	/// ([`EditUserField`]), no value where they set none.
	GetField {
		/// The entity the binding resolves from, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
		/// The field, dotted on the wire, eg `count` or `user.name`.
		#[serde(with = "dotted")]
		path: FieldPath,
		/// The component the user's own field is of, as the script named it,
		/// a record's where absent.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		component: Option<ReflectName>,
	},
	/// `await world.unset_field(entity, path)`, replying with no value: what
	/// the record's default holds is put back, and of a `component` nothing of
	/// the user's is left at the field, so what is beneath shows.
	UnsetField {
		/// The entity the binding resolves from, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
		/// The field, dotted on the wire, eg `count` or `user.name`.
		#[serde(with = "dotted")]
		path: FieldPath,
		/// As [`GetField`](Self::GetField)'s.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		component: Option<ReflectName>,
	},
	/// `await world.set_field(entity, path, value)`, replying with no value.
	SetField {
		/// The entity the binding resolves from, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
		/// The field, dotted on the wire, eg `count` or `user.name`.
		#[serde(with = "dotted")]
		path: FieldPath,
		/// The value to write.
		value: Value,
		/// As [`GetField`](Self::GetField)'s.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		component: Option<ReflectName>,
	},
	/// `await world.create_record(entity, collection, value, key)`, replying
	/// with no value: a record of `collection` created, under `key` where
	/// given, `entity` the subject asking, under the package declaring it.
	CreateRecord {
		/// The subject, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
		/// The collection, eg `org.beet.beetmania.todo`.
		collection: Nsid,
		/// What the record holds over its fields' defaults.
		value: Value,
		/// Its key, minted where absent.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		key: Option<Rkey>,
	},
	/// `await world.open_record(entity)`, replying with no value: the listed
	/// row `entity` is, or is in, opened in every editor bound to its list.
	OpenRecord {
		/// The row or an entity in it, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
	},
	/// `await world.rename_record(entity, key)`, replying with no value: the
	/// named record `entity` is bound to renamed `key`, else the name its
	/// list's name field holds.
	RenameRecord {
		/// The record's entity or one under it, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
		/// The record's new key, its list's name field's where omitted.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		key: Option<Rkey>,
	},
	/// `await world.save_record_as(entity, key)`, replying with no value:
	/// the listed record `entity` is bound to saved as a new record of its
	/// list's collection, under `key` where given.
	SaveRecordAs {
		/// The record's entity or one under it, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
		/// The new record's key, minted where absent.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		key: Option<Rkey>,
	},
	/// `await world.revert_record(entity)`, replying with no value: the
	/// user's patch over the listed file `entity` is bound to removed.
	RevertRecord {
		/// The record's entity or one under it, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
	},
	/// `await world.commit_record(entity, name)`, replying with no value:
	/// the listed file `entity` is bound to written as its author's, or the
	/// open value written as a new file `name` of the list's folder.
	CommitRecord {
		/// The record's entity or one under it, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
		/// The new file's name, where it writes one.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		name: Option<Rkey>,
	},
	/// `await world.delete_record(entity)`, replying with no value: the named
	/// record `entity` is bound to deleted.
	DeleteRecord {
		/// The record's entity or one under it, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
	},
	/// `await world.reset_record(entity)`, replying with no value: what is
	/// stored of the record `entity` is bound to removed, so it reads its
	/// default again.
	ResetRecord {
		/// The record's entity or one under it, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
	},
	/// `await world.save_draft(entity)`, replying with no value: the draft
	/// `entity` is beneath saved into its records' owners' layers.
	SaveDraft {
		/// The draft's entity or one beneath it, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
	},
	/// `await world.discard_draft(entity)`, replying with no value: the
	/// draft `entity` is beneath emptied with nothing written.
	DiscardDraft {
		/// The draft's entity or one beneath it, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
	},
	/// `await world.reset_space(entity)`, replying with no value: everything
	/// the user's space on this device holds for `entity`'s package discarded,
	/// a refusal rejecting the call.
	ResetSpace {
		/// Any entity under the package, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
	},
	/// `await world.sync_space(entity)`, replying with no value: the user's space on
	/// this device for `entity`'s package synced with the tables the package
	/// designates for it, a refusal rejecting the call.
	SyncSpace {
		/// Any entity under the package, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
	},
	/// `await world.sign_in(entity, account)`, replying with no value: the
	/// runtime's user signed in to their own account for `entity`'s package,
	/// the page left for their server, a refusal rejecting the call.
	SignIn {
		/// Any entity under the package, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
		/// The account's handle or did.
		account: SmolStr,
	},
	/// `await world.sign_out(entity)`, replying with no value: the runtime's
	/// user signed out of their account, a refusal rejecting the call.
	SignOut {
		/// Any entity of the page asking, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
	},
	/// `await world.export_record(entity)`, replying with
	/// `{ row, failure }`: the record `entity` is bound to as its layer
	/// stores it, and why it failed, each `null` where there is none.
	ExportRecord {
		/// The record's entity or one under it, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
	},
	/// `await world.share_url(entity)`, replying with the share link of the
	/// record `entity` is bound to under a `RecordParams`, its changes from the
	/// defaults, rejected while too long to share.
	ShareUrl {
		/// The record's entity or one under it, in [`entity_id`] form.
		#[serde(with = "entity_id")]
		entity: Entity,
	},
}

/// The host's answer to one [`WorldCall`].
///
/// ```json
/// { "status": "ok", "id": 3 }
/// { "status": "err", "id": 3, "message": "script may not write `Name`" }
/// ```
///
/// An [`Ok`](Self::Ok) with no value settles the promise with `undefined`,
/// which is how a void operation and an absent component both read in the
/// script. An [`Err`](Self::Err) *rejects* the promise, so a refused write is an
/// error the script can catch at the call site rather than a silent no-op.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum WorldReply {
	/// The operation succeeded.
	Ok {
		/// The call this answers.
		id: u64,
		/// What it produced, absent for a void operation.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		value: Option<Value>,
	},
	/// The operation failed, with the host's flattened message.
	Err {
		/// The call this answers.
		id: u64,
		/// Why it failed, as the script's `Error` message.
		message: String,
	},
}

impl WorldReply {
	/// The reply for a call that produced `value`, or failed.
	fn new(id: u64, result: Result<Option<Value>>) -> Self {
		match result {
			Ok(value) => Self::Ok { id, value },
			Err(err) => Self::err(id, err),
		}
	}

	/// The reply rejecting call `id` with `err`.
	///
	/// Carries the error's first line only. A [`BevyError`] renders its
	/// host-side location and backtrace after the message, and none of that
	/// means anything inside the sandbox: the script is about to see this as an
	/// `Error` it may print or answer with. Every message the bridge raises is
	/// one line by construction.
	pub fn err(id: u64, err: impl core::fmt::Display) -> Self {
		Self::Err {
			id,
			message: err
				.to_string()
				.lines()
				.next()
				.unwrap_or_default()
				.to_string(),
		}
	}
}

impl WorldCall {
	/// Read a call as the shim sent it, or the reply refusing it.
	///
	/// The shim sends whatever the script passed, so a call whose `id` reads
	/// but whose arguments do not, an entity that is no entity id or a
	/// collection that is no NSID, is the script's mistake: it is answered with
	/// the [`WorldReply::Err`] rejecting its own promise, catchable where it
	/// was made, never a failure of the run.
	///
	/// # Errors
	/// Errors when the call carries no `id`, which only a broken shim sends,
	/// since there is no promise to reject.
	pub fn parse(call: Value) -> Result<Result<Self, WorldReply>> {
		let id = call
			.get("id")
			.ok_or_else(|| bevyhow!("world call carries no `id`: {call}"))?
			.as_u64()?;
		Self::deserialize(ValueDeserializer::new(call))
			.map_err(|err| WorldReply::err(id, err))
			.xok()
	}

	/// Perform this call through `bridge`.
	///
	/// Infallible by construction: a failure is a [`WorldReply::Err`] the script
	/// can catch, never a failure of the run. A script asking for something it
	/// may not have is the sandbox working, not the host breaking.
	pub async fn execute(self, bridge: &WorldBridge) -> WorldReply {
		WorldReply::new(self.id, self.op.execute(bridge).await)
	}
}

impl WorldOp {
	/// Perform this operation, producing its reply value.
	///
	/// Async because an operation is not one indivisible step: it takes
	/// exclusive world access for as long as it needs and gives it back, so
	/// work that is legitimately asynchronous (a schema asking something beyond
	/// the world before it will accept a value) runs with nothing held. Each
	/// exclusive section is a [`WorldRead`] or [`WorldWrite`] call, which stay
	/// synchronous `&mut World` operations.
	async fn execute(self, bridge: &WorldBridge) -> Result<Option<Value>> {
		let world = bridge.world().clone();
		let config = bridge.config().clone();
		match self {
			Self::Get { entity, component } => {
				world
					.with(move |world| {
						WorldRead::get(world, entity, &component, &config)
					})
					.await
			}
			Self::Entities { component } => world
				.with(move |world| {
					WorldRead::entities(world, &component, &config)
				})
				.await
				.map(Some),
			Self::Schema { component } => world
				.with(move |world| {
					WorldRead::schema(world, &component, &config)
				})
				.await
				.map(Some),
			Self::Spawn { components } => {
				// every component is checked before any of them is spawned, so a
				// rejected value never leaves a half-built entity behind
				let mut validated = Map::default();
				for (ident, mut value) in components {
					Self::check(&world, &config, &ident, &mut value).await?;
					validated.insert(ident, value);
				}
				world
					.with(move |world| {
						WorldWrite::spawn(world, validated, &config)
					})
					.await?
					.xmap(entity_id::encode)
					.xmap(Value::str)
					.xmap(Some)
					.xok()
			}
			Self::Insert {
				entity,
				component,
				mut value,
			} => {
				Self::check(&world, &config, &component, &mut value).await?;
				world
					.with(move |world| {
						WorldWrite::insert(
							world, entity, &component, value, &config,
						)
					})
					.await
					.map(|_| None)
			}
			Self::Remove { entity, component } => world
				.with(move |world| {
					WorldWrite::remove(world, entity, &component, &config)
				})
				.await
				.map(|_| None),
			Self::Despawn { entity } => world
				.with(move |world| WorldWrite::despawn(world, entity))
				.await
				.map(|_| None),
			Self::GetField {
				entity,
				path,
				component: Some(component),
			} => {
				Self::user_field(
					&world,
					config,
					entity,
					component,
					path,
					UserFieldOp::Get,
				)
				.await
			}
			Self::SetField {
				entity,
				path,
				value,
				component: Some(component),
			} => {
				Self::user_field(
					&world,
					config,
					entity,
					component,
					path,
					UserFieldOp::Set(value),
				)
				.await
			}
			Self::UnsetField {
				entity,
				path,
				component: Some(component),
			} => {
				Self::user_field(
					&world,
					config,
					entity,
					component,
					path,
					UserFieldOp::Unset,
				)
				.await
			}
			Self::GetField {
				entity,
				path,
				component: None,
			} => {
				world
					.with(move |world| {
						WorldRead::get_field(world, entity, path, &config)
					})
					.await
			}
			Self::SetField {
				entity,
				path,
				value,
				component: None,
			} => world
				.with(move |world| {
					WorldWrite::set_field(world, entity, path, value, &config)
				})
				.await
				.map(|_| None),
			Self::UnsetField {
				entity,
				path,
				component: None,
			} => world
				.with(move |world| {
					WorldWrite::unset_field(world, entity, path, &config)
				})
				.await
				.map(|_| None),
			Self::CreateRecord {
				entity,
				collection,
				value,
				key,
			} => world
				.with(move |world| {
					WorldWrite::create_record(
						world, entity, collection, value, key, &config,
					)
				})
				.await
				.map(|_| None),
			Self::OpenRecord { entity } => world
				.with(move |world| {
					WorldWrite::open_record(world, entity, &config)
				})
				.await
				.map(|_| None),
			Self::RenameRecord { entity, key } => world
				.with(move |world| {
					WorldWrite::rename_record(world, entity, key, &config)
				})
				.await
				.map(|_| None),
			Self::SaveRecordAs { entity, key } => world
				.with(move |world| {
					WorldWrite::save_record_as(world, entity, key, &config)
				})
				.await
				.map(|_| None),
			Self::RevertRecord { entity } => world
				.with(move |world| {
					WorldWrite::revert_record(world, entity, &config)
				})
				.await
				.map(|_| None),
			Self::CommitRecord { entity, name } => world
				.with(move |world| {
					WorldWrite::commit_record(world, entity, name, &config)
				})
				.await
				.map(|_| None),
			Self::DeleteRecord { entity } => world
				.with(move |world| {
					WorldWrite::delete_record(world, entity, &config)
				})
				.await
				.map(|_| None),
			Self::ResetRecord { entity } => world
				.with(move |world| {
					WorldWrite::reset_record(world, entity, &config)
				})
				.await
				.map(|_| None),
			Self::SaveDraft { entity } => world
				.with(move |world| {
					WorldWrite::save_draft(world, entity, &config)
				})
				.await
				.map(|_| None),
			Self::DiscardDraft { entity } => world
				.with(move |world| {
					WorldWrite::discard_draft(world, entity, &config)
				})
				.await
				.map(|_| None),
			Self::ResetSpace { entity } => world
				.with(move |world| {
					WorldWrite::reset_space(world, entity, &config)
				})
				.await?
				.wait()
				.await
				.map(|_| None),
			Self::SyncSpace { entity } => world
				.with(move |world| {
					WorldWrite::sync_space(world, entity, &config)
				})
				.await?
				.wait()
				.await
				.map(|_| None),
			Self::SignIn { entity, account } => world
				.with(move |world| {
					WorldWrite::sign_in(world, entity, account, &config)
				})
				.await?
				.wait()
				.await
				.map(|_| None),
			Self::SignOut { entity } => world
				.with(move |world| WorldWrite::sign_out(world, entity, &config))
				.await?
				.wait()
				.await
				.map(|_| None),
			Self::ExportRecord { entity } => world
				.with(move |world| {
					WorldWrite::export_record(world, entity, &config)
				})
				.await?
				.wait()
				.await
				.map(Some),
			Self::ShareUrl { entity } => world
				.with(move |world| {
					WorldWrite::share_url(world, entity, &config)
				})
				.await?
				.wait()
				.await
				.map(Some),
		}
	}

	/// Do `op` to the user's own `path` of the nearest `component` above
	/// `entity`, waiting with no world access held.
	async fn user_field(
		world: &AsyncWorld,
		config: ScriptConfig,
		entity: Entity,
		component: ReflectName,
		path: FieldPath,
		op: UserFieldOp,
	) -> Result<Option<Value>> {
		world
			.with(move |world| {
				WorldWrite::edit_user_field(
					world, entity, &component, path, op, &config,
				)
			})
			.await?
			.wait()
			.await
	}

	/// Check `value` against whatever `ident` declared, coercing it where the
	/// schema says to.
	///
	/// Two short exclusive sections with the validation between them, which is
	/// the shape every mutation takes: read what the world says this component
	/// accepts, let go, decide, and only then apply. The world may change in
	/// that window, and a value validated against a schema that has since been
	/// redeclared would land under the new one. That is not a regression, since
	/// a script's own calls stay ordered (it awaits each one before making the
	/// next), but it is the widest window the bridge has, and it is here rather
	/// than anywhere else.
	async fn check(
		world: &AsyncWorld,
		config: &ScriptConfig,
		ident: &str,
		value: &mut Value,
	) -> Result {
		let Some(schema) = world
			.with({
				let (ident, config) = (ident.to_string(), config.clone());
				move |world| WorldWrite::declared_schema(world, &ident, &config)
			})
			.await?
		else {
			return Ok(());
		};
		WorldWrite::validate(&schema, ident, value).await
	}
}

/// A [`FieldPath`] in the dotted form a script writes, `user.name`.
mod dotted {
	use beet_core::prelude::*;
	use serde::Deserialize;

	pub fn serialize<S: serde::Serializer>(
		path: &FieldPath,
		serializer: S,
	) -> core::result::Result<S::Ok, S::Error> {
		serializer.collect_str(path)
	}

	pub fn deserialize<'de, D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> core::result::Result<FieldPath, D::Error> {
		SmolStr::deserialize(deserializer).map(|path| FieldPath::parse(&path))
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::scripting::dynamic::test_ext::*;
	use beet_core::prelude::*;

	/// The headline capability: a write lands before the read that follows it,
	/// because both are served against the same live world.
	#[beet_core::test]
	async fn a_read_sees_the_write_before_it() {
		let mut world = test_world();
		let entity = world.spawn_empty().id();
		serve(
			&mut world,
			&format!(
				r#"{{"id":0,"op":"insert","entity":"{entity}","component":"Name","value":"ada"}}"#
			),
		)
		.await;
		serve(
			&mut world,
			&format!(
				r#"{{"id":1,"op":"get","entity":"{entity}","component":"Name"}}"#
			),
		)
		.await
		.xpect_eq(WorldReply::Ok {
			id: 1,
			value: Some(Value::from("ada")),
		});
	}

	#[beet_core::test]
	async fn a_spawn_replies_with_a_usable_id() {
		let mut world = test_world();
		let WorldReply::Ok {
			value: Some(Value::Str(id)),
			..
		} = serve(
			&mut world,
			r#"{"id":0,"op":"spawn","components":{"Name":"ada"}}"#,
		)
		.await
		else {
			panic!("spawn did not reply with an id");
		};
		only_name(&mut world).xpect_eq(Name::new("ada"));
		serve(
			&mut world,
			&format!(
				r#"{{"id":1,"op":"get","entity":"{id}","component":"Name"}}"#
			),
		)
		.await
		.xpect_eq(WorldReply::Ok {
			id: 1,
			value: Some(Value::from("ada")),
		});
	}

	/// A component the entity does not carry replies with no value, which the
	/// shim settles as `undefined`.
	#[beet_core::test]
	async fn an_absent_component_replies_with_no_value() {
		let mut world = test_world();
		let entity = world.spawn_empty().id();
		serve(
			&mut world,
			&format!(
				r#"{{"id":0,"op":"get","entity":"{entity}","component":"Name"}}"#
			),
		)
		.await
		.xpect_eq(WorldReply::Ok { id: 0, value: None });
	}

	#[beet_core::test]
	async fn a_void_operation_replies_with_no_value() {
		let mut world = test_world();
		let entity = world.spawn(Name::new("ada")).id();
		serve(
			&mut world,
			&format!(r#"{{"id":4,"op":"despawn","entity":"{entity}"}}"#),
		)
		.await
		.xpect_eq(WorldReply::Ok { id: 4, value: None });
		entity_count(&world).xpect_eq(0);
	}

	/// A refusal is an error reply carrying the call's id, so the shim rejects
	/// exactly the promise that asked.
	#[beet_core::test]
	async fn a_failure_replies_with_the_calls_id() {
		let mut world = test_world();
		let WorldReply::Err { id, message } = serve(
			&mut world,
			r#"{"id":9,"op":"get","entity":"nope","component":"Name"}"#,
		)
		.await
		else {
			panic!("a malformed entity should not have succeeded");
		};
		id.xpect_eq(9);
		message.xpect_contains("is not an entity id");
	}

	/// An argument that does not parse is the script's mistake, refused under
	/// the call's id like any other failure rather than failing the run.
	#[beet_core::test]
	async fn a_malformed_argument_replies_with_the_calls_id() {
		let mut world = test_world();
		let entity = world.spawn_empty().id();
		let WorldReply::Err { id, message } = serve(
			&mut world,
			&format!(
				r#"{{"id":5,"op":"create_record","entity":"{entity}","collection":"todo","value":{{}}}}"#
			),
		)
		.await
		else {
			panic!("a collection that is no NSID should not have succeeded");
		};
		id.xpect_eq(5);
		message.xpect_contains("todo");
	}

	/// The field helpers resolve as a widget's binding does: the write walks up
	/// to the nearest record, prefixed by the scope between them, and
	/// the read that follows sees it.
	#[beet_core::test]
	async fn a_field_write_walks_to_the_ancestor_document() {
		let mut world = test_world();
		let doc = world.spawn(Record::inline(value!({ "counter": {} }))).id();
		let scope = world
			.spawn((ChildOf(doc), FieldScope::new(FieldPath::new(["counter"]))))
			.id();
		let button = world.spawn(ChildOf(scope)).id();
		serve(
			&mut world,
			&format!(
				r#"{{"id":0,"op":"set_field","entity":"{button}","path":"count","value":7}}"#
			),
		)
		.await
		.xpect_eq(WorldReply::Ok { id: 0, value: None });
		// the scope prefix landed it under `counter`, never on the button
		world
			.entity(doc)
			.get::<Record>()
			.unwrap()
			.read_field::<i64>(&[
				FieldSegment::key("counter"),
				FieldSegment::key("count"),
			])
			.unwrap()
			.xpect_eq(7);
		serve(
			&mut world,
			&format!(
				r#"{{"id":1,"op":"get_field","entity":"{button}","path":"count"}}"#
			),
		)
		.await
		// the wire carried an unsigned literal, and the field kept it verbatim
		.xpect_eq(WorldReply::Ok {
			id: 1,
			value: Some(Value::Uint(7)),
		});
	}

	/// A field that is not there reads as no value, the same `undefined` an
	/// absent component answers with.
	#[beet_core::test]
	async fn an_absent_field_replies_with_no_value() {
		let mut world = test_world();
		let doc = world.spawn(Record::default()).id();
		serve(
			&mut world,
			&format!(
				r#"{{"id":0,"op":"get_field","entity":"{doc}","path":"nope"}}"#
			),
		)
		.await
		.xpect_eq(WorldReply::Ok { id: 0, value: None });
	}

	/// The helpers are checked against the [`Record`] component, so a config
	/// that does not name it refuses them.
	#[beet_core::test]
	async fn a_narrow_config_refuses_a_field_write() {
		let mut world = test_world();
		let doc = world.spawn(Record::default()).id();
		let WorldReply::Err { message, .. } = serve_with(
			&mut world,
			&format!(
				r#"{{"id":0,"op":"set_field","entity":"{doc}","path":"count","value":1}}"#
			),
			ScriptConfig::new(["Name"]),
		)
		.await
		else {
			panic!(
				"a config naming only `Name` should not permit a field write"
			);
		};
		message.xpect_contains("may not write");
	}

	/// The wire tags are written by hand in the shared JS shim, so they are
	/// pinned here the way `ScriptEvent`'s are.
	#[beet_core::test]
	fn wire_tags_are_stable() {
		json_ext::to_string(&WorldCall {
			id: 1,
			op: WorldOp::Remove {
				entity: entity_id::decode("42v1").unwrap(),
				component: ReflectName::new("Name"),
			},
		})
		.unwrap()
		.xpect_eq(
			r#"{"id":1,"op":"remove","entity":"42v1","component":"Name"}"#,
		);
		json_ext::to_string(&WorldReply::Ok { id: 1, value: None })
			.unwrap()
			.xpect_eq(r#"{"status":"ok","id":1}"#);
		json_ext::to_string(&WorldReply::Err {
			id: 1,
			message: "boom".to_string(),
		})
		.unwrap()
		.xpect_eq(r#"{"status":"err","id":1,"message":"boom"}"#);
	}

	/// The wire is [`Value`], not JSON, so the encodings a script writes must
	/// still decode into the variants the world expects.
	#[beet_core::test]
	fn a_value_wire_decodes_a_json_line() {
		let WorldOp::Insert { value, .. } = json_ext::from_str::<WorldCall>(
			r#"{"id":0,"op":"insert","entity":"0v1","component":"a.B","value":{"n":-1,"list":[1,2]}}"#,
		)
		.unwrap()
		.op
		else {
			panic!("not an insert");
		};
		let mut expected = Map::default();
		expected.insert("n", Value::Int(-1));
		expected
			.insert("list", Value::List(vec![Value::Uint(1), Value::Uint(2)]));
		value.xpect_eq(Value::Map(expected));
	}
}
