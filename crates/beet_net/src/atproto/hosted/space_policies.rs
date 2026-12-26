//! [`SpacePolicies`]: the kinds of space a host keeps, each a provider.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// The space policies a host understands, by the lexicon each is. A space is
/// created under one of them, and one it does not know is refused by name
/// rather than read as something more open.
#[derive(Clone, Resource)]
pub struct SpacePolicies(HashMap<Nsid, Arc<dyn SpacePolicyProvider>>);

impl core::fmt::Debug for SpacePolicies {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_set().entries(self.0.keys()).finish()
	}
}

/// A personalspace, a memberspace and a group's.
impl Default for SpacePolicies {
	fn default() -> Self {
		Self(default())
			.with(PersonalSpacePolicy)
			.with(MemberSpacePolicy)
			.with(GroupSpacePolicy)
	}
}

impl SpacePolicies {
	/// Understand `provider`'s policy too, in place of any of its lexicon.
	pub fn with(mut self, provider: impl SpacePolicyProvider) -> Self {
		self.0.insert(provider.lexicon(), Arc::new(provider));
		self
	}

	/// The provider of `policy`.
	///
	/// ## Errors
	/// Errors naming the policy when this host knows none of its lexicon.
	pub fn of(
		&self,
		policy: &SpacePolicy,
	) -> Result<&Arc<dyn SpacePolicyProvider>> {
		let lexicon = policy.r#type()?;
		let refuse = |message: String| {
			BevyError::from(PdsRefusal::new("UnsupportedPolicy", message))
		};
		let provider = self.0.get(&lexicon).ok_or_else(|| {
			refuse(format!("this host keeps no space under `{lexicon}`"))
		})?;
		// a rule not kept is refused, never quietly dropped
		match provider.unsupported(policy) {
			Some(rule) => Err(refuse(format!(
				"this host does not keep `{rule}` of `{lexicon}`"
			))),
			None => provider.xok(),
		}
	}
}

/// One kind of space: who reads it, who writes it, and what it refuses.
pub trait SpacePolicyProvider: 'static + Send + Sync {
	/// The lexicon a policy of this kind names in its `$type`.
	fn lexicon(&self) -> Nsid;

	/// The first rule `policy` sets that this provider does not keep.
	fn unsupported(&self, policy: &SpacePolicy) -> Option<&'static str> {
		let _ = policy;
		None
	}

	/// Whether its authority lists members.
	fn lists_members(&self) -> bool { false }

	/// Whether someone other than the authority reads and writes the space,
	/// `member` what its list or its group's roles make of them, `None` for
	/// one in neither.
	fn access(
		&self,
		policy: &SpacePolicy,
		member: Option<&MemberAccess>,
	) -> SpaceAccessRights;

	/// Refuse a write for what it means, ie the last of a role removed, given
	/// the account's rows as they are when it lands: it is asked again
	/// wherever another write lands first.
	fn check_write(&self, write: SpaceWrite) -> SendBoxedFuture<Result> {
		let _ = write;
		Box::pin(async { OK })
	}
}

/// What a policy lets someone other than its authority do in a space.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpaceAccessRights {
	/// They read every repo in it.
	pub read: bool,
	/// They write their own repo in it.
	pub write: bool,
}

/// A write to a space, as its policy is asked of it.
pub struct SpaceWrite {
	/// The space.
	pub space: SpaceRef,
	/// Its policy.
	pub policy: SpacePolicy,
	/// Whose repo is written.
	pub author: Did,
	/// Each record changed and its body, `None` for a delete.
	pub changes: Vec<(Nsid, Rkey, Option<AtprotoValue>)>,
	/// The account's rows.
	pub rows: TableStore,
}

/// `com.atproto.personalspace.policy`: the authority alone.
#[derive(Debug, Clone, Copy, Default)]
pub struct PersonalSpacePolicy;

impl SpacePolicyProvider for PersonalSpacePolicy {
	fn lexicon(&self) -> Nsid { SpacePolicy::PERSONAL }
	fn access(
		&self,
		_: &SpacePolicy,
		_: Option<&MemberAccess>,
	) -> SpaceAccessRights {
		default()
	}
}

/// `com.atproto.memberspace.policy`: the authority and the members it lists,
/// and whoever else its `publicRead` and `publicWrite` let.
#[derive(Debug, Clone, Copy, Default)]
pub struct MemberSpacePolicy;

impl SpacePolicyProvider for MemberSpacePolicy {
	fn lexicon(&self) -> Nsid { SpacePolicy::MEMBER }
	fn unsupported(&self, policy: &SpacePolicy) -> Option<&'static str> {
		let value = policy.value();
		(value["publishMembers"].as_bool().ok() == Some(true))
			.then_some("publishMembers")
			.or_else(|| {
				value["allowedApps"]
					.as_list()
					.is_ok()
					.then_some("allowedApps")
			})
	}
	fn lists_members(&self) -> bool { true }
	fn access(
		&self,
		policy: &SpacePolicy,
		member: Option<&MemberAccess>,
	) -> SpaceAccessRights {
		SpaceAccessRights {
			read: policy.public_read()
				|| member.is_some_and(|member| member.read),
			// one listed as no writer is none, whoever else may
			write: member
				.map_or_else(|| policy.public_write(), |member| member.write),
		}
	}
}

/// `org.atgrp.policy`: the group and whoever holds a role it grants, and
/// anyone else its `publicRead` lets.
#[derive(Debug, Clone, Copy, Default)]
pub struct GroupSpacePolicy;

impl SpacePolicyProvider for GroupSpacePolicy {
	fn lexicon(&self) -> Nsid { GroupPolicy::NSID }
	fn unsupported(&self, policy: &SpacePolicy) -> Option<&'static str> {
		// one that does not read grants nobody anything, and one naming a role
		// twice says two things of it
		let is_kept = policy.group().is_ok_and(|policy| {
			policy.is_none_or(|policy| {
				let roles = policy.grants.iter().map(|grant| &grant.role);
				roles.collect::<HashSet<_>>().len() == policy.grants.len()
			})
		});
		(!is_kept).then_some("grants")
	}
	fn access(
		&self,
		policy: &SpacePolicy,
		member: Option<&MemberAccess>,
	) -> SpaceAccessRights {
		SpaceAccessRights {
			read: policy.public_read()
				|| member.is_some_and(|member| member.read),
			write: member.is_some_and(|member| member.write),
		}
	}
}
