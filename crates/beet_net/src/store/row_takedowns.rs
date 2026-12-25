//! [`RowTakedowns`]: which of a package's own rows its moderators took down.
use crate::prelude::*;
use beet_core::prelude::*;

/// What was taken out of one of a package's own collections: each row its
/// moderators labeled so in the collection labeling it ([`RowLabel`]), and
/// all an account taken down in the package's space wrote.
#[derive(Debug, Default, Clone)]
pub(super) struct RowTakedowns {
	/// The collection labeling the rows, `None` where none does.
	pub labels: Option<CollectionDecl>,
	/// The accounts taken down.
	pub accounts: Takedowns,
}

impl RowTakedowns {
	/// Whether `cx`'s caller may say what is, and so reads it all the same.
	pub fn is_reviewed_by(&self, cx: &GrantContext) -> bool {
		cx.caller == &Caller::Package
			|| self
				.labels
				.as_ref()
				.is_some_and(|labels| Self::is_labeled_by(labels, cx))
	}

	/// Whether `cx`'s caller puts labels in `labels` or takes them out.
	pub fn is_labeled_by(labels: &CollectionDecl, cx: &GrantContext) -> bool {
		[RecordVerb::Create, RecordVerb::Delete]
			.into_iter()
			.any(|verb| labels.grants.holds(verb, None, cx))
	}

	/// Whether `record`, a row of the collection kept in `store`, is.
	///
	/// ## Errors
	/// Errors where the store fails.
	pub async fn hides(
		&self,
		store: &TableStore,
		record: &StoredRecord,
	) -> Result<bool> {
		if self.hides_author(record) {
			return true.xok();
		}
		let prefix = RowLabel::prefix(&record.key);
		// the row's own labels alone, `;` following `:`
		let scan = Scan::default()
			.from(prefix.as_str())
			.before(format!("{};", record.key));
		self.labeled(store, scan).await?.contains(&record.key).xok()
	}

	/// `records`, every row of the collection kept in `store`, without what
	/// is, but for each `keep` holds of.
	///
	/// ## Errors
	/// Errors where the store fails.
	pub async fn retain(
		&self,
		store: &TableStore,
		records: &mut Vec<StoredRecord>,
		keep: impl Fn(&StoredRecord) -> bool,
	) -> Result {
		if records.is_empty() {
			return OK;
		}
		let labeled = self.labeled(store, Scan::default()).await?;
		records.retain(|record| {
			keep(record)
				|| !(labeled.contains(&record.key) || self.hides_author(record))
		});
		OK
	}

	/// The key of each row of `collection`, kept in `store`, that is.
	///
	/// ## Errors
	/// Errors where the store fails.
	pub async fn keys(
		&self,
		store: &TableStore,
		collection: &Nsid,
	) -> Result<HashSet<Rkey>> {
		let mut keys = self.labeled(store, Scan::default()).await?;
		if !self.accounts.is_empty() {
			for row in
				store.scan_all(collection.as_str(), Scan::default()).await?
			{
				let (key, _, row) = row.into_parts();
				// one that does not read fails where it is read
				if let Ok(record) = Rkey::parse(key.as_str()).and_then(|key| {
					StoredRecord::from_row(key, row.into_json_form())
				}) && self.hides_author(&record)
				{
					keys.insert(record.key);
				}
			}
		}
		keys.xok()
	}

	/// Whether nothing can be.
	pub fn is_empty(&self) -> bool {
		self.labels.is_none() && self.accounts.is_empty()
	}

	fn hides_author(&self, record: &StoredRecord) -> bool {
		record.author.as_ref().is_some_and(|author| {
			self.accounts.hides_account(author, Timestamp::now())
		})
	}

	/// The rows a label of `scan` takes down. One that does not read says
	/// nothing.
	async fn labeled(
		&self,
		store: &TableStore,
		scan: Scan,
	) -> Result<HashSet<Rkey>> {
		let Some(labels) = &self.labels else {
			return HashSet::default().xok();
		};
		let now = Timestamp::now();
		store
			.scan_all(labels.name.as_str(), scan)
			.await?
			.into_iter()
			.filter_map(|row| {
				let (key, _, row) = row.into_parts();
				let key = Rkey::parse(key.as_str()).ok()?;
				StoredRecord::from_row(key, row.into_json_form())
					.ok()?
					.value
					.into_serde::<RowLabel>()
					.ok()
			})
			.filter(|label| label.is_takedown(now))
			.map(|label| label.subject)
			.collect::<HashSet<_>>()
			.xok()
	}
}
