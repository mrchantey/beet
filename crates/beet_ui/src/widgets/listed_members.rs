//! [`ListedMembers`]: who is in a package keeping the list of its members
//! itself, as a [`GroupMembers`](crate::prelude::GroupMembers) shows and changes it.
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Who is in a package that lists them itself ([`PackageMember`]), each
/// change a record of its own collection, made as the runtime's user by what
/// that grants them, with no group to act as.
pub(super) struct ListedMembers {
	/// The package's records.
	records: Records,
	/// Its account, its admin whether or not it is listed.
	owner: Did,
}

impl ListedMembers {
	/// Those of the package of `view`, `None` where it keeps no such list, or
	/// nothing says whose it is.
	pub async fn of(view: &AsyncEntity) -> Result<Option<Self>> {
		let owner = view
			.with_state::<PackageSpaceQuery, _>(|view, spaces| {
				spaces.authority(view).ok().flatten()
			})
			.await?;
		let Some(owner) = owner else {
			return None.xok();
		};
		let package = PackageCollections::of(view).await?;
		package
			.collections
			.get(&PackageMember::COLLECTION)
			.is_some_and(CollectionDecl::is_package_kept)
			.then(|| Self {
				records: package.records,
				owner,
			})
			.xok()
	}

	/// Whether the runtime's user holds `verb` on the list.
	async fn holds(&self, verb: RecordVerb) -> Result<bool> {
		self.records
			.user_holds(&PackageMember::COLLECTION, None, verb, None)
			.await
	}

	/// The record listing `did`.
	fn id_of(did: &Did) -> Result<RecordId> {
		RecordId::named(PackageMember::COLLECTION, PackageMember::key_of(did)?)
			.xok()
	}

	/// Who is in it, and what the user, `user`, may do about that.
	pub async fn read(
		&self,
		view: &AsyncEntity,
		user: Option<Did>,
	) -> Result<UserRoster> {
		let account = |did: &Did| FindAccount {
			account: did.as_str().into(),
		};
		let owner = AskGroups::ask(view, account(&self.owner)).await?;
		let roster = |access, people| UserRoster {
			group: self.owner.clone(),
			name: owner.name.clone(),
			access,
			people,
			waiting: Vec::new(),
			is_listed: true,
		};
		let listed = match self.records.list(&PackageMember::COLLECTION).await {
			Ok(listed) => listed,
			Err(failure) if failure.kind == RecordFailureKind::Refused => {
				return roster(RosterAccess::Outside, Vec::new()).xok();
			}
			Err(failure) => return Err(failure.into()),
		};
		let is_removable = self.holds(RecordVerb::Delete).await?;
		let mut people = vec![RosterPerson {
			did: self.owner.clone(),
			name: owner.name.clone(),
			roles: MemberAccess::authority(self.owner.clone()).roles,
			is_confirmed: true,
			is_user: user.as_ref() == Some(&self.owner),
			is_removable: false,
		}];
		for (key, member) in listed {
			let did = Did::parse(key.as_str())?;
			if did == self.owner {
				continue;
			}
			let name = member?["name"].as_str().map(SmolStr::from);
			let is_user = user.as_ref() == Some(&did);
			people.push(RosterPerson {
				is_user,
				name: name.unwrap_or_else(|_| did.as_str().into()),
				did,
				roles: vec![RoleId::MEMBER],
				is_confirmed: true,
				is_removable: is_removable && !is_user,
			});
		}
		let access = match self.holds(RecordVerb::Create).await? || is_removable
		{
			true => RosterAccess::Acting,
			false => RosterAccess::Member,
		};
		roster(access, people).xok()
	}

	/// Do `op`, as the user.
	///
	/// ## Errors
	/// Errors where an account does not resolve or is in already, and where
	/// the package's server refuses.
	pub async fn change(
		&self,
		view: &AsyncEntity,
		op: RosterOp,
	) -> Result<RosterChange> {
		let account = match &op {
			RosterOp::Invite { account } => account.clone(),
			RosterOp::Admit { did }
			| RosterOp::Deny { did }
			| RosterOp::Remove { did } => did.as_str().into(),
		};
		let found = AskGroups::ask(view, FindAccount { account }).await?;
		let id = Self::id_of(&found.did)?;
		let change = match op {
			RosterOp::Invite { .. } | RosterOp::Admit { .. } => {
				if found.did == self.owner
					|| self.records.stored(&id).await?.is_some()
				{
					bevybail!("{} is in already", found.name);
				}
				let member = value!({ "name": (found.name.as_str()) });
				self.records.put(&id, member).await?;
				RosterChange::Admitted(found.name)
			}
			RosterOp::Remove { .. } => {
				self.records.remove(&id).await?;
				RosterChange::Removed(found.name)
			}
			RosterOp::Deny { .. } => {
				bevybail!(
					"nobody asks to be let in to a list its package keeps"
				)
			}
		};
		let changed = RosterChanged {
			group: self.owner.clone(),
			change: Some(change.clone()),
		};
		view.world()
			.with(move |world: &mut World| world.trigger(changed))
			.await;
		change.xok()
	}
}
