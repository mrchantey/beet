use beet::prelude::*;

/// Moves the rows a package's tables held before each table was named by its
/// row type's def id: `analytics_event`, `analytics_rollup` and
/// `visit_receipt` rows move to their record tables, rekeyed to legal record
/// keys and carrying `$type`, and a `package_kv` entry tagged with a
/// primitive's type path is retagged with its def id, ie `u64` to
/// `org.beet.vnd.core#u64`.
///
/// Each row moves in one write with its removal, so a rerun moves only what
/// is left, and an entry already moved is removed from the old table only
/// when it holds the same fields. `--archive` names the bucket whose
/// `analytics/events/<date>.db` archives move their events the same way,
/// with the `sqlite` feature. `--dry-run` counts what would move.
///
/// ```sh
/// beet --entry=site migrate-def-ids --dry-run
/// beet --entry=site --stage=prod --service-access=remote migrate-def-ids \
///   --archive=s3://beet-site--prod--archive
/// ```
#[action(route = "migrate-def-ids")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn MigrateDefIds(
	/// The table store, else the package's tables, local or remote by
	/// `--service-access`.
	#[param]
	store: Option<StoreUri>,
	/// The bucket of the analytics archives, ie
	/// `s3://my-app--prod--archive`.
	#[param]
	archive: Option<StoreUri>,
	/// Count what would move without writing.
	#[param]
	dry_run: bool,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let store = match &store {
		Some(uri) => TableStore::from_uri(uri)?,
		None => PackageTableStore::resolve(&cx.caller).await?,
	};
	let mut report = vec![format!("{}:", store.describe())];
	// the kv entry first, which a live counter reads on every visit
	report.push(retag_kv(&store, dry_run).await?);
	for table_move in TableMove::all() {
		let moved = table_move.run(&store, dry_run).await?;
		report.push(table_move.describe(moved, dry_run));
	}
	if let Some(archive) = &archive {
		report.push(
			migrate_archives(&BlobStore::from_uri(archive)?, dry_run).await?,
		);
	}
	report.join("\n").xmap(Response::ok_text).xok()
}

/// Move the events of every analytics archive in `bucket`, rewriting each
/// archive that held any with its records alone.
async fn migrate_archives(bucket: &BlobStore, dry_run: bool) -> Result<String> {
	cfg_if! {
		if #[cfg(feature = "sqlite")] {
			let events = &TableMove::all()[0];
			let (mut moved, mut rewritten) = (0, 0);
			for path in bucket.list().await? {
				if !path.as_str().starts_with("analytics/events/") {
					continue;
				}
				let count = events.rewrite_archive(bucket, &path, dry_run).await?;
				moved += count;
				rewritten += usize::from(count > 0);
			}
			let verb = if dry_run { "would rewrite" } else { "rewrote" };
			format!(
				"{}:\n  archives: {verb} {rewritten}\n{}",
				bucket.describe(),
				events.describe(moved, dry_run)
			)
			.xok()
		} else {
			let _ = (bucket, dry_run);
			bevybail!("moving the analytics archives needs the `sqlite` feature")
		}
	}
}

/// One old table whose rows move to a record table.
struct TableMove {
	/// The old table's name.
	from: &'static str,
	/// The record table.
	to: TableSpec,
	/// The old key's separator the record key spells `:`, if any.
	separator: Option<char>,
}

impl TableMove {
	/// The most rows one write moves, two writes each.
	const BATCH: usize = 50;

	fn all() -> [Self; 3] {
		[
			Self {
				from: "analytics_event",
				to: TableSpec::of::<AnalyticsEvent>(),
				separator: None,
			},
			Self {
				from: "analytics_rollup",
				to: TableSpec::of::<AnalyticsRollup>(),
				separator: Some('#'),
			},
			Self {
				from: "visit_receipt",
				to: TableSpec::new("org.beet.router.visitReceipt"),
				separator: Some('/'),
			},
		]
	}

	/// The report line for `moved` rows.
	fn describe(&self, moved: usize, dry_run: bool) -> String {
		let verb = if dry_run { "would move" } else { "moved" };
		format!("  {} -> {}: {verb} {moved}", self.from, self.to.name)
	}

	/// The record `old` becomes: rekeyed, in the data model as
	/// [`TableStoreRow::into_row`] writes one, and carrying `$type`, its key
	/// checked here so a dry run refuses what the move would.
	fn record(&self, old: &StoredRow) -> Result<StoredRow> {
		let key: TableKey = match self.separator {
			Some(separator) => old.key().replacen(separator, ":", 1).into(),
			None => old.key().clone(),
		};
		Rkey::parse(&key)?;
		let row = AtprotoValue::try_from(old.row().clone().into_value())?
			.into_record(&Nsid::parse(&self.to.name)?)?
			.into_wire()
			.xmap(Row::from_value)?;
		StoredRow::new(key, row)
	}

	/// Every row of `table` in `store`.
	async fn scan_all(
		store: &TableStore,
		table: &TableSpec,
	) -> Result<Vec<StoredRow>> {
		let mut rows = Vec::new();
		let mut cursor = None;
		loop {
			let page = store
				.scan(table, Scan::default().with_cursor(cursor))
				.await?;
			rows.extend(page.rows);
			match page.cursor {
				Some(next) => cursor = Some(next),
				None => return rows.xok(),
			}
		}
	}

	/// Move every row, answering the count.
	async fn run(&self, store: &TableStore, dry_run: bool) -> Result<usize> {
		let from = TableSpec::new(self.from);
		let old = Self::scan_all(store, &from).await?;
		// what a previous run moved already, read once
		let moved = Self::scan_all(store, &self.to)
			.await?
			.into_iter()
			.map(|row| (row.key().clone(), row))
			.collect::<HashMap<_, _>>();
		// each row's put and removal, which one write never splits
		let mut moves = Vec::new();
		for old in &old {
			let record = self.record(old)?;
			let mut writes = match moved.get(record.key()) {
				None => vec![TableWrite::Put {
					table: self.to.clone(),
					row: record,
					precondition: Precondition::Absent,
				}],
				Some(found) if found.row() == record.row() => Vec::new(),
				Some(_) => bevybail!(
					"`{}/{}` moves to `{}/{}`, which holds other fields",
					self.from,
					old.key(),
					self.to.name,
					record.key()
				),
			};
			writes.push(TableWrite::Remove {
				table: from.clone(),
				key: old.key().clone(),
				precondition: Precondition::Matches(old.cid().clone()),
			});
			moves.push(writes);
		}
		if !dry_run {
			for (i, batch) in moves.chunks(Self::BATCH).enumerate() {
				info!(
					"{} -> {}: {} of {}",
					self.from,
					self.to.name,
					i * Self::BATCH + batch.len(),
					moves.len()
				);
				store.apply(batch.concat()).await?;
			}
		}
		old.len().xok()
	}

	/// Rewrite the archive at `path` with each old row as its record,
	/// answering the count moved.
	#[cfg(feature = "sqlite")]
	async fn rewrite_archive(
		&self,
		bucket: &BlobStore,
		path: &FwdPath,
		dry_run: bool,
	) -> Result<usize> {
		// an opened archive refuses writes, so the rewrite is a fresh database
		let cold = TableArchive::open(bucket, path).await?;
		let read = async {
			let cold = TableStore::new(cold.clone());
			let old = Self::scan_all(&cold, &TableSpec::new(self.from)).await?;
			let records = match old.is_empty() {
				true => Vec::new(),
				false => Self::scan_all(&cold, &self.to).await?,
			};
			Ok::<_, BevyError>((old, records))
		}
		.await;
		cold.store_remove().await?;
		let (old, mut records) = read?;
		if old.is_empty() || dry_run {
			return old.len().xok();
		}
		for old in &old {
			records.push(self.record(old)?);
		}
		let fresh = SqliteStore::memory(format!("migrate-def-ids/{path}"));
		let written = async {
			TableStore::new(fresh.clone())
				.apply(
					records
						.into_iter()
						.map(|row| TableWrite::Put {
							table: self.to.clone(),
							row,
							precondition: Precondition::Any,
						})
						.collect(),
				)
				.await?;
			fresh.to_bytes().await
		}
		.await;
		fresh.store_remove().await?;
		let bytes = written?;
		bucket.insert(path, bytes.clone()).await?;
		if bucket.get(path).await? != bytes {
			bevybail!("archive `{path}` failed read-back verification");
		}
		info!("{path}: moved {}", old.len());
		old.len().xok()
	}
}

/// Retag each `package_kv` entry whose `type` is a primitive's type path,
/// refusing any other tag no def id reads.
async fn retag_kv(store: &TableStore, dry_run: bool) -> Result<String> {
	let table = PackageKvStore::spec();
	let mut retagged = Vec::new();
	for old in store.scan(table.clone(), Scan::default()).await?.rows {
		let (key, cid, mut row) = old.into_parts();
		let Ok(Value::Str(tag)) = row.get("type") else {
			bevybail!("kv `{key}` carries no `type`");
		};
		let tag = tag.clone();
		if DefId::parse(&tag).is_ok() {
			continue;
		}
		if !tag.chars().all(|ch| ch.is_ascii_alphanumeric()) {
			bevybail!("kv `{key}` is tagged `{tag}`, no primitive's type path");
		}
		let def_id = DefId::new(&Nsid::parse("org.beet.vnd.core")?, &tag)?;
		retagged.push(format!("{key} ({tag} -> {def_id})"));
		row.insert("type", Value::Str(def_id.as_str().into()));
		if !dry_run {
			store
				.put(
					table.clone(),
					StoredRow::new(key, row)?,
					Precondition::Matches(cid),
				)
				.await?;
		}
	}
	let verb = if dry_run { "would retag" } else { "retagged" };
	format!("  package_kv: {verb} {} {retagged:?}", retagged.len()).xok()
}

#[cfg(test)]
mod test {
	use super::*;

	/// The json tables in `temp`.
	fn uri(temp: &TempDir) -> String { format!("fs:{}", temp.path()) }

	fn store(temp: &TempDir) -> TableStore {
		TableStore::from_uri(&StoreUri::parse(&uri(temp)).unwrap()).unwrap()
	}

	/// Put the old `row` at `key` of the old table `table` in `store`.
	async fn seed(store: &TableStore, table: &str, key: &str, row: Value) {
		store
			.put(
				TableSpec::new(table),
				StoredRow::new(key, Row::from_value(row).unwrap()).unwrap(),
				Precondition::Absent,
			)
			.await
			.unwrap();
	}

	async fn migrate(temp: &TempDir, flags: &str) -> String {
		let mut world = crate::commands::render_world();
		let router = world.spawn((Router, children![MigrateDefIds])).id();
		world
			.entity_mut(router)
			.call::<Request, Response>(
				Request::from_cli_args(CliArgs::parse(&format!(
					"migrate-def-ids --store={} {flags}",
					uri(temp)
				)))
				.with_header::<header::Accept>(vec![MediaType::Text]),
			)
			.await
			.unwrap()
			.unwrap_str()
			.await
	}

	/// The old rows read as their record tables once moved, and a rerun
	/// moves nothing.
	#[beet::test]
	async fn moves_old_rows_to_their_records() {
		let temp = TempDir::new().unwrap();
		seed(
			&store(&temp),
			"visit_receipt",
			"2026-12-08/06e39cac-05c4-44dd-8e2b-0f6579453dd6",
			value!({"count": 139u64}),
		)
		.await;
		seed(
			&store(&temp),
			"package_kv",
			VisitCounter::KEY,
			value!({"type": "u64", "value": 143u64}),
		)
		.await;
		migrate(&temp, "--dry-run")
			.await
			.xpect_contains("would move 1")
			.xpect_contains("would retag 1");
		// a dry run writes nothing
		VisitCounter::new(PackageKvStore::new(store(&temp)))
			.count()
			.await
			.unwrap_err();

		migrate(&temp, "")
			.await
			.xpect_contains("moved 1")
			.xpect_contains("retagged 1");
		let counter = VisitCounter::new(PackageKvStore::new(store(&temp)));
		counter.count().await.unwrap().xpect_eq(143);
		store(&temp)
			.scan(
				TableSpec::new("org.beet.router.visitReceipt"),
				Scan::default(),
			)
			.await
			.unwrap()
			.rows[0]
			.key()
			.as_str()
			.xpect_eq("2026-12-08:06e39cac-05c4-44dd-8e2b-0f6579453dd6");
		migrate(&temp, "")
			.await
			.xpect_contains("moved 0")
			.xpect_contains("retagged 0");
	}

	/// An archive's events move inside it, the archive rewritten, a float
	/// crossing into the record and reading back as itself.
	#[cfg(feature = "sqlite")]
	#[beet::test]
	async fn moves_archived_events() {
		let (temp, bucket_dir) =
			(TempDir::new().unwrap(), TempDir::new().unwrap());
		let bucket =
			BlobStore::from_uri(&StoreUri::parse(&uri(&bucket_dir)).unwrap())
				.unwrap();
		let path = fwd_path!("analytics/events/2026-11-01.db");
		// a page view as the old table held it, its float written raw
		let event = AnalyticsEvent::from_beacon(
			value!({
				"kind": "page_view",
				"page_view_id": "0192f8a0-0000-7000-8000-000000000000",
				"path": "/",
				"duration_ms": 4200u64,
				"client": { "device_pixel_ratio": 1.5 }
			}),
			None,
			None,
			None,
		)
		.unwrap();
		let key = event.key();
		let cold = SqliteStore::memory("cli-migrate-def-ids-archive");
		TableStore::new(cold.clone())
			.put(
				TableSpec::new("analytics_event"),
				StoredRow::new(key.clone(), Row::from_serde(&event).unwrap())
					.unwrap(),
				Precondition::Absent,
			)
			.await
			.unwrap();
		bucket
			.insert(&path, cold.to_bytes().await.unwrap())
			.await
			.unwrap();
		cold.store_remove().await.unwrap();

		migrate(&temp, &format!("--archive={}", uri(&bucket_dir)))
			.await
			.xpect_contains(
				"rewrote 1\n  analytics_event -> org.beet.net.analyticsEvent: moved 1",
			);
		let cold = TableArchive::open(&bucket, &path).await.unwrap();
		let moved = TableStore::new(cold.clone())
			.table::<AnalyticsEvent>()
			.get(key)
			.await
			.unwrap()
			.unwrap();
		moved.id.xpect_eq(event.id);
		let AnalyticsEventData::PageView { client, .. } = &moved.data else {
			panic!("a page view");
		};
		client.device_pixel_ratio.xpect_eq(Some(1.5));
		cold.store_remove().await.unwrap();
	}
}
