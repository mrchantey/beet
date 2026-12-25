//! [`RowLabel`]: a label on a row a package keeps itself, which is no record
//! of a space for a [`LabelRecord`] to name.
use crate::prelude::*;
use alloc::collections::BTreeMap;

/// One label a package's moderators put on a row of its own, a record of the
/// collection declared to label that row's, in the same words a
/// [`LabelRecord`] says of a record in a space.
///
/// ```html
/// <Collection name="org.beet.beetmania.message" owner="package"
/// 	read="members" create="members" delete="author, role:moderator">
/// 	<StringField name="text"/>
/// </Collection>
/// <Collection name="org.beet.beetmania.messageLabel"
/// 	labels="org.beet.beetmania.message"
/// 	create="role:moderator" delete="role:moderator"/>
/// ```
///
/// - Such a collection is the package's own and says who labels: `create`
///   and `delete`, a label never edited. Everything else about it is its
///   subject's or this type's, so it declares no other attribute and no
///   field.
/// - Whoever reads the row reads its labels, `read` being the subject's, and
///   only who may label learns who did.
/// - A row labeled [`!takedown`](LabelValue::TAKEDOWN) is there for its
///   author and for who may label alone, everyone else reading a collection
///   without it, and it takes no change of theirs but being removed.
/// - Its key starts with its subject's ([`key_of`](Self::key_of)), so the
///   labels of one row are read together.
#[derive(Debug, Clone, PartialEq, Eq, SetWith, Serialize, Deserialize)]
pub struct RowLabel {
	/// The record key of the row labeled.
	#[set_with(skip)]
	pub subject: Rkey,
	/// What is said of it.
	#[set_with(skip)]
	pub val: LabelValue,
	/// When it was labeled.
	#[set_with(skip)]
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

impl RowLabel {
	/// The row at `subject` labeled `val` from now on.
	pub fn new(subject: Rkey, val: LabelValue) -> Self {
		Self {
			subject,
			val,
			cts: Timestamp::now(),
			exp: None,
		}
	}

	/// Whether it takes its row down at `now`.
	pub fn is_takedown(&self, now: Timestamp) -> bool {
		self.val == LabelValue::TAKEDOWN && !self.is_expired(now)
	}

	/// Whether it says nothing any longer at `now`.
	pub fn is_expired(&self, now: Timestamp) -> bool {
		self.exp.is_some_and(|expiry| expiry <= now)
	}

	/// A key for a new label of the row at `subject`:
	/// `<subject>:<tid>`.
	///
	/// ## Errors
	/// Errors where the subject's own key leaves no room for it.
	#[cfg(feature = "rand")]
	pub fn key_of(subject: &Rkey) -> Result<Rkey> {
		Rkey::parse(&format!("{}{}", Self::prefix(subject), Tid::now()))
	}

	/// What the key of every label of the row at `subject` starts with.
	pub fn prefix(subject: &Rkey) -> String { format!("{subject}:") }

	/// Whether this label may be kept at `key`: its subject's prefix and a
	/// TID.
	pub fn is_kept_at(&self, key: &Rkey) -> bool {
		key.as_str()
			.strip_prefix(&Self::prefix(&self.subject))
			.is_some_and(|tid| Tid::parse(tid).is_ok())
	}

	/// The fields of a collection of them.
	pub fn fields() -> ValueSchema {
		let datetime = || ValueSchema::string_format(StringFormat::Datetime);
		let value = StringSchema::default()
			.with(StringConstraint::MinLength {
				value: 1,
				behavior: default(),
			})
			.with(StringConstraint::MaxLength {
				value: LabelValue::MAX_LEN,
				behavior: default(),
			});
		ValueSchema::Struct(StructSchema {
			description: Some("A label on a row of the package's".into()),
			fields: vec![
				NamedFieldSchema::new(
					"subject",
					ValueSchema::string_format(StringFormat::RecordKey),
				)
				.with_description("The key of the row labeled"),
				NamedFieldSchema::new("val", ValueSchema::String(value))
					.with_description("What is said of it, ie `!takedown`"),
				NamedFieldSchema::new("cts", datetime())
					.with_description("When it was labeled"),
				NamedFieldSchema::new("exp", datetime())
					.optional()
					.with_description("When it stops being so"),
			],
			..default()
		})
	}

	/// What each of its fields grants: none is changed once it is made.
	pub(super) fn field_grants() -> BTreeMap<SmolStr, FieldGrants> {
		["subject", "val", "cts", "exp"]
			.into_iter()
			.map(|field| {
				(field.into(), FieldGrants {
					set: Some(vec![Grantee::Nobody]),
					..default()
				})
			})
			.collect()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn keeps_beside_its_subject() {
		let subject = Rkey::parse("a").unwrap();
		let label = RowLabel::new(subject.clone(), LabelValue::TAKEDOWN);
		let key = RowLabel::key_of(&subject).unwrap();
		label.is_kept_at(&key).xpect_true();
		// a row whose key starts with another's is not that other
		RowLabel::new(Rkey::parse("a:b").unwrap(), LabelValue::TAKEDOWN)
			.is_kept_at(&key)
			.xpect_false();
		label.is_kept_at(&subject).xpect_false();
	}

	#[crate::test]
	async fn its_fields_take_it() {
		let label = RowLabel::new(Rkey::SELF, LabelValue::TAKEDOWN)
			.with_exp(Timestamp::now());
		let fields = RowLabel::fields();
		for label in [label.clone(), RowLabel { exp: None, ..label }] {
			fields
				.validate(&mut Value::from_serde(&label).unwrap())
				.await
				.xpect_empty();
		}
	}
}
