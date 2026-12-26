//! Labels, the words an account says of what others wrote: a [`LabelRecord`]
//! each, of a [`LabelSubject`], and [`Takedowns`], what the `!takedown` ones
//! hide.
//!
//! In a space its authority alone is heard, so an atmosphere group's labels
//! are what it moderates its spaces by
//! ([atmospheregroups.org](https://atmospheregroups.org/spec/#moderation)):
//! written beside their subject, so read by whoever reads that, an account's
//! in the group's [members space](SpaceRef::members). The words are the
//! group's own, defined in its [`LabelerRecord`].
//!
//! The lexicons are atproto's and the specification's, never published by
//! beet.
use crate::prelude::*;

/// What a label says: 1 to 128 bytes, one an account defines for itself
/// lowercase letters and dashes, and one the protocol does starting `!`.
///
/// ```
/// # use beet_core::prelude::*;
/// LabelValue::parse("off-topic").unwrap().is_custom().xpect_true();
/// LabelValue::TAKEDOWN.is_custom().xpect_false();
/// LabelValue::parse("").unwrap_err();
/// ```
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Reflect,
	StringPrimitive,
	Serialize,
	Deserialize,
)]
#[serde(try_from = "SmolStr", into = "SmolStr")]
#[reflect(Serialize, Deserialize)]
pub struct LabelValue(SmolStr);

impl LabelValue {
	/// Its subject is taken out of the space it is in.
	pub const TAKEDOWN: Self = Self(SmolStr::new_static("!takedown"));
	/// The most bytes one has.
	pub const MAX_LEN: usize = 128;

	/// Parse a label.
	///
	/// ## Errors
	/// Errors on an empty one, one too long, and one holding white space.
	pub fn parse(text: &str) -> Result<Self> {
		match (1..=Self::MAX_LEN).contains(&text.len())
			&& !text.contains(char::is_whitespace)
		{
			true => Self(SmolStr::new(text)).xok(),
			false => bevybail!(
				"`{text}` is no label: 1 to {} bytes with no space, ie \
				 `off-topic`",
				Self::MAX_LEN
			),
		}
	}

	/// What it is called where nobody defines it: the words of one the
	/// protocol does, else itself.
	pub fn title(&self) -> &str {
		match *self == Self::TAKEDOWN {
			true => "Taken down",
			false => &self.0,
		}
	}

	/// Whether it is spelled as one an account defines for itself, as a
	/// moderator's tag is too.
	pub fn is_custom(&self) -> bool {
		self.0
			.bytes()
			.all(|byte| byte.is_ascii_lowercase() || byte == b'-')
	}
}

/// What is labeled, reported or appealed: an account, or one record.
///
/// ```
/// # use beet_core::prelude::*;
/// let account = LabelSubject::parse("did:web:ada.example").unwrap();
/// let post =
/// 	LabelSubject::parse("at://did:web:ada.example/com.example.post/a")
/// 		.unwrap();
/// post.account().xpect_eq(account.account().clone());
/// LabelSubject::parse("https://ada.example").unwrap_err();
/// ```
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Reflect,
	Serialize,
	Deserialize,
)]
#[serde(try_from = "SmolStr", into = "SmolStr")]
#[reflect(Serialize, Deserialize)]
pub enum LabelSubject {
	/// Everything an account is and writes.
	Account(Did),
	/// One record, in a public repo or a space.
	Record(AtUri),
}

impl LabelSubject {
	/// Parse an account's did or a record's address.
	///
	/// ## Errors
	/// Errors on anything else, a handle among them.
	pub fn parse(text: &str) -> Result<Self> {
		match text.starts_with("did:") {
			true => Self::Account(Did::parse(text)?),
			false => Self::Record(AtUri::parse(text)?),
		}
		.xok()
	}

	/// The account it is, or who wrote the record.
	pub fn account(&self) -> &Did {
		match self {
			Self::Account(did) => did,
			Self::Record(uri) => uri.did(),
		}
	}

	/// The record it is, `None` for an account.
	pub fn record(&self) -> Option<&AtUri> {
		match self {
			Self::Account(_) => None,
			Self::Record(uri) => Some(uri),
		}
	}

	/// The space it is a record of, `None` for an account and for a public
	/// record.
	pub fn space(&self) -> Option<&SpaceRef> {
		self.record()?.scope().space_ref()
	}

	/// The space `group` labels it in: the record's own, and its members
	/// space for an account. `None` for a record of no space of the group's,
	/// a public one among them, which it has no say in.
	pub fn labeled_in(&self, group: &Did) -> Option<SpaceRef> {
		match self {
			Self::Account(_) => Some(SpaceRef::members(group.clone())),
			Self::Record(_) => self
				.space()
				.filter(|space| &space.authority == group)
				.cloned(),
		}
	}
}

impl core::fmt::Display for LabelSubject {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Account(did) => write!(f, "{did}"),
			Self::Record(uri) => write!(f, "{uri}"),
		}
	}
}

impl core::str::FromStr for LabelSubject {
	type Err = BevyError;
	fn from_str(text: &str) -> Result<Self> { Self::parse(text) }
}

impl TryFrom<SmolStr> for LabelSubject {
	type Error = BevyError;
	fn try_from(text: SmolStr) -> Result<Self> { Self::parse(&text) }
}

impl From<LabelSubject> for SmolStr {
	fn from(subject: LabelSubject) -> Self { subject.to_string().into() }
}

/// `com.atproto.label.record`, one label an account wrote in its own repo,
/// taken back by deleting it.
///
/// ```
/// # use beet_core::prelude::*;
/// let ada = LabelSubject::parse("did:web:ada.example").unwrap();
/// let label = LabelRecord::new(ada, LabelValue::TAKEDOWN)
/// 	.with_exp(Timestamp::now() - Duration::from_secs(1));
/// label.is_expired(Timestamp::now()).xpect_true();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, SetWith, Serialize, Deserialize)]
pub struct LabelRecord {
	/// What is labeled.
	#[set_with(skip)]
	pub uri: LabelSubject,
	/// The one version of it labeled, `None` for every one.
	#[set_with(unwrap_option)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cid: Option<Cid>,
	/// What is said of it.
	#[set_with(skip)]
	pub val: LabelValue,
	/// When it was labeled.
	#[serde(with = "timestamp_iso8601")]
	pub cts: Timestamp,
	/// When it stops being so, `None` for never.
	#[set_with(unwrap_option)]
	#[serde(
		default,
		with = "timestamp_iso8601::option",
		skip_serializing_if = "Option::is_none"
	)]
	pub exp: Option<Timestamp>,
}

impl AtprotoRecord for LabelRecord {
	const COLLECTION: Nsid = nsid!("com.atproto.label.record");
}

impl LabelRecord {
	/// `subject` labeled `val` from now on.
	pub fn new(subject: LabelSubject, val: LabelValue) -> Self {
		Self {
			uri: subject,
			cid: None,
			val,
			cts: Timestamp::now(),
			exp: None,
		}
	}

	/// Whether it says nothing any longer at `now`.
	pub fn is_expired(&self, now: Timestamp) -> bool {
		self.exp.is_some_and(|expiry| expiry <= now)
	}
}

/// What the authority of a space takes out of it: each `!takedown` label it
/// wrote there, and, for a group, on an account in its members space. What is
/// taken down stays in its author's repo, and is there again once the label
/// is deleted or lapses.
///
/// ```
/// # use beet_core::prelude::*;
/// let post = AtUri::parse(
/// 	"at:space/did:web:garden.example/com.example.board/self/did:web:ada.example/com.example.post/a",
/// )
/// .unwrap();
/// let now = Timestamp::now();
/// let of_ada = |val| {
/// 	let ada = LabelSubject::Account(post.did().clone());
/// 	Takedowns::new([LabelRecord::new(ada, val)])
/// };
/// of_ada(LabelValue::TAKEDOWN).hides(&post, None, now).xpect_true();
/// of_ada(LabelValue::parse("rude").unwrap())
/// 	.hides(&post, None, now)
/// 	.xpect_false();
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Takedowns(Vec<LabelRecord>);

impl Takedowns {
	/// What `labels` take down.
	pub fn new(labels: impl IntoIterator<Item = LabelRecord>) -> Self {
		labels
			.into_iter()
			.filter(|label| label.val == LabelValue::TAKEDOWN)
			.collect::<Vec<_>>()
			.xmap(Self)
	}

	/// Whether nothing is.
	pub fn is_empty(&self) -> bool { self.0.is_empty() }

	/// Whether everything of `account`'s is, at `now`.
	pub fn hides_account(&self, account: &Did, now: Timestamp) -> bool {
		self.in_force(now).any(
			|label| matches!(&label.uri, LabelSubject::Account(did) if did == account),
		)
	}

	/// Whether the record at `uri` is, at `now`, in the version `cid` where
	/// it is known: itself, or all its author wrote. The space's authority is
	/// never taken down whole, since the labels are its own, nor is anyone in
	/// a group's members space, which is where that is said.
	pub fn hides(
		&self,
		uri: &AtUri,
		cid: Option<&Cid>,
		now: Timestamp,
	) -> bool {
		let is_kept = uri.scope().space_ref().is_some_and(|space| {
			&space.authority == uri.did() || space.r#type == SpaceRef::MEMBERS
		});
		(!is_kept && self.hides_account(uri.did(), now))
			|| self.in_force(now).any(|label| {
				label.uri.record() == Some(uri)
					&& label
						.cid
						.as_ref()
						.is_none_or(|named| cid.is_none_or(|cid| cid == named))
			})
	}

	fn in_force(&self, now: Timestamp) -> impl Iterator<Item = &LabelRecord> {
		self.0.iter().filter(move |label| !label.is_expired(now))
	}
}

/// `org.atgrp.labeler`, the words a group labels by and the reports it takes,
/// at [`Rkey::SELF`] of its own repo in its members space.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, SetWith, Serialize, Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub struct LabelerRecord {
	/// The words.
	pub policies: LabelerPolicies,
	/// The reasons it takes a report for, `None` for every one.
	#[set_with(unwrap_option)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reason_types: Option<Vec<ReportReason>>,
	/// What it takes a report of, `account` or `record`, `None` for both.
	#[set_with(unwrap_option)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub subject_types: Option<Vec<SmolStr>>,
	/// The collections it takes a report of a record of, `None` for every
	/// one.
	#[set_with(unwrap_option)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub subject_collections: Option<Vec<Nsid>>,
}

impl AtprotoRecord for LabelerRecord {
	const COLLECTION: Nsid = nsid!("org.atgrp.labeler");
}

impl LabelerRecord {
	/// Whether the group takes a report for `reason`.
	pub fn takes_reason(&self, reason: &ReportReason) -> bool {
		Self::takes(&self.reason_types, reason)
	}

	/// Whether the group takes a report of `subject`.
	pub fn takes_subject(&self, subject: &LabelSubject) -> bool {
		let kind = match subject.record() {
			Some(_) => "record",
			None => "account",
		};
		Self::takes(&self.subject_types, &kind.into())
			&& subject.record().is_none_or(|uri| {
				Self::takes(&self.subject_collections, uri.collection())
			})
	}

	fn takes<T: PartialEq>(listed: &Option<Vec<T>>, one: &T) -> bool {
		listed.as_ref().is_none_or(|listed| listed.contains(one))
	}
}

/// `org.atgrp.labeler#policies`, a group's words.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelerPolicies {
	/// Each it labels by.
	pub label_values: Vec<LabelValue>,
	/// What its own ones mean.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub label_value_definitions: Vec<LabelDefinition>,
}

impl LabelerPolicies {
	/// What `value` is called, in `lang` where the group says so in it: its
	/// definition's name, else its own [`title`](LabelValue::title).
	pub fn name(&self, value: &LabelValue, lang: &str) -> SmolStr {
		self.label_value_definitions
			.iter()
			.find(|definition| &definition.identifier == value)
			.and_then(|definition| {
				definition
					.locales
					.iter()
					.find(|locale| locale.lang == lang)
					.or_else(|| definition.locales.first())
			})
			.map(|locale| locale.name.clone())
			.unwrap_or_else(|| value.title().into())
	}
}

/// `com.atproto.label.defs#labelValueDefinition`, what one label means.
#[derive(Debug, Clone, PartialEq, Eq, SetWith, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelDefinition {
	/// The label.
	#[set_with(skip)]
	pub identifier: LabelValue,
	/// How it is shown, ie `inform`, `alert` or `none`.
	#[set_with(into)]
	pub severity: SmolStr,
	/// What it hides of what it labels, ie `content`, `media` or `none`.
	#[set_with(into)]
	pub blurs: SmolStr,
	/// What is done about it where a person does not say, ie `warn`.
	#[set_with(unwrap_option, into)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub default_setting: Option<SmolStr>,
	/// Whether only who sees adult content may say.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	#[set_with(unwrap_option)]
	pub adult_only: Option<bool>,
	/// What it is called and says, in each language.
	#[set_with(skip)]
	pub locales: Vec<LabelLocale>,
}

impl LabelDefinition {
	/// `value` shown as `name`, saying `description` in `lang`, hiding
	/// nothing.
	pub fn new(
		value: LabelValue,
		lang: impl Into<SmolStr>,
		name: impl Into<SmolStr>,
		description: impl Into<SmolStr>,
	) -> Self {
		Self {
			identifier: value,
			severity: "inform".into(),
			blurs: "none".into(),
			default_setting: None,
			adult_only: None,
			locales: vec![LabelLocale {
				lang: lang.into(),
				name: name.into(),
				description: description.into(),
			}],
		}
	}
}

/// `com.atproto.label.defs#labelValueDefinitionStrings`, what a label is
/// called in one language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelLocale {
	/// The language, ie `en`.
	pub lang: SmolStr,
	/// What it is called.
	pub name: SmolStr,
	/// What it means.
	pub description: SmolStr,
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn garden() -> Did { Did::parse("did:web:garden.example").unwrap() }
	fn ada() -> Did { Did::parse("did:web:ada.example").unwrap() }

	fn post(space: SpaceRef, author: Did) -> AtUri {
		AtUri::scoped(
			author.clone(),
			RepoScope::space(space, author),
			nsid!("com.example.post"),
			Rkey::parse("a").unwrap(),
		)
	}

	/// A group labels a record where it is, an account in its members space,
	/// and nothing public or in another's.
	#[crate::test]
	fn is_labeled_where_it_is_read() {
		let members = SpaceRef::members(garden());
		let todos = SpaceRef::package(garden(), "todos").unwrap();
		LabelSubject::Record(post(todos.clone(), ada()))
			.labeled_in(&garden())
			.xpect_eq(Some(todos));
		LabelSubject::Account(ada())
			.labeled_in(&garden())
			.xpect_eq(Some(members));
		LabelSubject::parse("at://did:web:ada.example/com.example.post/a")
			.unwrap()
			.labeled_in(&garden())
			.xpect_none();
		LabelSubject::Record(post(
			SpaceRef::package(ada(), "todos").unwrap(),
			garden(),
		))
		.labeled_in(&garden())
		.xpect_none();
	}

	/// A takedown hides one record, one version of it or all an account
	/// wrote, until it lapses, never the group's own nor a confirmation.
	#[cfg(feature = "dag_cbor")]
	#[crate::test]
	fn takes_down() {
		let now = Timestamp::now();
		let todos = SpaceRef::package(garden(), "todos").unwrap();
		let (hers, theirs) =
			(post(todos.clone(), ada()), post(todos, garden()));
		let member = post(SpaceRef::members(garden()), ada());
		let [first, second] = ["1", "2"].map(|text| {
			AtprotoValue::try_from(value!({ "text": text }))
				.unwrap()
				.cid()
		});
		let down = |subject: LabelSubject| {
			LabelRecord::new(subject, LabelValue::TAKEDOWN)
		};
		let hides = |label: LabelRecord, uri: &AtUri, cid: Option<&Cid>| {
			Takedowns::new([label]).hides(uri, cid, now)
		};
		for (label, uri, cid, hidden) in [
			(down(LabelSubject::Account(ada())), &hers, None, true),
			(down(LabelSubject::Account(ada())), &member, None, false),
			(down(LabelSubject::Account(garden())), &theirs, None, false),
			(down(LabelSubject::Record(hers.clone())), &hers, None, true),
			(
				down(LabelSubject::Record(theirs.clone())),
				&theirs,
				None,
				true,
			),
			(
				down(LabelSubject::Record(hers.clone()))
					.with_cid(first.clone()),
				&hers,
				Some(&first),
				true,
			),
			(
				down(LabelSubject::Record(hers.clone()))
					.with_cid(first.clone()),
				&hers,
				Some(&second),
				false,
			),
			(
				down(LabelSubject::Account(ada())).with_exp(now),
				&hers,
				None,
				false,
			),
		] {
			hides(label, uri, cid).xpect_eq(hidden);
		}
	}

	/// A group that lists what it takes takes nothing else.
	#[crate::test]
	fn takes_what_it_lists() {
		let subject = LabelSubject::Account(ada());
		let any = LabelerRecord::default();
		any.takes_subject(&subject).xpect_true();
		any.takes_reason(&ReportReason::Spam).xpect_true();
		let some = LabelerRecord::default()
			.with_reason_types(vec![ReportReason::Rude])
			.with_subject_types(vec!["record".into()])
			.with_subject_collections(vec![nsid!("com.example.post")]);
		some.takes_reason(&ReportReason::Spam).xpect_false();
		some.takes_subject(&subject).xpect_false();
		let todos = SpaceRef::package(garden(), "todos").unwrap();
		some.takes_subject(&LabelSubject::Record(post(todos, ada())))
			.xpect_true();
	}
}
