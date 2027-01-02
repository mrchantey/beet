//! [`DocStore`]: a package's documents, read and written by path.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bytes::Bytes;

/// A package's documents as one tree of paths, whatever backs each folder of
/// it: a page, a board, a chat and an agent's context all read and write
/// through this, by a path and nothing else. A package's compiled documents
/// are read alone, a write to one refused naming what to do instead.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let store = DocStore::new(TableDocStore::temp());
/// let path = fwd_path!("notes/first");
/// let record = DocumentRecord::default().with(&Provenance::default())?;
/// store.create(&path, record).await?;
/// // read, change and write back, again where another writer came between
/// store.edit(&path, |record| {
/// 	record.remove(&Provenance::DEF)?;
/// 	record.insert(&Spilled::default())
/// }).await?;
/// let note = store.get::<Option<Provenance>>(&path).await?.unwrap();
/// note.value().xpect_none();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
///
/// - **Folders**, each perhaps with a store of its own
///   ([`with_folder`](Self::with_folder)). Paths and versions are the same on
///   either side of one, and it is opaque from above: listing the folder
///   holding it does not list what is within, nor any document the outer
///   store holds there, ie its seed.
/// - **Large components** are read whole wherever a `T` names them, and by
///   [`load`](Self::load) otherwise, fetched where they had spilled. A page
///   asked for components that never spill reads no blob.
/// - **Who may** is asked once by every read and write, of
///   [`DocRequest::check`], as the [`DocCaller`] this acts for.
/// - **A draft** is answered as any document is, its `draft` set
///   ([`DocMeta::draft`]): whoever shows it to somebody leaves it out.
#[derive(Clone, Component)]
pub struct DocStore {
	root: Arc<dyn DocProvider>,
	/// Each folder with a store of its own, by its path from the root.
	folders: Arc<BTreeMap<FwdPath, Arc<dyn DocProvider>>>,
	/// Who reads each of them, and the root where that is one.
	readers: Arc<BTreeMap<FwdPath, DocReaders>>,
	/// The root's own path in its package, empty for the package's.
	base: FwdPath,
	caller: DocCaller,
}

impl core::fmt::Debug for DocStore {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("DocStore")
			.field("root", &self.root.describe())
			.field("folders", &self.folders.keys().collect::<Vec<_>>())
			.field("caller", &self.caller)
			.finish()
	}
}

/// What backs a path, and the path from there.
struct DocPlace<'a> {
	/// The folder the provider is at, empty for the root's.
	folder: &'a FwdPath,
	provider: &'a Arc<dyn DocProvider>,
	path: FwdPath,
}

impl DocStore {
	/// How many blobs are read at once.
	const IN_FLIGHT: usize = 16;

	/// The documents `provider` backs, read and written as the package's own
	/// process.
	pub fn new(provider: impl DocProvider) -> Self {
		Self {
			root: Arc::new(provider),
			folders: default(),
			readers: default(),
			base: default(),
			caller: default(),
		}
	}

	/// With `store` backing the folder at `path`, and every folder `store`
	/// has a store for beneath it, each read by whom `store` says
	/// ([`with_readers`](Self::with_readers)), else by nobody.
	pub fn with_folder(mut self, path: FwdPath, store: DocStore) -> Self {
		let folders = Arc::make_mut(&mut self.folders);
		let readers = Arc::make_mut(&mut self.readers);
		for (within, provider) in store.folders.iter() {
			folders.insert(path.join(within), provider.clone());
		}
		readers.insert(path.clone(), default());
		for (within, read_by) in store.readers.iter() {
			readers.insert(path.join(within), read_by.clone());
		}
		folders.insert(path, store.root);
		self
	}

	/// The documents of a folder, those of no folder within it that has a
	/// store of its own read by `readers`.
	pub fn with_readers(mut self, readers: DocReaders) -> Self {
		Arc::make_mut(&mut self.readers).insert(default(), readers);
		self
	}

	/// Who reads the folder at `path`, `None` where no store of its own keeps
	/// it.
	pub fn readers(&self, path: &FwdPath) -> Option<&DocReaders> {
		self.readers.get(self.backing_folder(path).folder)
	}

	/// Whether `caller` may read what is beneath the folder at `path`, asked
	/// before anything of it is, so a refusal says nothing of what is there.
	pub fn may_read(&self, path: &FwdPath, caller: &DocCaller) -> bool {
		DocRequest {
			verb: DocVerb::Read,
			path,
			caller,
			readers: self.readers(path),
		}
		.is_allowed()
	}

	/// These documents read and written for `caller`.
	pub fn with_caller(mut self, caller: DocCaller) -> Self {
		self.caller = caller;
		self
	}

	/// Who this reads and writes for.
	pub fn caller(&self) -> &DocCaller { &self.caller }

	/// Each folder with a store of its own.
	pub fn backed_folders(&self) -> impl Iterator<Item = &FwdPath> {
		self.folders.keys()
	}

	/// The deepest folder with a store of its own that `path` is or is
	/// beneath, and its documents alone, each by its path from there: for what
	/// is kept in one folder wherever its package puts it, ie the threads of a
	/// chat. Who may is still asked of a document's path in the package.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// let store = DocStore::new(TableDocStore::temp())
	/// 	.with_folder(fwd_path!("threads"), DocStore::new(TableDocStore::temp()));
	/// let (folder, _) =
	/// 	store.backed_folder(&fwd_path!("threads/coach")).unwrap();
	/// folder.xpect_eq(fwd_path!("threads"));
	/// store.backed_folder(&fwd_path!("notes")).xpect_none();
	/// ```
	pub fn backed_folder(&self, path: &FwdPath) -> Option<(FwdPath, Self)> {
		let DocPlace {
			folder, provider, ..
		} = self.nearest_folder(path, |_| true)?;
		let within = self
			.folders
			.iter()
			.filter(|(other, _)| *other != folder)
			.filter_map(|(other, provider)| {
				(other.strip_prefix(folder)?, provider.clone()).xsome()
			})
			.collect::<BTreeMap<_, _>>();
		let readers = self
			.readers
			.iter()
			.filter_map(|(other, readers)| {
				(other.strip_prefix(folder)?, readers.clone()).xsome()
			})
			.collect::<BTreeMap<_, _>>();
		(folder.clone(), Self {
			root: provider.clone(),
			folders: Arc::new(within),
			readers: Arc::new(readers),
			base: self.base.join(folder),
			caller: self.caller.clone(),
		})
			.xsome()
	}

	/// Whether the documents beneath `folder` have `capability`.
	pub fn supports(&self, folder: &FwdPath, capability: Capability) -> bool {
		self.backing_folder(folder)
			.provider
			.supports_documents(capability)
	}

	/// How the folders directly beneath `folder` are divided among partitions,
	/// `None` where its store has none.
	pub fn partition(&self, folder: &FwdPath) -> Option<DocPartition> {
		self.backing_folder(folder).provider.doc_partition()
	}

	/// The first `pick` answers with, of the documents an index holds, read a
	/// page at a time.
	///
	/// ## Errors
	/// Errors as [`find`](Self::find) and `pick` do.
	pub async fn find_first<T: DocComponents, U>(
		&self,
		mut find: DocFind,
		pick: impl Fn(LoadedDocument<T>) -> Result<Option<U>>,
	) -> Result<Option<U>> {
		loop {
			let page = self.find::<T>(find.clone()).await?;
			for document in page.rows {
				if let Some(picked) = pick(document)? {
					return picked.xsome().xok();
				}
			}
			if page.cursor.is_none() {
				return Ok(None);
			}
			find.scan.cursor = page.cursor;
		}
	}

	/// Where the document or folder at `path` is kept, for any error naming
	/// it.
	pub fn describe(&self, path: &FwdPath) -> String {
		self.backing_folder(path).provider.describe()
	}

	/// The document at `path`, `None` where there is none.
	///
	/// ## Errors
	/// Errors naming the path where it does not hold a `T`.
	pub async fn get<T: DocComponents>(
		&self,
		path: &FwdPath,
	) -> Result<Option<LoadedDocument<T>>> {
		let place = self.document(DocVerb::Read, path)?;
		match place.provider.get_document(&place.path).await? {
			Some(document) => place.load::<T>(document).await?.xsome(),
			None => None,
		}
		.xok()
	}

	/// The document at `path` with none of its components left in a blob, what
	/// another store is given of it.
	pub async fn get_whole(
		&self,
		path: &FwdPath,
	) -> Result<Option<DocumentRecord>> {
		let place = self.document(DocVerb::Read, path)?;
		let Some(document) = place.provider.get_document(&place.path).await?
		else {
			return Ok(None);
		};
		let mut record = document.record;
		let spilled = record.spilled()?.0.into_keys().collect::<Vec<_>>();
		place
			.fetch(&place.path, &mut record, &spilled)
			.await
			.map_err(|err| bevyhow!("the document `{path}`: {err}"))?;
		record.xsome().xok()
	}

	/// One page of the documents beneath a folder, without any the caller may
	/// not read, so a page may hold fewer than it was asked for.
	///
	/// Above partitions ([`DocPartition::Child`]) that is each one's index
	/// document and nothing else of it.
	///
	/// ## Errors
	/// An [`UnreadDocument`] where one of them does not read.
	pub async fn list<T: DocComponents>(
		&self,
		scan: DocScan,
	) -> Result<TablePage<LoadedDocument<T>>> {
		let place = self.folder(&scan.folder)?;
		let scan = scan.try_map_paths(|path| place.within(&path))?;
		let page = place
			.provider
			.list_documents(scan)
			.await
			.map_err(|err| UnreadDocument::within(&place.folder, err))?;
		self.load_page(place, page).await
	}

	/// Every document `scan` holds, a page at a time.
	pub async fn list_all<T: DocComponents>(
		&self,
		mut scan: DocScan,
	) -> Result<Vec<LoadedDocument<T>>> {
		let mut documents = Vec::new();
		loop {
			let page = self.list(scan.clone()).await?;
			documents.extend(page.rows);
			match page.cursor {
				Some(cursor) => scan.cursor = Some(cursor),
				None => return documents.xok(),
			}
		}
	}

	/// One page of the documents beneath a folder in the order of one of its
	/// store's indexes, of those a [`list`](Self::list) of it answers.
	///
	/// ## Errors
	/// A [`TableError::Unsupported`] where its store keeps none.
	pub async fn find<T: DocComponents>(
		&self,
		find: DocFind,
	) -> Result<TablePage<LoadedDocument<T>>> {
		let place = self.folder(&find.folder)?;
		let page = place
			.provider
			.find_documents(DocFind {
				folder: place.path.clone(),
				..find
			})
			.await?;
		self.load_page(place, page).await
	}

	/// The component `C` of `document`, fetched where it had spilled.
	///
	/// ## Errors
	/// Errors where the document lacks it, and where it has moved on since it
	/// was listed, so no component of one version stands beside another's.
	pub async fn load<C: LexiconDef + DeserializeOwned>(
		&self,
		document: &LoadedDocument<impl Sized>,
	) -> Result<C> {
		let place = self.document(DocVerb::Read, document.path())?;
		let mut record = document.record().clone();
		if !record.contains(&C::DEF)?
			&& place.provider.unlisted().contains(&C::DEF)
			&& let Some(whole) =
				place.provider.get_document(&place.path).await?
		{
			if &whole.cid != document.cid() {
				bevybail!(
					"the document `{}` is at {}, and was read at {}: read it \
					 again",
					document.path(),
					whole.cid,
					document.cid()
				);
			}
			record = whole.record;
		}
		place.fetch(&place.path, &mut record, &[C::DEF]).await?;
		record.get().map_err(|err| {
			bevyhow!("the document `{}`: {err}", document.path())
		})
	}

	/// The bytes of `blob`, a file a component of the document at `path`
	/// names. One is given with the write naming it
	/// ([`DocWrite::with_blobs`]).
	///
	/// ## Errors
	/// A [`BlobMissing`] where they are gone.
	pub async fn get_blob(
		&self,
		path: &FwdPath,
		blob: &BlobRef,
	) -> Result<Bytes> {
		let place = self.document(DocVerb::Read, path)?;
		place.provider.get_document_blob(&place.path, blob).await
	}

	/// Make the document at `path` hold exactly `record` whatever is there,
	/// answering the version it leaves.
	pub async fn set(
		&self,
		path: &FwdPath,
		record: DocumentRecord,
	) -> Result<Cid> {
		self.set_if(path, record, Precondition::Any).await
	}

	/// [`set`](Self::set) where no document is there yet, else a
	/// [`TableError::Conflict`].
	pub async fn create(
		&self,
		path: &FwdPath,
		record: DocumentRecord,
	) -> Result<Cid> {
		self.set_if(path, record, Precondition::Absent).await
	}

	/// [`set`](Self::set) when `precondition` holds, else a
	/// [`TableError::Conflict`].
	pub async fn set_if(
		&self,
		path: &FwdPath,
		record: DocumentRecord,
		precondition: Precondition,
	) -> Result<Cid> {
		self.apply(vec![DocWrite::set(path.clone(), record, precondition)])
			.await?
			.pop()
			.flatten()
			.ok_or_else(|| {
				bevyhow!("writing `{path}` answered no version of it")
			})
	}

	/// Remove the document at `path`, if any.
	pub async fn remove(&self, path: &FwdPath) -> Result {
		self.remove_if(path, Precondition::Any).await
	}

	/// [`remove`](Self::remove) when `precondition` holds, else a
	/// [`TableError::Conflict`].
	pub async fn remove_if(
		&self,
		path: &FwdPath,
		precondition: Precondition,
	) -> Result {
		self.apply(vec![DocWrite::remove(path.clone(), precondition)])
			.await?;
		OK
	}

	/// Change the document at `path`, `change` run again on what another
	/// writer left where one came between. What it does not touch is written
	/// back as it was, a component this binary does not know among it.
	///
	/// ## Errors
	/// Errors where there is no document there.
	pub async fn edit(
		&self,
		path: &FwdPath,
		change: impl Fn(&mut DocumentRecord) -> Result,
	) -> Result<Cid> {
		ConflictRetry::default()
			.run(|| async {
				let document =
					self.get::<()>(path).await?.ok_or_else(|| {
						bevyhow!(
							"there is no document at `{path}` of {}",
							self.describe(path)
						)
					})?;
				let cid = document.cid().clone();
				let mut record = document.into_record();
				change(&mut record)?;
				self.set_if(path, record, Precondition::Matches(cid)).await
			})
			.await
	}

	/// Apply every write or none, answering the version each leaves, `None`
	/// for a removal.
	///
	/// ## Errors
	/// Errors naming both where two are kept apart, since no batch spans two
	/// stores, nor two partitions of one.
	pub async fn apply(
		&self,
		writes: Vec<DocWrite>,
	) -> Result<Vec<Option<Cid>>> {
		let Some(first) = writes.first().map(|write| write.path().clone())
		else {
			return Vec::new().xok();
		};
		// every write is asked of before any is made
		let places = writes
			.iter()
			.map(|write| self.document(write.verb(), write.path()))
			.collect::<Result<Vec<_>>>()?;
		let place = self.backing_document(&first);
		let mut within = Vec::with_capacity(writes.len());
		for (write, other) in writes.into_iter().zip(places) {
			if other.folder != place.folder {
				bevybail!(
					"`{first}` and `{}` are kept by two stores, so no one \
					 batch writes both",
					write.path()
				);
			}
			within.push(write.at(other.path));
		}
		place
			.provider
			.apply_documents(within)
			.await
			.map_err(|err| place.conflict(err))
	}

	/// Each document of `page`, listed at `place`, but any beneath a folder
	/// with a store of its own and any the caller may not read.
	async fn load_page<T: DocComponents>(
		&self,
		place: DocPlace<'_>,
		page: TablePage<StoredDocument>,
	) -> Result<TablePage<LoadedDocument<T>>> {
		let unlisted = place.provider.unlisted();
		let is_whole = match T::reads_all() {
			true => unlisted.is_empty(),
			false => T::defs().iter().all(|def| !unlisted.contains(def)),
		};
		let mut rows = page.rows;
		rows.retain(|document| {
			let path = place.folder.join(&document.path);
			self.backing_document(&path).folder == place.folder
				&& self.document(DocVerb::Read, &path).is_ok()
		});
		if !is_whole {
			let whole = rows
				.iter()
				.map(|document| place.provider.get_document(&document.path));
			rows = async_ext::try_join_all_bounded(Self::IN_FLIGHT, whole)
				.await?
				.into_iter()
				// removed since it was listed, where there is none
				.flatten()
				.collect();
		}
		// most spill nothing, so a page waits on no more of them
		let spilled = rows
			.iter_mut()
			.filter(|document| {
				document.record.get_value(&Spilled::DEF).is_some()
			})
			.map(|document| place.unspill::<T>(document));
		async_ext::try_join_all_bounded(Self::IN_FLIGHT, spilled).await?;
		let rows = rows
			.into_iter()
			.map(|StoredDocument { path, cid, record }| {
				let path = place.folder.join(&path);
				let loaded = LoadedDocument::<T>::new(path, cid, record)?;
				match is_whole {
					true => loaded.with_unlisted(unlisted.clone()),
					false => loaded,
				}
				.xok::<BevyError>()
			})
			.collect::<Result<_>>()?;
		TablePage {
			cursor: page.cursor,
			rows,
		}
		.xok()
	}

	/// What backs the root, no folder with a store of its own.
	pub(super) fn root(&self) -> &Arc<dyn DocProvider> { &self.root }

	/// Ask whether the caller may `verb` what is at `path`, which the store of
	/// `folder` keeps.
	fn check(&self, verb: DocVerb, path: &FwdPath, folder: &FwdPath) -> Result {
		DocRequest {
			caller: &self.caller,
			verb,
			path: &self.base.join(path),
			readers: self.readers.get(folder),
		}
		.check()
	}

	/// Where the document at `path` is read or written, had by no other way
	/// than asking whether the caller may.
	fn document(&self, verb: DocVerb, path: &FwdPath) -> Result<DocPlace<'_>> {
		let place = self.backing_document(path);
		self.check(verb, path, place.folder)?;
		place.xok()
	}

	/// Where the documents beneath the folder at `path` are listed, asked for
	/// as [`document`](Self::document) is.
	fn folder(&self, path: &FwdPath) -> Result<DocPlace<'_>> {
		let place = self.backing_folder(path);
		self.check(DocVerb::Read, path, place.folder)?;
		place.xok()
	}

	/// What backs the document at `path`, for saying so and nothing more: one
	/// named as a folder with a store of its own is beside that folder, never
	/// within it.
	fn backing_document(&self, path: &FwdPath) -> DocPlace<'_> {
		self.backing(path, |within| !within.is_empty())
	}

	/// What backs the documents beneath the folder at `path`, for saying so
	/// and nothing more.
	fn backing_folder(&self, path: &FwdPath) -> DocPlace<'_> {
		self.backing(path, |_| true)
	}

	fn backing(
		&self,
		path: &FwdPath,
		is_within: impl Fn(&FwdPath) -> bool,
	) -> DocPlace<'_> {
		static ROOT: FwdPath = fwd_path!("");
		self.nearest_folder(path, is_within)
			.unwrap_or_else(|| DocPlace {
				folder: &ROOT,
				provider: &self.root,
				path: path.clone(),
			})
	}

	/// The deepest folder with a store of its own that `path` is beneath, its
	/// path from there one `is_within` answers for.
	fn nearest_folder(
		&self,
		path: &FwdPath,
		is_within: impl Fn(&FwdPath) -> bool,
	) -> Option<DocPlace<'_>> {
		// the deepest folder comes last of those a path is beneath
		self.folders.iter().rev().find_map(|(folder, provider)| {
			let path = path.strip_prefix(folder).filter(&is_within)?;
			Some(DocPlace {
				folder,
				provider,
				path,
			})
		})
	}
}

impl DocPlace<'_> {
	/// `path`, of the whole tree, from this provider's root.
	fn within(&self, path: &FwdPath) -> Result<FwdPath> {
		match self.folder.is_empty() {
			true => Some(path.clone()),
			false => path.strip_prefix(self.folder),
		}
		.ok_or_else(|| {
			bevyhow!("`{path}` is not beneath the folder `{}`", self.folder)
		})
	}

	/// `err` naming the document by its path of the whole tree, where it is a
	/// conflict.
	fn conflict(&self, err: BevyError) -> BevyError {
		match TableError::of(&err) {
			Some(TableError::Conflict {
				table,
				key,
				expected,
				found,
			}) if !self.folder.is_empty() => TableError::Conflict {
				table: table.clone(),
				key: format!("{}/{key}", self.folder).into(),
				expected: expected.clone(),
				found: found.clone(),
			}
			.into(),
			_ => err,
		}
	}

	/// Put back in `record`, the document at `path` of this provider, each of
	/// `defs` that had spilled.
	async fn fetch(
		&self,
		path: &FwdPath,
		record: &mut DocumentRecord,
		defs: &[DefId],
	) -> Result {
		if defs.is_empty() {
			return OK;
		}
		let spilled = record.spilled()?;
		let blobs = async_ext::try_join_all(
			defs.iter()
				.filter_map(|def| Some((def, spilled.get(def)?)))
				.map(|(def, blob)| async move {
					let bytes =
						self.provider.get_document_blob(path, blob).await?;
					(def, bytes).xok::<BevyError>()
				}),
		)
		.await?;
		for (def, bytes) in blobs {
			record.unspill(def, &bytes)?;
		}
		OK
	}

	/// [`fetch`](Self::fetch) what `T` reads of `document`, an error naming it
	/// by its path. Of what `T` reads and names nowhere, whatever's blob is
	/// gone stays spilled.
	async fn unspill<T: DocComponents>(
		&self,
		document: &mut StoredDocument,
	) -> Result {
		let StoredDocument { path, record, .. } = document;
		let fetched = async {
			self.fetch(path, record, &T::defs()).await?;
			let others = match T::reads_all() {
				true => record.spilled()?.keys().cloned().collect(),
				false => Vec::new(),
			};
			for def in others {
				match self
					.fetch(path, record, core::slice::from_ref(&def))
					.await
				{
					Err(err) if err.is::<BlobMissing>() => warn!(
						"the document `{}` lost its `{def}`: {err}",
						self.folder.join(path)
					),
					fetched => fetched?,
				}
			}
			OK
		}
		.await;
		fetched.map_err(|err| {
			bevyhow!("the document `{}`: {err}", self.folder.join(path))
		})
	}

	async fn load<T: DocComponents>(
		&self,
		mut document: StoredDocument,
	) -> Result<LoadedDocument<T>> {
		if document.record.get_value(&Spilled::DEF).is_some() {
			self.unspill::<T>(&mut document).await?;
		}
		let StoredDocument { path, cid, record } = document;
		LoadedDocument::new(self.folder.join(&path), cid, record)
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::store::document::doc_test;
	use crate::store::document::doc_test::Words;
	use crate::store::document::doc_test::words;

	/// The whole suite beneath a folder with a store of its own, answered as
	/// it is with none.
	#[beet_core::test]
	async fn runs_the_suite_within_folders() {
		let root = TableDocStore::temp();
		let store = ["round_trip", "limit", "stale", "lists/chat", "batch"]
			.into_iter()
			.fold(DocStore::new(root.clone()), |store, folder| {
				store.with_folder(
					FwdPath::new(folder).unwrap(),
					DocStore::new(TableDocStore::temp()),
				)
			});
		store
			.list_all::<()>(DocScan::beneath(default()))
			.await
			.unwrap()
			.len()
			.xpect_eq(0);
		store
			.create(&fwd_path!("limit"), words("beside the folder"))
			.await
			.unwrap();
		doc_test::run_all(store.clone()).await;
		// opaque from above
		store
			.list_all::<Words>(DocScan::beneath(default()))
			.await
			.unwrap()
			.iter()
			.map(|document| document.path().to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"limit".to_string(),
				"lists/chatter/posts/z".to_string(),
				"unknown/item".to_string(),
			]);
	}

	/// A folder with a store of its own is read by whom it says, and by nobody
	/// where it says nothing, one within another by its own word; the package
	/// alone writes one, and what it was compiled from is open.
	#[beet_core::test]
	async fn a_folder_says_who_reads_it() {
		let kept = || DocStore::new(TableDocStore::temp());
		let beside = |path: &FwdPath, name: &str| {
			path.parent().unwrap().join(&FwdPath::new(name).unwrap())
		};
		let read_by =
			|read: &str| kept().with_readers(DocReaders::parse(read).unwrap());
		let store =
			kept().with_folder(fwd_path!("unsaid"), kept()).with_folder(
				fwd_path!("open"),
				read_by("anyone").with_folder(
					fwd_path!("chat/members"),
					read_by("members, role:admin"),
				),
			);
		let paths = ["compiled/a", "unsaid/a", "open/a", "open/chat/members/a"]
			.map(|path| FwdPath::new(path).unwrap());
		for path in &paths {
			store.create(path, words("Periwinkle")).await.unwrap();
		}
		let account =
			Caller::Account(Did::parse("did:web:bea.example").unwrap());
		let member = CallerAccess::Known(MemberAccess {
			did: account.did().unwrap().clone(),
			roles: default(),
			read: true,
			write: true,
		});
		for (index, (caller, reads)) in [
			(DocCaller::default(), [true; 4]),
			(DocCaller::new(Caller::Anonymous), [
				true, false, true, false,
			]),
			(DocCaller::new(account.clone()), [true, false, true, false]),
			(DocCaller::new(account).with_access(member), [
				true, false, true, true,
			]),
		]
		.into_iter()
		.enumerate()
		{
			let is_package = caller.caller == Caller::Package;
			let store = store.clone().with_caller(caller);
			for (path, reads) in paths.iter().zip(reads) {
				let missing = beside(path, "missing");
				let read = store.get::<Words>(path).await;
				let absent = store.get::<Words>(&missing).await;
				(path, read.is_ok(), absent.is_ok())
					.xpect_eq((path, reads, reads));
				if let (Err(read), Err(absent)) = (read, absent) {
					// the same of what is not there
					read.to_string().replace(path.as_str(), "").xpect_eq(
						absent.to_string().replace(missing.as_str(), ""),
					);
				}
				// one by each caller, since a create finds the last one's
				store
					.create(&beside(path, &format!("new_{index}")), words("w"))
					.await
					.is_ok()
					.xpect_eq(is_package || path.as_str() == "compiled/a");
			}
		}
	}

	/// The deepest folder answers, one within another's included, and no
	/// batch spans two.
	#[beet_core::test]
	async fn the_deepest_folder_answers() {
		let threads = DocStore::new(TableDocStore::temp()).with_folder(
			fwd_path!("chat/drafts"),
			DocStore::new(TableDocStore::temp()),
		);
		let store = DocStore::new(TableDocStore::temp())
			.with_folder(fwd_path!("threads"), threads);
		store.backed_folders().count().xpect_eq(2);
		let draft = fwd_path!("threads/chat/drafts/a");
		let post = fwd_path!("threads/chat/posts/a");
		store.create(&draft, words("a draft")).await.unwrap();
		store.create(&post, words("a post")).await.unwrap();
		store
			.list_all::<Words>(DocScan::beneath(fwd_path!("threads/chat")))
			.await
			.unwrap()
			.iter()
			.map(|document| document.path().clone())
			.collect::<Vec<_>>()
			.xpect_eq(vec![post.clone()]);
		store
			.apply(vec![
				DocWrite::remove(draft.clone(), Precondition::Any),
				DocWrite::remove(post, Precondition::Any),
			])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("two stores");
		store.get::<Words>(&draft).await.unwrap().xpect_some();
	}
}
