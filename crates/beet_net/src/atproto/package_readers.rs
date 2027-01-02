//! [`PackageReader`]: who a package's space lets read it.
use crate::prelude::*;
use beet_core::prelude::*;

/// Somebody a package's space lets read it ([`Pds::package_readers`]), beside
/// the account it is of and a group's admins, who act as that account.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let member = PackageReader::Role { role: RoleId::MEMBER, is_let_in: true };
/// member.is_granted(&Grantee::Members).xpect_true();
/// member.is_granted(&Grantee::Nobody).xpect_false();
/// PackageReader::Anyone.is_granted(&Grantee::Members).xpect_false();
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageReader {
	/// Anybody at all, signed in or not.
	Anyone,
	/// Each account a memberspace lists.
	Listed,
	/// Whoever holds a role of the group.
	Role {
		/// The role.
		role: RoleId,
		/// Whether the policy lets its holders in to read, which makes them
		/// one of the space's [`Members`](Grantee::Members), rather than
		/// their reading it acting as the group alone.
		is_let_in: bool,
	},
	/// Whoever a policy of another lexicon lets in.
	Unknown(Nsid),
}

impl core::fmt::Display for PackageReader {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Anyone => write!(f, "anyone"),
			Self::Listed => write!(f, "its members"),
			Self::Role { role, .. } => write!(f, "whoever holds `{role}`"),
			Self::Unknown(policy) => {
				write!(f, "whoever its policy `{policy}` lets in")
			}
		}
	}
}

impl PackageReader {
	/// What `readers` are called together.
	pub fn name_all(readers: &[Self]) -> String {
		readers
			.iter()
			.map(Self::to_string)
			.collect::<Vec<_>>()
			.join(" and ")
	}

	/// Whether `grantee` takes in every one of them.
	pub fn is_granted(&self, grantee: &Grantee) -> bool {
		match (self, grantee) {
			(_, Grantee::Anyone) => true,
			// somebody signed out may be among them
			(Self::Anyone | Self::Unknown(_), _) => false,
			(_, Grantee::SignedIn) => true,
			(Self::Listed, Grantee::Members) => true,
			(Self::Listed, Grantee::Role(role)) => role == &RoleId::MEMBER,
			(Self::Role { is_let_in, .. }, Grantee::Members) => *is_let_in,
			(Self::Role { role, .. }, Grantee::Role(granted)) => {
				role == granted
			}
			_ => false,
		}
	}
}

impl SpacePolicy {
	/// Who the policy of the package space `space` lets read it, a group's
	/// admins left out.
	fn readers(&self, space: &SpaceRef) -> Result<Vec<PackageReader>> {
		if self.public_read() {
			return vec![PackageReader::Anyone].xok();
		}
		if let Some(group) = self.group()? {
			return group
				.grants
				.iter()
				.filter(|grant| {
					grant.read
						|| PermissionSet::reads(&grant.permissions, space)
				})
				.filter(|grant| grant.role != RoleId::ADMIN)
				.map(|grant| PackageReader::Role {
					role: grant.role.clone(),
					is_let_in: grant.read,
				})
				.collect::<Vec<_>>()
				.xok();
		}
		match self.r#type()? {
			personal if personal == SpacePolicy::PERSONAL => Vec::new(),
			member if member == SpacePolicy::MEMBER => {
				vec![PackageReader::Listed]
			}
			other => vec![PackageReader::Unknown(other)],
		}
		.xok()
	}
}

impl Pds {
	/// Who reads the package space this handle is scoped within, beside its
	/// account and, where that is a group, its admins: who its policy lets in,
	/// and each role that reads it acting as the group, whatever the policy
	/// says. Of a space yet to be made, who would once it is
	/// ([`create_package_space`](Self::create_package_space)).
	///
	/// ## Errors
	/// Errors where this handle's account may not read the policy, or its
	/// group's roles.
	pub async fn package_readers(&self) -> Result<Vec<PackageReader>> {
		let space = self.space_of("read its roles")?;
		let policy = self.package_policy().await?;
		let mut readers = policy.readers(space)?;
		if policy.public_read() || policy.group()?.is_none() {
			return readers.xok();
		}
		for role in self
			.group_members(&space.authority)?
			.list::<RoleRecord>()
			.await?
		{
			if !PermissionSet::reads(&role.value.permissions, space) {
				continue;
			}
			let id = RoleId::parse(role.rkey().as_str())?;
			if id != RoleId::ADMIN
				&& !readers.iter().any(
					|reader| matches!(reader, PackageReader::Role { role, .. } if *role == id),
				) {
				readers.push(PackageReader::Role {
					role: id,
					is_let_in: false,
				});
			}
		}
		readers.xok()
	}

	/// Those of [`package_readers`](Self::package_readers) the policy lets in,
	/// with no role of the group asked for.
	///
	/// ## Errors
	/// Errors where this handle's account may not read the policy.
	#[cfg(all(feature = "std", feature = "json", feature = "postcard"))]
	pub(crate) async fn policy_readers(&self) -> Result<Vec<PackageReader>> {
		self.package_policy()
			.await?
			.readers(self.space_of("read its policy")?)
	}

	/// The policy of the package space this handle is scoped within, the one
	/// it would be made under where there is none.
	async fn package_policy(&self) -> Result<SpacePolicy> {
		match self.space_policy().await? {
			Some(policy) => policy.xok(),
			None => self.new_package_policy().await,
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A package's space under `policy`, its account holding `roles`.
	async fn readers(
		policy: SpacePolicy,
		roles: &[(&str, &str)],
	) -> Vec<PackageReader> {
		let account = Pds::temp();
		let members = account.group_members(account.did()).unwrap();
		members.create_space().await.unwrap();
		for (role, permission) in roles {
			members
				.put(&Rkeyed::new(
					RoleId::parse(role).unwrap().rkey(),
					RoleRecord {
						permissions: vec![(*permission).into()],
						..default()
					},
				))
				.await
				.unwrap();
		}
		let space = account.package_space("todos").unwrap();
		space.create_space_under(policy).await.unwrap();
		space.package_readers().await.unwrap()
	}

	fn role(role: &str, is_let_in: bool) -> PackageReader {
		PackageReader::Role {
			role: RoleId::parse(role).unwrap(),
			is_let_in,
		}
	}

	/// The space of a package's backups, a group's or a person's, lets in
	/// nobody beside its account, before it is made and once it is, whoever may
	/// read or release the package: only a role that reads every space of the
	/// group's reads it.
	#[beet_core::test]
	async fn a_backup_space_lets_nobody_in() {
		let person = Pds::temp();
		let group = Pds::temp();
		let members = group.group_members(group.did()).unwrap();
		members.create_space().await.unwrap();
		let set_role = async |permissions: &[&str]| {
			let role = RoleRecord {
				permissions: permissions
					.iter()
					.map(|permission| (*permission).into())
					.collect(),
				..default()
			};
			let rkey = RoleId::parse("moderator").unwrap().rkey();
			members.put(&Rkeyed::new(rkey, role)).await.unwrap();
		};
		set_role(&[GroupPolicy::RELEASE, GroupPolicy::CONFIGURE]).await;
		for account in [&person, &group] {
			let space = account.backup_space("todos").unwrap();
			space.package_readers().await.unwrap().xpect_empty();
			space.create_package_space().await.unwrap().xpect_true();
			space.package_readers().await.unwrap().xpect_empty();
		}
		group
			.package_space("todos")
			.unwrap()
			.package_readers()
			.await
			.unwrap()
			.xpect_eq(vec![role("member", true), role("moderator", false)]);
		set_role(&["space:*?collection=*"]).await;
		group
			.backup_space("todos")
			.unwrap()
			.package_readers()
			.await
			.unwrap()
			.xpect_eq(vec![role("moderator", false)]);
	}

	/// Each kind of space lets in who its policy says, and a group's every
	/// role that reads it acting as the group.
	#[beet_core::test]
	async fn names_who_each_space_lets_in() {
		readers(SpacePolicy::personal(), &[]).await.xpect_empty();
		readers(SpacePolicy::member(false), &[])
			.await
			.xpect_eq(vec![PackageReader::Listed]);
		readers(SpacePolicy::member(true), &[])
			.await
			.xpect_eq(vec![PackageReader::Anyone]);
		let other = value!({ "$type": "com.example.policy" });
		readers(SpacePolicy::new(other.try_into().unwrap()).unwrap(), &[])
			.await
			.xpect_eq(vec![PackageReader::Unknown(nsid!(
				"com.example.policy"
			))]);

		let mut policy = GroupPolicy::package();
		policy.set_grant(
			RoleGrant::new(RoleId::parse("releaser").unwrap())
				.with_permissions(vec![GroupPolicy::RELEASE.into()]),
		);
		policy.set_grant(
			RoleGrant::new(RoleId::parse("author").unwrap()).with_write(true),
		);
		readers(SpacePolicy::of_group(&policy), &[
			("admin", "space:*"),
			("auditor", "space:*?action=read"),
			("editor", "repo:*"),
		])
		.await
		.xpect_eq(vec![
			role("member", true),
			role("releaser", false),
			role("auditor", false),
		]);
		policy.public_read = true;
		readers(SpacePolicy::of_group(&policy), &[])
			.await
			.xpect_eq(vec![PackageReader::Anyone]);
	}

	/// A space yet to be made is read by who it will be.
	#[beet_core::test]
	async fn names_who_a_space_to_come_lets_in() {
		let account = Pds::temp();
		let space = account.package_space("todos").unwrap();
		space.package_readers().await.unwrap().xpect_empty();
		// an account keeping a members space is a group
		let members = account.group_members(account.did()).unwrap();
		members.create_space().await.unwrap();
		space
			.package_readers()
			.await
			.unwrap()
			.xpect_eq(vec![role("member", true)]);
	}
}
