//! The controls a page puts its user's part in a group in reach with:
//! [`GroupMembership`], [`GroupMembers`] and [`GroupInvitations`].
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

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
	/// The class each control carries, beside its own.
	const CLASS: ClassName = ClassName::new_static("group-control");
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
		let classes = Classes::new([Self::CLASS, self.class()]);
		rsx! {
			<div {(GroupControlView { control: self, group, reads: 0 }, classes)}>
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
	/// How many reads began, so one overtaken by another draws nothing.
	reads: usize,
}

/// A button of a group control: what it does, and to which group.
#[derive(Debug, Clone, Component)]
struct GroupButton {
	group: Did,
	op: GroupOp,
}

/// What a group control read.
enum GroupShown {
	/// Nobody is signed in.
	SignedOut,
	/// The group, of a [`GroupControl::Membership`] or
	/// [`GroupControl::Members`].
	Group(UserGroup),
	/// The user's invitations.
	Invitations(Vec<UserInvitation>),
}

impl GroupControlView {
	/// Observer: read what a control shows as it is placed.
	fn placed(ev: On<Insert<GroupControlView>>, mut commands: Commands) {
		let view = ev.event_target();
		commands.queue(move |world: &mut World| Self::read(world, view, None));
	}

	/// Observer: read every control again as another user signs in, or out.
	fn user_changed(
		_ev: On<UserAccountChanged>,
		views: Query<Entity, With<GroupControlView>>,
		mut commands: Commands,
	) {
		for view in views.iter() {
			commands
				.queue(move |world: &mut World| Self::read(world, view, None));
		}
	}

	/// Observer: read every control again as the user joins or leaves, a
	/// group they now wait on shown so, which no read says.
	fn group_changed(
		ev: On<UserGroupChanged>,
		views: Query<Entity, With<GroupControlView>>,
		mut commands: Commands,
	) {
		for view in views.iter() {
			let changed = (ev.group.clone(), ev.standing.clone());
			commands.queue(move |world: &mut World| {
				Self::read(world, view, Some(changed))
			});
		}
	}

	/// Read what `view` shows and draw it, `changed` how the user was just
	/// told they stand in a group.
	fn read(
		world: &mut World,
		view: Entity,
		changed: Option<(Did, GroupStanding)>,
	) {
		// a prefab is what a page is built from, never shown
		if world.get_entity(view).is_err() || Prefab::holds(world, view) {
			return;
		}
		let linked = world
			.with_state::<LinkedPackageQuery, _>(|linked| linked.get(view).ok());
		let is_signed_in = world
			.global_mut()
			.get::<UserAccount>()
			.is_some_and(|account| account.did.is_some());
		let Ok(mut entity) = world.get_entity_mut(view) else {
			return;
		};
		let Some(mut held) = entity.get_mut::<Self>() else {
			return;
		};
		held.reads += 1;
		let (control, reads) = (held.control, held.reads);
		let group = held.group.clone().or_else(|| {
			linked.map(|linked| linked.package().record().uri.did().clone())
		});
		entity.run_async_local(async move |view: AsyncEntity| -> Result {
			let shown = match (is_signed_in, control) {
				(false, _) => GroupShown::SignedOut.xok(),
				(true, GroupControl::Invitations) => {
					let (event, outcome) = ReadInvitations::new(view.id());
					Self::ask(&view, event.reply.clone(), event, outcome)
						.await
						.map(GroupShown::Invitations)
				}
				(true, _) => match group {
					Some(group) => {
						let (event, outcome) = ReadGroup::new(view.id(), group);
						Self::ask(&view, event.reply.clone(), event, outcome)
							.await
							.map(GroupShown::Group)
					}
					None => Err(bevyhow!(
						"name the `group`: this page is of no package"
					)),
				},
			};
			let shown = shown.map(|mut shown| {
				if let GroupShown::Group(group) = &mut shown
					&& let Some((changed, standing)) = changed
					&& group.group == changed
					&& standing == GroupStanding::Waiting
				{
					group.standing = standing;
				}
				shown
			});
			view.with(move |mut entity: EntityWorldMut| {
				if entity
					.get::<Self>()
					.is_some_and(|view| view.reads == reads)
				{
					Self::draw(&mut entity, control, shown);
				}
			})
			.await
		});
	}

	/// Trigger `event` and await its outcome, one nothing in the runtime
	/// answers refused here.
	async fn ask<Out: 'static + Send, E>(
		view: &AsyncEntity,
		reply: EventReply<Result<Out>>,
		event: E,
		outcome: OnceValueRx<Result<Out>>,
	) -> Result<Out>
	where
		E: for<'a> EntityEvent<Trigger<'a>: Default>,
	{
		view.with(move |mut entity: EntityWorldMut| {
			entity.trigger(|_| event);
			if let Some(reply) = reply.claim() {
				reply.signal(Err(bevyhow!(
					"this runtime reads no groups: its build has no `atproto`"
				)));
			}
		})
		.await?;
		outcome.wait().await
	}

	/// Draw `shown` in place of what the control held.
	fn draw(
		entity: &mut EntityWorldMut,
		control: GroupControl,
		shown: Result<GroupShown>,
	) {
		entity.despawn_children();
		let view = entity.id();
		entity.world_scope(|world| match shown {
			Ok(GroupShown::SignedOut) => {
				world.spawn((ChildOf(view), rsx! {
					<p>{control.signed_out()}</p>
				}));
			}
			Ok(GroupShown::Group(group)) => match control {
				GroupControl::Members => Self::draw_members(world, view, group),
				_ => Self::draw_membership(world, view, group),
			},
			Ok(GroupShown::Invitations(invitations)) => {
				Self::draw_invitations(world, view, invitations)
			}
			Err(err) => Self::draw_refusal(world, view, &err),
		});
	}

	/// Say why, beneath what is shown.
	fn draw_refusal(world: &mut World, view: Entity, err: &BevyError) {
		let err = err.to_string();
		world.spawn((ChildOf(view), GroupRefusal, rsx! {
			<p role="alert">{err}</p>
		}));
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
			let private =
				format!("Only who is in {} sees who is", group.name);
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
		refusals: Query<(Entity, &ChildOf), With<GroupRefusal>>,
		mut commands: Commands,
	) -> Result {
		let (entity, button) = buttons.get(ev.event_target())?;
		let view = views.get(entity)?;
		Self::change(&mut commands, view, button.clone(), &refusals);
		OK
	}

	/// Observer: ask to join, saying what the form holds.
	fn submitted(
		ev: On<Submit>,
		buttons: Query<&GroupButton>,
		views: AncestorQuery<Entity, With<GroupControlView>>,
		refusals: Query<(Entity, &ChildOf), With<GroupRefusal>>,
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
		Self::change(&mut commands, view, button, &refusals);
		OK
	}

	/// Do `button`'s op, a refusal shown on `view` in place of the last. A
	/// change is drawn by the [`UserGroupChanged`] it is followed by.
	fn change(
		commands: &mut Commands,
		view: Entity,
		button: GroupButton,
		refusals: &Query<(Entity, &ChildOf), With<GroupRefusal>>,
	) {
		for (refusal, _) in
			refusals.iter().filter(|(_, parent)| parent.parent() == view)
		{
			commands.entity(refusal).try_despawn();
		}
		commands.entity(view).queue_async(
			async move |view: AsyncEntity| -> Result {
				let (event, outcome) =
					ChangeGroup::new(view.id(), button.group, button.op);
				if let Err(err) =
					Self::ask(&view, event.reply.clone(), event, outcome).await
				{
					view.with(move |mut entity: EntityWorldMut| {
						let view = entity.id();
						entity.world_scope(|world| {
							Self::draw_refusal(world, view, &err)
						});
					})
					.await?;
				}
				OK
			},
		);
	}
}

/// A line of a group control saying why the last thing asked was refused.
#[derive(Debug, Clone, Copy, Component)]
struct GroupRefusal;

/// Registers the group controls, and keeps what each shows its user's.
#[derive(Debug, Default, Clone, Copy)]
pub struct GroupControlsPlugin;

impl Plugin for GroupControlsPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(GroupMembership, GroupMembers, GroupInvitations)>()
			.register_type_data::<GroupMembership, ReflectNeedsRuntime>()
			.register_type_data::<GroupMembers, ReflectNeedsRuntime>()
			.register_type_data::<GroupInvitations, ReflectNeedsRuntime>()
			.add_observer(GroupControlView::placed)
			.add_observer(GroupControlView::user_changed)
			.add_observer(GroupControlView::group_changed);
	}
}

#[cfg(test)]
mod test {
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
		let mut world = (
			AsyncPlugin,
			TemplatePlugin,
			RecordPlugin,
			BsxDefaultsPlugin,
			FormPlugin,
		)
			.into_world();
		world.insert_resource(Garden {
			standing,
			asked: default(),
		});
		world.add_observer(|ev: On<ReadGroup>, garden: Res<Garden>| {
			let members = match garden.standing {
				GroupStanding::Member { .. } => vec![UserGroupMember {
					did: did(EmulatorPds::TEST_DID),
					name: "ada.example".into(),
					roles: vec![RoleId::ADMIN, RoleId::MEMBER],
				}],
				_ => default(),
			};
			ev.reply.claim().unwrap().signal(Ok(UserGroup {
				group: ev.group.clone(),
				name: "Garden club".into(),
				standing: garden.standing.clone(),
				members,
			}));
		});
		world.add_observer(|ev: On<ReadInvitations>, garden: Res<Garden>| {
			let invitations = match garden.standing {
				GroupStanding::Invited => vec![UserInvitation {
					group: did(GARDEN),
					name: "Garden club".into(),
					message: Some("come and dig".into()),
				}],
				_ => default(),
			};
			ev.reply.claim().unwrap().signal(Ok(invitations));
		});
		world.add_observer(
			|ev: On<ChangeGroup>,
			 mut garden: ResMut<Garden>,
			 mut commands: Commands| {
				garden.asked.push(ev.op.clone());
				let standing = match (&ev.op, &garden.standing) {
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
					group: ev.group.clone(),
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

	async fn sign_in(world: &mut World) {
		world.global_mut().insert(UserAccount {
			did: Some(did(EmulatorPds::TEST_DID)),
			..default()
		});
		world.trigger(UserAccountChanged);
		AsyncRunner::settle_async_tasks(world).await;
	}

	fn text(world: &mut World, root: Entity) -> String {
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				world,
				root,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	/// Press the first button saying `words`.
	async fn press(world: &mut World, words: &str) {
		let button = world
			.query_once::<(&Value, &ChildOf)>()
			.into_iter()
			.find(|(value, _)| **value == Value::str(words))
			.unwrap()
			.1
			.parent();
		world.entity_mut(button).trigger(PointerUp::new(button));
		AsyncRunner::settle_async_tasks(world).await;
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
		sign_in(&mut world).await;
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
		sign_in(&mut world).await;
		text(&mut world, root).xpect_contains("Join Garden club");
		let form = world
			.query_once::<(Entity, &Element)>()
			.into_iter()
			.find(|(_, element)| element.tag() == "form")
			.unwrap()
			.0;
		let values = value!({ "message": " Bob from the corner " });
		world
			.entity_mut(form)
			.trigger(|form| Submit { form, values });
		AsyncRunner::settle_async_tasks(&mut world).await;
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
