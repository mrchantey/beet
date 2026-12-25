//! [`RowTakedowns`]: which of a package's own rows its moderators took down.
use crate::prelude::*;
use beet_core::prelude::*;

/// What was taken out of one of a package's own collections: each row its
/// moderators labeled so in the collection labeling it ([`RecordLabel`]), and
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

	/// `record`, a row of the collection kept in `store`, with what it is
	/// labeled.
	///
	/// ## Errors
	/// Errors where the store fails.
	pub async fn labeled(
		&self,
		store: &TableStore,
		mut record: StoredRecord,
	) -> Result<StoredRecord> {
		// the row's own labels alone, `;` following `:`
		let scan = Scan::default()
			.from(RecordLabel::prefix(&record.key))
			.before(format!("{};", record.key));
		record.labels = self
			.labels_in(store, scan)
			.await?
			.remove(&record.key)
			.unwrap_or_default();
		record.xok()
	}

	/// Whether `record`, [labeled](Self::labeled), is.
	pub fn hides(&self, record: &StoredRecord) -> bool {
		record.labels.contains(&LabelValue::TAKEDOWN)
			|| self.hides_author(record)
	}

	/// `records`, every row of the collection kept in `store`, each with
	/// what it is labeled.
	///
	/// ## Errors
	/// Errors where the store fails.
	pub async fn all_labeled(
		&self,
		store: &TableStore,
		mut records: Vec<StoredRecord>,
	) -> Result<Vec<StoredRecord>> {
		if !records.is_empty() {
			let mut labels = self.labels_in(store, Scan::default()).await?;
			for record in &mut records {
				record.labels = labels.remove(&record.key).unwrap_or_default();
			}
		}
		records.xok()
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
		let mut keys = self
			.labels_in(store, Scan::default())
			.await?
			.into_iter()
			.filter(|(_, labels)| labels.contains(&LabelValue::TAKEDOWN))
			.map(|(key, _)| key)
			.collect::<HashSet<_>>();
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

	/// What each row the labels of `scan` are of is labeled, once each and
	/// in force now. One that does not read says nothing.
	async fn labels_in(
		&self,
		store: &TableStore,
		scan: Scan,
	) -> Result<HashMap<Rkey, Vec<LabelValue>>> {
		let mut labeled = HashMap::<Rkey, Vec<LabelValue>>::default();
		let Some(labels) = &self.labels else {
			return labeled.xok();
		};
		let now = Timestamp::now();
		for row in store.scan_all(labels.name.as_str(), scan).await? {
			let (key, _, row) = row.into_parts();
			let Ok(label) = Rkey::parse(key.as_str())
				.and_then(|key| {
					StoredRecord::from_row(key, row.into_json_form())
				})
				.and_then(|record| record.value.into_serde::<RecordLabel>())
			else {
				continue;
			};
			let said = labeled.entry(label.subject.clone()).or_default();
			if !label.is_expired(now) && !said.contains(&label.val) {
				said.push(label.val);
			}
		}
		labeled.xok()
	}
}
