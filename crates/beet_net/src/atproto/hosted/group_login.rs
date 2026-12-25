//! [`GroupLogin`]: a group acted as by its members, each signed in as
//! themself.
use super::account_mail::AccountPerson;
use super::hosted_group::GroupBook;
use super::pds_host::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Lets someone act as a group because of who they are already signed in as,
/// one of its members as its records name them then. It keeps no list of its
/// own, so whoever joins may at once and whoever leaves no longer.
#[derive(Debug, Default, Clone, Copy)]
pub struct GroupLogin;

impl GroupLogin {
	/// What a [`HostedLogin`] of one names.
	pub const NAME: &'static str = "group";

	/// How a group is entered from the first: by no address and no password.
	pub(super) fn person() -> Result<AccountPerson> {
		AccountPerson {
			login: HostedLogin::new(Self::NAME, Value::Null)?.xsome(),
			..default()
		}
		.xok()
	}
}

impl AccountLoginProvider for GroupLogin {
	fn name(&self) -> &str { Self::NAME }

	fn check(
		&self,
		account: HostedPds,
		_login: HostedLogin,
		proof: LoginProof,
	) -> SendBoxedFuture<Result<Option<LoginApproval>>> {
		Box::pin(async move {
			let LoginProof::Account(member) = proof else {
				return Ok(None);
			};
			GroupBook::of_member(&account, &member)
				.await?
				.filter(|book| book.holds(&member))
				.map(|_| LoginApproval {
					approver: member,
					login: None,
				})
				.xok()
		})
	}
}

impl PdsHost {
	/// Whether the account `did` is a group.
	pub async fn is_group(&self, did: &Did) -> Result<bool> {
		Pds::new(self.account(did).await?).is_group().await
	}

	/// What lets `member`, who has shown who they are, act as `group`, `None`
	/// for one who is no member of it.
	pub async fn act_as_group(
		&self,
		group: &Did,
		member: &Did,
	) -> Result<Option<ProvenSignIn>> {
		let proof = LoginProof::Account(member.clone());
		match self.sign_in(group.as_str(), proof).await {
			Ok(proven) => proven.xsome().xok(),
			Err(err) if PdsRefusal::of(&err).is_some() => Ok(None),
			Err(err) => Err(err),
		}
	}
}
