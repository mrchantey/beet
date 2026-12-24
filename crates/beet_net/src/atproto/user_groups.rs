//! Answers what a page asks about its user's groups, [`ReadGroup`],
//! [`ReadInvitations`] and [`ChangeGroup`], over their own account.
use crate::prelude::*;
use beet_core::prelude::*;

/// Answers [`ReadGroup`], [`ReadInvitations`] and [`ChangeGroup`] as the
/// runtime's user ([`PersonGroups`]), never as an account the scene
/// declares: a site publishing as an account of its own shows its visitors
/// none of that account's groups.
#[derive(Debug, Default, Clone, Copy)]
pub struct UserGroupsPlugin;

impl Plugin for UserGroupsPlugin {
	fn build(&self, app: &mut App) {
		app.add_observer(Self::read_group)
			.add_observer(Self::read_invitations)
			.add_observer(Self::change_group);
	}
}

impl UserGroupsPlugin {
	/// Observer: read the group.
	fn read_group(ev: On<ReadGroup>, mut commands: Commands) {
		let group = ev.group.clone();
		Self::answer(
			&mut commands,
			ev.entity,
			&ev.reply,
			async move |_, groups| groups.read(&group).await,
		);
	}

	/// Observer: read the invitations.
	fn read_invitations(ev: On<ReadInvitations>, mut commands: Commands) {
		Self::answer(
			&mut commands,
			ev.entity,
			&ev.reply,
			async move |_, groups| {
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
			},
		);
	}

	/// Observer: change how the user stands, and tell whatever shows it.
	fn change_group(ev: On<ChangeGroup>, mut commands: Commands) {
		let (group, op) = (ev.group.clone(), ev.op.clone());
		Self::answer(
			&mut commands,
			ev.entity,
			&ev.reply,
			async move |entity: AsyncEntity, groups: PersonGroups| {
				let standing = match op {
					GroupOp::Join { message } => {
						match groups.join(&group, message.as_deref()).await? {
							JoinOutcome::Joined => {
								groups.standing(&group).await?
							}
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
				let changed = UserGroupChanged {
					group,
					standing: standing.clone(),
				};
				entity
					.world()
					.with(move |world: &mut World| world.trigger(changed))
					.await;
				standing.xok()
			},
		);
	}

	/// Answer `reply` with the outcome of `func` over the user's groups.
	fn answer<Out, Func>(
		commands: &mut Commands,
		entity: Entity,
		reply: &EventReply<Result<Out>>,
		func: Func,
	) where
		Out: 'static + Send,
		Func: 'static
			+ Send
			+ AsyncFnOnce(AsyncEntity, PersonGroups) -> Result<Out>,
	{
		let Some(reply) = reply.claim() else {
			return;
		};
		commands.queue(move |world: &mut World| {
			let Some(account) = world.global().get::<Pds>().cloned() else {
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
				reply.signal(func(entity, groups).await);
			});
		});
	}
}
