//! An atmosphere group's records ([atmospheregroups.org](https://atmospheregroups.org/spec/)):
//! who is a member, the roles they hold, and what each role may do in one
//! space.
//!
//! A group is an account many people act for. Its own records in its
//! [members space](SpaceRef::members) say who is in it, a
//! [`MembershipRecord`] each, holding [`RoleRecord`]s by [`RoleId`], and each
//! of its spaces has a [`GroupPolicy`] granting roles their reads and writes
//! there. [`MemberAccess`] is the answer they add up to for one account in
//! one space, whatever the space's policy is.
//!
//! The lexicons are the specification's, never published by beet.
use crate::prelude::*;

/// A role's id, the key of its [`RoleRecord`]: lowercase letters and dashes,
/// at least three, as a label value is spelled.
///
/// ```
/// # use beet_core::prelude::*;
/// RoleId::parse("moderator").unwrap();
/// RoleId::parse("ab").unwrap_err();
/// RoleId::parse("Mod").unwrap_err();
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
pub struct RoleId(SmolStr);

impl RoleId {
	/// The role that may do everything in a group, which its founder holds.
	pub const ADMIN: Self = Self(SmolStr::new_static("admin"));
	/// The role every member holds.
	pub const MEMBER: Self = Self(SmolStr::new_static("member"));
	/// The fewest characters an id has.
	pub const MIN_LEN: usize = 3;

	/// Parse a role id.
	///
	/// ## Errors
	/// Errors on any character but `a-z` and `-`, and on fewer than three.
	pub fn parse(text: &str) -> Result<Self> {
		let spelled = text
			.bytes()
			.all(|byte| byte.is_ascii_lowercase() || byte == b'-');
		match spelled && text.len() >= Self::MIN_LEN {
			true => Self(SmolStr::new(text)).xok(),
			false => bevybail!(
				"`{text}` is no role: lowercase letters and `-`, at least {}, \
				 ie `moderator`",
				Self::MIN_LEN
			),
		}
	}

	/// The key its [`RoleRecord`] lives at.
	pub fn rkey(&self) -> Rkey {
		Rkey::parse(&self.0).expect("a role id is a record key")
	}
}

/// `org.atgrp.membership`, one member of a group: the roles they hold,
/// keyed by their did in the group's repo of its members space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipRecord {
	/// The roles held.
	pub roles: Vec<RoleId>,
	/// When they were let in.
	#[serde(with = "timestamp_iso8601")]
	pub created_at: Timestamp,
}

impl AtprotoRecord for MembershipRecord {
	const COLLECTION: Nsid = nsid!("org.atgrp.membership");
}

impl MembershipRecord {
	/// A member let in now, holding `roles`.
	pub fn new(roles: impl IntoIterator<Item = RoleId>) -> Self {
		Self {
			roles: roles.into_iter().collect(),
			created_at: Timestamp::now(),
		}
	}

	/// The key `did`'s membership lives at.
	///
	/// ## Errors
	/// Errors where the did is no record key, ie a `did:web` with a port.
	pub fn rkey_of(did: &Did) -> Result<Rkey> { Rkey::parse(did.as_str()) }
}

/// `org.atgrp.role`, one role of a group and what it grants throughout it,
/// keyed by its [`RoleId`] in the group's repo of its members space. What it
/// grants in one space is that space's [`GroupPolicy`].
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleRecord {
	/// The name a person reads, the role's id where absent.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub display_name: Option<SmolStr>,
	/// What the role is for.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub description: Option<SmolStr>,
	/// Whether a member let in by asking holds it.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub default: bool,
	/// What its holders may do acting as the group, each an atproto
	/// permission string, ie `repo:org.beet.release`.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub permissions: Vec<SmolStr>,
	/// The roles its holders may give and take, [`ANY`](Self::ANY) for every
	/// one.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub can_assign: Vec<SmolStr>,
}

impl AtprotoRecord for RoleRecord {
	const COLLECTION: Nsid = nsid!("org.atgrp.role");
}

impl RoleRecord {
	/// What [`can_assign`](Self::can_assign) names every role by.
	pub const ANY: &'static str = "*";

	/// The role a group's founder holds, which may do anything as the group
	/// and give every role.
	pub fn admin() -> Self {
		Self {
			display_name: Some("Admin".into()),
			permissions: vec![
				PermissionSet::ManageAdmin.scope().into(),
				"space:*?collection=*".into(),
				"space:*?manage=create&manage=update&manage=delete".into(),
				"repo:*".into(),
				"blob:*/*".into(),
				// a package's own records, read and changed as the group
				"rpc:org.beet.records.getRecord?aud=*".into(),
				"rpc:org.beet.records.listRecords?aud=*".into(),
				"rpc:org.beet.records.changeRecord?aud=*".into(),
			],
			can_assign: vec![Self::ANY.into()],
			..default()
		}
	}

	/// Whether its holders, acting as the group, let people in and put them
	/// out: it writes and deletes a [`MembershipRecord`].
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// RoleRecord::admin().manages_members().xpect_true();
	/// RoleRecord::member().manages_members().xpect_false();
	/// ```
	pub fn manages_members(&self) -> bool {
		let permissions = PermissionSet::expand(&self.permissions.join(" "));
		let may = |action: &str| {
			permissions
				.split(' ')
				.filter_map(|scope| scope.strip_prefix("space:"))
				.filter_map(|scope| scope.split_once('?'))
				.filter(|(space, _)| {
					["*", SpaceRef::MEMBERS.as_str()].contains(space)
				})
				.any(|(_, params)| {
					let names = |param: &str, wanted: &str| {
						params.split('&').any(|held| {
							held.split_once('=').is_some_and(|(name, value)| {
								name == param && ["*", wanted].contains(&value)
							})
						})
					};
					// one naming no action holds every one
					names("collection", MembershipRecord::COLLECTION.as_str())
						&& (names("action", action)
							|| !params.contains("action="))
				})
		};
		may("create") && may("delete")
	}

	/// The role every member holds.
	pub fn member() -> Self {
		Self {
			display_name: Some("Member".into()),
			default: true,
			..default()
		}
	}
}

/// `org.atgrp.policy`, who reads and writes one space of a group: each
/// role's grant there. It says nothing of what a record in the space means,
/// which is its application's, ie a package's collection [`Grants`].
///
/// ```
/// # use beet_core::prelude::*;
/// let mut policy = GroupPolicy::package();
/// let moderator = RoleId::parse("moderator").unwrap();
/// policy.set_grant(RoleGrant::new(moderator.clone()).with_read(true));
/// policy.access(&[moderator]).xpect_eq((true, false));
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupPolicy {
	/// Whether anyone reads the space, which makes no one a member.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub public_read: bool,
	/// Whether the space is left out of the group's index of its spaces.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub unlisted: bool,
	/// Each role's grant, at most one a role.
	pub grants: Vec<RoleGrant>,
}

impl GroupPolicy {
	/// The policy's lexicon.
	pub const NSID: Nsid = nsid!("org.atgrp.policy");

	/// What a role needs in a package's space to merge into the group's own
	/// branches and to release them.
	pub const RELEASE: &'static str =
		"space:org.beet.space.package?collection=*";
	/// What a role needs in a package's space to change its policy.
	pub const CONFIGURE: &'static str =
		"space:org.beet.space.package?manage=update";

	/// A new package's: `admin` everything, `member` read, so a member runs
	/// the package and writes no branch of it until a role says so.
	pub fn package() -> Self {
		Self {
			grants: vec![
				RoleGrant::new(RoleId::ADMIN)
					.with_read(true)
					.with_write(true)
					.with_permissions(vec![
						Self::RELEASE.into(),
						Self::CONFIGURE.into(),
					]),
				RoleGrant::new(RoleId::MEMBER).with_read(true),
			],
			..default()
		}
	}

	/// A new package's backups': `admin` everything, and nobody else
	/// anything, since a backup holds what a folder shows its members only as
	/// it says.
	pub fn backup() -> Self {
		Self {
			grants: vec![
				RoleGrant::new(RoleId::ADMIN)
					.with_read(true)
					.with_write(true)
					.with_permissions(vec![
						format!("space:{}?collection=*", SpaceRef::BACKUP)
							.into(),
						format!("space:{}?manage=update", SpaceRef::BACKUP)
							.into(),
					]),
			],
			..default()
		}
	}

	/// The grant of `role`.
	pub fn grant(&self, role: &RoleId) -> Option<&RoleGrant> {
		self.grants.iter().find(|grant| &grant.role == role)
	}

	/// Give `grant`'s role that grant, replacing any it had.
	pub fn set_grant(&mut self, grant: RoleGrant) {
		match self.grants.iter_mut().find(|held| held.role == grant.role) {
			Some(held) => *held = grant,
			None => self.grants.push(grant),
		}
	}

	/// Whether a holder of `roles` reads and writes the space, the union of
	/// each role's grant.
	pub fn access(&self, roles: &[RoleId]) -> (bool, bool) {
		self.grants
			.iter()
			.filter(|grant| roles.contains(&grant.role))
			.fold((false, false), |(read, write), grant| {
				(read || grant.read, write || grant.write)
			})
	}
}

/// One role's grant in a space, see [`GroupPolicy`].
#[derive(Debug, Clone, PartialEq, Eq, SetWith, Serialize, Deserialize)]
pub struct RoleGrant {
	/// The role.
	#[set_with(skip)]
	pub role: RoleId,
	/// Whether its holders read every repo in the space.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub read: bool,
	/// Whether its holders write their own repo in the space.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub write: bool,
	/// What its holders may do in the space acting as the group, each an
	/// atproto permission string.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub permissions: Vec<SmolStr>,
}

impl RoleGrant {
	/// `role` granted nothing yet.
	pub fn new(role: RoleId) -> Self {
		Self {
			role,
			read: false,
			write: false,
			permissions: Vec::new(),
		}
	}
}

/// `org.atgrp.space`, one entry of a group's index of its spaces, in its
/// members space and written by its host alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupSpaceRecord {
	/// The space.
	pub space: SpaceRef,
	/// When it was created.
	#[serde(with = "timestamp_iso8601")]
	pub created_at: Timestamp,
}

impl AtprotoRecord for GroupSpaceRecord {
	const COLLECTION: Nsid = nsid!("org.atgrp.space");
}

/// What one account is in one space: the roles it holds, and whether it was
/// let in to read it and to write its own repo there. A space anyone reads
/// lets nobody in by that, so [`read`](Self::read) is a member's alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberAccess {
	/// The account.
	pub did: Did,
	/// The roles it holds.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub roles: Vec<RoleId>,
	/// Whether it was let in to read the space.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub read: bool,
	/// Whether it writes its own repo in the space.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub write: bool,
}

impl MemberAccess {
	/// `did`, holding no role and let in to nothing.
	pub fn none(did: Did) -> Self {
		Self {
			did,
			roles: Vec::new(),
			read: false,
			write: false,
		}
	}

	/// `did`, the account the space is of: an admin and a member under any
	/// policy.
	pub fn authority(did: Did) -> Self {
		Self {
			did,
			roles: vec![RoleId::ADMIN, RoleId::MEMBER],
			read: true,
			write: true,
		}
	}

	/// `did`, listed by a space keeping a plain list of its members.
	pub fn listed(did: Did, read: bool, write: bool) -> Self {
		Self {
			did,
			roles: vec![RoleId::MEMBER],
			read,
			write,
		}
	}

	/// `did`, holding `roles` of a group whose space has `policy`.
	pub fn of_roles(
		did: Did,
		roles: Vec<RoleId>,
		policy: &GroupPolicy,
	) -> Self {
		let (read, write) = policy.access(&roles);
		Self {
			did,
			roles,
			read,
			write,
		}
	}

	/// Whether it holds `role`.
	pub fn holds(&self, role: &RoleId) -> bool { self.roles.contains(role) }
}

/// What a package's server knows of its caller's place in the package's
/// space when it checks a [`Grants`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum CallerAccess {
	/// The caller is nobody there, or no grant asked.
	#[default]
	None,
	/// What the caller is there.
	Known(MemberAccess),
	/// Who is in the space could not be read, so nothing granted to a member
	/// or a role is given.
	Unread {
		/// Why.
		why: SmolStr,
	},
}

impl CallerAccess {
	/// What the caller is there, where it is known.
	pub fn known(&self) -> Option<&MemberAccess> {
		match self {
			Self::Known(access) => Some(access),
			_ => None,
		}
	}
}

impl From<MemberAccess> for CallerAccess {
	fn from(access: MemberAccess) -> Self { Self::Known(access) }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// The specification's lexicons, as published at the commit they name,
	/// and atproto's for labels, which they refer to.
	fn lexicons() -> LexiconSet {
		let mut set = LexiconSet::default();
		for fixture in [
			include_str!("fixtures/atgrp_lexicons.json"),
			include_str!("fixtures/label_lexicons.json"),
		] {
			let fixture = Value::parse_json(fixture).unwrap();
			// a method and a permission set are no record's schema
			for doc in fixture["lexicons"].as_list().unwrap() {
				let kind = &doc["defs"]["main"]["type"];
				if ["query", "procedure", "permission-set"]
					.iter()
					.any(|other| kind.as_str().is_ok_and(|kind| kind == *other))
				{
					continue;
				}
				set.insert_doc(doc.clone().into_serde().unwrap()).unwrap();
			}
		}
		set
	}

	fn role(text: &str) -> RoleId { RoleId::parse(text).unwrap() }

	fn ada() -> Did { Did::parse("did:web:ada.example").unwrap() }

	/// Each record as beet writes it is one the specification's own schema
	/// accepts, and reads back as itself.
	#[crate::test]
	fn writes_what_the_specification_accepts() {
		fn check<T>(nsid: &Nsid, record: T)
		where
			T: core::fmt::Debug + PartialEq + Serialize + DeserializeOwned,
		{
			let value = Value::from_serde(&record).unwrap();
			lexicons().validate(nsid.as_str(), &value).unwrap();
			value.into_serde::<T>().unwrap().xpect_eq(record);
		}
		check(
			&MembershipRecord::COLLECTION,
			MembershipRecord::new([RoleId::ADMIN, role("moderator")]),
		);
		check(&RoleRecord::COLLECTION, RoleRecord::admin());
		check(&RoleRecord::COLLECTION, RoleRecord::member());
		check(&GroupPolicy::NSID, GroupPolicy::package());
		check(&GroupSpaceRecord::COLLECTION, GroupSpaceRecord {
			space: SpaceRef::package(ada(), "todos").unwrap(),
			created_at: Timestamp::now(),
		});
		check(
			&GroupAboutRecord::COLLECTION,
			GroupAboutRecord::new("Garden club")
				.with_description("Grows things")
				.with_website("https://garden.example"),
		);
		check(&GroupConfigRecord::COLLECTION, GroupConfigRecord {
			join_policy: JoinPolicy::Invite,
		});
		check(&DeclarationRecord::COLLECTION, DeclarationRecord {});
		check(&ConfirmationRecord::COLLECTION, ConfirmationRecord {
			created_at: Timestamp::now(),
		});
		check(
			&InviteRecord::COLLECTION,
			InviteRecord::new()
				.with_expires_at(Timestamp::now())
				.with_message("Come and dig"),
		);
		let post = AtUri::parse(
			"at:space/did:web:ada.example/org.beet.space.package/todos/did:web:ada.example/org.beet.test.todo/a",
		)
		.unwrap();
		let off_topic = LabelValue::parse("off-topic").unwrap();
		check(
			&LabelRecord::COLLECTION,
			LabelRecord::new(LabelSubject::Record(post), off_topic.clone())
				.with_exp(Timestamp::now()),
		);
		check(&LabelerRecord::COLLECTION, LabelerRecord {
			policies: LabelerPolicies {
				label_values: vec![LabelValue::TAKEDOWN, off_topic.clone()],
				label_value_definitions: vec![LabelDefinition::new(
					off_topic,
					"en",
					"Off topic",
					"Not about the garden",
				)],
			},
			reason_types: Some(ReportReason::ALL.to_vec()),
			..default()
		});
		check(
			&RuleRecord::COLLECTION,
			RuleRecord::new("Be kind", "To each other and the worms")
				.with_order(1),
		);
		// the schemas are checking: a membership of no roles field is refused
		lexicons()
			.validate(
				MembershipRecord::COLLECTION.as_str(),
				&value!({ "createdAt": "2026-12-24T00:00:00Z" }),
			)
			.unwrap_err();
	}

	/// The members space is the specification's, expecting what beet writes.
	#[crate::test]
	fn names_the_members_space() {
		let space = SpaceRef::members(ada());
		let set = lexicons();
		let Some(LexiconKind::Space { collections, .. }) =
			set.def(space.r#type.as_str()).map(|def| &def.kind)
		else {
			panic!("`{}` is no space", space.r#type)
		};
		collections
			.contains(&MembershipRecord::COLLECTION)
			.xpect_true();
		collections.contains(&RoleRecord::COLLECTION).xpect_true();
	}

	#[crate::test]
	fn spells_a_role() {
		for text in ["", "ab", "Mod", "mod_1", "mod2", "über"] {
			RoleId::parse(text).unwrap_err();
		}
		role("co-host").rkey().as_str().xpect_eq("co-host");
	}

	/// Grants add up, and a role the policy never names holds nothing.
	#[crate::test]
	fn adds_up_the_roles_held() {
		let mut policy = GroupPolicy::package();
		policy.set_grant(RoleGrant::new(role("author")).with_write(true));
		let access =
			|roles: Vec<RoleId>| MemberAccess::of_roles(ada(), roles, &policy);
		let member = access(vec![RoleId::MEMBER]);
		(member.read, member.write).xpect_eq((true, false));
		let author = access(vec![RoleId::MEMBER, role("author")]);
		(author.read, author.write).xpect_eq((true, true));
		let stranger = access(vec![role("treasurer")]);
		(stranger.read, stranger.write).xpect_eq((false, false));
		stranger.holds(&role("treasurer")).xpect_true();
		// a role's grant is replaced, never doubled
		policy.set_grant(RoleGrant::new(role("author")));
		policy.grants.len().xpect_eq(3);
		policy.access(&[role("author")]).xpect_eq((false, false));
	}

	/// A space everyone reads makes nobody a member.
	#[crate::test]
	fn public_read_lets_nobody_in() {
		let policy = GroupPolicy {
			public_read: true,
			..GroupPolicy::package()
		};
		MemberAccess::of_roles(ada(), Vec::new(), &policy)
			.xpect_eq(MemberAccess::none(ada()));
	}
}
