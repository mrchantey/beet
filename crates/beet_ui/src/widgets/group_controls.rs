//! The controls a page puts its user's part in a group in reach with:
//! [`GroupMembership`], [`GroupMembers`] and [`GroupInvitations`].
use super::group_view::GroupRefusal;
use super::group_view::GroupView;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Joining and leaving a group, placed by a page's author wherever it
/// belongs:
///
/// ```html
/// <GroupMembership/>
/// <GroupMembership group="did:plc:gardengardengardengarden"/>
/// ```
///
/// The group is the account the page's package belongs to where none is
/// named. Its user is shown how they stand in it and what they may do next
/// ([`GroupStanding`]): outside it a field to say who they are in and a
/// button asking to join, which the group's own policy answers, invited one
/// that joins, waiting one that stops, and in it their roles and a way to
/// leave, behind a disclosure so no single press leaves. A refusal is shown
/// beside them in the host's words.
///
/// Every control of a group reads as the runtime's user, so a page is served
/// saying to sign in, shows its user's own as its runtime boots, and places a
/// `<UserAccountControl/>` for them to sign in with. The site asks for what
/// groups need of them by `<AtprotoSignInRoutes groups=true/>`. The same
/// controls are drawn on the page and in the terminal.
#[template]
pub fn GroupMembership(group: Option<Did>) -> impl Bundle {
	GroupControl::Membership.bundle(group)
}

/// Who is in a group, each by the handle they go by and with the roles they
/// hold, for a user who is in it too:
///
/// ```html
/// <GroupMembers/>
/// ```
///
/// A member is listed once they said themselves that they are in it. The
/// group, and how the control is served, are as [`GroupMembership`]'s.
#[template]
pub fn GroupMembers(group: Option<Did>) -> impl Bundle {
	GroupControl::Members.bundle(group)
}

/// Every group's invitation waiting for the page's user, what it says and
/// the two answers to it:
///
/// ```html
/// <GroupInvitations/>
/// ```
///
/// Reading them makes the inbox a group invites the user in, so a page
/// holding one is where a person becomes one who can be invited. How the
/// control is served is as [`GroupMembership`]'s.
#[template]
pub fn GroupInvitations() -> impl Bundle {
	GroupControl::Invitations.bundle(None)
}

/// A page holding one shows its user's own as it opens.
impl NeedsRuntime for GroupMembership {}
/// A page holding one shows its user's own as it opens.
impl NeedsRuntime for GroupMembers {}
/// A page holding one shows its user's own as it opens.
impl NeedsRuntime for GroupInvitations {}

/// Which of the group controls an entity is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GroupControl {
	Membership,
	Members,
	Invitations,
}

impl GroupControl {
	/// The name of the field saying who asks to join.
	const MESSAGE: &'static str = "message";

	/// The control's own class.
	fn class(self) -> ClassName {
		match self {
			Self::Membership => ClassName::new_static("group-membership"),
			Self::Members => ClassName::new_static("group-members"),
			Self::Invitations => ClassName::new_static("group-invitations"),
		}
	}

	/// What a visitor signs in for.
	fn signed_out(self) -> &'static str {
		match self {
			Self::Membership => "Sign in to join",
			Self::Members => "Sign in to see who is in",
			Self::Invitations => "Sign in to see your invitations",
		}
	}

	/// The control, of `group`.
	fn bundle(self, group: Option<Did>) -> impl Bundle {
		let classes = Classes::new([GroupControlView::CLASS, self.class()]);
		let view = GroupControlView {
			control: self,
			group,
			changed: None,
		};
		rsx! {
			<div {(view, classes)}>
				<p>{self.signed_out()}</p>
			</div>
		}
	}
}

/// The root of a group control: what it shows and of which group, `None` for
/// its package's own.
#[derive(Debug, Clone, Component)]
pub(crate) struct GroupControlView {
	control: GroupControl,
	group: Option<Did>,
	/// How the user was last told they stand in a group, which no read says
	/// of one they wait on.
	changed: Option<(Did, GroupStanding)>,
}

/// A button of a group control: what it does, and to which group.
#[derive(Debug, Clone, Component)]
struct GroupButton {
	group: Did,
	op: GroupOp,
}

/// What a group control read.
pub(crate) enum GroupShown {
	/// The group, of a [`GroupControl::Membership`] or
	/// [`GroupControl::Members`].
	Group(UserGroup),
	/// The user's invitations.
	Invitations(Vec<UserInvitation>),
}

impl GroupView for GroupControlView {
	type Shown = GroupShown;

	fn signed_out(&self) -> Option<&'static str> {
		Some(self.control.signed_out())
	}

	async fn read(self, view: &AsyncEntity) -> Result<GroupShown> {
		if self.control == GroupControl::Invitations {
			return AskGroups::ask(view, ReadInvitations)
				.await
				.map(GroupShown::Invitations);
		}
		let group = Self::group(view, self.group).await?;
		let mut group = AskGroups::ask(view, ReadGroup { group }).await?;
		if let Some((changed, standing @ GroupStanding::Waiting)) = self.changed
			&& group.group == changed
		{
			group.standing = standing;
		}
		GroupShown::Group(group).xok()
	}

	fn draw(self, world: &mut World, view: Entity, shown: GroupShown) {
		match (shown, self.control) {
			(GroupShown::Group(group), GroupControl::Members) => {
				Self::draw_members(world, view, group)
			}
			(GroupShown::Group(group), _) => {
				Self::draw_membership(world, view, group)
			}
			(GroupShown::Invitations(invitations), _) => {
				Self::draw_invitations(world, view, invitations)
			}
		}
	}
}

impl GroupControlView {
	/// Observer: read every control again as the user joins or leaves.
	fn group_changed(
		ev: On<UserGroupChanged>,
		mut views: Query<(Entity, &mut GroupControlView)>,
		mut commands: Commands,
	) {
		for (entity, mut view) in views.iter_mut() {
			view.changed = Some((ev.group.clone(), ev.standing.clone()));
			commands.queue(move |world: &mut World| {
				Self::refresh(world, entity);
				// said once, of the user it was said to
				if let Some(mut view) = world.get_mut::<Self>(entity) {
					view.changed = None;
				}
			});
		}
	}

	/// How the user stands in `group`, and what they may do next.
	fn draw_membership(world: &mut World, view: Entity, group: UserGroup) {
		let UserGroup {
			group,
			name,
			standing,
			..
		} = group;
		let button = |op: GroupOp| GroupButton {
			group: group.clone(),
			op,
		};
		let join = GroupOp::Join { message: None };
		match standing {
			GroupStanding::Member { roles } => {
				let held = format!("You are in {name}: {}", Self::roles(&roles));
				let leave = format!("Leave {name}");
				world.spawn((ChildOf(view), rsx! {
					<p>{held}</p>
					<details>
						<summary>"Leave"</summary>
						<p>"You no longer read what its members do."</p>
						<Button action=true {(button(GroupOp::Leave), OnSpawn::observe(Self::pressed))}>{leave}</Button>
					</details>
				}))
			}
			GroupStanding::Admitted => world.spawn((ChildOf(view), rsx! {
				<p>{format!("{name} has let you in. Its members see you there once you join.")}</p>
				<Button action=true {(button(join), OnSpawn::observe(Self::pressed))}>"Join"</Button>
			})),
			GroupStanding::Invited => world.spawn((ChildOf(view), rsx! {
				<p>{format!("{name} invites you")}</p>
				<Button action=true {(button(join), OnSpawn::observe(Self::pressed))}>"Join"</Button>
				" "<Button variant=ButtonVariant::Text action=true {(button(GroupOp::Decline), OnSpawn::observe(Self::pressed))}>"No thanks"</Button>
			})),
			GroupStanding::Waiting => world.spawn((ChildOf(view), rsx! {
				<p>{format!("You asked to join {name}, and wait for a member to let you in")}</p>
				<Button action=true {(button(join), OnSpawn::observe(Self::pressed))}>"Ask again"</Button>
				" "<Button variant=ButtonVariant::Text action=true {(button(GroupOp::Cancel), OnSpawn::observe(Self::pressed))}>"Stop waiting"</Button>
			})),
			GroupStanding::Outside => world.spawn((ChildOf(view), rsx! {
				<Form {(button(join), OnSpawn::observe(Self::submitted))}>
					<TextField
						name={GroupControl::MESSAGE}
						placeholder="Say who you are"
						{Attribute::bundle("aria-label", "A message to the group")}
					/>
					<Button>{format!("Join {name}")}</Button>
				</Form>
			})),
		};
	}

	/// Who is in `group`.
	fn draw_members(world: &mut World, view: Entity, group: UserGroup) {
		if !matches!(
			group.standing,
			GroupStanding::Member { .. } | GroupStanding::Admitted
		) {
			let private = format!("Only who is in {} sees who is", group.name);
			world.spawn((ChildOf(view), rsx! { <p>{private}</p> }));
			return;
		}
		let members = group
			.members
			.into_iter()
			.map(|member| {
				let roles = Self::roles(&member.roles);
				rsx! { <li><strong>{member.name}</strong>" "<span>{roles}</span></li> }
			})
			.collect::<Vec<_>>();
		world.spawn((ChildOf(view), rsx! { <ul>{members}</ul> }));
	}

	/// The user's invitations, each with its answers.
	fn draw_invitations(
		world: &mut World,
		view: Entity,
		invitations: Vec<UserInvitation>,
	) {
		if invitations.is_empty() {
			world.spawn((ChildOf(view), rsx! { <p>"No invitations"</p> }));
			return;
		}
		let invitations = invitations
			.into_iter()
			.map(|invitation| {
				let button = |op: GroupOp| GroupButton {
					group: invitation.group.clone(),
					op,
				};
				let message = invitation
					.message
					.map(|message| format!(": {message}"))
					.unwrap_or_default();
				rsx! {
					<li>
						<strong>{invitation.name}</strong>{message}" "
						<Button action=true {(button(GroupOp::Join { message: None }), OnSpawn::observe(Self::pressed))}>"Join"</Button>
						" "<Button variant=ButtonVariant::Text action=true {(button(GroupOp::Decline), OnSpawn::observe(Self::pressed))}>"No thanks"</Button>
					</li>
				}
			})
			.collect::<Vec<_>>();
		world.spawn((ChildOf(view), rsx! { <ul>{invitations}</ul> }));
	}

	/// `roles` as a line.
	fn roles(roles: &[RoleId]) -> String {
		roles
			.iter()
			.map(|role| role.as_str())
			.collect::<Vec<_>>()
			.join(", ")
	}

	/// Observer: do what the button pressed says.
	fn pressed(
		ev: On<PointerUp>,
		buttons: AncestorQuery<(Entity, &GroupButton)>,
		views: AncestorQuery<Entity, With<GroupControlView>>,
		mut commands: Commands,
	) -> Result {
		let (entity, button) = buttons.get(ev.event_target())?;
		let view = views.get(entity)?;
		Self::change(&mut commands, view, button.clone());
		OK
	}

	/// Observer: ask to join, saying what the form holds.
	fn submitted(
		ev: On<Submit>,
		buttons: Query<&GroupButton>,
		views: AncestorQuery<Entity, With<GroupControlView>>,
		mut commands: Commands,
	) -> Result {
		let message = ev.values[GroupControl::MESSAGE]
			.as_str()
			.ok()
			.map(str::trim)
			.filter(|message| !message.is_empty())
			.map(SmolStr::from);
		let button = GroupButton {
			op: GroupOp::Join { message },
			..buttons.get(ev.form)?.clone()
		};
		let view = views.get(ev.form)?;
		Self::change(&mut commands, view, button);
		OK
	}

	/// Do `button`'s op, drawn by the [`UserGroupChanged`] it is followed by.
	fn change(commands: &mut Commands, view: Entity, button: GroupButton) {
		GroupRefusal::attempt(commands, view, async move |view| {
			let GroupButton { group, op } = button;
			AskGroups::ask(&view, ChangeGroup { group, op }).await?;
			OK
		});
	}
}

/// Registers the group controls, and keeps what each shows its user's.
#[derive(Debug, Default, Clone, Copy)]
pub struct GroupControlsPlugin;

impl Plugin for GroupControlsPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(GroupMembership, GroupMembers, GroupInvitations)>(
		)
		.register_type_data::<GroupMembership, ReflectNeedsRuntime>()
		.register_type_data::<GroupMembers, ReflectNeedsRuntime>()
		.register_type_data::<GroupInvitations, ReflectNeedsRuntime>()
		.add_observer(GroupControlView::group_changed);
		GroupControlView::install(app);
	}
}

#[cfg(test)]
mod test {
	use super::super::group_view::test_ext::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	const GARDEN: &str = "did:plc:gardengardengardengarden";

	fn did(did: &str) -> Did { Did::parse(did).unwrap() }

	/// How the user stands in the garden, and what they last asked of it.
	#[derive(Resource)]
	struct Garden {
		standing: GroupStanding,
		asked: Vec<GroupOp>,
	}

	/// The three controls of the garden, whose host lets in who it invited,
	/// makes the rest wait and lets no one leave.
	async fn world(standing: GroupStanding) -> (World, Entity) {
		let mut world = group_world();
		world.insert_resource(Garden {
			standing,
			asked: default(),
		});
		world.add_observer(
			|ev: On<AskGroups<ReadGroup>>, garden: Res<Garden>| {
				let members = match garden.standing {
					GroupStanding::Member { .. } => vec![UserGroupMember {
						did: did(EmulatorPds::TEST_DID),
						name: "ada.example".into(),
						roles: vec![RoleId::ADMIN, RoleId::MEMBER],
					}],
					_ => default(),
				};
				ev.reply.claim().unwrap().signal(Ok(UserGroup {
					group: ev.ask.group.clone(),
					name: "Garden club".into(),
					standing: garden.standing.clone(),
					members,
				}));
			},
		);
		world.add_observer(
			|ev: On<AskGroups<ReadInvitations>>, garden: Res<Garden>| {
				let invitations = match garden.standing {
					GroupStanding::Invited => vec![UserInvitation {
						group: did(GARDEN),
						name: "Garden club".into(),
						message: Some("come and dig".into()),
					}],
					_ => default(),
				};
				ev.reply.claim().unwrap().signal(Ok(invitations));
			},
		);
		world.add_observer(
			|ev: On<AskGroups<ChangeGroup>>,
			 mut garden: ResMut<Garden>,
			 mut commands: Commands| {
				garden.asked.push(ev.ask.op.clone());
				let standing = match (&ev.ask.op, &garden.standing) {
					(GroupOp::Leave, _) => {
						return ev
							.reply
							.claim()
							.unwrap()
							.signal(Err(bevyhow!("its only admin")));
					}
					(GroupOp::Join { .. }, GroupStanding::Invited) => {
						GroupStanding::Member {
							roles: vec![RoleId::MEMBER],
						}
					}
					(GroupOp::Join { .. }, _) => GroupStanding::Waiting,
					_ => GroupStanding::Outside,
				};
				// no host says who waits
				garden.standing = match &standing {
					GroupStanding::Waiting => GroupStanding::Outside,
					other => other.clone(),
				};
				commands.trigger(UserGroupChanged {
					group: ev.ask.group.clone(),
					standing: standing.clone(),
				});
				ev.reply.claim().unwrap().signal(Ok(standing));
			},
		);
		let root = world
			.spawn_template(rsx! {
				<main>
					<GroupMembership group={did(GARDEN)}/>
					<GroupMembers group={did(GARDEN)}/>
					<GroupInvitations/>
				</main>
			})
			.unwrap()
			.id();
		AsyncRunner::settle_async_tasks(&mut world).await;
		(world, root)
	}

	/// A visitor is asked to sign in, and a user invited joins from the
	/// invitation, every control then showing them in.
	#[beet_core::test]
	async fn an_invitation_is_taken_up() {
		let (mut world, root) = world(GroupStanding::Invited).await;
		text(&mut world, root)
			.xpect_contains("Sign in to join")
			.xpect_contains("Sign in to see who is in")
			.xpect_contains("Sign in to see your invitations");
		sign_in(&mut world, &did(EmulatorPds::TEST_DID)).await;
		text(&mut world, root)
			.xpect_contains("Garden club invites you")
			.xpect_contains("Only who is in Garden club sees who is")
			.xpect_contains(": come and dig")
			.xnot()
			.xpect_contains("Sign in");
		press(&mut world, "Join").await;
		text(&mut world, root)
			.xpect_contains("You are in Garden club: member")
			.xpect_contains("ada.example")
			.xpect_contains("admin, member")
			.xpect_contains("No invitations");
		// a refusal is shown beside what still holds, once
		for _ in 0..2 {
			press(&mut world, "Leave Garden club").await;
		}
		text(&mut world, root)
			.xpect_contains("You are in Garden club")
			.matches("its only admin")
			.count()
			.xpect_eq(1);
	}

	/// One not invited says who they are, waits, and stops waiting.
	#[beet_core::test]
	async fn asks_to_join() {
		let (mut world, root) = world(GroupStanding::Outside).await;
		sign_in(&mut world, &did(EmulatorPds::TEST_DID)).await;
		text(&mut world, root).xpect_contains("Join Garden club");
		submit(&mut world, value!({ "message": " Bob from the corner " }))
			.await;
		text(&mut world, root)
			.xpect_contains("wait for a member to let you in");
		press(&mut world, "Stop waiting").await;
		text(&mut world, root).xpect_contains("Join Garden club");
		world.resource::<Garden>().asked.clone().xpect_eq(vec![
			GroupOp::Join {
				message: Some("Bob from the corner".into()),
			},
			GroupOp::Cancel,
		]);
	}
}
