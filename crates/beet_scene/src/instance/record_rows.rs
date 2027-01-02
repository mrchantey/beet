//! [`RecordRows`]: a list of records, one row each, a collection's records
//! beside a folder's files read as values, every row marked where it lives,
//! and the verbs a listed row answers.
use super::inline_record::LayeredRecord;
use super::named_record::NamedRecords;
use super::named_record::PackageCollections;
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::change_detection::Tick;
use bevy::ecs::query::Allow;

/// A list of records, one row per record, each row a clone of its
/// `<template>` holding its own [`Record`], so a binding in the row reads
/// and writes that record: under one path, the files of the package's
/// `folder` (each by its stem) beside the records of one `collection` (each
/// by its key), generic over any folder and collection.
///
/// ```html
/// <ul bx:for="$collection:org.beet.beetmania.todo">
/// 	<li>
/// 		{$record:title}
/// 		<button bx:event:click="target.delete_record()">Remove</button>
/// 	</li>
/// </ul>
/// <button bx:event:click="target.create_record('org.beet.beetmania.todo', {title: 'water'})">Add</button>
/// ```
///
/// - **A file** of the folder is a document of the package, listed from the
///   package record's index of its documents, the list the scene editor's
///   [`DocumentPicker`](https://docs.rs/beet_ui) reads. Where the list
///   names `fields`, each file is read as a value of that document's fields
///   ([`SeedFile`]), a file declaring other fields left out, and a user's
///   edit of it is a patch over the file in their layer, never a write to
///   it. Without `fields` a file row holds no value, only its path.
/// - **A record** of the collection is one its seed gives or one the user
///   created.
/// - **Each row is marked** ([`RowMark`]) where it lives: `upstream`, a file
///   or a seeded record the user has changed nothing of; `changed`, one they
///   have; `created`, a record they created. What a row offers follows from
///   it. Beside it a row the draft holds an edit of is marked unsaved
///   ([`UnsavedRecord`]).
/// - **Open** ([`OpenRecord`]) binds a row's record into every editor bound
///   to the list (`{RecordRef($entity:list)}`), retargeting each to the row,
///   so the editor edits the row's own record and the row shows each edit.
///   Under a [`Draft`] switching rows keeps each row's edit until it is
///   saved or discarded, and `select` carries the open row and its edit in
///   the page's url, so they survive a reload.
/// - **The verbs** a row answers each write the record's layer beneath any
///   draft, never over a record held: [`CreateRecord`], [`SaveRecordAs`],
///   [`RenameRecord`] (one apply), [`DeleteRecord`] (announced as
///   [`RecordDeleted`] for its undo), [`RevertRecord`] (a file or
///   a seeded record as upstream holds it) and [`CommitRecord`] (a file written as its author's, here or
///   through the source launch serving the page). A verb naming no key
///   takes the text of the list's [`RecordNameField`] where it holds one.
///
/// Rows are [`Derived`], listed again as the element is built, after a write
/// of a verb reaching it and as the layers are read again for another
/// runtime's write, in order, files then records by key, so a collection
/// keyed by TID lists oldest first, or newest first where it is `reversed`,
/// and a row new to a list joins it in its place.
/// A source that fails to list (the collection's layer refused or
/// unreachable) marks the list with its [`RecordFailure`] and leaves its rows
/// as last listed, until a listing succeeds again.
///
/// A list is [`Loading`] until a listing first lays its rows, so a surface
/// paints it listed, never empty then filled.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, NeedsRuntime, SceneMeta)]
#[require(Loading)]
pub struct RecordRows {
	/// The collection whose records are listed, which the entry declares.
	#[reflect(default)]
	pub collection: Option<Nsid>,
	/// The folder of the package whose documents are listed, the root for
	/// an empty path.
	#[reflect(default)]
	pub folder: Option<FwdPath>,
	/// Every document beneath `folder` listed, each by its path within it,
	/// not only its own.
	#[reflect(default)]
	pub deep: bool,
	/// List the last first, ie the newest record of a collection keyed by TID.
	#[reflect(default)]
	pub reversed: bool,
	/// The document whose fields each file's value is, read as a value of
	/// them, a file declaring other fields left out.
	#[reflect(default)]
	pub fields: Option<DocPath>,
	/// The url param naming the open row, so the row and its unsaved edit
	/// survive a reload: opening a row writes its name there, and its edit
	/// rides in the url's other params as a selected [`RecordParams`]'s does,
	/// the changes from its saved value, laid into the draft again as the
	/// page is built for that url. A route showing the list declares each,
	/// where `fields` or `collection` says what a row's are.
	#[reflect(default)]
	pub select: Option<SmolStr>,
	/// The row the list opens where the url names none, ie the design a
	/// plain url shows and a share link is laid over. A list opening none
	/// has no share link.
	#[reflect(default)]
	pub open: Option<SmolStr>,
	/// The params of the request the list is built for, captured as it is
	/// built, read once by the first listing to reach its files.
	#[reflect(ignore)]
	request: Option<RequestParams>,
}

/// One row of a [`RecordRows`]: its name and what it lists.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
pub struct RecordRow {
	/// What the row is called: a file's stem, or its path within the folder
	/// in a deep list, a record's key.
	pub name: SmolStr,
	/// The file or record listed.
	pub entry: RowEntry,
}

/// What a [`RecordRow`] lists.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RowEntry {
	/// A document of the package, by its path.
	File(FwdPath),
	/// A record of the list's collection, by its key.
	Record(Rkey),
}

impl RowEntry {
	/// The record this entry is, a file's its patch's ([`SeedFile::record_id`]).
	pub fn record_id(&self, collection: Option<&Nsid>) -> Option<RecordId> {
		match self {
			Self::File(path) => SeedFile::record_id(path).xsome(),
			Self::Record(key) => collection.map(|collection| {
				RecordId::named(collection.clone(), key.clone())
			}),
		}
	}
}

/// The row a [`RecordRows`] has open, kept by what it lists so it opens again
/// as the list is listed again, ie once a renamed or created record's row is
/// cloned.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
pub struct OpenEntry(pub RowEntry);

/// On a [`RecordRows`] whose open record is being renamed, until its rename
/// is answered: a listing that reads the rename first follows it to its new
/// key ([`RecordRows::bind_open`]).
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[component(clone_behavior = Ignore)]
struct RenamingEntry {
	from: RowEntry,
	to: RowEntry,
}

/// How many times a [`RecordRows`] was listed, so only its latest listing
/// reconciles its rows, never one a later write overtook, and never cloned,
/// so a list cloned from a prefab lists its own.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
#[component(clone_behavior = Ignore)]
pub(crate) struct RowsListed(u64);

/// Marks a [`RecordRows`] whose rows were listed for whoever its page was for
/// before ([`PageCaller`]), until it is listed again: a listing that fails
/// meanwhile keeps none of them.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
#[component(clone_behavior = Ignore)]
pub(crate) struct RowsOfAnother;

/// Marks a [`RecordRows`] whose listing has read the row its url opens, so no
/// later one opens it again, and never cloned, so a list cloned from a
/// prefab reads its own.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
#[component(clone_behavior = Ignore)]
pub(crate) struct RowsOpened;

/// A file of a [`RecordRows`]'s folder as listed.
struct ListedFile {
	path: FwdPath,
	name: SmolStr,
	mark: ListedMark,
}

/// A record of a [`RecordRows`]'s collection as listed.
struct ListedRecord {
	key: Rkey,
	value: Result<Value, RecordFailure>,
	mark: ListedMark,
}

/// Where a listed row's record lives, or why its layer would not say.
type ListedMark = Result<RowMark, RecordFailure>;

/// A collection's records as listed, the fields' default beside them, or why
/// the layer would not list them.
type ListedRecords = Result<(Value, Vec<ListedRecord>), RecordFailure>;

/// A page holding one boots its runtime at once, which lists the records.
impl NeedsRuntime for RecordRows {}

/// Records the open row among its document's [`RecordParamsSites`], as a
/// [`RecordParams`] records its record.
impl SceneMeta for RecordRows {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		let rows = cx.get::<Self>()?.clone();
		let Some(adapter) = rows.row_params().filter(|_| !cx.is_held()) else {
			return Ok(());
		};
		let shape = match (rows.fields, rows.collection) {
			(Some(fields), _) => {
				RecordParamsShape::Document(fields.resolve(cx.document)?)
			}
			(None, Some(collection)) => {
				RecordParamsShape::Collection(collection)
			}
			// each file declares its own, known once one is open
			(None, None) => return Ok(()),
		};
		let key = cx.key.clone();
		cx.meta_mut::<RecordParamsSites>().0.push(RecordParamsSite {
			key,
			shape,
			adapter,
		});
		Ok(())
	}
}

impl RecordRows {
	/// A list of the package's documents beneath `folder`, each its own row.
	pub fn folder(folder: impl Into<FwdPath>) -> Self {
		Self {
			folder: Some(folder.into()),
			..default()
		}
	}

	/// A list of the records of `collection`, each its own row.
	pub fn collection(collection: Nsid) -> Self {
		Self {
			collection: Some(collection),
			..default()
		}
	}

	/// This list naming every document beneath its folder, not only its
	/// own, each by its path within it.
	pub fn deep(mut self) -> Self {
		self.deep = true;
		self
	}

	/// This list also listing the documents beneath `folder`.
	pub fn with_folder(mut self, folder: impl Into<FwdPath>) -> Self {
		self.folder = Some(folder.into());
		self
	}

	/// This list also listing the records of `collection`.
	pub fn with_collection(mut self, collection: Nsid) -> Self {
		self.collection = Some(collection);
		self
	}

	/// This list reading each file as a value of the fields of `fields`.
	pub fn with_fields(mut self, fields: DocPath) -> Self {
		self.fields = Some(fields);
		self
	}

	/// This list carrying its open row in the url param `select`.
	pub fn with_select(mut self, select: impl Into<SmolStr>) -> Self {
		self.select = Some(select.into());
		self
	}

	/// This list opening the row `open` where the url names none.
	pub fn with_open(mut self, open: impl Into<SmolStr>) -> Self {
		self.open = Some(open.into());
		self
	}

	/// Capture `params` as those of the request the list is built for.
	pub fn set_request(&mut self, params: Option<RequestParams>) {
		self.request = params;
	}

	/// The row the url the list is built for selects, if it names one.
	fn selected(&self) -> Option<SmolStr> {
		self.select
			.as_ref()
			.zip(self.request.as_ref())
			.and_then(|(select, params)| params.get(select))
			.filter(|name| !name.is_empty())
			.map(SmolStr::new)
	}

	/// Whether the row the list opens can be told from `files` and `records`:
	/// one that is no file may be a record of a collection that failed to
	/// list.
	fn reads_opened(
		&self,
		files: &[ListedFile],
		records: Option<&ListedRecords>,
	) -> bool {
		!matches!(records, Some(Err(_)))
			|| self
				.selected()
				.or_else(|| self.open.clone())
				.is_none_or(|name| files.iter().any(|file| file.name == name))
	}

	/// The url adapter of the list's open row, where it has a `select`
	/// param.
	fn row_params(&self) -> Option<RecordParams> {
		self.select.as_ref().map(|select| {
			let mut params = RecordParams::default();
			params.select = Some(select.clone());
			params
		})
	}

	/// List every [`RecordRows`] not yet listed, once it is shown: a list
	/// landing held, in a prefab, lists as it is unheld.
	#[cfg(feature = "records")]
	pub(crate) fn list_added(
		added: Populated<Entity, (With<RecordRows>, Without<RowsListed>)>,
		mut commands: Commands,
	) {
		for entity in added.iter() {
			commands.queue(move |world: &mut World| Self::list(world, entity));
		}
	}

	/// List every [`RecordRows`] again once the layers are read again, ie for
	/// another tab's write ([`SceneLayers::refresh`]), or a package is linked
	/// again, ie once a document is added to it.
	#[cfg(feature = "records")]
	pub(crate) fn list_on_refresh(
		layers: Option<Res<SceneLayers>>,
		relinked: Query<(), Changed<LinkedPackage>>,
		lists: Query<Entity, (With<RecordRows>, With<RowsListed>)>,
		mut commands: Commands,
	) {
		let refreshed = layers
			.is_some_and(|layers| layers.is_changed() && !layers.is_added());
		if !refreshed && relinked.is_empty() {
			return;
		}
		for entity in lists.iter() {
			commands.queue(move |world: &mut World| Self::list(world, entity));
		}
	}

	/// List the files and records `entity` holds again, reconciling its rows.
	pub(super) fn list(world: &mut World, entity: Entity) {
		let Ok(mut entity_mut) = world.get_entity_mut(entity) else {
			return;
		};
		let generation = RowsListed(
			entity_mut
				.get::<RowsListed>()
				.map_or(0, |listed| listed.0 + 1),
		);
		entity_mut.insert(generation);
		entity_mut.run_async_local(
			async move |entity: AsyncEntity| -> Result {
				let listed = Self::list_rows(&entity, generation).await;
				// the later listing answers for itself, maybe for another user
				if listed.is_err()
					&& entity.get(|last: &RowsListed| *last).await.ok()
						!= Some(generation)
				{
					return OK;
				}
				if listed.is_err() {
					Self::drop_anothers(&entity, generation).await?;
				}
				if listed.is_err() && Self::is_linked(&entity).await {
					// a page waiting on it is answered with the rows it has
					Self::end_loading(&entity, generation).await?;
				}
				listed
			},
		);
	}

	/// Despawn the record rows of the list `entity` read for somebody its page
	/// is for no more, unless a later listing than `generation` began.
	async fn drop_anothers(
		entity: &AsyncEntity,
		generation: RowsListed,
	) -> Result {
		entity
			.with_world(move |world, entity| {
				let Ok(mut list) = world.get_entity_mut(entity) else {
					return;
				};
				if list.get::<RowsListed>() != Some(&generation)
					|| list.take::<RowsOfAnother>().is_none()
				{
					return;
				}
				let rows = list
					.get::<Children>()
					.map(|children| children.iter().collect::<Vec<_>>())
					.unwrap_or_default();
				for row in rows {
					if world.get::<RecordRow>(row).is_some_and(|row| {
						matches!(row.entry, RowEntry::Record(_))
					}) {
						Self::unbind(world, row, entity);
						world.entity_mut(row).despawn();
					}
				}
			})
			.await
	}

	/// Let a page waiting on the list `entity` be answered, unless a later
	/// listing than `generation` began, which it waits on instead.
	async fn end_loading(
		entity: &AsyncEntity,
		generation: RowsListed,
	) -> Result {
		entity
			.with(move |mut entity| {
				if entity.get::<RowsListed>() == Some(&generation) {
					Loading::clear_on(&mut entity);
				}
			})
			.await
	}

	/// Whether `entity`'s package is linked, before which a listing fails and
	/// is made again once it is.
	async fn is_linked(entity: &AsyncEntity) -> bool {
		entity
			.with_state::<LinkedPackageQuery, _>(|entity, linked| {
				linked.get(entity).is_ok()
			})
			.await
			.unwrap_or_default()
	}

	/// Read what `entity` lists and lay its rows, unless a later listing than
	/// `generation` began.
	///
	/// ## Errors
	/// Errors where the package or its collections cannot be read.
	async fn list_rows(entity: &AsyncEntity, generation: RowsListed) -> Result {
		let rows = entity.get(|rows: &RecordRows| rows.clone()).await?;
		// a row its user opened meanwhile is not taken back by the url
		let opening = !entity.contains::<RowsOpened>().await
			&& !entity.contains::<OpenEntry>().await;
		let mut resolved = PackageCollections::of(entity).await?;
		if let Some(collection) = &rows.collection {
			FollowedCollection::follow(entity, &resolved, collection).await?;
		}
		// what each row showed as it was asked, an edit made meanwhile newer
		// than what is read
		let since = entity
			.with_world(|world, entity| {
				Self::rows_of(world, entity)
					.into_iter()
					.filter_map(|(_, row)| {
						Some((row, LayeredRecord::shown_since(world, row)?))
					})
					.collect::<HashMap<_, _>>()
			})
			.await?;
		let files = Self::files(entity, &rows, &resolved.records).await?;
		let records = match &rows.collection {
			Some(collection) => {
				match Self::records(entity, &mut resolved, collection).await? {
					Some(records) => Some(records),
					// a collection the user has not shared asks, never
					// raises, the list as listed as it will be
					None => {
						Self::drop_anothers(entity, generation).await?;
						return Self::end_loading(entity, generation).await;
					}
				}
			}
			None => None,
		};
		// the url is read once, by the first listing to reach what it
		// opens, so one ending early, ie before the package is linked,
		// or whose collection would not list, leaves it for the next
		if opening && rows.reads_opened(&files, records.as_ref()) {
			let laid = Self::lay_url(
				entity,
				&rows,
				&files,
				records.as_ref(),
				&mut resolved,
			)
			.await;
			// a layer that may yet answer leaves the url for the next
			// listing too, its edit never lost to one failed read
			let is_read = !laid.as_ref().is_err_and(|err| {
				err.downcast_ref::<RecordFailure>()
					.is_some_and(|failure| failure.kind.may_answer_later())
			});
			let opened = match laid {
				Ok(opened) => opened,
				// a warning: a row the url names that does not read is its
				// own problem, the rest listed
				Err(err) => {
					entity
						.world()
						.with(move |world: &mut World| {
							world.handle_command_error::<Self>(
								err.with_severity(
									bevy::ecs::error::Severity::Warning,
								),
							)
						})
						.await;
					None
				}
			};
			if is_read {
				entity
					.with(move |mut entity| {
						if let Some(entry) = opened {
							entity.insert(OpenEntry(entry));
						}
						entity.insert(RowsOpened);
						if let Some(mut rows) = entity.get_mut::<RecordRows>() {
							rows.bypass_change_detection().request = None;
						}
					})
					.await?;
			}
		}
		entity
			.with_world(move |world, entity| {
				// a later listing read the layers after this one did
				if world.get::<RowsListed>(entity) != Some(&generation) {
					return OK;
				}
				Self::reconcile(world, entity, &rows, files, records, &since)?;
				Loading::clear_on(&mut world.entity_mut(entity));
				OK
			})
			.await?
	}

	/// Lay the url the list `entity` is built for over the row it opens, a
	/// row of the session nearest the list, else one of its own, so its user
	/// sees the edit the url carries, unsaved: answers the row to open, `None`
	/// where the list opens none.
	///
	/// A url selecting a row lays over that row as saved. One selecting none,
	/// a share link, lays over the list's `open` row as its package holds it,
	/// whatever the user saved over it, as does one selecting a row its user
	/// cannot read, which marks the list ([`RecordParamsFault`]). A url whose
	/// param does not read marks the list and lays nothing.
	async fn lay_url(
		entity: &AsyncEntity,
		rows: &RecordRows,
		files: &[ListedFile],
		records: Option<&ListedRecords>,
		resolved: &mut PackageCollections,
	) -> Result<Option<RowEntry>> {
		let selected = rows.selected();
		let found = selected
			.as_ref()
			.and_then(|name| Self::named_entry(name, files, records));
		if let Some(missing) = selected
			&& found.is_none()
		{
			entity
				.with_world(move |world, entity| {
					RecordParamsBinder::missing(world, entity, missing)
				})
				.await?;
		}
		let is_selected = found.is_some();
		let Some(entry) = found.or_else(|| {
			rows.open
				.as_ref()
				.and_then(|open| Self::named_entry(open, files, records))
		}) else {
			return None.xok();
		};
		let Some(id) = entry.record_id(rows.collection.as_ref()) else {
			return None.xok();
		};
		let Some(mut params) = rows.row_params() else {
			return entry.xsome().xok();
		};
		params.set_request(rows.request.clone());
		let open = rows.open.as_ref().and_then(|open| {
			files
				.iter()
				.find(|file| file.name == *open)
				.map(|file| file.path.clone())
		});
		let binding =
			Self::row_binding(entity, rows, &entry, open, resolved).await?;
		let value = entity
			.with_world(move |world, entity| {
				let over = match is_selected {
					true => binding.base.clone(),
					false => binding.defaults,
				};
				let value = RecordParamsBinder::resolve(
					world,
					entity,
					&params,
					&binding.schema,
					over.clone(),
				);
				(value != over && value != binding.base).then_some(value)
			})
			.await?;
		let Some(value) = value else {
			return entry.xsome().xok();
		};
		// the url's edit is unsaved, held in a session as a draft's is
		let has_session = entity
			.with_state::<NearestTablesQuery<SessionTableStore>, _>(
				|entity, sessions| sessions.designated(entity).is_some(),
			)
			.await?;
		if !has_session {
			entity
				.insert((
					TableStore::new(InMemoryTableStore::new()),
					SessionTableStore,
				))
				.await?;
			*resolved = PackageCollections::of(entity).await?;
		}
		resolved.records.put(&id, value).await?;
		entry.xsome().xok()
	}

	/// The row called `name` of those listed, a file of `files` before a
	/// record of `records`.
	fn named_entry(
		name: &SmolStr,
		files: &[ListedFile],
		records: Option<&ListedRecords>,
	) -> Option<RowEntry> {
		let file = files
			.iter()
			.find(|file| file.name == *name)
			.map(|file| RowEntry::File(file.path.clone()));
		file.or_else(|| {
			let (_, listed) = records?.as_ref().ok()?;
			listed
				.iter()
				.find(|record| record.key.as_str() == name.as_str())
				.map(|record| RowEntry::Record(record.key.clone()))
		})
	}

	/// What the url of the list's row `entry` is read by and laid over: the
	/// fields its file or its collection declares, its saved value, beneath
	/// any draft, and what a share link encodes from, which every recipient
	/// holds: the file the list opens for a url selecting none, `open`, else
	/// the fields' defaults. A list opening no row has no share link, which
	/// would show none.
	async fn row_binding(
		entity: &AsyncEntity,
		rows: &RecordRows,
		entry: &RowEntry,
		open: Option<FwdPath>,
		resolved: &mut PackageCollections,
	) -> Result<RecordParamsBinding> {
		let below = resolved.records.clone().without_session();
		let (schema, defaults, base) = match entry {
			RowEntry::File(path) => {
				let file = FileValue::read(entity, path).await?;
				let base =
					match below.stored(&SeedFile::record_id(path)).await? {
						Some(set) => {
							let mut base = file.value.clone();
							base.merge(set);
							// a patch the fields refuse is marked by its row's
							// own read
							file.complete(entity, path, base)
								.await
								.unwrap_or_else(|_| file.value.clone())
						}
						None => file.value.clone(),
					};
				(file.schema, file.value, base)
			}
			RowEntry::Record(key) => {
				let Some(collection) = &rows.collection else {
					bevybail!(
						"a list of no collection lists no record `{key}`"
					);
				};
				let id = RecordId::named(collection.clone(), key.clone());
				let fields = resolved.fields(entity, &id, collection).await?;
				let defaults = fields.default_value();
				let stored = below.stored(&id).await?;
				let base =
					below.complete(&id, defaults.clone(), stored).await?;
				(fields, defaults, base)
			}
		};
		// files of several documents' fields share no value to encode from
		let defaults = match open {
			Some(open) if rows.fields.is_some() => {
				FileValue::read(entity, &open).await?.value
			}
			_ => defaults,
		};
		RecordParamsBinding {
			schema,
			defaults,
			is_shareable: rows.open.is_some(),
			base,
			selected: None,
		}
		.xok()
	}

	/// The documents of `rows`' folder in the package `entity` is under,
	/// each marked by whether the user's layer patches it, the files
	/// declaring fields other than `rows`' left out.
	async fn files(
		entity: &AsyncEntity,
		rows: &RecordRows,
		records: &Records,
	) -> Result<Vec<ListedFile>> {
		let Some(folder) = &rows.folder else {
			return Vec::new().xok();
		};
		let linked = entity
			.with_state::<LinkedPackageQuery, _>(|entity, linked| {
				linked.get(entity)
			})
			.await??;
		let paths = linked
			.package()
			.files()
			.scenes()
			.filter_map(|(path, _)| {
				let within = path.strip_prefix(folder)?;
				match rows.deep
					|| within.parent().is_none_or(|parent| parent.is_empty())
				{
					true => Some((path.clone(), within)),
					false => None,
				}
			})
			.collect::<Vec<_>>();
		// the mark is where the saved value lives, never the draft's edit
		let below = records.clone().without_session();
		let mut listed = Vec::with_capacity(paths.len());
		for (path, within) in paths {
			if let Some(fields) = &rows.fields
				&& !Self::declares(entity, &path, fields).await?
			{
				continue;
			}
			let mark =
				below.state(&SeedFile::record_id(&path)).await.map(|state| {
					match state {
						RecordState::Changed | RecordState::Local => {
							RowMark::Changed
						}
						RecordState::Upstream | RecordState::Absent => {
							RowMark::Upstream
						}
					}
				});
			let name = match rows.deep {
				true => SmolStr::new(within.as_str()),
				false => SmolStr::new(within.file_stem().unwrap_or_default()),
			};
			listed.push(ListedFile { path, name, mark });
		}
		listed.xok()
	}

	/// Whether the file at `path` is a value of `fields`' fields, a file that
	/// does not read as a value kept, so its row shows why.
	async fn declares(
		entity: &AsyncEntity,
		path: &FwdPath,
		fields: &DocPath,
	) -> Result<bool> {
		let Ok(document) = FileValue::document(entity, path).await else {
			return true.xok();
		};
		// the list's fields were made package absolute as it was reflected
		(document.schema == ValueSchema::document(fields.fwd_path()?)).xok()
	}

	/// The records of `collection`, completed over its fields' defaults, or
	/// why its layer would not list them, `None` where the list asked the user
	/// to share it.
	async fn records(
		entity: &AsyncEntity,
		resolved: &mut PackageCollections,
		collection: &Nsid,
	) -> Result<Option<ListedRecords>> {
		// a visitor's public repo holds nothing, its fields no one's to fetch
		if resolved.records.is_signed_out(collection) {
			return Some(Ok(default())).xok();
		}
		let all = RecordId::named(collection.clone(), Rkey::SELF);
		let fields = resolved.fields(entity, &all, collection).await?;
		match resolved.records.list(collection).await {
			Ok(listed) => {
				// the mark is where the saved record lives, never the draft's
				let below = resolved.records.clone().without_session();
				let mut records = Vec::with_capacity(listed.len());
				for (key, value) in listed {
					let id = RecordId::named(collection.clone(), key.clone());
					let mark =
						below.state(&id).await.map(|state| match state {
							RecordState::Upstream => RowMark::Upstream,
							RecordState::Changed => RowMark::Changed,
							RecordState::Local | RecordState::Absent => {
								RowMark::Created
							}
						});
					records.push(ListedRecord { key, value, mark });
				}
				Some(Ok((fields.default_value(), records))).xok()
			}
			Err(failure) if failure.kind == RecordFailureKind::Unauthorized => {
				let request = resolved.request(collection, Some(&fields));
				entity
					.with_world(move |world, entity| {
						if let Some(request) = request {
							NamedRecords::ask(world, entity, request);
						}
						LayeredRecord::fail(world, entity, failure);
					})
					.await?;
				None.xok()
			}
			Err(failure) => Some(Err(failure)).xok(),
		}
	}

	/// Keep the rows still listed, marked as they now stand and showing what
	/// was listed of each unless it changed `since` it was asked, despawn the
	/// rest, and clone a row for each entry new to the list. A collection
	/// that failed to list keeps its rows as they were, and marks the list,
	/// one refused its user keeping none, nor one whose rows are another's
	/// ([`RowsOfAnother`]).
	/// Nothing is left to do for a list its page has let go of, ie one
	/// replaced as the user signs out.
	fn reconcile(
		world: &mut World,
		entity: Entity,
		rows: &RecordRows,
		files: Vec<ListedFile>,
		records: Option<ListedRecords>,
		since: &HashMap<Entity, Tick>,
	) -> Result {
		// what is listed, in order, a collection that failed to list leaving
		// its rows where they are
		let mut order = files
			.iter()
			.map(|file| RowEntry::File(file.path.clone()))
			.chain(records.iter().flat_map(|records| {
				records.iter().flat_map(|(_, listed)| {
					listed
						.iter()
						.map(|record| RowEntry::Record(record.key.clone()))
				})
			}))
			.collect::<Vec<_>>();
		if rows.reversed {
			order.reverse();
		}
		// despawning a row runs what is queued, the despawn of the list and
		// every row of it among them, so that runs first
		world.flush();
		if world.get_entity(entity).is_err() {
			return OK;
		}
		let children = world
			.get::<Children>(entity)
			.map(|children| children.iter().collect::<Vec<_>>())
			.unwrap_or_default();
		let prefab = world
			.query_filtered::<(), (With<Prefab>, Allow<Held>)>()
			.xmap(|mut prefabs| {
				children
					.iter()
					.copied()
					.find(|child| prefabs.get(world, *child).is_ok())
			})
			.ok_or_else(|| {
				bevyhow!("a list of records holds no `<template>` for its rows")
			})?;
		let existing = children
			.iter()
			.filter_map(|child| {
				world
					.get::<RecordRow>(*child)
					.map(|row| (row.entry.clone(), *child))
			})
			.collect::<Vec<_>>();
		let collection = rows.collection.clone();
		let all = collection
			.as_ref()
			.map(|collection| RecordId::named(collection.clone(), Rkey::SELF));
		let is_anothers =
			world.entity_mut(entity).take::<RowsOfAnother>().is_some();
		let is_listed = matches!(records, Some(Ok(_)));
		let (default, listed) = match records {
			Some(Ok((default, listed))) => {
				if let Some(all) = &all {
					RecordFailures::clear(world, entity, all);
				}
				if let Ok(mut entity_mut) = world.get_entity_mut(entity) {
					entity_mut.remove::<PermissionRequest>();
				}
				(default, Some(listed))
			}
			Some(Err(failure)) => {
				let is_dropped =
					is_anothers || failure.kind == RecordFailureKind::Refused;
				LayeredRecord::fail(world, entity, failure);
				(Value::Null, is_dropped.then(Vec::new))
			}
			None => (Value::Null, Some(Vec::new())),
		};
		// what stays: every file listed, and every record listed, or every
		// record row as it was where the collection failed to list
		let listed_entry = |entry: &RowEntry| match entry {
			RowEntry::File(path) => files.iter().any(|file| file.path == *path),
			RowEntry::Record(key) => match &listed {
				Some(listed) => listed.iter().any(|listed| listed.key == *key),
				None => true,
			},
		};
		for (entry, row) in &existing {
			if !listed_entry(entry) {
				if let (RowEntry::Record(key), Some(collection)) =
					(entry, &collection)
					&& is_listed && !is_anothers
				{
					world.entity_mut(*row).trigger(|entity| RecordUnlisted {
						entity,
						collection: collection.clone(),
						key: key.clone(),
					});
				}
				// an editor bound to the row is bound back to the list first,
				// its relationship otherwise despawned with it
				Self::unbind(world, *row, entity);
				world.entity_mut(*row).despawn();
			}
		}
		let row_of = |entry: &RowEntry| {
			existing
				.iter()
				.find(|(existing, _)| existing == entry)
				.map(|(_, row)| *row)
		};
		for file in files {
			let entry = RowEntry::File(file.path.clone());
			if let Some(row) = row_of(&entry) {
				Self::mark(world, row, file.mark);
				continue;
			}
			let row = RecordRow {
				name: file.name,
				entry,
			};
			let row = match &rows.fields {
				// the file read from the package itself, which a page shown
				// on a surface holds no store above
				Some(_) => {
					let document = DocPath::from(file.path.clone());
					let blob = world.with_state::<PackageFilesQuery, _>(
						|packages| packages.resolve(entity, &document),
					)?;
					Prefab::clone_content_under(
						world,
						prefab,
						entity,
						(
							ReactiveChild,
							Derived,
							row,
							SeedFile::new(file.path),
							blob,
						),
					)?
				}
				None => Prefab::clone_content_under(
					world,
					prefab,
					entity,
					(ReactiveChild, Derived, row),
				)?,
			};
			Self::mark(world, row.root, file.mark);
		}
		if let (Some(collection), Some(listed)) = (&collection, listed) {
			for ListedRecord { key, value, mark } in listed {
				let entry = RowEntry::Record(key.clone());
				let is_read = value.is_ok();
				let mut record = default.clone();
				if let Ok(value) = value {
					record.merge(value);
				}
				if let Some(row) = row_of(&entry) {
					if let Some(since) = since.get(&row).filter(|_| is_read) {
						LayeredRecord::show_listed(
							world,
							row,
							&RecordId::named(collection.clone(), key),
							*since,
							record,
						);
					}
					Self::mark(world, row, mark);
					continue;
				}
				let row = Prefab::clone_content_under(
					world,
					prefab,
					entity,
					(
						ReactiveChild,
						Derived,
						RecordRow {
							name: SmolStr::new(key.as_str()),
							entry,
						},
						Record {
							id: Some(RecordId::named(collection.clone(), key)),
							value: record,
							author: None,
						},
						// what it reads where nobody wrote, never what is listed
						RecordDefault(default.clone()),
					),
				)?;
				Self::mark(world, row.root, mark);
			}
		}
		Self::place(world, entity, &order);
		Self::mark_committable(world, entity);
		Self::bind_open(world, entity);
		OK
	}

	/// Put the rows of the list `entity` in `order`, each row kept as it is
	/// and after whatever else the list holds, one of nothing listed last.
	fn place(world: &mut World, entity: Entity, order: &[RowEntry]) {
		let placed = order
			.iter()
			.enumerate()
			.map(|(index, entry)| (entry, index))
			.collect::<HashMap<_, _>>();
		let Some(children) = world.get::<Children>(entity) else {
			return;
		};
		let children = children.iter().collect::<Vec<_>>();
		let mut sorted = children.clone();
		// stable, so what is no row leads as it stood
		sorted.sort_by_key(|child| {
			world.get::<RecordRow>(*child).map(|row| {
				placed.get(&row.entry).copied().unwrap_or(usize::MAX)
			})
		});
		if sorted != children {
			world.entity_mut(entity).replace_children(&sorted);
		}
	}

	/// Mark each row of the list `entity` a [`CommittableRow`] where its
	/// author commits its package's files ([`FileCommits`]): a file into
	/// itself, and any row as a new file under its list's name.
	fn mark_committable(world: &mut World, entity: Entity) {
		if FileCommits::of(world, entity).is_none() {
			return;
		}
		for (_, row) in Self::rows_of(world, entity) {
			if !world.entity(row).contains::<CommittableRow>() {
				world.entity_mut(row).insert(CommittableRow);
			}
		}
	}

	/// Bind every editor bound to `row` to `list` instead.
	fn unbind(world: &mut World, row: Entity, list: Entity) {
		let editors = world
			.get::<RecordRefs>(row)
			.map(|refs| refs.iter().collect::<Vec<_>>())
			.unwrap_or_default();
		for editor in editors {
			world.entity_mut(editor).insert(RecordRef(list));
		}
	}

	/// Mark `row` `mark`, where it is marked otherwise, or failed where its
	/// layer would not say, its mark kept as it last read. One whose layer
	/// answers again is read again, which clears its failure.
	fn mark(world: &mut World, row: Entity, mark: ListedMark) {
		let mark = match mark {
			Ok(mark) => mark,
			Err(failure) => return LayeredRecord::fail(world, row, failure),
		};
		if world.get::<RowMark>(row) != Some(&mark) {
			world.entity_mut(row).insert(mark);
		}
		let Some(failure) = world
			.get::<RecordFailure>(row)
			.filter(|failure| failure.kind.may_answer_later())
			.cloned()
		else {
			return;
		};
		match world.entity(row).contains::<Record>() {
			true => LayeredRecord::read_again(world, row),
			// a file listed by its path alone holds no record to read
			false => RecordFailures::clear(world, row, &failure.id),
		}
	}

	/// Each row of the list `entity`, by what it lists.
	fn rows_of(world: &World, entity: Entity) -> Vec<(RowEntry, Entity)> {
		world
			.get::<Children>(entity)
			.into_iter()
			.flat_map(|children| children.iter())
			.filter_map(|child| {
				world
					.get::<RecordRow>(child)
					.map(|row| (row.entry.clone(), child))
			})
			.collect()
	}

	/// Bind the row the list `entity` has open into every editor bound to
	/// the list, the list itself where its open row is listed no longer, one
	/// being renamed followed to its new key ([`RenamingEntry`]).
	fn bind_open(world: &mut World, entity: Entity) {
		let rows = Self::rows_of(world, entity);
		let is_listed =
			|entry: &RowEntry| rows.iter().any(|(listed, _)| listed == entry);
		if let Some(RenamingEntry { from, to }) =
			world.get::<RenamingEntry>(entity).cloned()
			&& is_listed(&to)
			&& !is_listed(&from)
		{
			Self::follow_rename(world, entity, &from, to);
		}
		let open = world.get::<OpenEntry>(entity).map(|open| open.0.clone());
		let opened = open.as_ref().and_then(|open| {
			rows.iter()
				.find(|(entry, _)| entry == open)
				.map(|(_, row)| *row)
		});
		if open.is_some() && opened.is_none() {
			world.entity_mut(entity).remove::<OpenEntry>();
		}
		let target = opened.unwrap_or(entity);
		// every editor is bound to the list or a row of it, and nothing in a
		// row binds a row
		let editors = core::iter::once(entity)
			.chain(rows.iter().map(|(_, row)| *row))
			.filter(|holder| *holder != target)
			.flat_map(|holder| {
				world
					.get::<RecordRefs>(holder)
					.into_iter()
					.flat_map(|refs| refs.iter())
					.collect::<Vec<_>>()
			})
			.collect::<Vec<_>>();
		for editor in editors {
			world.entity_mut(editor).insert(RecordRef(target));
		}
		for (_, row) in &rows {
			match Some(*row) == opened {
				true if !world.entity(*row).contains::<OpenRow>() => {
					world.entity_mut(*row).insert(OpenRow);
				}
				false if world.entity(*row).contains::<OpenRow>() => {
					world.entity_mut(*row).remove::<(
						OpenRow,
						RecordParams,
						RecordParamsBinding,
					)>();
				}
				_ => {}
			}
		}
		if let (Some(row), Some(entry)) = (opened, open) {
			Self::bind_url(world, entity, row, entry);
		}
	}

	/// Bind the open row `row` of the list `entity` to the url, where the
	/// list has a `select` param: its name the selection, its edit the
	/// changes from its saved value, read again with each listing so the
	/// changes follow a save or a revert.
	fn bind_url(
		world: &mut World,
		entity: Entity,
		row: Entity,
		entry: RowEntry,
	) {
		let Some(rows) = world.get::<RecordRows>(entity).cloned() else {
			return;
		};
		let Some(params) = rows.row_params() else {
			return;
		};
		let Some(name) =
			world.get::<RecordRow>(row).map(|row| row.name.clone())
		else {
			return;
		};
		let open = world
			.get::<Children>(entity)
			.into_iter()
			.flat_map(|children| children.iter())
			.filter_map(|child| world.get::<RecordRow>(child))
			.find(|row| Some(&row.name) == rows.open.as_ref())
			.and_then(|row| match &row.entry {
				RowEntry::File(path) => Some(path.clone()),
				RowEntry::Record(_) => None,
			});
		world.entity_mut(entity).run_async_local(
			async move |entity: AsyncEntity| -> Result {
				let mut resolved = PackageCollections::of(&entity).await?;
				let mut binding = Self::row_binding(
					&entity,
					&rows,
					&entry,
					open,
					&mut resolved,
				)
				.await?;
				binding.selected = Some(name);
				entity
					.world()
					.with(move |world: &mut World| {
						// the row is open still, and bound otherwise
						if !world.get_entity(row).is_ok_and(|row| {
							row.contains::<OpenRow>()
								&& row.get::<RecordParamsBinding>()
									!= Some(&binding)
						}) {
							return;
						}
						let mut row = world.entity_mut(row);
						if row.contains::<RecordParams>() {
							row.insert(binding);
						} else {
							row.insert((params, binding));
						}
					})
					.await;
				OK
			},
		);
	}

	/// The list `subject` acts on and the row it is bound to: the row it is
	/// in, or the one its editor binds, else the list it is bound to, else
	/// the nearest list above it, how every verb a list answers finds its
	/// list.
	pub fn list_of(
		world: &mut World,
		subject: Entity,
	) -> Option<(Entity, Option<Entity>)> {
		let bound = world.with_state::<RecordResolver, _>(|records| {
			records.entity(subject, &RecordPath::Ancestor)
		});
		if world
			.get_entity(bound)
			.is_ok_and(|bound| bound.contains::<RecordRows>())
		{
			return (bound, None).xsome();
		}
		let rows = world.with_state::<AncestorQuery<&RecordRow>, _>(|rows| {
			rows.get_entity(subject).ok()
		});
		let row = [Some(bound), rows].into_iter().flatten().find(|row| {
			world
				.get_entity(*row)
				.is_ok_and(|row| row.contains::<RecordRow>())
		});
		if let Some(row) = row
			&& let Some(list) = world.get::<ChildOf>(row).map(ChildOf::parent)
			&& world
				.get_entity(list)
				.is_ok_and(|list| list.contains::<RecordRows>())
		{
			return (list, Some(row)).xsome();
		}
		world
			.with_state::<AncestorQuery<&RecordRows>, _>(|lists| {
				lists.get_entity(subject).ok()
			})
			.map(|list| (list, None))
	}

	/// The name the [`RecordNameField`] bound to `list` holds, the field
	/// beside it, `None` where none is bound or the one bound is empty: the
	/// nearest legal key to the text its user typed ([`Rkey::nearest`]).
	///
	/// ## Errors
	/// Errors where the text holds nothing a key keeps.
	#[cfg(feature = "records")]
	fn field_name(
		world: &mut World,
		list: Entity,
	) -> Result<Option<(Entity, Rkey)>> {
		let fields = world
			.query_filtered_once::<Entity, With<RecordNameField>>()
			.into_iter()
			.collect::<Vec<_>>();
		let Some(field) = fields.into_iter().find(|field| {
			Self::list_of(world, *field).is_some_and(|(bound, _)| bound == list)
		}) else {
			return Ok(None);
		};
		let text = world
			.get::<Value>(field)
			.map(|value| value.as_str().map(|text| text.trim().to_string()))
			.transpose()?
			.unwrap_or_default();
		if text.is_empty() {
			return Ok(None);
		}
		match Rkey::nearest(&text) {
			Some(key) => (field, key).xsome().xok(),
			None => bevybail!("`{text}` holds nothing a name keeps"),
		}
	}

	/// The key a verb naming `key` or none makes in `list`: `key`, else the
	/// name its [`RecordNameField`] holds, with the field to empty once the
	/// verb lands.
	#[cfg(feature = "records")]
	fn key_or_field(
		world: &mut World,
		list: Option<Entity>,
		key: Option<Rkey>,
	) -> Result<(Option<Rkey>, Option<Entity>)> {
		match (key, list) {
			(Some(key), _) => (Some(key), None).xok(),
			(None, Some(list)) => match Self::field_name(world, list)? {
				Some((field, key)) => (Some(key), Some(field)).xok(),
				None => (None, None).xok(),
			},
			(None, None) => (None, None).xok(),
		}
	}

	/// Empty the name `field` held, once a verb took it.
	#[cfg(feature = "records")]
	fn empty_field(world: &mut World, field: Option<Entity>) {
		if let Some(mut field) =
			field.and_then(|field| world.get_entity_mut(field).ok())
		{
			field.insert(Value::str(""));
		}
	}

	/// Observer: list a collection again as a record of it is labeled, which
	/// takes one its moderators took down out of every list but theirs and
	/// its author's.
	#[cfg(feature = "records")]
	pub(crate) fn list_on_labels(
		ev: On<LabelsChanged>,
		mut commands: Commands,
	) {
		let Some(uri) = ev.subject.record() else {
			return;
		};
		let collection = uri.collection().clone();
		commands
			.queue(move |world: &mut World| Self::list_all(world, &collection));
	}

	/// List again every [`RecordRows`] of `collection`.
	#[cfg(feature = "records")]
	pub(super) fn list_all(world: &mut World, collection: &Nsid) {
		let lists = world
			.query_once::<(Entity, &RecordRows)>()
			.into_iter()
			.filter(|(_, rows)| rows.collection.as_ref() == Some(collection))
			.map(|(entity, _)| entity)
			.collect::<Vec<_>>();
		for list in lists {
			Self::list(world, list);
		}
	}

	/// List again every [`RecordRows`], ie once a draft's save moved where
	/// its rows' values live.
	#[cfg(feature = "records")]
	pub(super) fn list_every(world: &mut World) {
		let lists = world
			.query_once::<(Entity, &RecordRows)>()
			.into_iter()
			.map(|(entity, _)| entity)
			.collect::<Vec<_>>();
		for list in lists {
			Self::list(world, list);
		}
	}

	/// Open, in the list `list`, `entry` once it is listed.
	#[cfg(feature = "records")]
	fn open_entry(world: &mut World, list: Entity, entry: RowEntry) {
		world.entity_mut(list).insert(OpenEntry(entry));
		Self::bind_open(world, list);
	}

	/// Keep the record the list `list` has open as `from` open as `to`,
	/// nothing where it has another open by now.
	fn follow_rename(
		world: &mut World,
		list: Entity,
		from: &RowEntry,
		to: RowEntry,
	) {
		if let Ok(mut list) = world.get_entity_mut(list)
			&& list.get::<OpenEntry>().is_some_and(|open| open.0 == *from)
		{
			list.insert(OpenEntry(to));
		}
	}

	/// Open the row an [`OpenRecord`] reaches.
	#[cfg(feature = "records")]
	pub(crate) fn open(ev: On<OpenRecord>, mut commands: Commands) {
		let subject = ev.entity;
		commands.queue(move |world: &mut World| -> Result {
			let Some((list, Some(row))) = Self::list_of(world, subject) else {
				bevybail!("{subject} is in no listed row to open");
			};
			let entry = world.get::<RecordRow>(row).unwrap().entry.clone();
			Self::open_entry(world, list, entry);
			OK
		});
	}

	/// Create the record a [`CreateRecord`] asks for, then list its
	/// collection again, opening the record in a list the subject acts on
	/// unless that shows [`ContentRows`].
	#[cfg(feature = "records")]
	pub(crate) fn create(ev: On<CreateRecord>, mut commands: Commands) {
		let CreateRecord {
			entity,
			collection,
			value,
			key,
		} = ev.event().clone();
		commands.queue(move |world: &mut World| -> Result {
			let list = Self::list_of(world, entity)
				.map(|(list, _)| list)
				.filter(|list| {
					world.get::<RecordRows>(*list).is_some_and(|rows| {
						rows.collection.as_ref() == Some(&collection)
					})
				});
			let (key, field) = Self::key_or_field(world, list, key)?;
			let Ok(mut entity_mut) = world.get_entity_mut(entity) else {
				return OK;
			};
			entity_mut.run_async_local(
				async move |entity: AsyncEntity| -> Result {
					UserSaveFailed::raising(&entity, async {
						let key = Self::create_record(
							&entity,
							&collection,
							value,
							key,
						)
						.await?;
						let asker = entity.id();
						entity
							.world()
							.with(move |world: &mut World| {
								Self::empty_field(world, field);
								world.trigger(RecordCreated {
									entity: asker,
									collection: collection.clone(),
									key: key.clone(),
								});
								if let Some(list) = list.filter(|list| {
									world.get::<ContentRows>(*list).is_none()
								}) {
									world.entity_mut(list).insert(OpenEntry(
										RowEntry::Record(key),
									));
								}
								Self::list_all(world, &collection)
							})
							.await;
						OK
					})
					.await
				},
			);
			OK
		});
	}

	/// Create a record of `collection`, `value` over its fields' defaults,
	/// under `key` or one minted, refused where the key is held: never an
	/// overwrite. Answers the key it is created under.
	#[cfg(feature = "records")]
	async fn create_record(
		entity: &AsyncEntity,
		collection: &Nsid,
		value: Value,
		key: Option<Rkey>,
	) -> Result<Rkey> {
		let mut resolved = PackageCollections::of(entity).await?;
		let decl = resolved.decl(collection)?.clone();
		let key = match key {
			Some(key) => {
				decl.check_key(&key)?;
				key
			}
			None => decl.mint_key(),
		};
		let id = RecordId::named(collection.clone(), key.clone());
		let fields = resolved.fields(entity, &id, collection).await?;
		decl.check_required(&fields, &value)?;
		if resolved.records.stored(&id).await?.is_some() {
			bevybail!("`{id}` is held already, and a create never overwrites");
		}
		let mut record = fields.default_value();
		record.merge(value);
		// a create is a save, beneath any draft
		let records = resolved.records.clone().without_session();
		records.put(&id, record).await?;
		UserSaved::tell(entity, records.save_place(&id)).await;
		key.xok()
	}

	/// The named record `subject` is bound to, as a binding beneath it
	/// reaches it, `verb` naming what refused another.
	#[cfg(feature = "records")]
	pub(super) fn named_of(
		world: &mut World,
		subject: Entity,
		verb: &str,
	) -> Result<(Entity, Nsid, Rkey)> {
		let entity = world.with_state::<RecordResolver, _>(|records| {
			records.entity(subject, &RecordPath::Ancestor)
		});
		match world
			.get::<Record>(entity)
			.and_then(|record| record.id.clone())
		{
			Some(RecordId::Named { collection, key }) => {
				(entity, collection, key).xok()
			}
			_ => bevybail!(
				"entity {subject} is bound to no named record, the only kind \
				 `{verb}` acts on"
			),
		}
	}

	/// What a verb removing the record of `entity` runs on: its list where it
	/// is a row of one, since any listing landing meanwhile despawns the row.
	#[cfg(feature = "records")]
	fn row_owner(world: &World, entity: Entity) -> Entity {
		world
			.get::<ChildOf>(entity)
			.filter(|_| world.entity(entity).contains::<RecordRow>())
			.map_or(entity, ChildOf::parent)
	}

	/// Delete the named record a [`DeleteRecord`] reaches, then list its
	/// collection again, which despawns its row: announced as
	/// [`RecordDeleted`], with what undoing it needs, from the list
	/// it was asked within, as a control in the row despawns with it, unless
	/// that shows [`ContentRows`].
	#[cfg(feature = "records")]
	pub(crate) fn delete(ev: On<DeleteRecord>, mut commands: Commands) {
		let subject = ev.entity;
		commands.queue(move |world: &mut World| -> Result {
			let (entity, collection, key) =
				Self::named_of(world, subject, "delete_record")?;
			let announcer = Self::list_of(world, subject)
				.map(|(list, _)| list)
				.unwrap_or(subject);
			let id = RecordId::named(collection.clone(), key.clone());
			let owner = Self::row_owner(world, entity);
			world.entity_mut(owner).run_async_local(
				async move |entity: AsyncEntity| -> Result {
					UserSaveFailed::raising(&entity, async {
						let resolved = PackageCollections::of(&entity).await?;
						let value = resolved.records.stored(&id).await?;
						// a delete is a save, beneath any draft, its unsaved
						// edit dropped with it
						resolved.records.discard(&id).await?;
						resolved
							.records
							.clone()
							.without_session()
							.remove(&id)
							.await?;
						entity
							.world()
							.with(move |world: &mut World| {
								Self::list_all(world, &collection);
								if let Some(value) = value
									&& world
										.get::<ContentRows>(announcer)
										.is_none()
								{
									world.trigger(RecordDeleted {
										entity: announcer,
										collection,
										key,
										value,
									});
								}
							})
							.await;
						OK
					})
					.await
				},
			);
			OK
		});
	}

	/// Put back the record a [`RestoreRecord`] names, then list its collection
	/// again, saying whether it is back.
	#[cfg(feature = "records")]
	pub(crate) fn restore(ev: On<RestoreRecord>, mut commands: Commands) {
		let restore = ev.event().clone();
		commands.entity(restore.entity).queue_async_local(
			async move |entity: AsyncEntity| -> Result {
				let id = RecordId::named(
					restore.collection.clone(),
					restore.key.clone(),
				);
				let restored = async {
					// a restore is a save, beneath any draft
					PackageCollections::of(&entity)
						.await?
						.records
						.clone()
						.without_session()
						.restore(&id, restore.value.clone())
						.await
				}
				.await;
				entity
					.world()
					.with(move |world: &mut World| match restored {
						Ok(()) => {
							Self::list_all(world, &restore.collection);
							world.trigger(RecordRestored { restore });
						}
						Err(error) => {
							let error = CloneError::new(error);
							world.trigger(RecordNotRestored {
								restore,
								error: error.clone(),
							});
							UserSaveFailed::warn(world, error);
						}
					})
					.await;
				OK
			},
		);
	}

	/// Rename the named record a [`RenameRecord`] reaches, one apply of its
	/// layer, its row opened again under its new key where it was open.
	#[cfg(feature = "records")]
	pub(crate) fn rename(ev: On<RenameRecord>, mut commands: Commands) {
		let RenameRecord {
			entity: subject,
			key,
		} = ev.event().clone();
		commands.queue(move |world: &mut World| -> Result {
			let (entity, collection, from) =
				Self::named_of(world, subject, "rename_record")?;
			let list = Self::list_of(world, subject).map(|(list, _)| list);
			let (Some(key), field) = Self::key_or_field(world, list, key)?
			else {
				bevybail!(
					"a rename names the new key, or its list's name field \
					 (`<RecordName/>`) holds it"
				);
			};
			let renaming = RenamingEntry {
				from: RowEntry::Record(from.clone()),
				to: RowEntry::Record(key.clone()),
			};
			let reopen = list.filter(|list| {
				world
					.get::<OpenEntry>(*list)
					.is_some_and(|open| open.0 == renaming.from)
			});
			let owner = Self::row_owner(world, entity);
			world.entity_mut(owner).run_async_local(
				async move |entity: AsyncEntity| -> Result {
					UserSaveFailed::raising(&entity, async {
						let resolved = PackageCollections::of(&entity).await?;
						resolved.decl(&collection)?.check_key(&key)?;
						let begun = renaming.clone();
						entity
							.world()
							.with(move |world: &mut World| {
								if let Some(Ok(mut list)) = reopen
									.map(|list| world.get_entity_mut(list))
								{
									list.insert(begun);
								}
							})
							.await;
						let renamed = resolved
							.records
							.rename(
								&RecordId::named(collection.clone(), from),
								&RecordId::named(collection.clone(), key),
							)
							.await;
						entity
							.world()
							.with(move |world: &mut World| -> Result {
								if let Some(Ok(mut list)) = reopen
									.map(|list| world.get_entity_mut(list))
									&& list.get::<RenamingEntry>()
										== Some(&renaming)
								{
									list.remove::<RenamingEntry>();
								}
								renamed?;
								Self::empty_field(world, field);
								if let Some(list) = reopen {
									let RenamingEntry { from, to } = renaming;
									Self::follow_rename(world, list, &from, to);
								}
								Self::list_all(world, &collection);
								OK
							})
							.await
					})
					.await
				},
			);
			OK
		});
	}

	/// Save the value of the listed record a [`SaveRecordAs`] reaches as a
	/// new record of its list's collection, then drop the source's unsaved
	/// edit and open the new record: the create lands first, so a failure
	/// partway leaves the source as it was.
	#[cfg(feature = "records")]
	pub(crate) fn save_as(ev: On<SaveRecordAs>, mut commands: Commands) {
		let SaveRecordAs {
			entity: subject,
			key,
		} = ev.event().clone();
		commands.queue(move |world: &mut World| -> Result {
			let Some((list, Some(row))) = Self::list_of(world, subject) else {
				bevybail!("{subject} is bound to no listed record to save as");
			};
			let Some(collection) = world
				.get::<RecordRows>(list)
				.and_then(|rows| rows.collection.clone())
			else {
				bevybail!(
					"the list of {subject} names no collection to save a \
					 record into"
				);
			};
			let Some(record) = world.get::<Record>(row).cloned() else {
				bevybail!("the row of {subject} holds no record to save");
			};
			let (key, field) = Self::key_or_field(world, Some(list), key)?;
			world.entity_mut(row).run_async_local(
				async move |entity: AsyncEntity| -> Result {
					UserSaveFailed::raising(&entity, async {
						let key = Self::create_record(
							&entity,
							&collection,
							record.value,
							key,
						)
						.await?;
						if let Some(id) = &record.id {
							let resolved =
								PackageCollections::of(&entity).await?;
							resolved.records.discard(id).await?;
						}
						entity
							.with_world(move |world, row| {
								Self::empty_field(world, field);
								LayeredRecord::read_again(world, row);
								world
									.entity_mut(list)
									.insert(OpenEntry(RowEntry::Record(key)));
								Self::list_all(world, &collection)
							})
							.await
					})
					.await
				},
			);
			OK
		});
	}

	/// Commit the listed file a [`CommitRecord`] reaches as its author's: the
	/// row's value written into the package's file, then the user's patch
	/// over it and any unsaved edit removed, so it reads as the file now
	/// holds it. The file is written first, so a failure partway leaves the
	/// patch as it was. With a name the open value is a new file instead
	/// ([`commit_as`](Self::commit_as)).
	#[cfg(feature = "records")]
	pub(crate) fn commit(ev: On<CommitRecord>, mut commands: Commands) {
		let CommitRecord {
			entity: subject,
			name,
		} = ev.event().clone();
		commands.queue(move |world: &mut World| -> Result {
			let Some((list, Some(row))) = Self::list_of(world, subject) else {
				bevybail!("{subject} is bound to no listed file to commit");
			};
			let Some(commits) = FileCommits::of(world, list) else {
				bevybail!(
					"the package's files are committed only by its author \
					 running it from source: a visitor's save is a patch of \
					 theirs"
				);
			};
			if let (Some(name), field) =
				Self::key_or_field(world, Some(list), name)?
			{
				return Self::commit_as(world, commits, list, row, name, field);
			}
			let Some(RowEntry::File(path)) =
				world.get::<RecordRow>(row).map(|row| row.entry.clone())
			else {
				bevybail!(
					"{subject} is bound to a record of a collection, the \
					 user's own, which is saved rather than committed"
				);
			};
			let Some(value) =
				world.get::<Record>(row).map(|record| record.value.clone())
			else {
				bevybail!("the row of {subject} holds no record to commit");
			};
			#[cfg(feature = "json")]
			let schema = world
				.get::<DocumentSchema>(row)
				.map(|schema| schema.schema.clone());
			// the value the file is written as, and what the row reads under
			// the patch removed
			world.entity_mut(row).insert(RecordDefault(value.clone()));
			let id = SeedFile::record_id(&path);
			world.entity_mut(row).run_async_local(
				async move |entity: AsyncEntity| -> Result {
					UserSaveFailed::raising(&entity, async {
						match commits {
							FileCommits::Here => {
								SeedFile::commit(entity.clone()).await?;
							}
							#[cfg(feature = "json")]
							FileCommits::Origin(client) => {
								let Some(schema) = schema else {
									bevybail!(
										"`{path}` declares no schema to commit \
									 under"
									);
								};
								client
									.commit_file(&FileCommit {
										path: path.clone(),
										document: SeedDocument::new(
											schema, value,
										),
										create: false,
									})
									.await?;
							}
						}
						let resolved = PackageCollections::of(&entity).await?;
						resolved.records.revert(&id).await?;
						entity
							.with_world(move |world, row| {
								LayeredRecord::read_again(world, row);
								Self::list(world, list);
							})
							.await
					})
					.await
				},
			);
			OK
		});
	}

	/// Write the value of the list's open `row`, a file's or a record's, as
	/// the new file `name` of its folder, its fields' document its schema,
	/// then list again: a preset beside the package's others, a checkout
	/// change for its author to commit. The row keeps its edit, so nothing
	/// shown is lost before a compile lists the new file. Refused where the
	/// file is held.
	#[cfg(feature = "records")]
	fn commit_as(
		world: &mut World,
		commits: FileCommits,
		list: Entity,
		row: Entity,
		name: Rkey,
		field: Option<Entity>,
	) -> Result {
		let Some((Some(folder), Some(fields))) = world
			.get::<RecordRows>(list)
			.map(|rows| (rows.folder.clone(), rows.fields.clone()))
		else {
			bevybail!(
				"a list names its `folder` and their `fields` to commit a new \
				 file into"
			);
		};
		let Some(value) =
			world.get::<Record>(row).map(|record| record.value.clone())
		else {
			bevybail!("the open row of {list} holds no record to commit");
		};
		let path = folder.join(&FwdPath::new(format!("{name}.json"))?);
		let document =
			SeedDocument::new(ValueSchema::document(fields.fwd_path()?), value);
		let blob = match &commits {
			FileCommits::Here => world
				.with_state::<PackageFilesQuery, _>(|packages| {
					packages.resolve(list, &DocPath::from(path.clone()))
				})?
				.xsome(),
			#[cfg(feature = "json")]
			FileCommits::Origin(_) => None,
		};
		world.entity_mut(list).run_async_local(
			async move |entity: AsyncEntity| -> Result {
				match (commits, blob) {
					(FileCommits::Here, Some(blob)) => {
						SeedFile::write(&blob, &document, true).await?;
					}
					#[cfg(feature = "json")]
					(FileCommits::Origin(client), _) => {
						client
							.commit_file(&FileCommit {
								path,
								document,
								create: true,
							})
							.await?;
					}
					(FileCommits::Here, None) => {
						bevybail!("`{path}` resolved to no file to write")
					}
				}
				entity
					.with_world(move |world, list| {
						Self::empty_field(world, field);
						Self::list(world, list)
					})
					.await
			},
		);
		OK
	}

	/// Put the listed row a [`RevertRecord`] reaches back as upstream holds
	/// it ([`Records::revert`]).
	#[cfg(feature = "records")]
	pub(crate) fn revert(ev: On<RevertRecord>, mut commands: Commands) {
		let subject = ev.entity;
		commands.queue(move |world: &mut World| -> Result {
			let Some((list, Some(row))) = Self::list_of(world, subject) else {
				bevybail!("{subject} is bound to no listed row to revert");
			};
			let collection = world
				.get::<RecordRows>(list)
				.and_then(|rows| rows.collection.clone());
			let Some(id) = world
				.get::<RecordRow>(row)
				.and_then(|row| row.entry.record_id(collection.as_ref()))
			else {
				bevybail!("{subject} is bound to no record to revert");
			};
			world.entity_mut(row).run_async_local(
				async move |entity: AsyncEntity| -> Result {
					UserSaveFailed::raising(&entity, async {
						let resolved = PackageCollections::of(&entity).await?;
						resolved.records.revert(&id).await?;
						entity
							.with_world(move |world, row| {
								LayeredRecord::read_again(world, row);
								Self::list(world, list);
							})
							.await
					})
					.await
				},
			);
			OK
		});
	}
}

/// Where an author's commit of a list's files is written: here where its
/// package runs from their source, else through the source launch that
/// served the page ([`OriginRecords::commits`]), so a tab on the author's
/// local serve commits where they work.
enum FileCommits {
	/// This launch runs the package from its author's source.
	Here,
	/// The source launch serving the page writes it.
	#[cfg(feature = "records")]
	Origin(RecordsClient),
}

impl FileCommits {
	/// Where the list `list`'s author commits its files, `None` where
	/// nothing here commits them, a visitor's save a patch of theirs.
	fn of(world: &mut World, list: Entity) -> Option<Self> {
		let source = world.with_state::<LinkedPackageQuery, _>(|linked| {
			linked
				.get(list)
				.is_ok_and(|linked| linked.is_source_launch())
		});
		if source {
			return Some(Self::Here);
		}
		cfg_if! {
			if #[cfg(feature = "records")] {
				world
					.get_resource::<OriginRecords>()
					.and_then(OriginRecords::commits)
					.cloned()
					.map(Self::Origin)
			} else {
				None
			}
		}
	}
}

/// A listed file as a value of the fields it declares.
struct FileValue {
	/// Its fields, read with no resolver.
	schema: ValueSchema,
	/// The document whose fields they are, `None` for a file declaring its
	/// own.
	prefab: Option<Arc<InstancePrefab>>,
	/// What the file holds, completed over its fields' defaults, as its row
	/// reads it.
	value: Value,
}

impl FileValue {
	/// The document the file at `path` of the package `entity` is under
	/// holds.
	async fn document(
		entity: &AsyncEntity,
		path: &FwdPath,
	) -> Result<SeedDocument> {
		let document = DocPath::from(path.clone());
		let blob = entity
			.with_state::<PackageFilesQuery, _>(move |entity, packages| {
				packages.resolve(entity, &document)
			})
			.await??;
		SeedFile::decode(path, blob.get().await?)
	}

	/// The file at `path` of the package `entity` is under, its fields
	/// loaded.
	async fn read(entity: &AsyncEntity, path: &FwdPath) -> Result<Self> {
		let SeedDocument { schema, value } =
			Self::document(entity, path).await?;
		let ValueSchema::Ref(SchemaRef::Document(document)) = &schema else {
			return Self {
				schema,
				prefab: None,
				value,
			}
			.xok();
		};
		let linked = entity
			.with_state::<LinkedPackageQuery, _>(|entity, linked| {
				linked.get(entity)
			})
			.await??;
		let prefab = linked.prefab(&entity.world(), document).await?;
		let schema = entity
			.world()
			.with({
				let prefab = prefab.clone();
				move |world: &mut World| {
					prefab
						.fields(&world.get_resource_or_init::<SchemaRegistry>())
				}
			})
			.await?;
		let mut file = Self {
			schema,
			prefab: Some(prefab),
			value: Value::Null,
		};
		file.value = file.complete(entity, path, value).await?;
		file.xok()
	}

	/// `value` of the file at `path` completed over its fields' defaults.
	async fn complete(
		&self,
		entity: &AsyncEntity,
		path: &FwdPath,
		value: Value,
	) -> Result<Value> {
		match &self.prefab {
			Some(prefab) => {
				prefab
					.complete_design(
						&entity.world(),
						format!("`{path}`"),
						Some(value),
					)
					.await
			}
			None => value.xok(),
		}
	}
}

#[cfg(all(test, feature = "records", feature = "compile", feature = "bsx"))]
mod test {
	use super::super::inline_record::test::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A user's swatches, keyed by their name.
	const SWATCH: &str = "org.beet.beetmania.swatch";

	/// The swatch's fields.
	const FIELDS: &str = r#"<StringField name="hue" default="red"/><I64Field name="size" default=3/>"#;

	/// The folder of the package's swatches beside the user's, each
	/// editable in a draft, the open one bound into an editor.
	const ENTRY: &str = r#"<main>
	<Collection name="org.beet.beetmania.swatch" key="any" fields="design/Swatch.bsx"/>
	<section {Draft}>
		<ul bx:ref="swatches" {RecordRows{folder:"design/swatch", collection:"org.beet.beetmania.swatch", fields:"design/Swatch.bsx"}}>
			<template><li>{$record:hue}</li></template>
		</ul>
		<p {RecordRef($entity:swatches)}>{$record:hue}</p>
	</section>
</main>"#;

	/// A published swatch file of `hue`.
	fn swatch_file(hue: &str) -> String {
		format!(
			r#"{{"schema":{{"Ref":{{"Document":"design/Swatch.bsx"}}}},"value":{{"hue":"{hue}","size":3}}}}"#
		)
	}

	/// The swatches booted on `device`, the package's `blue` and `green`
	/// beside a note of other fields, which the folder leaves out.
	async fn boot_swatches(device: &Device) -> World {
		let blue = swatch_file("blue");
		let green = swatch_file("green");
		boot(
			&[
				("main.bsx", ENTRY),
				("design/Swatch.bsx", FIELDS),
				("design/Note.bsx", r#"<StringField name="text"/>"#),
				("design/swatch/blue.json", &blue),
				("design/swatch/green.json", &green),
				(
					"design/swatch/note.json",
					r#"{"schema":{"Ref":{"Document":"design/Note.bsx"}},"value":{"text":"hi"}}"#,
				),
			],
			device,
		)
		.await
	}

	/// The swatches booted on `device` for a page at `query`, the list's
	/// `swatch` param naming its open row, else `blue`, as a router captures
	/// it.
	async fn boot_swatches_at(device: &Device, query: &str) -> World {
		boot_swatches_over(TableStore::new(device.0.clone()), query).await
	}

	/// [`boot_swatches_at`], the user's records in `tables`.
	async fn boot_swatches_over(tables: TableStore, query: &str) -> World {
		let entry = ENTRY.replace(
			r#"fields:"design/Swatch.bsx"}}"#,
			r#"fields:"design/Swatch.bsx", select:"swatch", open:"blue"}}"#,
		);
		let blue = swatch_file("blue");
		let params = RequestParams::parse_query(query);
		let mut world = unsettled_with(
			&[
				("main.bsx", &entry),
				("design/Swatch.bsx", FIELDS),
				("design/swatch/blue.json", &blue),
			],
			(UserTableStore, tables),
			move |world| {
				world.add_observer(
					move |ev: On<Insert<RecordRows>>,
					      mut rows: Query<&mut RecordRows>| {
						if let Ok(mut rows) = rows.get_mut(ev.entity) {
							rows.set_request(Some(params.clone()));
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

	/// A list whose page is let go of as its rows change, ie by a sign out,
	/// is left to go.
	#[beet_core::test]
	async fn a_list_let_go_of_is_not_reconciled() {
		let mut world = boot_swatches(&Device::default()).await;
		rows(&mut world).len().xpect_eq(2);
		let list = list(&mut world);
		let listing = world.get::<RecordRows>(list).unwrap().clone();
		world.commands().entity(list).despawn();
		// both rows are gone from the listing, and from the world
		RecordRows::reconcile(
			&mut world,
			list,
			&listing,
			Vec::new(),
			None,
			&default(),
		)
		.unwrap();
		world.get_entity(list).is_err().xpect_true();
	}

	/// Each row's name, mark and what it shows, in list order.
	fn rows(world: &mut World) -> Vec<(String, RowMark, Value)> {
		let list = list(world);
		world
			.get::<Children>(list)
			.unwrap()
			.iter()
			.filter_map(|child| {
				let row = world.get::<RecordRow>(child)?;
				(
					row.name.to_string(),
					*world.get::<RowMark>(child)?,
					world
						.get::<Record>(child)
						.map(|record| record.value["hue"].clone())
						.unwrap_or_default(),
				)
					.xsome()
			})
			.collect()
	}

	fn list(world: &mut World) -> Entity {
		world.query_once::<(Entity, &RecordRows)>()[0].0
	}

	fn row(world: &mut World, name: &str) -> Entity {
		world
			.query_once::<(Entity, &RecordRow)>()
			.into_iter()
			.find(|(_, row)| row.name == name)
			.unwrap_or_else(|| panic!("no row `{name}`"))
			.0
	}

	/// The editor bound to the list.
	fn editor(world: &mut World) -> Entity {
		let list = list(world);
		world
			.query_once::<(Entity, &RecordRef)>()
			.into_iter()
			.find(|(entity, _)| *entity != list)
			.unwrap()
			.0
	}

	/// The hue the editor shows.
	fn edited(world: &mut World) -> Value {
		let editor = editor(world);
		let record = world.get::<RecordRef>(editor).unwrap().record();
		world.get::<Record>(record).unwrap().value["hue"].clone()
	}

	async fn open(world: &mut World, name: &str) {
		let row = row(world, name);
		world
			.entity_mut(row)
			.trigger(|entity| OpenRecord { entity });
		settle(world).await;
	}

	async fn set_hue(world: &mut World, name: &str, hue: &str) {
		let row = row(world, name);
		world
			.get_mut::<Record>(row)
			.unwrap()
			.value
			.set_path(&[FieldSegment::key("hue")], hue)
			.unwrap();
		settle(world).await;
	}

	fn swatch(key: &str) -> RecordId {
		RecordId::named(Nsid::parse(SWATCH).unwrap(), Rkey::parse(key).unwrap())
	}

	/// The user's records of `device`.
	fn user_records(device: &Device) -> Records {
		Records::user(TableStore::new(device.0.clone()))
			.with_collection(Nsid::parse(SWATCH).unwrap(), Owner::User)
	}

	async fn stored(device: &Device, id: &RecordId) -> Option<Value> {
		user_records(device).stored(id).await.unwrap()
	}

	async fn plant(device: &Device, key: &str, hue: &str) {
		user_records(device)
			.put(&swatch(key), value!({ "hue": hue, "size": 3 }))
			.await
			.unwrap();
	}

	/// The folder's files of its fields beside the user's records, each
	/// marked where it lives, the list loading until they land.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn lists_files_beside_records_each_marked() {
		let device = Device::default();
		plant(&device, "coral", "pink").await;
		let mut world = boot_swatches(&device).await;
		rows(&mut world).xpect_eq(vec![
			("blue".into(), RowMark::Upstream, Value::str("blue")),
			("green".into(), RowMark::Upstream, Value::str("green")),
			("coral".into(), RowMark::Created, Value::str("pink")),
		]);
		// listed, so a surface may paint it
		let list = list(&mut world);
		world.entity(list).contains::<Loading>().xpect_false();
	}

	/// A record written around an open page, ie by another tab, is listed and
	/// one removed there leaves, with no reload, once the page is told
	/// ([`SceneLayers::refresh`]).
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_record_written_elsewhere_is_listed() {
		let device = Device::default();
		let mut world = boot_swatches(&device).await;
		let created = |world: &mut World| {
			rows(world)
				.into_iter()
				.filter(|(_, mark, _)| *mark == RowMark::Created)
				.map(|(name, _, hue)| (name, hue))
				.collect::<Vec<_>>()
		};
		created(&mut world).xpect_empty();

		plant(&device, "plum", "purple").await;
		SceneLayers::refresh(&mut world);
		settle(&mut world).await;
		created(&mut world)
			.xpect_eq(vec![("plum".into(), Value::str("purple"))]);

		user_records(&device).remove(&swatch("plum")).await.unwrap();
		SceneLayers::refresh(&mut world);
		settle(&mut world).await;
		created(&mut world).xpect_empty();
	}

	/// A record new to an open list joins it where its key stands, and a
	/// reversed list reads the other way.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_new_record_joins_in_its_place() {
		let device = Device::default();
		let mut world = boot_swatches(&device).await;
		let created = |world: &mut World| {
			rows(world)
				.into_iter()
				.filter(|(_, mark, _)| *mark == RowMark::Created)
				.map(|(name, _, _)| name)
				.collect::<Vec<_>>()
		};
		for (name, listed) in [
			("plum", vec!["plum"]),
			("apple", vec!["apple", "plum"]),
			("mint", vec!["apple", "mint", "plum"]),
		] {
			plant(&device, name, "purple").await;
			SceneLayers::refresh(&mut world);
			settle(&mut world).await;
			created(&mut world).xpect_eq(listed);
		}
		for mut list in world.query::<&mut RecordRows>().iter_mut(&mut world) {
			list.reversed = true;
		}
		SceneLayers::refresh(&mut world);
		settle(&mut world).await;
		created(&mut world).xpect_eq(vec!["plum", "mint", "apple"]);
	}

	/// A row renders as its template's content, so its mark's class lands
	/// on the `<li>` it shows as, where a rule reaches it, and follows the
	/// row as it is opened.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_rows_element_carries_its_mark() {
		let device = Device::default();
		plant(&device, "coral", "pink").await;
		let mut world = boot_swatches(&device).await;
		let classes = |world: &mut World, name: &str| {
			let row = row(world, name);
			let item = world.get::<Children>(row).unwrap()[0];
			world
				.get::<Classes>(item)
				.map(|classes| {
					classes
						.iter()
						.map(|class| class.as_selector().to_string())
						.collect::<Vec<_>>()
						.join(" ")
				})
				.unwrap_or_default()
		};
		classes(&mut world, "blue").xpect_contains("record-upstream");
		classes(&mut world, "coral").xpect_contains("record-created");
		open(&mut world, "blue").await;
		classes(&mut world, "blue").xpect_contains("record-open");
	}

	/// A list naming a row to `open` opens it unasked, the editor beside it
	/// bound to that row's record.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn opens_its_named_row_unasked() {
		let device = Device::default();
		let entry = ENTRY.replace(
			r#"fields:"design/Swatch.bsx"}}"#,
			r#"fields:"design/Swatch.bsx", open:"green"}}"#,
		);
		let green = swatch_file("green");
		let mut world = boot(
			&[
				("main.bsx", &entry),
				("design/Swatch.bsx", FIELDS),
				("design/swatch/green.json", &green),
			],
			&device,
		)
		.await;
		edited(&mut world).xpect_eq(Value::str("green"));
		let green = row(&mut world, "green");
		world.entity(green).contains::<OpenRow>().xpect_true();
	}

	/// An editor bound to a file row reads its fields' schema, the one the
	/// file names by document, so a generated form edits it.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_open_file_row_resolves_its_fields() {
		let device = Device::default();
		let mut world = boot_swatches(&device).await;
		open(&mut world, "blue").await;
		let editor = editor(&mut world);
		world
			.run_system_once(move |records: RecordQuery| {
				records.field_schema(editor, &FieldRef::default())
			})
			.unwrap()
			.and_then(|schema| match schema {
				ValueSchema::Struct(schema) => schema
					.fields
					.iter()
					.map(|field| field.key.to_string())
					.collect::<Vec<_>>()
					.xsome(),
				_ => None,
			})
			.xpect_eq(Some(vec!["hue".to_string(), "size".to_string()]));
	}

	/// A field of a file whose shape is named by its def id reads that
	/// shape's fields, so a generated form edits them too.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_open_file_row_resolves_a_shape_by_its_id() {
		let device = Device::default();
		let entry = format!(
			r#"<SchemaDef name="org.beet.beetmania.paint#tone" document="design/Tone.bsx"/>
{ENTRY}"#
		);
		let fields = format!(
			r#"{FIELDS}<SchemaField name="tone" schema="org.beet.beetmania.paint#tone"/>"#
		);
		let blue = r#"{"schema":{"Ref":{"Document":"design/Swatch.bsx"}},"value":{"hue":"blue","size":3,"tone":{"depth":7}}}"#;
		let mut world = boot(
			&[
				("main.bsx", &entry),
				("design/Swatch.bsx", &fields),
				("design/Tone.bsx", r#"<I64Field name="depth" default=5/>"#),
				("design/swatch/blue.json", blue),
			],
			&device,
		)
		.await;
		open(&mut world, "blue").await;
		let keys = |schema: Option<ValueSchema>| match schema {
			Some(ValueSchema::Struct(schema)) => schema
				.fields
				.iter()
				.map(|field| field.key.to_string())
				.collect::<Vec<_>>(),
			_ => default(),
		};
		// a form is handed the reference and follows it
		let editor = editor(&mut world);
		world
			.run_system_once(
				move |records: RecordQuery, schemas: Res<SchemaRegistry>| {
					records
						.field_schema(editor, &FieldRef::new("tone"))
						.unwrap()
						.resolve(
							SchemaResolver::default().with_schemas(&schemas),
						)
						.unwrap()
				},
			)
			.unwrap()
			.xmap(Some)
			.xmap(keys)
			.xpect_eq(vec!["depth".to_string()]);

		// the file's own fields hold the shape whole, with no resolver
		let list = list(&mut world);
		let file = world
			.run_async_local_then(async move |world| {
				super::FileValue::read(
					&world.entity(list),
					&fwd_path!("design/swatch/blue.json"),
				)
				.await
			})
			.await
			.unwrap();
		let ValueSchema::Struct(fields) = file.schema else {
			panic!("the file declares named fields");
		};
		fields
			.fields
			.into_iter()
			.find(|field| field.key == "tone")
			.map(|field| field.schema)
			.xmap(keys)
			.xpect_eq(vec!["depth".to_string()]);
	}

	/// Open binds a row into the editor, whose edit the row shows marked
	/// unsaved; switching rows keeps each edit, a save of a file is a patch
	/// over it, marked changed, and a revert removes it.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn opens_edits_saves_and_reverts_a_file() {
		let device = Device::default();
		let mut world = boot_swatches(&device).await;
		open(&mut world, "blue").await;
		edited(&mut world).xpect_eq(Value::str("blue"));
		let blue = row(&mut world, "blue");
		world.entity(blue).contains::<OpenRow>().xpect_true();

		set_hue(&mut world, "blue", "navy").await;
		world.entity(blue).contains::<UnsavedRecord>().xpect_true();
		// two rows mid-edit at once
		open(&mut world, "green").await;
		set_hue(&mut world, "green", "lime").await;
		edited(&mut world).xpect_eq(Value::str("lime"));
		world.entity(blue).contains::<OpenRow>().xpect_false();
		rows(&mut world)[0].2.clone().xpect_eq(Value::str("navy"));
		let file = SeedFile::record_id(&fwd_path!("design/swatch/blue.json"));
		stored(&device, &file).await.xpect_none();

		let section = world.query_once::<(Entity, &Draft)>()[0].0;
		world
			.entity_mut(section)
			.trigger(|entity| SaveDraft { entity });
		settle(&mut world).await;
		rows(&mut world)[0].1.xpect_eq(RowMark::Changed);
		stored(&device, &file)
			.await
			.unwrap()
			.xpect_eq(value!({ "hue": "navy" }));

		open(&mut world, "blue").await;
		let editor = editor(&mut world);
		world
			.entity_mut(editor)
			.trigger(|entity| RevertRecord { entity });
		settle(&mut world).await;
		stored(&device, &file).await.xpect_none();
		rows(&mut world)[0].xpect_eq((
			"blue".into(),
			RowMark::Upstream,
			Value::str("blue"),
		));
	}

	/// Save as creates a record of the user's from a file's edit, never over
	/// one held, and opens it, the file left as published.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn saves_a_file_as_a_record() {
		let device = Device::default();
		plant(&device, "coral", "pink").await;
		let mut world = boot_swatches(&device).await;
		open(&mut world, "blue").await;
		set_hue(&mut world, "blue", "navy").await;
		let editor = editor(&mut world);
		// an overwrite refused, the edit kept
		world.entity_mut(editor).trigger(|entity| SaveRecordAs {
			entity,
			key: Some(Rkey::parse("coral").unwrap()),
		});
		settle(&mut world).await;
		stored(&device, &swatch("coral"))
			.await
			.unwrap()
			.xpect_eq(value!({ "hue": "pink", "size": 3 }));
		edited(&mut world).xpect_eq(Value::str("navy"));

		world.entity_mut(editor).trigger(|entity| SaveRecordAs {
			entity,
			key: Some(Rkey::parse("navy").unwrap()),
		});
		settle(&mut world).await;
		stored(&device, &swatch("navy"))
			.await
			.unwrap()
			.xpect_eq(value!({ "hue": "navy", "size": 3 }));
		edited(&mut world).xpect_eq(Value::str("navy"));
		let opened = row(&mut world, "navy");
		world.entity(opened).contains::<OpenRow>().xpect_true();
		rows(&mut world)[0].xpect_eq((
			"blue".into(),
			RowMark::Upstream,
			Value::str("blue"),
		));
	}

	/// A verb naming no key takes the name its list's name field holds, the
	/// nearest legal key to the text typed, and empties the field once it
	/// lands: a save as, then a rename of what it saved.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_name_field_names_the_next_verb() {
		let device = Device::default();
		let mut world = boot_swatches(&device).await;
		open(&mut world, "blue").await;
		set_hue(&mut world, "blue", "navy").await;
		let editor = editor(&mut world);
		let list = list(&mut world);
		let field = world
			.spawn((RecordNameField, RecordRef(list), Value::str("deep navy")))
			.id();
		world
			.entity_mut(editor)
			.trigger(|entity| SaveRecordAs { entity, key: None });
		settle(&mut world).await;
		stored(&device, &swatch("deep-navy"))
			.await
			.unwrap()
			.xpect_eq(value!({ "hue": "navy", "size": 3 }));
		world
			.get::<Value>(field)
			.unwrap()
			.clone()
			.xpect_eq(Value::str(""));

		world.entity_mut(field).insert(Value::str("midnight"));
		world
			.entity_mut(editor)
			.trigger(|entity| RenameRecord { entity, key: None });
		settle(&mut world).await;
		stored(&device, &swatch("deep-navy")).await.xpect_none();
		stored(&device, &swatch("midnight")).await.xpect_some();
		world
			.get::<Value>(field)
			.unwrap()
			.clone()
			.xpect_eq(Value::str(""));
	}

	/// A rename moves a record to its new key in one apply, keeping it open,
	/// and refuses a key held or illegal, naming the nearest legal one.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn renames_a_record() {
		let device = Device::default();
		plant(&device, "coral", "pink").await;
		plant(&device, "other", "teal").await;
		let mut world = boot_swatches(&device).await;
		open(&mut world, "coral").await;
		let editor = editor(&mut world);
		world.entity_mut(editor).trigger(|entity| RenameRecord {
			entity,
			key: Some(Rkey::parse("other").unwrap()),
		});
		settle(&mut world).await;
		stored(&device, &swatch("coral")).await.xpect_some();

		world.entity_mut(editor).trigger(|entity| RenameRecord {
			entity,
			key: Some(Rkey::parse("rose").unwrap()),
		});
		settle(&mut world).await;
		stored(&device, &swatch("coral")).await.xpect_none();
		stored(&device, &swatch("rose"))
			.await
			.unwrap()
			.xpect_eq(value!({ "hue": "pink", "size": 3 }));
		let opened = row(&mut world, "rose");
		world.entity(opened).contains::<OpenRow>().xpect_true();
		edited(&mut world).xpect_eq(Value::str("pink"));
		Rkey::parse("my rose")
			.unwrap_err()
			.to_string()
			.xpect_contains("`my-rose` is legal");
	}

	/// A listing that reads a rename before its writer hears it landed keeps
	/// the record open, so a verb of its editor acts on it at once.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_listing_within_a_rename_keeps_it_open() {
		let device = Device::default();
		plant(&device, "coral", "pink").await;
		let tables = FaultyTableStore::new(device.0.clone());
		let mut world =
			boot_swatches_over(TableStore::new(tables.clone()), "").await;
		open(&mut world, "coral").await;
		let (editor, list) = (editor(&mut world), list(&mut world));
		let answer = tables.answer_late(TableOp::Apply);
		world.entity_mut(editor).trigger(|entity| RenameRecord {
			entity,
			key: Some(Rkey::parse("rose").unwrap()),
		});
		let mut is_listed = false;
		for _ in 0..100 {
			world.update_local();
			async_ext::yield_now().await;
			if stored(&device, &swatch("rose")).await.is_some() && !is_listed {
				RecordRows::list(&mut world, list);
				is_listed = true;
			}
		}
		let renamed = row(&mut world, "rose");
		world
			.get::<RecordRef>(editor)
			.unwrap()
			.record()
			.xpect_eq(renamed);
		world.entity(renamed).contains::<OpenRow>().xpect_true();

		drop(answer);
		settle(&mut world).await;
		world
			.entity_mut(editor)
			.trigger(|entity| DeleteRecord { entity });
		settle(&mut world).await;
		stored(&device, &swatch("rose")).await.xpect_none();
	}

	/// A record opened while another is renamed stays open, and a rename that
	/// has ended moves no record opened under its first key since.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_rename_moves_the_record_it_found_open_alone() {
		let device = Device::default();
		plant(&device, "coral", "pink").await;
		let tables = FaultyTableStore::new(device.0.clone());
		let mut world =
			boot_swatches_over(TableStore::new(tables.clone()), "").await;
		let rename = |world: &mut World| {
			let editor = editor(world);
			world.entity_mut(editor).trigger(|entity| RenameRecord {
				entity,
				key: Some(Rkey::parse("rose").unwrap()),
			});
		};
		open(&mut world, "coral").await;
		let answer = tables.answer_late(TableOp::Apply);
		rename(&mut world);
		for _ in 0..50 {
			world.update_local();
			async_ext::yield_now().await;
		}
		let blue = row(&mut world, "blue");
		world
			.entity_mut(blue)
			.trigger(|entity| OpenRecord { entity });
		drop(answer);
		settle(&mut world).await;
		world.entity(blue).contains::<OpenRow>().xpect_true();
		edited(&mut world).xpect_eq(Value::str("blue"));

		user_records(&device).remove(&swatch("rose")).await.unwrap();
		plant(&device, "coral", "pink").await;
		let list = list(&mut world);
		RecordRows::list(&mut world, list);
		settle(&mut world).await;
		open(&mut world, "coral").await;
		rename(&mut world);
		settle(&mut world).await;
		plant(&device, "coral", "red").await;
		RecordRows::list(&mut world, list);
		settle(&mut world).await;
		open(&mut world, "coral").await;
		user_records(&device)
			.remove(&swatch("coral"))
			.await
			.unwrap();
		RecordRows::list(&mut world, list);
		settle(&mut world).await;
		let rose = row(&mut world, "rose");
		world.entity(rose).contains::<OpenRow>().xpect_false();
	}

	/// A list read before an edit of one of its records landed, and answered
	/// after, never takes the edit back.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_list_read_before_an_edit_landed_keeps_it() {
		let device = Device::default();
		plant(&device, "coral", "pink").await;
		let tables = FaultyTableStore::new(device.0.clone());
		// with no draft, an edit is sent as it is made
		let mut world = try_boot(
			&[
				("main.bsx", &ENTRY.replace(" {Draft}", "")),
				("design/Swatch.bsx", FIELDS),
				("design/swatch/blue.json", &swatch_file("blue")),
			],
			(UserTableStore, TableStore::new(tables.clone())),
		)
		.await
		.unwrap();
		let (coral, list) = (row(&mut world, "coral"), list(&mut world));
		// until one more `op` was asked of the tables
		let until = async |world: &mut World, op: TableOp, before: usize| {
			while tables.calls(op) == before {
				world.update_local();
				async_ext::yield_now().await;
			}
		};
		// the edit alone is held, the list reading the same tables
		let (land, landing) = async_channel::bounded::<()>(1);
		tables.race(async move {
			landing.recv().await.ok();
		});
		let edits = tables.calls(TableOp::Apply);
		world
			.get_mut::<Record>(coral)
			.unwrap()
			.value
			.set_path(&[FieldSegment::key("hue")], "red")
			.unwrap();
		until(&mut world, TableOp::Apply, edits).await;
		let late = tables.answer_late(TableOp::Scan);
		let scans = tables.calls(TableOp::Scan);
		RecordRows::list(&mut world, list);
		until(&mut world, TableOp::Scan, scans).await;
		drop(land);
		while stored(&device, &swatch("coral")).await.unwrap()["hue"]
			!= Value::str("red")
		{
			world.update_local();
			async_ext::yield_now().await;
		}
		drop(late);
		settle(&mut world).await;
		world.get::<Record>(coral).unwrap().value["hue"]
			.clone()
			.xpect_eq(Value::str("red"));
	}

	/// A delete removes a record and announces what undoes it, a create
	/// under the same key and value, from the list, which outlives the row
	/// that asked; a published file is never deleted.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn deletes_and_undoes() {
		let device = Device::default();
		plant(&device, "coral", "pink").await;
		let mut world = boot_swatches(&device).await;
		let deleted = Store::<Vec<RecordDeleted>>::default();
		world.add_observer(move |ev: On<RecordDeleted>| {
			deleted.push(ev.event().clone());
		});
		let coral = row(&mut world, "coral");
		world
			.entity_mut(coral)
			.trigger(|entity| DeleteRecord { entity });
		settle(&mut world).await;
		stored(&device, &swatch("coral")).await.xpect_none();
		rows(&mut world).len().xpect_eq(2);
		let undo = deleted.get()[0].clone();
		undo.key.as_str().xpect_eq("coral");
		// the row that asked is gone, so the undo is the list's
		undo.entity.xpect_eq(list(&mut world));

		world
			.entity_mut(undo.entity)
			.trigger(|entity| RestoreRecord {
				entity,
				collection: undo.collection,
				key: undo.key,
				value: undo.value,
			});
		settle(&mut world).await;
		rows(&mut world)[2].clone().xpect_eq((
			"coral".into(),
			RowMark::Created,
			Value::str("pink"),
		));

		let blue = row(&mut world, "blue");
		world
			.entity_mut(blue)
			.trigger(|entity| DeleteRecord { entity });
		settle(&mut world).await;
		rows(&mut world).len().xpect_eq(3);
	}

	/// A list whose rows are its page's own content opens none it creates and
	/// announces none it deletes.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn content_rows_are_neither_opened_nor_announced() {
		let device = Device::default();
		let mut world = boot_swatches(&device).await;
		let deleted = Store::<Vec<RecordDeleted>>::default();
		world.add_observer(move |ev: On<RecordDeleted>| {
			deleted.push(ev.event().clone());
		});
		let list = list(&mut world);
		world
			.entity_mut(list)
			.insert(ContentRows)
			.trigger(|entity| CreateRecord {
				entity,
				collection: Nsid::parse(SWATCH).unwrap(),
				value: value!({ "hue": "pink", "size": 3 }),
				key: Some(Rkey::parse("coral").unwrap()),
			});
		settle(&mut world).await;
		let coral = row(&mut world, "coral");
		world.entity(coral).contains::<OpenRow>().xpect_false();
		world
			.entity_mut(coral)
			.trigger(|entity| DeleteRecord { entity });
		settle(&mut world).await;
		rows(&mut world).len().xpect_eq(2);
		deleted.get().len().xpect_eq(0);
	}

	/// REGRESSION: a delete ran on the row it deletes, so another listing
	/// landing first, ie of a record created as this one is deleted, despawned
	/// the row and cancelled what was left of it.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_delete_outlives_its_row() {
		let device = Device::default();
		plant(&device, "coral", "pink").await;
		let mut world = boot_swatches(&device).await;
		let deleted = Store::<Vec<RecordDeleted>>::default();
		world.add_observer(move |ev: On<RecordDeleted>| {
			deleted.push(ev.event().clone());
		});
		let coral = row(&mut world, "coral");
		world
			.entity_mut(coral)
			.trigger(|entity| DeleteRecord { entity });
		world.flush();
		world.entity_mut(coral).despawn();
		settle(&mut world).await;
		stored(&device, &swatch("coral")).await.xpect_none();
		deleted.get()[0].key.as_str().xpect_eq("coral");
	}

	/// A page built for a url naming a row opens it, the url's edit laid into
	/// its draft unsaved, and the row bound to the url by its name, its
	/// edits encoded from its saved value.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn the_url_opens_a_row_and_its_unsaved_edit() {
		let device = Device::default();
		plant(&device, "coral", "pink").await;
		let mut world = boot_swatches_at(&device, "swatch=blue&hue=navy").await;
		let blue = row(&mut world, "blue");
		world.entity(blue).contains::<OpenRow>().xpect_true();
		world.entity(blue).contains::<UnsavedRecord>().xpect_true();
		edited(&mut world).xpect_eq(Value::str("navy"));
		let file = SeedFile::record_id(&fwd_path!("design/swatch/blue.json"));
		stored(&device, &file).await.xpect_none();
		let binding = world.get::<RecordParamsBinding>(blue).unwrap();
		binding.selected.clone().xpect_eq(Some("blue".into()));
		binding.base["hue"].clone().xpect_eq(Value::str("blue"));

		// another row opened is bound in its place
		open(&mut world, "coral").await;
		world
			.entity(blue)
			.contains::<RecordParamsBinding>()
			.xpect_false();
		let coral = row(&mut world, "coral");
		world
			.get::<RecordParamsBinding>(coral)
			.unwrap()
			.selected
			.clone()
			.xpect_eq(Some("coral".into()));
		rows(&mut world)[0].2.clone().xpect_eq(Value::str("navy"));
	}

	/// A store that does not answer as the page opens leaves the url's edit
	/// for the listing made once it does, and the row it marked unreachable
	/// is read again then.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_store_that_answers_again_mends_the_list() {
		let tables = FaultyTableStore::new(InMemoryTableStore::new())
			.with_fault(TableOp::Get, TableFault::Unavailable);
		let mut world = boot_swatches_over(
			TableStore::new(tables.clone()),
			"swatch=blue&hue=navy",
		)
		.await;
		let list = list(&mut world);
		let blue = row(&mut world, "blue");
		world.entity(list).contains::<Loading>().xpect_false();
		world.entity(blue).contains::<OpenRow>().xpect_false();
		world
			.get::<RecordFailure>(blue)
			.map(|failure| failure.kind)
			.xpect_eq(Some(RecordFailureKind::Unreachable));
		RaisedErrors::take().is_empty().xpect_false();

		tables.set_fault(TableOp::Get, None);
		SceneLayers::refresh(&mut world);
		settle(&mut world).await;
		world.entity(blue).contains::<RecordFailure>().xpect_false();
		world
			.resource::<RecordFailures>()
			.found()
			.is_empty()
			.xpect_true();
		world.entity(blue).contains::<OpenRow>().xpect_true();
		edited(&mut world).xpect_eq(Value::str("navy"));

		// one failing later marks its row, until it answers
		for fault in [Some(TableFault::Unavailable), None] {
			tables.set_fault(TableOp::Get, fault);
			SceneLayers::refresh(&mut world);
			settle(&mut world).await;
			world
				.entity(blue)
				.contains::<RecordFailure>()
				.xpect_eq(fault.is_some());
		}
		RaisedErrors::take().is_empty().xpect_false();
		edited(&mut world).xpect_eq(Value::str("navy"));
	}

	/// A listing overtaken by a later one leaves the page waiting on that.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_overtaken_listing_ends_no_wait() {
		let mut world = boot_swatches(&Device::default()).await;
		let list = list(&mut world);
		let latest = *world.get::<RowsListed>(list).unwrap();
		world.entity_mut(list).insert(Loading::Pending);
		for (generation, waits) in
			[(RowsListed::default(), true), (latest, false)]
		{
			world
				.run_async_local_then(async move |world| {
					RecordRows::end_loading(&world.entity(list), generation)
						.await
				})
				.await
				.unwrap();
			world.entity(list).contains::<Loading>().xpect_eq(waits);
		}
	}

	/// The way the url of the list is wrong, where it is.
	fn fault(world: &mut World) -> Option<RecordParamsFaultKind> {
		let list = list(world);
		world.get::<RecordParamsFault>(list).map(|fault| fault.kind)
	}

	/// A url naming a record its user does not hold, as one shared by
	/// another user does, marks the list and invents no row, its edit laid
	/// over the row the list opens.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_url_naming_no_row_is_marked() {
		for (query, hue) in
			[("swatch=coral&hue=navy", "navy"), ("swatch=coral", "blue")]
		{
			let mut world = boot_swatches_at(&Device::default(), query).await;
			fault(&mut world).xpect_eq(Some(RecordParamsFaultKind::Missing));
			rows(&mut world).len().xpect_eq(1);
			edited(&mut world).xpect_eq(Value::str(hue));
			let list = list(&mut world);
			world.entity(list).contains::<Loading>().xpect_false();
		}
	}

	/// A share link, a url selecting no row, lays over the file the list
	/// opens as its package holds it, never over what its reader saved, and
	/// every row encodes one from that file.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_share_link_shows_the_shared_value() {
		let device = Device::default();
		plant(&device, "coral", "pink").await;
		user_records(&device)
			.put(
				&SeedFile::record_id(&fwd_path!("design/swatch/blue.json")),
				value!({ "hue": "navy" }),
			)
			.await
			.unwrap();
		let mut world = boot_swatches_at(&device, "size=5").await;
		fault(&mut world).xpect_none();
		edited(&mut world).xpect_eq(Value::str("blue"));
		let blue = row(&mut world, "blue");
		let binding = world.get::<RecordParamsBinding>(blue).unwrap();
		binding.base["hue"].clone().xpect_eq(Value::str("navy"));
		binding.defaults["hue"].clone().xpect_eq(Value::str("blue"));
		binding.is_shareable.xpect_true();

		open(&mut world, "coral").await;
		let coral = row(&mut world, "coral");
		world.get::<RecordParamsBinding>(coral).unwrap().defaults["hue"]
			.clone()
			.xpect_eq(Value::str("blue"));

		// a list opening no row has none to encode one from
		let open = list(&mut world);
		world.get_mut::<RecordRows>(open).unwrap().open = None;
		SceneLayers::refresh(&mut world);
		settle(&mut world).await;
		world
			.get::<RecordParamsBinding>(coral)
			.unwrap()
			.is_shareable
			.xpect_false();

		// with nothing to lay, the reader's own edit of the file is shown
		let mut world = boot_swatches_at(&device, "").await;
		edited(&mut world).xpect_eq(Value::str("navy"));
	}

	/// A record its collection's seed gives is upstream's until its user
	/// changes it, and reverts to the seed.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_seeded_record_is_marked_upstream() {
		let device = Device::default();
		let entry = ENTRY
			.replace(r#"key="any""#, r#"key="any" seed="design/seeds.json""#);
		let mut world = boot(
			&[
				("main.bsx", &entry),
				("design/Swatch.bsx", FIELDS),
				("design/swatch/blue.json", &swatch_file("blue")),
				(
					"design/seeds.json",
					r#"{"moss": {"hue": "olive", "size": 3}}"#,
				),
			],
			&device,
		)
		.await;
		let moss = |world: &mut World| {
			rows(world)
				.into_iter()
				.find(|(name, ..)| name == "moss")
				.map(|(_, mark, hue)| (mark, hue))
		};
		moss(&mut world)
			.xpect_eq(Some((RowMark::Upstream, Value::str("olive"))));
		open(&mut world, "moss").await;
		set_hue(&mut world, "moss", "lime").await;
		let editor = editor(&mut world);
		world
			.entity_mut(editor)
			.trigger(|entity| SaveDraft { entity });
		settle(&mut world).await;
		moss(&mut world).xpect_eq(Some((RowMark::Changed, Value::str("lime"))));
		let row = row(&mut world, "moss");
		world
			.entity_mut(row)
			.trigger(|entity| RevertRecord { entity });
		settle(&mut world).await;
		moss(&mut world)
			.xpect_eq(Some((RowMark::Upstream, Value::str("olive"))));
	}

	/// A url whose param does not read marks the list, its rows listed and
	/// the row it names open as saved.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_url_that_does_not_read_is_marked() {
		let mut world =
			boot_swatches_at(&Device::default(), "swatch=blue&size=wide").await;
		fault(&mut world).xpect_eq(Some(RecordParamsFaultKind::Malformed));
		let blue = row(&mut world, "blue");
		world.entity(blue).contains::<OpenRow>().xpect_true();
		world.entity(blue).contains::<UnsavedRecord>().xpect_false();
		let list = list(&mut world);
		world.entity(list).contains::<Loading>().xpect_false();
	}

	/// Its author's commit writes a file's edit into the package, the
	/// user's patch over it gone, and a record of the user's is refused.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn commits_a_file_as_its_authors() {
		let device = Device::default();
		plant(&device, "coral", "pink").await;
		let mut world = boot_swatches(&device).await;
		open(&mut world, "blue").await;
		set_hue(&mut world, "blue", "navy").await;
		let editor = editor(&mut world);
		world
			.entity_mut(editor)
			.trigger(|entity| CommitRecord { entity, name: None });
		settle(&mut world).await;
		let path = fwd_path!("design/swatch/blue.json");
		let bytes = PackageStore::get(&mut world)
			.unwrap()
			.get(&path)
			.await
			.unwrap();
		MediaBytes::new(MediaType::Json, bytes)
			.deserialize::<SeedDocument>()
			.unwrap()
			.value["hue"]
			.clone()
			.xpect_eq(Value::str("navy"));
		stored(&device, &SeedFile::record_id(&path))
			.await
			.xpect_none();
		rows(&mut world)[0].xpect_eq((
			"blue".into(),
			RowMark::Upstream,
			Value::str("navy"),
		));
		let blue = row(&mut world, "blue");
		world.entity(blue).contains::<UnsavedRecord>().xpect_false();

		open(&mut world, "coral").await;
		world
			.entity_mut(editor)
			.trigger(|entity| CommitRecord { entity, name: None });
		settle(&mut world).await;
		RaisedErrors::take()
			.xfmt_debug()
			.xpect_contains("saved rather than committed");
	}

	/// A named commit writes the open value as a new file of the folder, a
	/// record's as readily as a file's, its fields' document its schema,
	/// and refuses a name a file holds.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn commits_a_value_as_a_new_file() {
		let device = Device::default();
		plant(&device, "coral", "pink").await;
		let mut world = boot_swatches(&device).await;
		open(&mut world, "coral").await;
		let editor = editor(&mut world);
		world.entity_mut(editor).trigger(|entity| CommitRecord {
			entity,
			name: Some(Rkey::parse("rose").unwrap()),
		});
		settle(&mut world).await;
		let bytes = PackageStore::get(&mut world)
			.unwrap()
			.get(&fwd_path!("design/swatch/rose.json"))
			.await
			.unwrap();
		let document = MediaBytes::new(MediaType::Json, bytes)
			.deserialize::<SeedDocument>()
			.unwrap();
		document.value["hue"].clone().xpect_eq(Value::str("pink"));
		document
			.schema
			.xpect_eq(ValueSchema::document(fwd_path!("design/Swatch.bsx")));
		// the source kept as it was
		stored(&device, &swatch("coral"))
			.await
			.unwrap()
			.xpect_eq(value!({ "hue": "pink", "size": 3 }));

		world.entity_mut(editor).trigger(|entity| CommitRecord {
			entity,
			name: Some(Rkey::parse("blue").unwrap()),
		});
		settle(&mut world).await;
		RaisedErrors::take()
			.xfmt_debug()
			.xpect_contains("`design/swatch/blue.json` is held");
	}

	/// A collection whose layer fails to list marks the list and keeps its
	/// rows as last listed.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_failed_listing_marks_the_list_and_keeps_its_rows() {
		let device = Device::default();
		plant(&device, "coral", "pink").await;
		let mut world = boot_swatches(&device).await;
		// the device's store holding bytes that read as no table
		let broken = BlobStore::temp();
		broken
			.insert(&fwd_path!("@root.json"), "not json")
			.await
			.unwrap();
		let root = world.query_once::<(Entity, &UserTableStore)>()[0].0;
		world
			.entity_mut(root)
			.insert(JsonTableStore::over(broken).unwrap());
		let list = list(&mut world);
		RecordRows::list(&mut world, list);
		settle(&mut world).await;
		world.entity(list).contains::<RecordFailure>().xpect_true();
		rows(&mut world).len().xpect_eq(3);
	}
}
