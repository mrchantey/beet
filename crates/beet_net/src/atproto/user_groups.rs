//! Answers what a page asks about its user's groups, each [`AskGroups`],
//! over their own account.
use super::manage_roster::ManageRoster;
use crate::prelude::*;
use beet_core::prelude::*;

/// Answers each [`AskGroups`] as the runtime's user ([`PersonGroups`]), never
/// as an account the scene declares: a site publishing as an account of its
/// own shows its visitors none of that account's groups. A [`ManageGroup`] is
/// the package's to answer, whose sign in it is.
#[derive(Debug, Default, Clone, Copy)]
pub struct UserGroupsPlugin;

impl Plugin for UserGroupsPlugin {
	fn build(&self, app: &mut App) {
		app.add_observer(Self::answer::<ReadGroup>)
			.add_observer(Self::answer::<ReadInvitations>)
			.add_observer(Self::answer::<ChangeGroup>)
			.add_observer(Self::answer::<ReadRoster>)
			.add_observer(Self::answer::<ChangeRoster>)
			.add_observer(Self::answer::<FindAccount>)
			.add_observer(Self::answer::<StopManagingGroup>)
			.add_observer(Self::answer::<ReadGroupTerms>)
			.add_observer(Self::answer::<ReportToGroup>)
			.add_observer(Self::answer::<AppealToGroup>)
			.add_observer(Self::answer::<ReadGroupNotices>)
			.add_observer(Self::answer::<ReadGroupLabels>)
			.add_observer(Self::answer::<ReadGroupReviews>)
			.add_observer(Self::answer::<ReviewInGroup>);
	}
}

/// A [`GroupAsk`] answered over the groups of the person asking.
trait AnswerGroups: GroupAsk {
	/// Its answer, `entity` the page's entity asking.
	async fn answer(
		self,
		entity: &AsyncEntity,
		groups: &PersonGroups,
	) -> Result<Self::Answer>;
}

impl UserGroupsPlugin {
	/// Observer: answer the ask with the user's groups.
	fn answer<Ask: AnswerGroups>(
		ev: On<AskGroups<Ask>>,
		mut commands: Commands,
	) {
		let Some(reply) = ev.reply.claim() else {
			return;
		};
		let (entity, ask) = (ev.entity, ev.ask.clone());
		commands.queue(move |world: &mut World| {
			let account = world
				.with_state::<AncestorQuery<&Pds, With<UserAccount>>, _>(
					|users| users.get(entity).ok().cloned(),
				);
			let Some(account) = account else {
				return reply.signal(Err(bevyhow!("sign in to be in a group")));
			};
			let resolver = world
				.get_resource::<DidResolver>()
				.cloned()
				.unwrap_or_default();
			let groups = PersonGroups::new(account).with_resolver(resolver);
			let Ok(mut entity) = world.get_entity_mut(entity) else {
				return reply.signal(Err(bevyhow!(
					"{entity} was despawned before its group was read"
				)));
			};
			entity.run_async_local(async move |entity: AsyncEntity| {
				reply.signal(ask.answer(&entity, &groups).await);
			});
		});
	}

	/// Tell whatever shows it of `event`.
	async fn tell(
		entity: &AsyncEntity,
		event: impl for<'a> Event<Trigger<'a>: Default>,
	) {
		entity
			.world()
			.with(move |world: &mut World| world.trigger(event))
			.await;
	}
}

impl AnswerGroups for ReadGroup {
	async fn answer(
		self,
		_: &AsyncEntity,
		groups: &PersonGroups,
	) -> Result<UserGroup> {
		groups.read(&self.group).await
	}
}

impl AnswerGroups for ReadInvitations {
	async fn answer(
		self,
		_: &AsyncEntity,
		groups: &PersonGroups,
	) -> Result<Vec<UserInvitation>> {
		groups
			.invitations()
			.await?
			.into_iter()
			.filter(|invitation| !invitation.is_expired())
			.map(|invitation| UserInvitation {
				group: invitation.group,
				name: invitation.name,
				message: invitation.invite.message,
			})
			.collect::<Vec<_>>()
			.xok()
	}
}

impl AnswerGroups for ChangeGroup {
	async fn answer(
		self,
		entity: &AsyncEntity,
		groups: &PersonGroups,
	) -> Result<GroupStanding> {
		let Self { group, op } = self;
		let standing = match op {
			GroupOp::Join { message } => {
				match groups.join(&group, message.as_deref()).await? {
					JoinOutcome::Joined => groups.standing(&group).await?,
					JoinOutcome::Waiting => GroupStanding::Waiting,
				}
			}
			GroupOp::Cancel => {
				groups.cancel(&group).await?;
				GroupStanding::Outside
			}
			GroupOp::Decline => {
				groups.decline(&group).await?;
				GroupStanding::Outside
			}
			GroupOp::Leave => {
				groups.leave(&group).await?;
				GroupStanding::Outside
			}
		};
		UserGroupsPlugin::tell(entity, UserGroupChanged {
			group,
			standing: standing.clone(),
		})
		.await;
		standing.xok()
	}
}

impl AnswerGroups for ReadRoster {
	async fn answer(
		self,
		entity: &AsyncEntity,
		groups: &PersonGroups,
	) -> Result<UserRoster> {
		ManageRoster::of(entity, groups, self.group)
			.await?
			.read()
			.await
	}
}

impl AnswerGroups for FindAccount {
	async fn answer(
		self,
		entity: &AsyncEntity,
		groups: &PersonGroups,
	) -> Result<FoundAccount> {
		// asked as the user, of no group
		let user = groups.account.did().clone();
		ManageRoster::of(entity, groups, user)
			.await?
			.find(&self.account)
			.await
	}
}

impl AnswerGroups for ChangeRoster {
	async fn answer(
		self,
		entity: &AsyncEntity,
		groups: &PersonGroups,
	) -> Result<RosterChange> {
		let Self { group, op } = self;
		let change = ManageRoster::of(entity, groups, group.clone())
			.await?
			.change(op)
			.await?;
		UserGroupsPlugin::tell(entity, RosterChanged {
			group,
			change: Some(change.clone()),
		})
		.await;
		change.xok()
	}
}

impl AnswerGroups for StopManagingGroup {
	async fn answer(
		self,
		entity: &AsyncEntity,
		groups: &PersonGroups,
	) -> Result {
		let group = self.group;
		ManageRoster::of(entity, groups, group.clone())
			.await?
			.stop()
			.await?;
		UserGroupsPlugin::tell(entity, RosterChanged {
			group,
			change: None,
		})
		.await;
		OK
	}
}

impl AnswerGroups for ReadGroupTerms {
	async fn answer(
		self,
		_: &AsyncEntity,
		groups: &PersonGroups,
	) -> Result<GroupTerms> {
		groups.terms(&self.group).await
	}
}

impl AnswerGroups for ReportToGroup {
	async fn answer(self, _: &AsyncEntity, groups: &PersonGroups) -> Result {
		groups.report(&self.group, &self.report).await
	}
}

impl AnswerGroups for AppealToGroup {
	async fn answer(self, _: &AsyncEntity, groups: &PersonGroups) -> Result {
		groups
			.appeal(&self.group, &self.subject, self.note.as_deref())
			.await
	}
}

impl AnswerGroups for ReadGroupNotices {
	async fn answer(
		self,
		_: &AsyncEntity,
		groups: &PersonGroups,
	) -> Result<GroupNotices> {
		GroupNotices {
			name: groups.name(&self.group).await,
			events: groups.moderation(&self.group).await?,
		}
		.xok()
	}
}

impl AnswerGroups for ReadGroupLabels {
	async fn answer(
		self,
		_: &AsyncEntity,
		groups: &PersonGroups,
	) -> Result<Vec<LabelValue>> {
		groups.labels(&self.group, &self.subject).await
	}
}

impl AnswerGroups for ReadGroupReviews {
	async fn answer(
		self,
		_: &AsyncEntity,
		groups: &PersonGroups,
	) -> Result<GroupReviews> {
		groups.moderates(&self.group).reviews(groups).await
	}
}

impl AnswerGroups for ReviewInGroup {
	async fn answer(
		self,
		entity: &AsyncEntity,
		groups: &PersonGroups,
	) -> Result {
		groups
			.moderates(&self.group)
			.review(&self.subject, self.op)
			.await?;
		UserGroupsPlugin::tell(entity, LabelsChanged {
			subject: self.subject,
		})
		.await;
		OK
	}
}
