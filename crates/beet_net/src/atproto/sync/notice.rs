//! What a space's host tells a registered syncer, and the registration
//! that asks it to.
use crate::prelude::*;
use base64::Engine;
use beet_core::prelude::*;

/// Where a space's host sends its write notifications
/// (`authorizeSpaceSync`'s `notify`): a public https base url serving the
/// two syncer methods (`<SpaceSyncRoutes/>`), and a token per space, stable
/// across authorizations, that every notification carries back so the
/// syncer knows it is the host's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncRegistration {
	/// The syncer's base url, ie `https://sync.example.com`.
	pub endpoint: SmolStr,
	/// The space's notification token.
	pub token: SmolStr,
}

impl SyncRegistration {
	/// The registration of `endpoint` under `token`.
	pub fn new(
		endpoint: impl Into<SmolStr>,
		token: impl Into<SmolStr>,
	) -> Self {
		Self {
			endpoint: SmolStr::new(endpoint.into().trim_end_matches('/')),
			token: token.into(),
		}
	}

	/// A fresh token: 32 random bytes, base64url.
	pub fn mint_token() -> Result<SmolStr> {
		base64::engine::general_purpose::URL_SAFE_NO_PAD
			.encode(SecureRandom::new()?.bytes::<32>())
			.xmap(SmolStr::from)
			.xok()
	}

	/// The registration as `authorizeSpaceSync` carries it.
	pub fn to_value(&self) -> Value {
		value!({ "endpoint": (self.endpoint.as_str()), "token": (self.token.as_str()) })
	}
}

/// One notification a space's host sends (`notifySpaceUpdate`'s `update`).
/// The space revision moves once per notice, so a `prev_space_rev` that is
/// not the last one seen reveals a missed notice, recovered by listing the
/// writer set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpaceNotice {
	/// A writer's repo moved (`com.atproto.space.defs#repoWrite`).
	RepoWrite {
		/// The writer, its repo's revision and digest.
		writer: WriterState,
		/// The space revision before this one.
		prev_space_rev: Option<Tid>,
	},
	/// A writer left the writer set (`com.atproto.space.defs#repoRemoved`).
	RepoRemoved {
		/// The repo removed.
		repo: Did,
		/// The space revision this recorded.
		space_rev: Tid,
		/// The space revision before this one.
		prev_space_rev: Option<Tid>,
	},
	/// The space was deleted: drop every copy of it.
	SpaceDeleted,
	/// The registration lapsed with the syncer's last credential: nothing
	/// more is sent but a deletion until it authorizes again.
	RegistrationExpired {
		/// The space revision when it lapsed.
		space_rev: Tid,
	},
}

impl SpaceNotice {
	/// The `$type` of a repo write.
	pub const REPO_WRITE: &'static str = "com.atproto.space.defs#repoWrite";
	/// The `$type` of a removal.
	pub const REPO_REMOVED: &'static str = "com.atproto.space.defs#repoRemoved";
	/// The `$type` of a deletion.
	pub const SPACE_DELETED: &'static str =
		"com.atproto.space.notifySpaceUpdate#spaceDeleted";
	/// The `$type` of a lapsed registration.
	pub const REGISTRATION_EXPIRED: &'static str =
		"com.atproto.space.notifySpaceUpdate#registrationExpired";

	/// The notice `value` holds, by its `$type`.
	pub fn from_value(value: &Value) -> Result<Self> {
		let tid =
			|name: &str| -> Result<Tid> { Tid::parse(value[name].as_str()?) };
		let prev = || -> Result<Option<Tid>> {
			value["prevSpaceRev"]
				.as_str()
				.ok()
				.map(Tid::parse)
				.transpose()
		};
		match value["$type"].as_str()? {
			Self::REPO_WRITE => Self::RepoWrite {
				writer: WriterState::from_value(value)?,
				prev_space_rev: prev()?,
			},
			Self::REPO_REMOVED => Self::RepoRemoved {
				repo: Did::parse(value["repo"].as_str()?)?,
				space_rev: tid("spaceRev")?,
				prev_space_rev: prev()?,
			},
			Self::SPACE_DELETED => Self::SpaceDeleted,
			Self::REGISTRATION_EXPIRED => Self::RegistrationExpired {
				space_rev: tid("spaceRev")?,
			},
			other => bevybail!("an unknown space notice `{other}`"),
		}
		.xok()
	}

	/// The notice as the protocol carries it.
	pub fn to_value(&self) -> Value {
		let (r#type, mut value, prev) = match self {
			Self::RepoWrite {
				writer,
				prev_space_rev,
			} => (Self::REPO_WRITE, writer.to_value(), prev_space_rev),
			Self::RepoRemoved {
				repo,
				space_rev,
				prev_space_rev,
			} => (
				Self::REPO_REMOVED,
				value!({
					"repo": (repo.as_str()),
					"spaceRev": (space_rev.to_string()),
				}),
				prev_space_rev,
			),
			Self::SpaceDeleted => (Self::SPACE_DELETED, value!({}), &None),
			Self::RegistrationExpired { space_rev } => (
				Self::REGISTRATION_EXPIRED,
				value!({ "spaceRev": (space_rev.to_string()) }),
				&None,
			),
		};
		if let Some(prev) = prev {
			insert(&mut value, "prevSpaceRev", prev.to_string());
		}
		insert(&mut value, "$type", r#type);
		value
	}
}

/// Insert `field` into the map `value`, which every caller built.
fn insert(value: &mut Value, field: &str, item: impl Into<Value>) {
	value
		.insert(field, item)
		.unwrap_or_else(|_| unreachable!("a map takes a key"));
}

impl WriterState {
	/// A writer as `listWriters` and a `#repoWrite` carry it, `data` a
	/// byte string, `{"$bytes": ..}` on the json wire.
	pub fn from_value(value: &Value) -> Result<Self> {
		let data = SpaceCommit::bytes(&value["data"])?;
		Self {
			repo: Did::parse(value["repo"].as_str()?)?,
			repo_rev: Tid::parse(value["repoRev"].as_str()?)?,
			data: data
				.as_slice()
				.try_into()
				.map_err(|_| bevyhow!("a writer's `data` is 32 bytes"))?,
			space_rev: value["spaceRev"]
				.as_str()
				.ok()
				.map(Tid::parse)
				.transpose()?,
		}
		.xok()
	}

	/// The writer as the json wire carries it.
	pub fn to_value(&self) -> Value {
		let mut value = value!({
			"repo": (self.repo.as_str()),
			"repoRev": (self.repo_rev.to_string()),
			"data": {
				"$bytes": (base64::engine::general_purpose::STANDARD_NO_PAD
					.encode(self.data))
			},
		});
		if let Some(space_rev) = self.space_rev {
			insert(&mut value, "spaceRev", space_rev.to_string());
		}
		value
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn round_trips_every_notice() {
		let writer = WriterState {
			repo: Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap(),
			repo_rev: Tid::from_parts(10, 0),
			data: [7; 32],
			space_rev: Some(Tid::from_parts(11, 0)),
		};
		for notice in [
			SpaceNotice::RepoWrite {
				writer: writer.clone(),
				prev_space_rev: Some(Tid::from_parts(9, 0)),
			},
			SpaceNotice::RepoRemoved {
				repo: writer.repo.clone(),
				space_rev: Tid::from_parts(12, 0),
				prev_space_rev: None,
			},
			SpaceNotice::SpaceDeleted,
			SpaceNotice::RegistrationExpired {
				space_rev: Tid::from_parts(13, 0),
			},
		] {
			SpaceNotice::from_value(&notice.to_value())
				.unwrap()
				.xpect_eq(notice);
		}
	}
}
