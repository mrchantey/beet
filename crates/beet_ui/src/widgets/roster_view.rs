//! [`GroupMembers`]: who is in a group, and letting people in and out of it.
use super::group_controls::GroupControlView;
use super::group_view::GroupView;
use super::listed_members::ListedMembers;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Who is in a group, each by the handle they go by and with the roles they
/// hold, for a user who is in it too:
///
/// ```html
/// <GroupMembers/>
/// <GroupMembers manage=true/>
/// ```
///
/// A member is listed once they said themselves that they are in it. The
/// group, and how the control is served, are as [`GroupMembership`]'s.
///
/// `manage` lets whoever's role in the group changes its members do so there:
/// invite someone by their handle, answer who asks to join and take someone
/// out, told how long that takes to be felt. The page then acts as the group,
/// for that and nothing else, so they press a button and let it at the
/// group's host first, staying signed in as themselves. The site asks for
/// what that needs by `<AtprotoSignInRoutes members=true/>`.
///
/// A package keeping the list of its members itself ([`PackageMember`]) needs
/// no group: with `manage` whoever its collection lets do so lets people in and
/// takes them out as themselves, asked for nothing first.
///
/// Beside a list its collection grants to `members`, it answers who sees the
/// list where that is asked.
#[template]
pub fn GroupMembers(group: Option<Did>, #[prop] manage: bool) -> impl Bundle {
	let view = RosterView {
		group,
		manage,
		change: None,
	};
	rsx! {
		<div {(view, Classes::new([RosterView::CLASS, ClassName::new_static("group-members")]))}>
			<p>{RosterView::SIGNED_OUT}</p>
		</div>
	}
}

/// A page holding one shows its user's own as it opens.
impl NeedsRuntime for GroupMembers {}

/// The root of a [`GroupMembers`]: of which group, `None` for its package's
/// own.
#[derive(Debug, Clone, Component)]
pub(crate) struct RosterView {
	group: Option<Did>,
	/// Whether who is in it is changed here.
	manage: bool,
	/// What was last changed, said once.
	change: Option<RosterChange>,
}

impl GroupView for RosterView {
	type Shown = UserRoster;

	fn signed_out(&self) -> Option<&'static str> { Some(Self::SIGNED_OUT) }

	async fn read(self, view: &AsyncEntity) -> Result<UserRoster> {
		if self.group.is_none()
			&& let Some(listed) = ListedMembers::of(view).await?
		{
			let user = view
				.with_state::<AncestorQuery<&UserAccount>, _>(|view, users| {
					users.get(view).ok()?.did.clone()
				})
				.await?;
			return listed.read(view, user).await;
		}
		let group = Self::group(view, self.group).await?;
		AskGroups::ask(view, ReadRoster { group }).await
	}

	fn draw(self, world: &mut World, view: Entity, roster: UserRoster) {
		let access = match (self.manage, roster.access) {
			(_, RosterAccess::Outside) => {
				let private = match roster.is_listed {
					true => format!(
						"Only who is let in sees who is. Ask {} to let you in.",
						roster.name
					),
					false => {
						format!("Only who is in {} sees who is", roster.name)
					}
				};
				world.spawn((ChildOf(view), rsx! { <p>{private}</p> }));
				return;
			}
			(true, access) => access,
			(false, _) => RosterAccess::Member,
		};
		let felt = Self::felt(&roster);
		Self::draw_people(world, view, &roster, access);
		if let Some(change) = self.change {
			let said = Self::describe(&change, &felt);
			world.spawn((ChildOf(view), rsx! { <p role="status">{said}</p> }));
		}
		match access {
			RosterAccess::Manager => Self::draw_manage(world, view, &roster),
			RosterAccess::Acting => Self::draw_acting(world, view, roster),
			RosterAccess::Member | RosterAccess::Outside => {}
		}
	}
}

impl RosterView {
	const SIGNED_OUT: &'static str = "Sign in to see who is in";
	/// The name of the field saying who is invited.
	const ACCOUNT: &'static str = "account";

	/// Observer: read each again, saying what was changed.
	pub(crate) fn roster_changed(
		ev: On<RosterChanged>,
		views: Query<(Entity, &Self)>,
		mut commands: Commands,
	) {
		// one of its package's own group may be of this one
		let is_of = |view: &Self| {
			view.group.as_ref().is_none_or(|group| *group == ev.group)
		};
		for (entity, _) in views.iter().filter(|(_, view)| is_of(view)) {
			let change = ev.change.clone();
			commands.queue(move |world: &mut World| {
				let say = |world: &mut World, change| {
					if let Some(mut view) = world.get_mut::<Self>(entity) {
						view.change = change;
					}
				};
				say(world, change);
				Self::refresh(world, entity);
				say(world, None);
			});
		}
	}

	/// Observer: read each again as the user joins or leaves.
	pub(crate) fn group_changed(
		_: On<UserGroupChanged>,
		views: Query<Entity, With<Self>>,
		mut commands: Commands,
	) {
		for entity in views.iter() {
			commands
				.queue(move |world: &mut World| Self::refresh(world, entity));
		}
	}

	/// Change who is in the group of the control at `view`, or in the list its
	/// package keeps.
	async fn change(view: &AsyncEntity, group: Did, op: RosterOp) -> Result {
		let of_package = view
			.get::<Self, _>(|control| control.group.is_none())
			.await?;
		if of_package && let Some(listed) = ListedMembers::of(view).await? {
			return listed.change(view, op).await.map(drop);
		}
		AskGroups::ask(view, ChangeRoster { group, op })
			.await
			.map(drop)
	}

	/// When somebody taken out of `roster` is out, in words.
	fn felt(roster: &UserRoster) -> String {
		match roster.is_listed {
			true => "at once".into(),
			false => format!("within {}", Self::within()),
		}
	}

	/// How long somebody taken out may still be in, in words.
	fn within() -> String {
		let secs = RosterChange::REMOVED_WITHIN.as_secs();
		match (secs, secs.div_ceil(60)) {
			(..60, _) => format!("{secs} seconds"),
			(_, 1) => "a minute".into(),
			(_, minutes) => format!("{minutes} minutes"),
		}
	}

	/// What became of a change, in words, a removal `felt` then.
	fn describe(change: &RosterChange, felt: &str) -> String {
		match change {
			RosterChange::Invited(name) => format!(
				"{name} is invited, and is in once they sign in and press Join"
			),
			RosterChange::Admitted(name) => format!("{name} is in"),
			RosterChange::Denied(name) => {
				format!("{name} was turned down")
			}
			RosterChange::Removed(name) => format!(
				"{name} is out. They stop seeing and changing what is here {felt}."
			),
		}
	}

	/// A button of `op`, saying `words`.
	fn button(
		roster: &UserRoster,
		variant: ButtonVariant,
		words: impl Into<String>,
		op: RosterOp,
	) -> impl Bundle {
		let group = roster.group.clone();
		let words = words.into();
		let change = Self::on_press(move |view| {
			let (group, op) = (group.clone(), op.clone());
			async move { Self::change(&view, group, op).await }
		});
		rsx! { <Button variant=variant action=true {change}>{words}</Button> }
	}

	/// Everyone in it, each with a way to take them out where the page
	/// changes that.
	fn draw_people(
		world: &mut World,
		view: Entity,
		roster: &UserRoster,
		access: RosterAccess,
	) {
		let people = roster
			.people
			.iter()
			.filter(|person| {
				person.is_confirmed || access != RosterAccess::Member
			})
			.map(|person| {
				let mut held = GroupControlView::roles(&person.roles);
				if person.is_user {
					held.push_str(", you");
				}
				if !person.is_confirmed {
					held.push_str(", has yet to join");
				}
				let name = person.name.clone();
				// their own way out is `<GroupMembership/>`
				let removes =
					access == RosterAccess::Acting && person.is_removable;
				let remove = removes.then(|| {
					let felt = format!(
						"They stop seeing and changing what is here {}. What they copied before stays with them.",
						Self::felt(roster)
					);
					let button = Self::button(
						roster,
						ButtonVariant::default(),
						format!("Take {name} out"),
						RosterOp::Remove {
							did: person.did.clone(),
						},
					);
					rsx! {
						<details>
							<summary>"Take out"</summary>
							<p>{felt}</p>
							{button}
						</details>
					}
				});
				rsx! { <li><strong>{name.clone()}</strong>" "<span>{held}</span>{remove}</li> }
			})
			.collect::<Vec<_>>();
		world.spawn((ChildOf(view), rsx! { <ul>{people}</ul> }));
	}

	/// The way to have the page act as the group.
	fn draw_manage(world: &mut World, view: Entity, roster: &UserRoster) {
		let group = roster.group.clone();
		let manage = Self::on_press(move |view| {
			let ask = ManageGroup {
				group: group.clone(),
			};
			async move {
				AskGroups::ask(&view, ask).await?;
				view.with(|mut view: EntityWorldMut| {
					let entity = view.id();
					view.world_scope(|world| Self::refresh(world, entity));
				})
				.await
			}
		});
		let asked = format!(
			"You are asked first whether this page may change who is in {}. You stay signed in as yourself.",
			roster.name
		);
		world.spawn((ChildOf(view), rsx! {
			<Button action=true {manage}>"Invite or take out"</Button>
			<p>{asked}</p>
		}));
	}

	/// Who waits, a form inviting somebody, and a way to be done.
	fn draw_acting(world: &mut World, view: Entity, roster: UserRoster) {
		let waiting = roster
			.waiting
			.iter()
			.map(|request| {
				let message = request
					.message
					.as_ref()
					.map(|message| format!(": {message}"))
					.unwrap_or_default();
				let admit = Self::button(
					&roster,
					ButtonVariant::default(),
					"Let in",
					RosterOp::Admit {
						did: request.did.clone(),
					},
				);
				let deny = Self::button(
					&roster,
					ButtonVariant::Text,
					"Turn down",
					RosterOp::Deny {
						did: request.did.clone(),
					},
				);
				rsx! {
					<li>
						<strong>{request.name.clone()}</strong>" asks to join"{message}" "
						{admit}" "{deny}
					</li>
				}
			})
			.collect::<Vec<_>>();
		if !waiting.is_empty() {
			world.spawn((ChildOf(view), rsx! { <ul>{waiting}</ul> }));
		}
		let group = roster.group.clone();
		let invite = Self::on_submit(move |view, values| {
			let group = group.clone();
			async move {
				let Some(account) = Self::said(&values, Self::ACCOUNT) else {
					bevybail!("say who to invite, by their handle");
				};
				Self::change(&view, group, RosterOp::Invite { account }).await
			}
		});
		let group = roster.group;
		// one who acts as themselves has nothing to let go of
		let stop = (!roster.is_listed).then(|| {
			let stop = Self::on_press(move |view| {
				let ask = StopManagingGroup {
					group: group.clone(),
				};
				async move { AskGroups::ask(&view, ask).await }
			});
			rsx! { <Button variant=ButtonVariant::Text action=true {stop}>"Done with who is in"</Button> }
		});
		world.spawn((ChildOf(view), rsx! {
			<Form {invite}>
				<TextField
					name={Self::ACCOUNT}
					placeholder="Their handle"
					{Attribute::bundle("aria-label", "Who to invite, by their handle")}
				/>
				<Button>"Invite"</Button>
			</Form>
			<p>"They need an account first, and its handle is what they sign in with."</p>
			{stop}
		}));
	}
}

#[cfg(test)]
mod test {
	use super::super::group_view::test_ext::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	const GARDEN: &str = "did:plc:gardengardengardengarden";
	const BEA: &str = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";
	const TOMAS: &str = "did:plc:cccccccccccccccccccccccc";

	fn did(did: &str) -> Did { Did::parse(did).unwrap() }

	/// The garden as its host and the page's sign in answer of it.
	#[derive(Resource)]
	struct Garden {
		access: RosterAccess,
		people: Vec<RosterPerson>,
		waiting: Vec<RosterRequest>,
	}

	fn person(account: &str, name: &str, is_user: bool) -> RosterPerson {
		RosterPerson {
			did: did(account),
			name: name.into(),
			roles: match is_user {
				true => vec![RoleId::ADMIN, RoleId::MEMBER],
				false => vec![RoleId::MEMBER],
			},
			is_confirmed: is_user,
			is_user,
			is_removable: !is_user,
		}
	}

	/// A page over the garden, whose user may do what `access` says, `manage`
	/// where it offers to.
	async fn world(access: RosterAccess, manage: bool) -> (World, Entity) {
		let mut world = group_world();
		world.insert_resource(Garden {
			access,
			people: vec![
				person(EmulatorPds::TEST_DID, "ada.example", true),
				person(BEA, "bea.example", false),
			],
			waiting: vec![RosterRequest {
				did: did(TOMAS),
				name: "tomas.example".into(),
				message: Some("from the corner".into()),
			}],
		});
		world.add_observer(
			|ev: On<AskGroups<ReadRoster>>, garden: Res<Garden>| {
				ev.reply.claim().unwrap().signal(Ok(UserRoster {
					group: ev.ask.group.clone(),
					name: "Garden club".into(),
					access: garden.access,
					people: garden.people.clone(),
					waiting: garden.waiting.clone(),
					is_listed: false,
				}));
			},
		);
		world.add_observer(
			|ev: On<AskGroups<ManageGroup>>, mut garden: ResMut<Garden>| {
				garden.access = RosterAccess::Acting;
				ev.reply.claim().unwrap().signal(Ok(()));
			},
		);
		world.add_observer(
			|ev: On<AskGroups<StopManagingGroup>>,
			 mut garden: ResMut<Garden>,
			 mut commands: Commands| {
				garden.access = RosterAccess::Manager;
				commands.trigger(RosterChanged {
					group: ev.ask.group.clone(),
					change: None,
				});
				ev.reply.claim().unwrap().signal(Ok(()));
			},
		);
		world.add_observer(
			|ev: On<AskGroups<ChangeRoster>>,
			 mut garden: ResMut<Garden>,
			 mut commands: Commands| {
				let reply = ev.reply.claim().unwrap();
				let change = match &ev.ask.op {
					RosterOp::Invite { account } if account.contains('.') => {
						RosterChange::Invited(account.clone())
					}
					RosterOp::Invite { account } => {
						return reply.signal(Err(PdsRefusal::new(
							"InvalidHandle",
							format!("`{account}` is no handle"),
						)
						.into()));
					}
					RosterOp::Admit { did } => {
						garden.waiting.clear();
						garden.people.push(person(
							did.as_str(),
							"tomas.example",
							false,
						));
						RosterChange::Admitted("tomas.example".into())
					}
					RosterOp::Deny { .. } => {
						garden.waiting.clear();
						RosterChange::Denied("tomas.example".into())
					}
					RosterOp::Remove { did } => {
						garden.people.retain(|person| person.did != *did);
						RosterChange::Removed("bea.example".into())
					}
				};
				commands.trigger(RosterChanged {
					group: ev.ask.group.clone(),
					change: Some(change.clone()),
				});
				reply.signal(Ok(change));
			},
		);
		let root = world
			.spawn_template(rsx! {
				<main><GroupMembers group={did(GARDEN)} manage=manage/></main>
			})
			.unwrap()
			.id();
		AsyncRunner::settle_async_tasks(&mut world).await;
		text(&mut world, root).xpect_contains("Sign in to see who is in");
		sign_in(&mut world, &did(EmulatorPds::TEST_DID)).await;
		(world, root)
	}

	/// Whoever may change who is in a group does so beside the list of it,
	/// told what became of each and how long a removal takes.
	#[beet_core::test]
	async fn lets_people_in_and_out() {
		let (mut world, root) = world(RosterAccess::Manager, true).await;
		text(&mut world, root)
			.xpect_contains("admin, member, you")
			.xpect_contains("You stay signed in as yourself")
			.xnot()
			.xpect_contains("Take out");
		press(&mut world, "Invite or take out").await;
		text(&mut world, root)
			.xpect_contains("tomas.example")
			.xpect_contains("asks to join: from the corner")
			.xpect_contains("member, has yet to join")
			.xpect_contains(&format!("within {}", RosterView::within()))
			// nobody takes themselves out here
			.xnot()
			.xpect_contains("Take ada.example out");

		press(&mut world, "Let in").await;
		text(&mut world, root)
			.xpect_contains("tomas.example is in")
			.xnot()
			.xpect_contains("asks to join");
		submit(&mut world, value!({ "account": "ines" })).await;
		// in the refusal's words, never the protocol's name for it
		text(&mut world, root)
			.xpect_contains("`ines` is no handle")
			.xnot()
			.xpect_contains("InvalidHandle");
		submit(&mut world, value!({ "account": " ines.example " })).await;
		text(&mut world, root)
			.xpect_contains("ines.example is invited")
			.xnot()
			.xpect_contains("is no handle");
		press(&mut world, "Take bea.example out").await;
		text(&mut world, root)
			.xpect_contains(&format!(
				"bea.example is out. They stop seeing and changing what is here within {}",
				RosterView::within()
			))
			.xnot()
			.xpect_contains("Take bea.example out");
		press(&mut world, "Done with who is in").await;
		text(&mut world, root)
			.xpect_contains("Invite or take out")
			.xnot()
			.xpect_contains("is out.");
	}

	/// A member whose role changes nobody sees who is in and nothing to press,
	/// as does everyone where the page offers none of it, and a stranger is
	/// told only that.
	#[beet_core::test]
	async fn offers_only_what_may_be_done() {
		for (access, manage) in [
			(RosterAccess::Member, true),
			(RosterAccess::Acting, false),
			(RosterAccess::Manager, false),
		] {
			let (mut world, root) = world(access, manage).await;
			text(&mut world, root)
				.xpect_contains("ada.example")
				.xnot()
				.xpect_contains("bea.example")
				.xnot()
				.xpect_contains("<button");
		}
		let (mut world, root) = world(RosterAccess::Outside, true).await;
		text(&mut world, root)
			.xpect_contains("Only who is in Garden club sees who is")
			.xnot()
			.xpect_contains("ada.example");
	}
}
