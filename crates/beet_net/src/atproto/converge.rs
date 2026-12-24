//! Making a collection match what a document declares.
use crate::prelude::*;
use beet_core::prelude::*;

/// What a [`Pds::converge`] may do beyond writing the wanted records.
///
/// The defaults are the conservative ones: write what differs, report
/// orphans, delete nothing.
#[derive(SetWith)]
pub struct Converge<T> {
	/// Delete the orphans rather than only reporting them.
	prune: bool,
	/// Which listed records this converge answers for, so an unwanted one is
	/// an orphan rather than a stranger's. A collection is often shared: an
	/// author's reposts hold the ones they made by hand beside the ones a
	/// publish made, and only the latter are ever orphans.
	#[set_with(skip)]
	scope: Box<dyn Fn(&T) -> bool + Send + Sync>,
}

impl<T> Default for Converge<T> {
	fn default() -> Self {
		Self {
			prune: false,
			scope: Box::new(|_| true),
		}
	}
}

impl<T> Converge<T> {
	/// Answer for only the listed records `scope` accepts; by default every
	/// record of the collection that reads as a `T`.
	pub fn with_scope(
		mut self,
		scope: impl 'static + Send + Sync + Fn(&T) -> bool,
	) -> Self {
		self.scope = Box::new(scope);
		self
	}
}

/// What one [`Pds::converge`] did, or over a [`DryRunPds`] would do, each
/// list in the order the wanted records were given, then rkey order for the
/// listing.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ConvergeReport {
	/// Whether the run wrote to a [`DryRunPds`], so its lines say what a
	/// run would do.
	pub dry_run: bool,
	/// Wanted records with nothing at their rkey, written.
	pub created: Vec<StrongRef>,
	/// Wanted records that differed from what was there, rewritten.
	pub updated: Vec<StrongRef>,
	/// Wanted records already matching, left alone.
	pub unchanged: Vec<StrongRef>,
	/// Records in scope that nothing wanted, left in place.
	pub orphans: Vec<StrongRef>,
	/// Records in scope that nothing wanted, deleted under `prune`.
	pub removed: Vec<StrongRef>,
}

impl ConvergeReport {
	/// Whether the run wrote and deleted nothing.
	pub fn is_noop(&self) -> bool {
		self.created.is_empty()
			&& self.updated.is_empty()
			&& self.removed.is_empty()
	}
}

impl core::fmt::Display for ConvergeReport {
	/// One [`ConvergeVerb::line`] per record, the lines a publish logs.
	fn fmt(&self, formatter: &mut core::fmt::Formatter) -> core::fmt::Result {
		for (verb, refs) in [
			(ConvergeVerb::Created, &self.created),
			(ConvergeVerb::Updated, &self.updated),
			(ConvergeVerb::Unchanged, &self.unchanged),
			(ConvergeVerb::Orphan, &self.orphans),
			(ConvergeVerb::Removed, &self.removed),
		] {
			for strong_ref in refs {
				writeln!(
					formatter,
					"{}",
					verb.line(self.dry_run, &strong_ref.uri)
				)?;
			}
		}
		Ok(())
	}
}

/// What a converge did to one record, the first word of the line a run logs,
/// so every step of a publish reads alike, dry or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConvergeVerb {
	/// Written where nothing was.
	Created,
	/// Rewritten, having differed.
	Updated,
	/// Already matching, left alone.
	Unchanged,
	/// Wanted by nothing, left in place.
	Orphan,
	/// Wanted by nothing, deleted.
	Removed,
}

impl ConvergeVerb {
	/// The verb as logged, a write's in its `would` form under a dry run, so
	/// no line of a dry run reads as done: `would create`.
	pub fn word(self, dry_run: bool) -> &'static str {
		match (self, dry_run) {
			(Self::Created, false) => "created",
			(Self::Created, true) => "would create",
			(Self::Updated, false) => "updated",
			(Self::Updated, true) => "would update",
			(Self::Unchanged, _) => "unchanged",
			(Self::Orphan, _) => "orphan",
			(Self::Removed, false) => "removed",
			(Self::Removed, true) => "would remove",
		}
	}

	/// The logged line, the verb padded so subjects align, ie
	/// `would create at://did:plc:../site.standard.document/3n2..`.
	pub fn line(
		self,
		dry_run: bool,
		subject: impl core::fmt::Display,
	) -> String {
		format!("{:<12} {subject}", self.word(dry_run))
	}
}

impl Pds {
	/// Make `T`'s collection match `wanted`, each record paired with the rkey
	/// it lives at: get it there, compare, and write only what differs; then
	/// list the collection once to find the orphans in `options`' scope,
	/// deleting them under `prune`.
	///
	/// Both sides are read through `T` before the comparison, so a field the
	/// PDS added that `T` does not know never reads as a change, and `T`'s
	/// `PartialEq` decides the rest. Running it
	/// twice writes nothing the second time, and an interrupted run resumes,
	/// since every record it already wrote now compares equal.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// #[derive(Debug, PartialEq, Serialize, Deserialize)]
	/// struct Note {
	/// 	text: String,
	/// }
	/// impl AtprotoRecord for Note {
	/// 	const COLLECTION: Nsid = nsid!("com.example.note");
	/// }
	/// # async_ext::block_on(async {
	/// let pds = Pds::temp();
	/// let note = || Rkeyed::new(Rkey::parse("first").unwrap(), Note { text: "hi".into() });
	/// let report = pds.converge([note()], &default()).await?;
	/// report.created.len().xpect_eq(1);
	/// pds.converge([note()], &default()).await?.is_noop().xpect_true();
	/// # Ok::<_, BevyError>(())
	/// # })
	/// # .unwrap();
	/// ```
	pub async fn converge<T: AtprotoRecord>(
		&self,
		wanted: impl IntoIterator<Item = Rkeyed<T>>,
		options: &Converge<T>,
	) -> Result<ConvergeReport> {
		let mut report = ConvergeReport {
			dry_run: self.is_dry_run(),
			..default()
		};
		let mut wanted_rkeys = HashSet::<Rkey>::default();
		for record in wanted {
			let rkey = record.rkey().clone();
			if !wanted_rkeys.insert(rkey.clone()) {
				bevybail!(
					"two wanted `{}` records share the rkey `{rkey}`",
					T::COLLECTION
				);
			}
			let existing = self.get_record(&T::COLLECTION, &rkey).await?;
			let (list, changed) = match &existing {
				None => (&mut report.created, true),
				Some(existing) => {
					match Self::same(&*record, &existing.value)? {
						true => (&mut report.unchanged, false),
						false => (&mut report.updated, true),
					}
				}
			};
			let strong_ref = match (changed, existing) {
				(false, Some(existing)) => existing.strong_ref(),
				_ => self.put(&record).await?,
			};
			list.push(strong_ref);
		}
		// the one listing: records in scope that nothing wanted
		for entry in self.list_records(&T::COLLECTION).await? {
			if wanted_rkeys.contains(entry.rkey())
				|| !entry
					.value
					.clone()
					.into_serde::<T>()
					.is_ok_and(|record| (options.scope)(&record))
			{
				continue;
			}
			if !options.prune {
				report.orphans.push(entry.strong_ref());
				continue;
			}
			self.delete_record(&T::COLLECTION, entry.rkey()).await?;
			report.removed.push(entry.strong_ref());
		}
		report.xok()
	}

	/// Write `record` at its rkey unless the record there already has its
	/// cid, first copying each blob it references that this repo lacks from
	/// `from`, verified ([`copy_blob`](Self::copy_blob)), unless the two repos
	/// share one blob pool
	/// ([`shares_blobs_with`](Self::shares_blobs_with)): a byte for byte copy, so the copy's cid is the original's and
	/// the two are known to agree by comparing cids. The write is conditional
	/// on what was read, so a record moved meanwhile is a [`RecordConflict`]
	/// rather than a lost write. What it did is pushed onto `report`.
	pub async fn converge_copy(
		&self,
		from: &Pds,
		collection: &Nsid,
		record: Rkeyed<AtprotoValue>,
		report: &mut ConvergeReport,
	) -> Result<StrongRef> {
		let cid = record.cid();
		let existing = self.get_record(collection, record.rkey()).await?;
		if let Some(existing) = &existing
			&& existing.cid == cid
		{
			report.unchanged.push(existing.strong_ref());
			return existing.strong_ref().xok();
		}
		// one pool, ie two repos of an account on one PDS: the copy's
		// reference makes the uploaded blob its own, and no bytes cross
		let blobs = match self.shares_blobs_with(from) {
			true => Vec::new(),
			false => record.blob_refs(),
		};
		for blob in blobs {
			if let Err(err) = self.copy_blob(from, &blob).await {
				match err.downcast_ref::<BlobMissing>() {
					Some(_) => bevybail!(
						"{} references blob {}, which {} does not hold",
						self.uri(collection, record.rkey()),
						blob.cid,
						from.describe()
					),
					None => return Err(err),
				}
			}
		}
		let precondition =
			existing.as_ref().map_or(Precondition::Absent, |existing| {
				Precondition::Matches(existing.cid.clone())
			});
		let written =
			self.put_record_if(collection, record, precondition).await?;
		if written.cid != cid {
			bevybail!(
				"{} stored {} as {}, not the {cid} it copied",
				self.describe(),
				written.uri,
				written.cid
			);
		}
		match existing {
			Some(_) => report.updated.push(written.clone()),
			None => report.created.push(written.clone()),
		}
		written.xok()
	}

	/// Whether `existing` already holds `wanted`, both read through `T`. A
	/// body that does not read as a `T` at all differs.
	fn same<T: AtprotoRecord>(
		wanted: &T,
		existing: &AtprotoValue,
	) -> Result<bool> {
		let Ok(existing) = existing.clone().into_serde::<T>() else {
			return Ok(false);
		};
		AtprotoValue::from_serde(wanted)?
			.into_serde::<T>()?
			.xmap(|wanted| wanted == existing)
			.xok()
	}
}

#[cfg(test)]
pub(crate) mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A foreign record keyed by TID, its natural key `path`, with a float
	/// to cross the data model.
	#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
	struct Doc {
		path: String,
		title: String,
		weight: f32,
	}

	impl AtprotoRecord for Doc {
		const COLLECTION: Nsid = nsid!("com.example.doc");
	}

	/// `rkey` paired with its document.
	fn doc(rkey: &str, path: &str, title: &str) -> Rkeyed<Doc> {
		Rkeyed::new(Rkey::parse(rkey).unwrap(), Doc {
			path: path.into(),
			title: title.into(),
			weight: 0.1,
		})
	}

	/// The rkeys of `refs`, for a compact assertion.
	fn rkeys(refs: &[StrongRef]) -> Vec<String> {
		refs.iter()
			.map(|strong_ref| strong_ref.uri.rkey().to_string())
			.collect()
	}

	/// The converge suite, run against any repo: the emulator here, the
	/// test org behind the live gate.
	pub(crate) async fn converge_suite(pds: &Pds) {
		let both = || [doc("aaa", "/one", "One"), doc("bbb", "/two", "Two")];
		// first write
		let report = pds.converge(both(), &default()).await.unwrap();
		rkeys(&report.created).xpect_eq(vec!["aaa", "bbb"]);
		// no-op
		let report = pds.converge(both(), &default()).await.unwrap();
		report.is_noop().xpect_true();
		rkeys(&report.unchanged).xpect_eq(vec!["aaa", "bbb"]);
		// update, its cid moving with its content
		let before =
			pds.get::<Doc>(&Rkey::parse("bbb").unwrap()).await.unwrap();
		let report = pds
			.converge(
				[doc("aaa", "/one", "One"), doc("bbb", "/two", "Two!")],
				&default(),
			)
			.await
			.unwrap();
		rkeys(&report.updated).xpect_eq(vec!["bbb"]);
		(report.updated[0].cid != before.unwrap().cid).xpect_true();
		// orphan: reported, left in place
		let report = pds
			.converge([doc("aaa", "/one", "One")], &default())
			.await
			.unwrap();
		rkeys(&report.orphans).xpect_eq(vec!["bbb"]);
		pds.get::<Doc>(&Rkey::parse("bbb").unwrap())
			.await
			.unwrap()
			.xpect_some();
		// a dry run prunes nothing but says what it would
		let report = pds
			.dry()
			.converge(
				[doc("aaa", "/one", "One")],
				&Converge::default().with_prune(true),
			)
			.await
			.unwrap();
		rkeys(&report.removed).xpect_eq(vec!["bbb"]);
		pds.get::<Doc>(&Rkey::parse("bbb").unwrap())
			.await
			.unwrap()
			.xpect_some();
		// prune
		let report = pds
			.converge(
				[doc("aaa", "/one", "One")],
				&Converge::default().with_prune(true),
			)
			.await
			.unwrap();
		rkeys(&report.removed).xpect_eq(vec!["bbb"]);
		pds.list::<Doc>().await.unwrap().len().xpect_eq(1);
		// clean up, so a live account is left as it was found
		pds.converge::<Doc>([], &Converge::default().with_prune(true))
			.await
			.unwrap();
	}

	#[beet_core::test]
	async fn converges() { converge_suite(&Pds::temp()).await; }

	/// The same code over a member's repo in a space, which never learns
	/// which scope it holds, leaving the public repo untouched.
	#[beet_core::test]
	async fn converges_within_a_space() {
		let public = Pds::temp();
		let space = public.package_space("site").unwrap();
		space.create_space().await.unwrap();
		converge_suite(&space).await;
		public.list::<Doc>().await.unwrap().xpect_empty();
	}

	/// A record copied out of a space with its blob keeps its cid, a second
	/// copy is unchanged, and a copy deleted by hand is copied again.
	#[beet_core::test]
	async fn copies_a_record_byte_for_byte() {
		let public = Pds::temp();
		let space = public.package_space("site").unwrap();
		space.create_space().await.unwrap();
		let blob = space.upload_blob("png", MediaType::Png).await.unwrap();
		let collection = Doc::COLLECTION;
		let rkey = Rkey::parse("aaa").unwrap();
		let original = space
			.put_record(
				&collection,
				Rkeyed::new(
					rkey.clone(),
					value!({ "image": (Value::from_serde(&blob).unwrap()) })
						.try_into()
						.unwrap(),
				),
			)
			.await
			.unwrap();
		let copy = async || {
			let record = space
				.get_record(&collection, &rkey)
				.await
				.unwrap()
				.unwrap()
				.into_rkeyed();
			let mut report = ConvergeReport::default();
			public
				.converge_copy(&space, &collection, record, &mut report)
				.await
				.unwrap()
				.cid
				.xpect_eq(original.cid.clone());
			report
		};
		copy().await.created.len().xpect_eq(1);
		public.get_blob(&blob.cid).await.unwrap().xpect_some();
		copy().await.is_noop().xpect_true();
		public.delete_record(&collection, &rkey).await.unwrap();
		public.get_blob(&blob.cid).await.unwrap().xpect_none();
		copy().await.created.len().xpect_eq(1);
	}

	/// A blob the repo holds is not read again, so a copy needs only what it
	/// lacks, and one neither holds is named beside its record.
	#[beet_core::test]
	async fn copies_only_the_blobs_a_repo_lacks() {
		let from_store = BlobStore::temp();
		let did = Did::parse(EmulatorPds::TEST_DID).unwrap();
		let from = Pds::new(EmulatorPds::new(did, from_store.clone()));
		let to = Pds::temp();
		let blob = from.upload_blob("png", MediaType::Png).await.unwrap();
		let record = |rkey: &str, blob: &BlobRef| {
			Rkeyed::new(
				Rkey::parse(rkey).unwrap(),
				value!({
					"$type": (Doc::COLLECTION.as_str()),
					"image": (Value::from_serde(blob).unwrap()),
				})
				.try_into()
				.unwrap(),
			)
		};
		let copy = async |rkey: &str, blob: &BlobRef| {
			to.converge_copy(
				&from,
				&Doc::COLLECTION,
				record(rkey, blob),
				&mut default(),
			)
			.await
		};
		copy("aaa", &blob).await.unwrap();
		for path in from_store.list().await.unwrap() {
			from_store.remove(&path).await.unwrap();
		}
		copy("bbb", &blob).await.unwrap();
		to.get_blob(&blob.cid)
			.await
			.unwrap()
			.unwrap()
			.xpect_eq("png");
		let lost = BlobRef::of(b"jpg", MediaType::Png);
		copy("ccc", &lost)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("ccc references blob")
			.xpect_contains(lost.cid.as_str())
			.xpect_contains("does not hold");
	}

	/// A dry run's report carries the cid the write would produce.
	#[beet_core::test]
	async fn a_dry_run_writes_nothing() {
		let pds = Pds::temp();
		let wanted = doc("aaa", "/one", "One");
		let dry = pds
			.dry()
			.converge([wanted.clone()], &default())
			.await
			.unwrap();
		pds.list::<Doc>().await.unwrap().len().xpect_eq(0);
		// no line of a dry run reads as done
		dry.to_string().xpect_starts_with("would create at://");
		let report = pds.converge([wanted], &default()).await.unwrap();
		report.created.clone().xpect_eq(dry.created);
		report.to_string().xpect_starts_with("created      at://");
	}

	/// An interrupted run resumes: what it wrote compares equal, the rest is
	/// created, and nothing is written twice.
	#[beet_core::test]
	async fn resumes_an_interrupted_run() {
		let pds = Pds::temp();
		let all = || {
			["aaa", "bbb", "ccc"]
				.map(|rkey| doc(rkey, &format!("/{rkey}"), rkey))
		};
		let [first, ..] = all();
		pds.converge([first], &default()).await.unwrap();
		let report = pds.converge(all(), &default()).await.unwrap();
		rkeys(&report.unchanged).xpect_eq(vec!["aaa"]);
		rkeys(&report.created).xpect_eq(vec!["bbb", "ccc"]);
	}

	/// A lost index is rebuilt from one listing, matching each record by its
	/// natural key.
	#[beet_core::test]
	async fn rebuilds_an_index_from_a_listing() {
		let pds = Pds::temp();
		pds.converge(
			[doc("aaa", "/one", "One"), doc("bbb", "/two", "Two")],
			&default(),
		)
		.await
		.unwrap();
		pds.list::<Doc>()
			.await
			.unwrap()
			.into_iter()
			.map(|entry| (entry.value.path.clone(), entry.rkey().to_string()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("/one".to_string(), "aaa".to_string()),
				("/two".to_string(), "bbb".to_string()),
			]);
	}

	/// A shared collection's strangers are never orphans, so never pruned.
	#[beet_core::test]
	async fn prunes_only_its_scope() {
		let pds = Pds::temp();
		pds.converge(
			[doc("aaa", "/blog/one", "One"), doc("bbb", "/notes/x", "X")],
			&default(),
		)
		.await
		.unwrap();
		let report = pds
			.converge::<Doc>(
				[],
				&Converge::default()
					.with_prune(true)
					.with_scope(|doc: &Doc| doc.path.starts_with("/blog/")),
			)
			.await
			.unwrap();
		rkeys(&report.removed).xpect_eq(vec!["aaa"]);
		pds.list::<Doc>().await.unwrap().len().xpect_eq(1);
	}

	#[beet_core::test]
	async fn refuses_a_shared_rkey() {
		Pds::temp()
			.converge(
				[doc("aaa", "/one", "One"), doc("aaa", "/two", "Two")],
				&default(),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("share the rkey");
	}
}
