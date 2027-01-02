//! What a [`RecordParams`] does to the record on its entity: binds the record its
//! url selects and lays the url over it, see [`RecordParamsBinder`].
use super::inline_record::LayeredRecord;
use super::named_record::PackageCollections;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Lays a [`RecordParams`]'s url over the record on its entity as it lands,
/// once per build of the page, before its first
/// render.
///
/// - **Unselected**, an inline record, or a named one whose url selects
///   none, its `select` param absent or undeclared: the record is held on
///   its entity, never placed, its value the fields' defaults with the url
///   laid over them, reading and writing nothing stored. The id its author
///   wrote names only its collection.
/// - **Selected**, a named record the url's `select` param names: placed as
///   any named record, the url laid over what its owner's layer
///   holds as a row of the session nearest it, a [`Draft`]'s, else one of
///   its own, so its user sees the url's value and a draft's save
///   writes it into the record.
///
/// Its schema and base land as the [`RecordParamsBinding`], its base following
/// what the owner's layer holds as the record is read again, and a param that
/// does not read or a selection naming no record as the [`RecordParamsFault`],
/// the url kept as written.
pub(crate) struct RecordParamsBinder;

/// Marks a record its [`RecordParams`] bound, so it binds once per build, never
/// cloned, so a page cloned from its prefab binds its own.
#[derive(Debug, Default, Clone, Copy, Component)]
#[component(clone_behavior = Ignore)]
pub(crate) struct RecordParamsBound;

impl RecordParamsBinder {
	/// Observer: bind a `RecordParams` landing beside its record, once every
	/// component of its spawn has landed and its request is captured.
	pub(crate) fn record_params_inserted(
		ev: On<Insert<RecordParams>>,
		mut commands: Commands,
	) {
		let entity = ev.entity;
		commands.queue(move |world: &mut World| Self::bind(world, entity));
	}

	/// Observer: bind a record landing beside its `RecordParams`, ie an inline one
	/// a binding placed after the `RecordParams` landed.
	pub(crate) fn record_inserted(
		ev: On<Insert<Record>>,
		record_params_query: Query<
			(),
			(With<RecordParams>, Without<RecordParamsBound>),
		>,
		mut commands: Commands,
	) {
		let entity = ev.entity;
		if record_params_query.contains(entity) {
			commands.queue(move |world: &mut World| Self::bind(world, entity));
		}
	}

	/// Bind the record on `entity` to its [`RecordParams`], as it lands so the
	/// url is laid over it before the page's first render: the record its
	/// url selects, or none, held on its entity, every selected one beneath
	/// a session.
	fn bind(world: &mut World, entity: Entity) {
		let Ok(entity_ref) = world.get_entity(entity) else {
			return;
		};
		// a template's original is never shown, its clones are, and a
		// binding landed with its `RecordParams`, an open listed row's, is
		// its list's to keep
		if entity_ref.contains::<Held>()
			|| entity_ref.contains::<RecordParamsBound>()
			|| entity_ref.contains::<RecordParamsBinding>()
		{
			return;
		}
		let (Some(record_params), Some(record)) =
			(entity_ref.get::<RecordParams>(), entity_ref.get::<Record>())
		else {
			return;
		};
		let selection = record_params.selection();
		let collection = match &record.id {
			Some(RecordId::Named { collection, .. }) => {
				Some(collection.clone())
			}
			_ => None,
		};
		// only the url's own selection reads a stored record, never the id
		// its author wrote, so a link never lays over a recipient's record
		// unasked
		let selected = match (&collection, &selection) {
			(Some(collection), Ok(Some(key))) => {
				RecordId::named(collection.clone(), key.clone()).xsome()
			}
			_ => None,
		};
		let has_session = world
			.with_state::<NearestTablesQuery<SessionTableStore>, _>(
				|sessions| sessions.designated(entity).is_some(),
			);
		world.entity_mut(entity).insert(RecordParamsBound);
		if let Err(err) = &selection {
			let fault = RecordParamsFault::new(
				RecordParamsFaultKind::Malformed,
				err.to_string(),
			);
			Self::fault(world, entity, fault);
		}
		let mut entity_mut = world.entity_mut(entity);
		match selected {
			Some(id) => {
				// placed as any named record, its edits held in a session
				entity_mut
					.get_mut::<Record>()
					.unwrap()
					.bypass_change_detection()
					.id = Some(id);
				if !has_session {
					entity_mut.insert((
						TableStore::new(InMemoryTableStore::new()),
						SessionTableStore,
					));
				}
			}
			None => {
				// held on its entity, read and written nowhere
				entity_mut
					.get_mut::<Record>()
					.unwrap()
					.bypass_change_detection()
					.id = None;
				entity_mut.insert(Loading::Pending);
				Self::hold(world, entity, collection);
			}
		}
	}

	/// Lay the url over the defaults of the unselected record on `entity`:
	/// its collection's fields' where it names one, else its default's.
	fn hold(world: &mut World, entity: Entity, collection: Option<Nsid>) {
		let Ok(mut entity_mut) = world.get_entity_mut(entity) else {
			return;
		};
		match collection {
			None => {
				let default = match entity_mut.get::<RecordDefault>() {
					Some(default) => default.0.clone(),
					None => entity_mut
						.get::<Record>()
						.map(|record| record.value.clone())
						.unwrap_or_default(),
				};
				let schema = ValueSchema::shaped_by(&default);
				Self::lay(world, entity, schema, default.clone(), default);
			}
			Some(collection) => {
				entity_mut.run_async_local(
					async move |entity: AsyncEntity| -> Result {
						let laid = Self::hold_named(&entity, collection).await;
						// failed and reported, so nothing waits on it
						if laid.is_err() {
							Loading::clear(&entity).await?;
						}
						laid
					},
				);
			}
		}
	}

	/// Lay the url over the defaults of the unselected named record on
	/// `entity`, its `collection`'s fields'.
	async fn hold_named(entity: &AsyncEntity, collection: Nsid) -> Result {
		let id = RecordId::named(collection.clone(), Rkey::SELF);
		let mut resolved = PackageCollections::of(entity).await?;
		let schema = resolved.fields(entity, &id, &collection).await?;
		let defaults = schema.default_value();
		entity
			.with_world(move |world, entity| {
				Self::lay(world, entity, schema, defaults.clone(), defaults)
			})
			.await
	}

	/// Lay the url of the [`RecordParams`] on `entity` over `base`, the record
	/// held there of the `schema`, and bind them.
	fn lay(
		world: &mut World,
		entity: Entity,
		schema: ValueSchema,
		defaults: Value,
		base: Value,
	) {
		let value = Self::resolve_own(world, entity, &schema, base.clone());
		let Ok(mut entity_mut) = world.get_entity_mut(entity) else {
			return;
		};
		Loading::clear_on(&mut entity_mut);
		entity_mut.insert(RecordParamsBinding {
			schema,
			defaults,
			is_shareable: true,
			base,
			selected: None,
		});
		if let Some(mut record) = entity_mut.get_mut::<Record>() {
			record.value = value;
		}
	}

	/// [`resolve`](Self::resolve) by the [`RecordParams`] on `entity`, `base`
	/// itself where it has none.
	fn resolve_own(
		world: &mut World,
		entity: Entity,
		schema: &ValueSchema,
		base: Value,
	) -> Value {
		match world.get::<RecordParams>(entity).cloned() {
			Some(record_params) => {
				Self::resolve(world, entity, &record_params, schema, base)
			}
			None => base,
		}
	}

	/// The url of `record_params` laid over `base`, or `base` itself with
	/// `entity` marked, where a param does not read.
	pub(super) fn resolve(
		world: &mut World,
		entity: Entity,
		record_params: &RecordParams,
		schema: &ValueSchema,
		base: Value,
	) -> Value {
		let types = world.resource::<AppTypeRegistry>().clone();
		let types = types.read();
		let resolver = SchemaResolver::default().with_types(&types);
		match record_params.resolve(resolver, schema, base.clone()) {
			Ok(value) => value,
			Err(err) => {
				drop(types);
				let fault = RecordParamsFault::new(
					RecordParamsFaultKind::Malformed,
					err.to_string(),
				);
				Self::fault(world, entity, fault);
				base
			}
		}
	}

	/// Before the selected record `id` on `entity` is read: where the url is
	/// not yet laid over it, lay it as a row of its session over what its
	/// owner's layer holds, the record's fields `schema`, and in every read
	/// keep its base what that layer holds.
	pub(super) async fn seed(
		entity: &AsyncEntity,
		records: &Records,
		id: &RecordId,
		schema: &ValueSchema,
	) -> Result {
		let Some((record_params, bound)) = entity
			.with_world(|world, entity| {
				world.get::<RecordParams>(entity).cloned().map(
					|record_params| {
						(
							record_params,
							world
								.entity(entity)
								.contains::<RecordParamsBinding>(),
						)
					},
				)
			})
			.await?
		else {
			return OK;
		};
		if records.owner(id)? != Owner::User {
			// a url over a record the package keeps, not the user's, reads
			// nothing: a warning on the record, never a panic, since any url
			// that does not read is its page's problem and the server carries on
			let id = id.clone();
			entity
				.with_world(move |world, entity| {
					Self::fault(
						world,
						entity,
						RecordParamsFault::new(
							RecordParamsFaultKind::Package,
							format!(
								"a `RecordParams` lays its url over `{id}`, a record the package keeps, not the user's"
							),
						),
					);
				})
				.await?;
			return OK;
		}
		let below = records.clone().without_session();
		// a record that does not read is marked by the read that follows
		let Ok(stored) = below.stored(id).await else {
			return OK;
		};
		let defaults = schema.default_value();
		let base = match &stored {
			Some(_) => below
				.complete(id, defaults.clone(), stored.clone())
				.await
				.unwrap_or_else(|_| defaults.clone()),
			None => defaults.clone(),
		};
		let selected = record_params.selection().ok().flatten().is_some();
		let schema = schema.clone();
		let id = id.clone();
		let written = entity
			.with_world(move |world, entity| {
				if bound {
					if let Some(mut binding) =
						world.get_mut::<RecordParamsBinding>(entity)
					{
						binding.base = base;
					}
					return None;
				}
				if stored.is_none() && selected {
					Self::missing(world, entity, id.to_string());
				}
				let value =
					Self::resolve_own(world, entity, &schema, base.clone());
				world.entity_mut(entity).insert(RecordParamsBinding {
					schema,
					defaults,
					is_shareable: true,
					base: base.clone(),
					selected: None,
				});
				(value != base).then_some((id, value))
			})
			.await?;
		if let Some((id, value)) = written {
			records.put(&id, value).await?;
		}
		OK
	}

	/// Mark `entity` as bound to a url whose selection, `name`, names no
	/// record its user can read.
	pub(super) fn missing(
		world: &mut World,
		entity: Entity,
		name: impl core::fmt::Display,
	) {
		let fault = RecordParamsFault::new(
			RecordParamsFaultKind::Missing,
			format!("the selection names no record, `{name}`"),
		);
		Self::fault(world, entity, fault);
	}

	/// Mark the record on `entity` faulted, and each element it holds, and
	/// raise it once.
	pub(super) fn fault(
		world: &mut World,
		entity: Entity,
		fault: RecordParamsFault,
	) {
		for marked in LayeredRecord::marked(world, entity) {
			world.entity_mut(marked).insert(fault.clone());
		}
		// a warning: a url that does not read is its page's problem, never
		// the runtime's
		world.handle_command_error::<Self>(
			bevyhow!("{}", fault.message)
				.with_severity(bevy::ecs::error::Severity::Warning),
		);
	}
}

#[cfg(all(test, feature = "records"))]
mod test {
	use super::super::inline_record::test::Device;
	use super::super::inline_record::test::settle;
	use super::super::inline_record::test::unsettled_with;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// The logo collection, its designs keyed by tid, one selected by the
	/// url's `design` param.
	const LOGO: &str = "org.beet.beetmania.logo";

	/// A design every user can select.
	const SAVED: &str = "3lf2a7kq3xc2a";

	/// A logo design bound to the url, beside a draft when `drafted`.
	fn logo_entry(drafted: bool) -> String {
		let shown = r#"<p {Record{id:"org.beet.beetmania.logo"}} {RecordParams{select:"design"}}>{$record:hue}</p>"#;
		let shown = match drafted {
			true => format!(
				"<section {{Draft}}>{shown}<button>Save</button></section>"
			),
			false => shown.to_string(),
		};
		format!(
			r#"<main>
	<Collection name="org.beet.beetmania.logo" key="tid">
		<StringField name="hue" default="red"/>
		<I64Field name="size" default=3/>
	</Collection>
	{shown}
</main>"#
		)
	}

	/// `entry` booted on `device` for a request at `query`, as a router's
	/// page captures it.
	async fn boot_at(entry: &str, query: &str, device: &Device) -> World {
		let params = RequestParams::parse_query(query);
		let mut world = unsettled_with(
			&[("main.bsx", entry)],
			(UserTableStore, device.0.clone()),
			move |world| {
				world.add_observer(
					move |ev: On<Insert<RecordParams>>,
					      mut record_params_query: Query<&mut RecordParams>| {
						if let Ok(mut record_params) = record_params_query.get_mut(ev.entity)
						{
							record_params.set_request(Some(params.clone()));
						}
					},
				);
			},
		)
		.await
		.unwrap();
		settle(&mut world).await;
		world
	}

	/// The entity of the record a [`RecordParams`] binds.
	fn bound(world: &mut World) -> Entity {
		world.query_once::<(Entity, &RecordParams)>()[0].0
	}

	/// The value of the record a [`RecordParams`] binds.
	fn shown(world: &mut World) -> Value {
		let entity = bound(world);
		world.get::<Record>(entity).unwrap().value.clone()
	}

	/// The base the url of the record a [`RecordParams`] binds is laid over.
	fn base(world: &mut World) -> Value {
		let entity = bound(world);
		world
			.get::<RecordParamsBinding>(entity)
			.unwrap()
			.base
			.clone()
	}

	/// The fault the record a [`RecordParams`] binds is marked with, if any.
	fn fault(world: &mut World) -> Option<RecordParamsFaultKind> {
		let entity = bound(world);
		world
			.get::<RecordParamsFault>(entity)
			.map(|fault| fault.kind)
	}

	fn design(key: &str) -> RecordId {
		RecordId::named(Nsid::parse(LOGO).unwrap(), Rkey::parse(key).unwrap())
	}

	/// The user's records of `device`.
	fn user_records(device: &Device) -> Records {
		Records::user(TableStore::new(device.0.clone()))
			.with_collection(Nsid::parse(LOGO).unwrap(), Owner::User)
	}

	async fn plant(device: &Device, key: &str, value: Value) {
		user_records(device).put(&design(key), value).await.unwrap();
	}

	async fn stored(device: &Device, key: &str) -> Option<Value> {
		user_records(device).stored(&design(key)).await.unwrap()
	}

	/// An inline record's url is laid over its defaults, nothing stored.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn lays_the_url_over_an_inline_records_defaults() {
		let device = Device::default();
		let mut world = boot_at(
			"<p {Record{value:{count:0}}} {RecordParams}>{$record:count}</p>",
			"count=3",
			&device,
		)
		.await;
		shown(&mut world).xpect_eq(value!({ "count": 3 }));
		base(&mut world).xpect_eq(value!({ "count": 0 }));
		Records::user(TableStore::new(device.0.clone()))
			.list_inline()
			.await
			.unwrap()
			.xpect_empty();
	}

	/// A url selecting nothing lays over the fields' defaults alone, never
	/// reading the user's own designs nor writing any.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_unselected_record_reads_nothing_stored() {
		let device = Device::default();
		plant(&device, SAVED, value!({ "hue": "blue", "size": 5 })).await;
		let mut world = boot_at(&logo_entry(false), "hue=green", &device).await;
		shown(&mut world).xpect_eq(value!({ "hue": "green", "size": 3 }));
		base(&mut world).xpect_eq(value!({ "hue": "red", "size": 3 }));
		fault(&mut world).xpect_none();
		user_records(&device)
			.list(&Nsid::parse(LOGO).unwrap())
			.await
			.unwrap()
			.len()
			.xpect_eq(1);
	}

	/// A `RecordParams` declaring no selection never reads the record its author
	/// named, the user's own copy of it, only its collection's defaults.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_authored_id_selects_nothing() {
		let device = Device::default();
		plant(&device, "self", value!({ "hue": "blue", "size": 5 })).await;
		let entry = logo_entry(false)
			.replace(r#"{RecordParams{select:"design"}}"#, "{RecordParams}");
		let mut world = boot_at(&entry, "hue=green", &device).await;
		shown(&mut world).xpect_eq(value!({ "hue": "green", "size": 3 }));
		base(&mut world).xpect_eq(value!({ "hue": "red", "size": 3 }));
		stored(&device, "self")
			.await
			.xpect_eq(Some(value!({ "hue": "blue", "size": 5 })));
	}

	/// A selected design shows the url's changes over it, as a row of a
	/// session of its own: the user's space unwritten.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_selection_lays_over_the_selected_record_unwritten() {
		let device = Device::default();
		plant(&device, SAVED, value!({ "hue": "blue", "size": 5 })).await;
		let mut world = boot_at(
			&logo_entry(false),
			&format!("design={SAVED}&hue=green"),
			&device,
		)
		.await;
		shown(&mut world).xpect_eq(value!({ "hue": "green", "size": 5 }));
		base(&mut world).xpect_eq(value!({ "hue": "blue", "size": 5 }));
		stored(&device, SAVED)
			.await
			.xpect_eq(Some(value!({ "hue": "blue", "size": 5 })));
	}

	/// A draft's save writes the url's changes into the selected design.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_drafts_save_writes_the_urls_changes() {
		let device = Device::default();
		plant(&device, SAVED, value!({ "hue": "blue", "size": 5 })).await;
		let mut world = boot_at(
			&logo_entry(true),
			&format!("design={SAVED}&size=8"),
			&device,
		)
		.await;
		shown(&mut world).xpect_eq(value!({ "hue": "blue", "size": 8 }));
		stored(&device, SAVED)
			.await
			.xpect_eq(Some(value!({ "hue": "blue", "size": 5 })));

		let button = world
			.query_once::<(Entity, &Element)>()
			.into_iter()
			.find(|(_, element)| element.tag() == "button")
			.unwrap()
			.0;
		world
			.entity_mut(button)
			.trigger(|entity| SaveDraft { entity });
		settle(&mut world).await;
		stored(&device, SAVED)
			.await
			.xpect_eq(Some(value!({ "hue": "blue", "size": 8 })));
		// its base follows the save, so the url's changes from it are none
		base(&mut world).xpect_eq(value!({ "hue": "blue", "size": 8 }));
	}

	/// A selection naming no record is marked, the url laid over the
	/// defaults.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_selection_naming_no_record_is_marked() {
		let device = Device::default();
		let mut world = boot_at(
			&logo_entry(false),
			"design=3lf2a7kq3xc2b&hue=green",
			&device,
		)
		.await;
		fault(&mut world).xpect_eq(Some(RecordParamsFaultKind::Missing));
		shown(&mut world).xpect_eq(value!({ "hue": "green", "size": 3 }));
		RaisedErrors::take()
			.xfmt_debug()
			.xpect_contains("names no record");
	}

	/// The compile refuses a url laid over a record the package keeps, naming
	/// the element and the collection, so it never reaches a running page.
	///
	/// REGRESSION: it compiled without a word, then each such url raised a
	/// panicked task from the seed once for each request.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn the_compile_refuses_a_url_over_a_package_record() {
		let device = Device::default();
		let entry = logo_entry(false)
			.replace(r#"key="tid">"#, r#"key="tid" owner="package">"#);
		unsettled_with(
			&[("main.bsx", &entry)],
			(UserTableStore, device.0.clone()),
			|_| {},
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("org.beet.beetmania.logo")
		.xpect_contains("the package keeps");
	}

	/// A url over a record the package keeps that no compile checked, ie a
	/// `RecordParams` spawned into a running page rather than written in a
	/// document the compile refuses, is marked with a warning rather than
	/// panicking the task, the server carrying on.
	///
	/// REGRESSION: the seed raised this as a panicked task, once for each
	/// request, leaving the reader their page and the author a filling log.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_unchecked_url_over_a_package_record_is_marked_not_panicked() {
		let device = Device::default();
		// the package collection alone, no url over it, so the compile takes it
		let entry = r#"<main>
	<Collection name="org.beet.beetmania.logo" key="tid" owner="package">
		<StringField name="hue" default="red"/>
		<I64Field name="size" default=3/>
	</Collection>
</main>"#;
		let mut world =
			boot_at(entry, &format!("design={SAVED}&hue=green"), &device).await;
		// under the page, so it resolves the package's collection as the
		// compiled tree would, then a url no compile saw over a kept record
		let page = world
			.query_once::<(Entity, &Element)>()
			.into_iter()
			.find(|(_, element)| element.tag() == "main")
			.unwrap()
			.0;
		let mut record_params = RecordParams::default();
		record_params.select = Some("design".into());
		world.spawn((
			ChildOf(page),
			Record {
				id: Some(design(SAVED)),
				..default()
			},
			record_params,
		));
		settle(&mut world).await;
		fault(&mut world).xpect_eq(Some(RecordParamsFaultKind::Package));
		RaisedErrors::take()
			.xfmt_debug()
			.xpect_contains("a record the package keeps");
	}

	/// A param that does not read is marked, the record its base, the url
	/// kept as written.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_malformed_param_is_marked() {
		let device = Device::default();
		let mut world =
			boot_at(&logo_entry(false), "size=huge&hue=green", &device).await;
		fault(&mut world).xpect_eq(Some(RecordParamsFaultKind::Malformed));
		shown(&mut world).xpect_eq(value!({ "hue": "red", "size": 3 }));
		let entity = bound(&mut world);
		world
			.get::<Classes>(entity)
			.unwrap()
			.contains_name(&RecordParamsFault::FAILED)
			.xpect_true();
		RaisedErrors::take().xfmt_debug().xpect_contains("size");
	}

	/// An instance under a `RecordParams` binding its props to the record takes
	/// no `RequestProps`, the url read once, refused at compile.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn refuses_request_props_under_a_record_params() {
		let card = r#"<I64Field name="count"/><b>{$prop:count}</b>"#;
		let entry = r#"<main {Record{value: {count: 0}}} {RecordParams}><Instance document="./Card.bsx" props=$record {RequestProps}/></main>"#;
		unsettled_with(
			&[("main.bsx", entry), ("Card.bsx", card)],
			(),
			|world| {
				world
					.resource::<AppTypeRegistry>()
					.write()
					.register::<RequestProps>();
			},
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("takes no `RequestProps`");
	}
}
