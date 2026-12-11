//! One secret's record: its plaintext index entry, its sealed copy, and the
//! opened form a reader holds.

use crate::prelude::*;
use core::fmt;
use core::str::FromStr;

/// What consumes a record automatically. A record with no role is kept and
/// viewed, nothing more; the enum grows a variant only when a second
/// automatic consumer exists in `beet_core`'s own vocabulary.
#[derive(
	Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum SecretRole {
	/// Loaded into the process environment under the record's name when its
	/// document loads (the process environment wins, then `.env`).
	EnvVar,
}

impl SecretRole {
	/// The spelling `role = ".."` and `--role=..` take.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::EnvVar => "env_var",
		}
	}
}

impl FromStr for SecretRole {
	type Err = BevyError;
	fn from_str(value: &str) -> Result<Self> {
		match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
			"env_var" | "envvar" => Self::EnvVar.xok(),
			other => bevybail!(
				"`{other}` is not a secret role: `env_var` loads the record \
				into the process environment, and no role keeps it for viewing"
			),
		}
	}
}

impl fmt::Display for SecretRole {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.as_str())
	}
}

/// A record's metadata: the plaintext index entry under
/// `[groups.<group>.secrets.NAME]`, mirrored inside its group's sealed
/// blob. The sealed copy is the truth and the index its mirror, so a hand
/// edit of the index is caught on open rather than obeyed. The group is
/// not a field: it is the map the record sits in.
///
/// An index field this build does not know refuses the document: a reader
/// older than the writer would otherwise drop the field and, on its next
/// seal, write the document back without it.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Hash, Serialize, Deserialize,
)]
#[serde(deny_unknown_fields)]
pub struct SecretRecord {
	/// What consumes the record automatically.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub role: Option<SecretRole>,
	/// A plaintext note for a reader of the index, so it is never a secret:
	/// what the value is for, where it is rolled.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub note: Option<SmolStr>,
	/// When the value was last written.
	#[serde(
		default,
		skip_serializing_if = "Option::is_none",
		with = "timestamp_iso8601::option"
	)]
	pub modified: Option<Timestamp>,
	/// When the value stops authenticating, for a credential minted with a
	/// lifetime; absent on one that lasts until revoked. A launch that puts
	/// the record to use warns inside the last
	/// [`EXPIRY_NOTICE`](Self::EXPIRY_NOTICE) of it, and `secrets/check`
	/// fails once it has passed.
	#[serde(
		default,
		skip_serializing_if = "Option::is_none",
		with = "timestamp_iso8601::option"
	)]
	pub expires: Option<Timestamp>,
	/// The provider address the value was exported from, on an export.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub address: Option<SmolStr>,
	/// How the secret is rolled, declared by whatever minted it; absent on a
	/// hand-kept record.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub roll: Option<SecretRoll>,
	/// Facts a writer records about the value, by its own keys, for a later
	/// reader to compare against: ie what a deploy credential was minted to
	/// grant. Plaintext in the index like every other field, so never a
	/// secret. Strings, since every document format holds them; a writer
	/// needing structure encodes it, a newline-joined list reading well in
	/// `secrets/ls`.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub metadata: BTreeMap<SmolStr, SmolStr>,
}

impl SecretRecord {
	/// How long before its [`expires`](Self::expires) a record is
	/// [`Expiring`](SecretExpiry::Expiring): a fortnight, so a credential
	/// used weekly still warns twice before it lapses. An elevated deploy
	/// renews a deploy credential with a lifetime inside the same window, so
	/// the warning and the renewal agree on when a credential is due.
	pub const EXPIRY_NOTICE: Duration = Duration::from_secs(14 * 24 * 60 * 60);

	/// Where this record stands against its [`expires`](Self::expires) at
	/// `now`.
	pub fn expiry(&self, now: Timestamp) -> SecretExpiry {
		match self.expires {
			Some(expiry) if expiry <= now => SecretExpiry::Expired { expiry },
			Some(expiry) if expiry <= now + Self::EXPIRY_NOTICE => {
				SecretExpiry::Expiring { expiry }
			}
			_ => SecretExpiry::Lasting,
		}
	}
}

/// Where a record stands against its [`SecretRecord::expires`] at one
/// instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretExpiry {
	/// No expiry, or one further off than [`SecretRecord::EXPIRY_NOTICE`].
	Lasting,
	/// Still authenticating, inside the notice.
	Expiring {
		/// When it stops.
		expiry: Timestamp,
	},
	/// No longer authenticating.
	Expired {
		/// When it stopped.
		expiry: Timestamp,
	},
}

/// One record inside a group's sealed blob: the value and a copy of its
/// index entry. [`Debug`] redacts the value.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedRecord {
	/// The secret itself.
	pub value: SmolStr,
	/// The record's metadata, mirrored from the index.
	#[serde(flatten)]
	pub record: SecretRecord,
}

impl fmt::Debug for SealedRecord {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("SealedRecord")
			.field("value", &"<redacted>")
			.field("record", &self.record)
			.finish()
	}
}

/// The payload of one group's age blob: the recipient list it was sealed
/// to, and its records by name. Serialized in the document's own media type
/// (a `.toml` document seals toml), so `age -d` on the pasted blob yields
/// a file in the format already chosen.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedGroup {
	/// Who the blob was sealed to, so a list edited since can be told.
	#[serde(default)]
	pub recipients: Vec<AgeRecipient>,
	/// The records, keyed by name.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub secrets: BTreeMap<SmolStr, SealedRecord>,
}

/// One opened record: its name, the group it was sealed in, its value and
/// its sealed metadata. [`Debug`] redacts the value, a [`SecretValue`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Secret {
	/// The record's name: an env var name, or a stack's secret label.
	pub name: SmolStr,
	/// The group the record was sealed in.
	pub group: SmolStr,
	/// The secret itself.
	pub value: SecretValue,
	/// The sealed metadata.
	pub record: SecretRecord,
}

impl Secret {
	/// One line saying this record is expiring or has expired, and how it
	/// rolls; `None` while it lasts. What a launch warns and
	/// `secrets/check` reports.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let now = Date::parse("2027-01-01").unwrap().timestamp();
	/// let secret = Secret {
	/// 	name: "API_TOKEN".into(),
	/// 	group: "default".into(),
	/// 	value: "..".into(),
	/// 	record: SecretRecord {
	/// 		expires: Some(Date::parse("2027-01-10").unwrap().timestamp()),
	/// 		roll: Some(SecretRoll::manual("beet mint\n> step two")),
	/// 		..default()
	/// 	},
	/// };
	/// secret
	/// 	.expiry_notice(now)
	/// 	.unwrap()
	/// 	.xpect_eq("`API_TOKEN` expires 2027-01-10, in 9 day(s), rolled by `beet mint`");
	/// ```
	pub fn expiry_notice(&self, now: Timestamp) -> Option<String> {
		let when = match self.record.expiry(now) {
			SecretExpiry::Lasting => return None,
			SecretExpiry::Expiring { expiry } => {
				// rounded up, so the last hours of a credential read as a day
				let days = (expiry.millis() - now.millis()
					+ Date::MILLIS_PER_DAY
					- 1) / Date::MILLIS_PER_DAY;
				format!("expires {}, in {days} day(s)", Date::from(expiry))
			}
			SecretExpiry::Expired { expiry } => {
				format!("expired {}", Date::from(expiry))
			}
		};
		// the first line of a roll is the command, the rest its steps
		let roll = match &self.record.roll {
			Some(SecretRoll::Manual { why }) => {
				why.lines().next().map(|line| format!("`{}`", line.trim()))
			}
			Some(SecretRoll::Elevated) => {
				Some("an elevated deploy (`--elevated --roll`)".into())
			}
			Some(roll) => Some(format!("`{roll}`")),
			None => None,
		};
		format!(
			"`{}` {when}{}",
			self.name,
			roll.map(|roll| format!(", rolled by {roll}"))
				.unwrap_or_default()
		)
		.xmap(Some)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn role_spellings() {
		"env_var"
			.parse::<SecretRole>()
			.unwrap()
			.xpect_eq(SecretRole::EnvVar);
		"EnvVar"
			.parse::<SecretRole>()
			.unwrap()
			.xpect_eq(SecretRole::EnvVar);
		"env-var"
			.parse::<SecretRole>()
			.unwrap()
			.xpect_eq(SecretRole::EnvVar);
		"admin"
			.parse::<SecretRole>()
			.unwrap_err()
			.to_string()
			.xpect_contains("env_var");
		SecretRole::EnvVar.to_string().xpect_eq("env_var");
	}

	#[crate::test]
	fn debug_redacts() {
		let secret = Secret {
			name: "TOKEN".into(),
			group: "default".into(),
			value: "hunter2".into(),
			record: default(),
		};
		format!("{secret:?}")
			.xpect_contains("<redacted>")
			.xnot()
			.xpect_contains("hunter2");
		let sealed = SealedRecord {
			value: "hunter2".into(),
			record: default(),
		};
		format!("{sealed:?}").xnot().xpect_contains("hunter2");
	}
}
