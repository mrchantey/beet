//! What a space's authority takes out of it, kept from whoever reads another
//! member's repo there: every read of one through a [`Pds`] leaves out what
//! the authority's [`Takedowns`] hide, a page, a branch, a dependency and a
//! merge alike.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;

/// The labels last read of each space, shared by every handle of one
/// account, since a page reads many records of few spaces.
#[derive(Default, Clone)]
pub(super) struct SpaceLabels(Arc<Mutex<HashMap<SpaceRef, LabelReading>>>);

#[derive(Clone)]
struct LabelReading {
	labels: Vec<LabelRecord>,
	read: Instant,
}

impl SpaceLabels {
	/// How long a reading answers, so a takedown reaches a page open
	/// elsewhere within it.
	const BOUND: Duration = Duration::from_secs(60);

	fn held(&self, space: &SpaceRef) -> Option<LabelReading> {
		self.0
			.lock()
			.unwrap_or_else(|err| err.into_inner())
			.get(space)
			.cloned()
	}

	fn hold(&self, space: SpaceRef, labels: Vec<LabelRecord>) {
		self.0.lock().unwrap_or_else(|err| err.into_inner()).insert(
			space,
			LabelReading {
				labels,
				read: Instant::now(),
			},
		);
	}

	/// Read again from here on, a label having been written through this
	/// account.
	pub fn forget(&self) {
		self.0.lock().unwrap_or_else(|err| err.into_inner()).clear();
	}
}

impl Pds {
	/// The labels the authority of the space this handle is scoped within
	/// wrote there, none where there is no such space or this account may
	/// not read it. One that does not read says nothing.
	///
	/// ## Errors
	/// Errors where the authority's host is out of reach.
	pub async fn labels(&self) -> Result<Vec<LabelRecord>> {
		let space = self.space_of("read its labels")?.clone();
		let authority = space.authority.clone();
		let labels = self
			.scoped(RepoScope::space(space, authority))?
			.provider()
			.list_records(LabelRecord::COLLECTION)
			.await;
		match labels {
			Ok(labels) => labels
				.into_iter()
				.filter_map(|label| label.value.into_serde().ok())
				.collect::<Vec<_>>()
				.xok(),
			Err(err) if Self::is_unreadable(&err) => Vec::new().xok(),
			Err(err) => Err(err),
		}
	}

	/// What the authority of the space this handle is scoped within takes
	/// out of it: by its labels there, and a group's by those on accounts in
	/// its members space.
	///
	/// ## Errors
	/// Errors where the authority's host is out of reach and never answered
	/// here: a reading it can no longer confirm still holds.
	pub async fn takedowns(&self) -> Result<Takedowns> {
		let space = self.space_of("read its takedowns")?.clone();
		let members = SpaceRef::members(space.authority.clone());
		let mut labels = self.labels_kept(&space).await?;
		if space != members {
			labels.extend(self.labels_kept(&members).await?);
		}
		Takedowns::new(labels).xok()
	}

	/// [`takedowns`](Self::takedowns), asked of the authority's host now.
	///
	/// ## Errors
	/// Errors where it is out of reach.
	pub async fn read_takedowns(&self) -> Result<Takedowns> {
		self.space_labels.forget();
		self.takedowns().await
	}

	async fn labels_kept(&self, space: &SpaceRef) -> Result<Vec<LabelRecord>> {
		let held = self.space_labels.held(space);
		if let Some(held) = &held
			&& held.read.elapsed() < SpaceLabels::BOUND
		{
			return held.labels.clone().xok();
		}
		match self.space(space.clone())?.labels().await {
			Ok(labels) => {
				self.space_labels.hold(space.clone(), labels.clone());
				labels.xok()
			}
			Err(err) => match held {
				Some(held) => {
					warn!("the labels of `{space}` did not read again: {err}");
					held.labels.xok()
				}
				None => Err(err),
			},
		}
	}

	/// What is taken down of the repo this handle is scoped to, `None` where
	/// nobody but its account has a say: a public repo, the account's own,
	/// the authority's, and any to who [reviews](Self::reviewing).
	pub(super) async fn hidden_here(&self) -> Result<Option<Takedowns>> {
		match self.scope() {
			RepoScope::Space { space, author }
				if !self.is_reviewing
					&& author != self.did()
					&& author != &space.authority =>
			{
				let down = self.takedowns().await?;
				(!down.is_empty()).then_some(down).xok()
			}
			_ => None.xok(),
		}
	}

	/// This handle reading what is taken down too, as whoever looks at
	/// whether it should be does.
	pub fn reviewing(&self) -> Self {
		let mut reviewing = self.clone();
		reviewing.is_reviewing = true;
		reviewing
	}

	/// Whether `err` is a host refusing the account or its session a space,
	/// rather than one that did not answer.
	pub(crate) fn is_refused(err: &BevyError) -> bool {
		#[cfg(feature = "atproto")]
		if XrpcError::is_ungranted(err) {
			return true;
		}
		Self::is_unreadable(err)
	}

	/// The errors a space's host refuses a reader it does not let in with.
	/// The protocol lets it answer as if there were no such space, so nobody
	/// learns of one they are kept out of, and the reference hosts do.
	const UNREADABLE: [&'static str; 4] = [
		"SpaceNotFound",
		"AccountNotAuthorized",
		"NotAuthorized",
		"RepoNotFound",
	];

	/// Whether `err` refuses the account a space it may not read, or that is
	/// not there, which a host need not tell apart.
	pub(crate) fn is_unreadable(err: &BevyError) -> bool {
		Self::UNREADABLE.iter().any(|name| {
			#[cfg(feature = "atproto")]
			if XrpcError::is(err, name) {
				return true;
			}
			PdsRefusal::is(err, name)
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn garden() -> Did { Did::parse("did:web:garden.example").unwrap() }
	fn ada() -> Did { Did::parse("did:web:ada.example").unwrap() }
	fn bob() -> Did { Did::parse("did:web:bob.example").unwrap() }
	fn post() -> Nsid { nsid!("com.example.post") }

	/// Bob's copy of the garden's package, where Ada and he each wrote
	/// `kept` and `spam`.
	async fn garden_space() -> Pds {
		let bob = Pds::new(EmulatorPds::new(bob(), BlobStore::temp()))
			.space(SpaceRef::package(garden(), "todos").unwrap())
			.unwrap();
		for (author, key) in [
			(ada(), "kept"),
			(ada(), "spam"),
			(self::bob(), "kept"),
			(self::bob(), "spam"),
		] {
			bob.member(author)
				.unwrap()
				.put_record(
					&post(),
					Rkeyed::new(
						Rkey::parse(key).unwrap(),
						AtprotoValue::try_from(value!({ "text": key }))
							.unwrap(),
					),
				)
				.await
				.unwrap();
		}
		bob
	}

	/// The keys of `author`'s posts as `reader` reads them.
	async fn reads(reader: &Pds, author: Did) -> Vec<String> {
		reader
			.member(author)
			.unwrap()
			.list_records(&post())
			.await
			.unwrap()
			.iter()
			.map(|entry| entry.rkey().to_string())
			.collect()
	}

	/// The garden's takedown of `subject` in `space` as `reader`'s copy
	/// learns it, its key answered.
	async fn take_down(
		reader: &Pds,
		space: SpaceRef,
		subject: LabelSubject,
	) -> Rkey {
		let rkey = Rkey::from(Tid::now());
		reader
			.scoped(RepoScope::space(space, garden()))
			.unwrap()
			.put(&Rkeyed::new(
				rkey.clone(),
				LabelRecord::new(subject, LabelValue::TAKEDOWN),
			))
			.await
			.unwrap();
		rkey
	}

	/// A record taken down is gone to every reader but who wrote it and who
	/// reviews it, listed and asked for alike.
	#[beet_core::test]
	async fn hides_a_record() {
		let reader = garden_space().await;
		let spam = Rkey::parse("spam").unwrap();
		let space = reader.scope().space_ref().unwrap().clone();
		reads(&reader, ada()).await.xpect_eq(vec!["kept", "spam"]);
		for author in [ada(), bob()] {
			let uri = reader.member(author).unwrap().uri(&post(), &spam);
			take_down(&reader, space.clone(), LabelSubject::Record(uri)).await;
		}
		reads(&reader, ada()).await.xpect_eq(vec!["kept"]);
		reader
			.member(ada())
			.unwrap()
			.get_record(&post(), &spam)
			.await
			.unwrap()
			.xpect_none();
		reads(&reader, bob()).await.xpect_eq(vec!["kept", "spam"]);
		reads(&reader.reviewing(), ada())
			.await
			.xpect_eq(vec!["kept", "spam"]);
	}

	/// An account taken down in the members space is gone from every other
	/// space of the group until the label is.
	#[beet_core::test]
	async fn hides_an_account() {
		let reader = garden_space().await;
		let members = SpaceRef::members(garden());
		let rkey =
			take_down(&reader, members.clone(), LabelSubject::Account(ada()))
				.await;
		reads(&reader, ada()).await.xpect_empty();
		reader
			.scoped(RepoScope::space(members, garden()))
			.unwrap()
			.delete_record(&LabelRecord::COLLECTION, &rkey)
			.await
			.unwrap();
		reads(&reader, ada()).await.len().xpect_eq(2);
	}
}
