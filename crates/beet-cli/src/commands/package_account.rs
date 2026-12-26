//! The declared accounts a verb over a package acts as.
use beet::prelude::*;

/// Whose package a verb over one acts on, the package's folder's own local
/// account unless `--account` names a declared one.
#[derive(Default, Reflect)]
pub(crate) struct AccountParams {
	/// The declared `<AtprotoAccount/>` whose package it is, a person's or a
	/// group's, by handle or did. The folder's own `.beet/pds/` when absent.
	account: Option<SmolStr>,
	/// The declared account of the member working on a group's package, whose
	/// own repo within it holds their branches. The one other account that
	/// signs in when absent.
	member: Option<SmolStr>,
}

/// The accounts a verb over a package acts as.
pub(crate) struct PackageAccount {
	/// The account whose package it is.
	pub account: Pds,
	/// Whose own repo within a group's package it compiles into, `None` on a
	/// person's own.
	pub member: Option<Pds>,
}

impl PackageAccount {
	/// The accounts `params` names, `None` where it names none.
	///
	/// ## Errors
	/// Errors where one is not declared, and where the account is a group's
	/// and which member acts is left to guess.
	pub async fn of(
		cx: &ActionContext<RequestParts>,
		params: &AccountParams,
	) -> Result<Option<Self>> {
		let Some(name) = params.account.clone() else {
			return match &params.member {
				Some(member) => bevybail!(
					"`--member={member}` works on a group's package: name the \
					 group, `--account`"
				),
				None => Ok(None),
			};
		};
		let account = declared_account(cx, name.clone()).await?;
		// a member named needs no session of the group's own
		if let Some(member) = params.member.clone() {
			return Self {
				account,
				member: declared_account(cx, member).await?.xsome(),
			}
			.xsome()
			.xok();
		}
		let member = match account.is_group().await? {
			true => sole_other(cx, account.did().clone()).await?.xsome(),
			false => None,
		};
		Self { account, member }.xsome().xok()
	}
}

/// The repo handle of the declared account `name`, by handle or did.
pub(crate) async fn declared_account(
	cx: &ActionContext<RequestParts>,
	name: SmolStr,
) -> Result<Pds> {
	cx.world()
		.with_state::<(AtprotoAccountQuery, Query<&Pds>), _>(
			move |(accounts, repos)| {
				let (entity, _) = accounts.by_handle(&name)?;
				repos.get(entity)?.clone().xok()
			},
		)
		.await
}

/// The one declared account but `group` that signs in: the member acting on
/// its package.
async fn sole_other(
	cx: &ActionContext<RequestParts>,
	group: Did,
) -> Result<Pds> {
	cx.world()
		.with_state::<(AtprotoAccountQuery, Query<&Pds>), _>(
			move |(accounts, repos)| {
				let others = accounts
					.iter()
					.filter(|(_, account)| {
						account.secret().is_some() && account.did() != &group
					})
					.collect::<Vec<_>>();
				let [(entity, _)] = others.as_slice() else {
					bevybail!(
						"{group} is a group, whose members each compile into \
						 their own repo of its packages: name yours, \
						 `--member`, one of the declared accounts that sign \
						 in: {}",
						others
							.iter()
							.map(|(_, account)| account.handle().as_str())
							.collect::<Vec<_>>()
							.join(", ")
					);
				};
				repos.get(*entity)?.clone().xok()
			},
		)
		.await
}
