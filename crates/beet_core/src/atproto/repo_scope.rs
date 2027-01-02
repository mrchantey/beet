//! [`RepoScope`]: which repo of an account a record lives in, its public one
//! or a member's within one space, and [`SpaceRef`], the space.
use crate::prelude::*;

/// One space: the account that is its authority, its type, an NSID naming the
/// modality and resolving to a declaration that defines no schema, and its
/// key, written `at:space/<authority>/<type>/<key>`, the protocol's
/// `space-ref` and the only form that parses.
///
/// A package's space is of type [`SpaceRef::PACKAGE`] keyed by the package's
/// name, its authority the account that owns the package.
///
/// ```
/// # use beet_core::prelude::*;
/// let space = SpaceRef::parse(
/// 	"at:space/did:plc:7bxw2ljdoqcny4rio7oiqsru/org.beet.space.package/todos",
/// )
/// .unwrap();
/// space.key.as_str().xpect_eq("todos");
/// space.r#type.xpect_eq(SpaceRef::PACKAGE);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct SpaceRef {
	/// The account that governs the space and issues its credentials.
	pub authority: Did,
	/// The modality, ie [`SpaceRef::PACKAGE`].
	pub r#type: Nsid,
	/// The space's key within its type and authority, keyed as an rkey is
	/// since it is a segment of every address in the space: a package's name
	/// for a package space.
	pub key: Rkey,
}

impl SpaceRef {
	/// The scheme and kind every space address opens with.
	pub const PREFIX: &'static str = "at:space/";
	/// The type every package's space shares, so one consent covers every
	/// package of an account.
	pub const PACKAGE: Nsid = nsid!("org.beet.space.package");
	/// The type of the space a package's backups are kept in, one a package
	/// beside its own, so whoever is let in to a package, or to every package
	/// of an account, is let in to no backup.
	pub const BACKUP: Nsid = nsid!("org.beet.space.backup");
	/// The type of a person's home, the records of theirs that apply in every
	/// package they open, one a person.
	pub const HOME: Nsid = nsid!("org.beet.space.home");
	/// The type of the space an atmosphere group keeps its members and roles
	/// in, one a group.
	pub const MEMBERS: Nsid = nsid!("org.atgrp.members");
	/// The type of the space an atmosphere group says what it is in, one a
	/// group.
	pub const META: Nsid = nsid!("org.atgrp.meta");
	/// The type of the space a person's invitations to groups arrive in, one
	/// a person.
	pub const INBOX: Nsid = nsid!("org.atgrp.inbox");

	/// `authority`'s space of `type` keyed `key`.
	pub fn new(authority: Did, r#type: Nsid, key: Rkey) -> Self {
		Self {
			authority,
			r#type,
			key,
		}
	}

	/// `authority`'s space of `type` keyed by the text `key`.
	///
	/// # Errors
	/// Errors when `key` is empty or holds a character an rkey may not.
	pub fn keyed(authority: Did, r#type: Nsid, key: &str) -> Result<Self> {
		Rkey::parse(key)
			.map_err(|err| {
				bevyhow!("`{key}` is no space key, keyed as an rkey is: {err}")
			})?
			.xmap(|key| Self::new(authority, r#type, key))
			.xok()
	}

	/// `authority`'s space of the package `name`.
	///
	/// # Errors
	/// Errors as [`keyed`](Self::keyed).
	pub fn package(authority: Did, name: &str) -> Result<Self> {
		Self::keyed(authority, Self::PACKAGE, name)
	}

	/// The space `authority` keeps the backups of the package `name` in.
	///
	/// # Errors
	/// Errors as [`keyed`](Self::keyed).
	pub fn backup(authority: Did, name: &str) -> Result<Self> {
		Self::keyed(authority, Self::BACKUP, name)
	}

	/// `authority`'s home, theirs alone.
	pub fn home(authority: Did) -> Self {
		Self::new(authority, Self::HOME, Rkey::SELF)
	}

	/// The space the group `authority` keeps its members and roles in.
	pub fn members(authority: Did) -> Self {
		Self::new(authority, Self::MEMBERS, Rkey::SELF)
	}

	/// The space the group `authority` says what it is in.
	pub fn meta(authority: Did) -> Self {
		Self::new(authority, Self::META, Rkey::SELF)
	}

	/// The space groups write `authority`'s invitations in.
	pub fn inbox(authority: Did) -> Self {
		Self::new(authority, Self::INBOX, Rkey::SELF)
	}

	/// Strict parse of `at:space/<authority>/<type>/<key>`. The alpha's
	/// `at://<did>/space/..` is refused, as the protocol refuses it.
	pub fn parse(space: &str) -> Result<Self> {
		let Some(rest) = space.strip_prefix(Self::PREFIX) else {
			bevybail!(
				"`{space}` is not a space: expected `at:space/<authority>/<type>/<key>`"
			);
		};
		match rest.split('/').collect::<Vec<_>>().as_slice() {
			[authority, r#type, key] => {
				Self::keyed(Did::parse(authority)?, Nsid::parse(r#type)?, key)
			}
			_ => bevybail!(
				"`{space}` is not a space: expected `at:space/<authority>/<type>/<key>`"
			),
		}
	}
}

impl core::fmt::Display for SpaceRef {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(
			f,
			"{}{}/{}/{}",
			Self::PREFIX,
			self.authority,
			self.r#type,
			self.key
		)
	}
}

impl core::str::FromStr for SpaceRef {
	type Err = BevyError;
	fn from_str(space: &str) -> Result<Self> { Self::parse(space) }
}

impl TryFrom<SmolStr> for SpaceRef {
	type Error = BevyError;
	fn try_from(space: SmolStr) -> Result<Self> { Self::parse(&space) }
}

impl From<SpaceRef> for SmolStr {
	fn from(space: SpaceRef) -> SmolStr { SmolStr::new(space.to_string()) }
}

/// Which repo of an account: its public repo, or one member's repo within one
/// space. A record is addressed within its scope, so a handle scoped to either
/// reads and writes the same way and never learns which it holds.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect,
)]
pub enum RepoScope {
	/// The account's public repo: what was published.
	#[default]
	Public,
	/// `author`'s repo within `space`, the account's own when `author` is the
	/// account.
	Space {
		/// The space.
		space: SpaceRef,
		/// The member who wrote the records.
		author: Did,
	},
}

impl RepoScope {
	/// `author`'s repo within `space`.
	pub fn space(space: SpaceRef, author: Did) -> Self {
		Self::Space { space, author }
	}

	/// The space this scope is within, `None` for the public repo.
	pub fn space_ref(&self) -> Option<&SpaceRef> {
		match self {
			Self::Public => None,
			Self::Space { space, .. } => Some(space),
		}
	}

	/// Whose repo this scope is when `account` holds the handle: the
	/// account's for its public repo, the author's within a space.
	pub fn repo<'a>(&'a self, account: &'a Did) -> &'a Did {
		match self {
			Self::Public => account,
			Self::Space { author, .. } => author,
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	const SPACE: &str = "at:space/did:plc:7bxw2ljdoqcny4rio7oiqsru/org.beet.space.package/todos";

	#[crate::test]
	fn round_trips_a_space() {
		SpaceRef::parse(SPACE).unwrap().to_string().xpect_eq(SPACE);
	}

	/// Only the one form parses: the alpha's, a handle and a bad key refused.
	#[crate::test]
	fn refuses_other_forms() {
		SpaceRef::parse(
			"at://did:plc:7bxw2ljdoqcny4rio7oiqsru/space/org.beet.space.package/todos",
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("at:space/");
		SpaceRef::parse(
			"at:space/beetmania.beet.org/org.beet.space.package/todos",
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("not a did");
		SpaceRef::parse(
			"at:space/did:plc:7bxw2ljdoqcny4rio7oiqsru/org.beet.space.package",
		)
		.unwrap_err();
		SpaceRef::parse(
			"at:space/did:plc:7bxw2ljdoqcny4rio7oiqsru/org.beet.space.package/a b",
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("no space key");
	}
}
