//! [`UserRecordsControl`]: which runtime keeps the user's records, and their
//! move to another.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Where the records a package's runtime keeps for its user are
/// (`<Collection kept="runtime">`), placed by its author wherever it belongs,
/// ie a settings page:
///
/// ```html
/// <UserRecordsControl/>
/// ```
///
/// A signed-in user is shown who keeps them, when they were last copied to
/// the user's own account, and a form taking the address of another site
/// serving the package, which they move to for every device of the user's
/// ([`MoveUserRecords`]). Where the one keeping them is out of reach it says
/// so, and a move then begins from that copy. What is amiss is said beside,
/// ie an account whose host keeps no private space, with what still works. A
/// visitor's records are nowhere but on their device, so they are shown
/// nothing.
///
/// An author wanting other words reads [`KeptRecords`], and calls the event.
#[template]
pub fn UserRecordsControl() -> impl Bundle {
	rsx! {
		<div {(
			UserRecordsView,
			UserRecordsPart::Whole,
			Attribute::bundle("hidden", ""),
			Classes::new([UserRecordsControl::CLASS]),
		)}>
			<p {UserRecordsPart::Keeper}>""</p>
			<p {(
				UserRecordsPart::Unreached,
				Attribute::bundle("hidden", ""),
				Attribute::bundle("role", "status"),
			)}>""</p>
			<p {(
				UserRecordsPart::Refused,
				Attribute::bundle("hidden", ""),
				Attribute::bundle("role", "alert"),
			)}>""</p>
			<p {(UserRecordsPart::Stays, Attribute::bundle("hidden", ""))}>""</p>
			<Form {(UserRecordsPart::Move, OnSpawn::observe(UserRecordsView::ask))}>
				<TextField
					name={UserRecordsControl::FIELD}
					placeholder="todos.example.com"
					{Attribute::bundle("aria-label", "The site to keep them")}
				/>
				<Button variant=ButtonVariant::Text>"Move them there"</Button>
			</Form>
			<p {(
				UserRecordsPart::Outcome,
				Attribute::bundle("hidden", ""),
				Attribute::bundle("role", "status"),
			)}>""</p>
		</div>
	}
}

impl UserRecordsControl {
	/// The class the control carries.
	pub const CLASS: ClassName = ClassName::new_static("user-records");
	/// The name of the field taking the site.
	const FIELD: &'static str = "site";
}

/// A page holding one says where its user's records are as it opens.
impl NeedsRuntime for UserRecordsControl {}

/// The root of a [`UserRecordsControl`].
#[derive(Debug, Clone, Copy, Component)]
pub struct UserRecordsView;

/// A part of a [`UserRecordsControl`], shown by what there is to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub(crate) enum UserRecordsPart {
	/// All of it, a signed-in user's.
	Whole,
	/// Who keeps them, and when they were last copied.
	Keeper,
	/// That the one keeping them is out of reach.
	Unreached,
	/// Why some are on this device alone.
	Refused,
	/// Why they can neither move nor be copied.
	Stays,
	/// The form moving them.
	Move,
	/// How the last move asked for here went.
	Outcome,
}

/// On a [`UserRecordsView`]: how the last move asked for here went.
#[derive(Debug, Clone, Component)]
pub(crate) struct UserRecordsOutcome(SmolStr);

impl UserRecordsPart {
	/// What the part says of `kept`, `None` where it is not shown.
	fn text(
		self,
		kept: &KeptRecords,
		outcome: Option<&UserRecordsOutcome>,
	) -> Option<SmolStr> {
		match self {
			Self::Whole => SmolStr::default().xsome(),
			Self::Move => kept.stays.is_none().then(SmolStr::default),
			Self::Keeper => {
				let copied = match kept.copied {
					Some(copied) => format!(
						" They were last copied to your own account at {}.",
						copied.format_iso8601_mins()
					),
					None => String::new(),
				};
				kept.keeper.as_ref().map(|keeper| {
					format!("{keeper} keeps your records here.{copied}").into()
				})
			}
			Self::Unreached => kept.unreached.as_ref().map(|reason| {
				let next = match (&kept.stays, kept.copied) {
					(None, Some(_)) => {
						" Moving them now begins from the last copy."
					}
					_ => "",
				};
				format!(
					"It is out of reach, so what you change waits on this \
					 device ({reason}).{next}"
				)
				.into()
			}),
			Self::Refused => (!kept.refused.is_empty()).then(|| {
				format!("Some are on this device alone: {}.", {
					kept.refused.join("; ")
				})
				.into()
			}),
			Self::Stays => kept.stays.as_ref().map(|stays| {
				let mut letters = stays.chars();
				let first = letters.next().unwrap_or_default();
				format!("{}{}.", first.to_uppercase(), letters.as_str()).into()
			}),
			Self::Outcome => outcome.map(|outcome| outcome.0.clone()),
		}
	}
}

impl UserRecordsView {
	/// Observer: the form asks for the move, from the copy where the one
	/// keeping them is out of reach.
	fn ask(
		ev: On<Submit>,
		views: AncestorQuery<Entity, With<UserRecordsView>>,
		tables: UserTableStoreQuery,
		kept: Query<&KeptRecords>,
		mut commands: Commands,
	) -> Result {
		let site = ev.values[UserRecordsControl::FIELD]
			.as_str()
			.unwrap_or_default()
			.trim()
			.to_string();
		let view = views.get(ev.form)?;
		let kept = kept.get(tables.declaration(view)?)?;
		let is_gone = kept.unreached.is_some();
		let (event, outcome) =
			MoveUserRecords::new(view, site.clone(), is_gone);
		let reply = event.reply.clone();
		commands
			.entity(view)
			.insert(UserRecordsOutcome("Moving them…".into()))
			.trigger(|_| event)
			.queue(move |_: EntityWorldMut| {
				if let Some(reply) = reply.claim() {
					reply.signal(Err(bevyhow!(
						"this runtime moves no records: its build has no `json`"
					)));
				}
			})
			.queue_async(async move |view: AsyncEntity| -> Result {
				let outcome = match outcome.wait().await {
					Ok(()) => format!("{site} keeps them now."),
					Err(err) => err.to_string(),
				};
				view.insert(UserRecordsOutcome(outcome.into())).await.ok();
				OK
			});
		OK
	}

	/// System: show each part by where the user's records are, none of it
	/// where no runtime keeps any for them.
	pub(crate) fn show(
		parts: Query<(Entity, &UserRecordsPart, Option<&Children>)>,
		tables: UserTableStoreQuery,
		kept: Query<&KeptRecords>,
		outcomes: AncestorQuery<&'static UserRecordsOutcome>,
		mut nodes: ParamSet<(ElementQueryMut, Query<&mut Value>)>,
	) {
		for (entity, part, children) in parts.iter() {
			let text = tables
				.declaration(entity)
				.ok()
				.and_then(|tables| kept.get(tables).ok())
				.and_then(|kept| part.text(kept, outcomes.get(entity).ok()));
			if let Ok(mut element) = nodes.p0().get_mut(entity)
				&& element.contains_attribute("hidden") == text.is_some()
			{
				match text.is_some() {
					true => {
						element.remove_attribute("hidden");
					}
					false => {
						element.set_attribute("hidden", "");
					}
				}
			}
			if matches!(part, UserRecordsPart::Whole | UserRecordsPart::Move) {
				continue;
			}
			let text = text.unwrap_or_default();
			for child in children.into_iter().flatten() {
				if let Ok(mut value) = nodes.p1().get_mut(*child) {
					value.set_if_neq(Value::from(text.clone()));
				}
			}
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	/// The control on a page whose user's records are kept as `kept` says,
	/// each move answered by `answer`.
	fn world(
		kept: Option<KeptRecords>,
		answer: fn(&MoveUserRecords) -> Result,
	) -> (World, Entity) {
		let mut world = (
			TemplatePlugin,
			ScenePlugin,
			RecordPlugin,
			BsxDefaultsPlugin,
			FormPlugin,
		)
			.into_world();
		world.add_observer(move |ev: On<MoveUserRecords>| {
			ev.reply.claim().unwrap().signal(answer(&ev));
		});
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		let mut tables = world.spawn((
			ChildOf(root),
			TableStore::new(InMemoryTableStore::new()),
			UserTableStore,
		));
		if let Some(kept) = kept {
			tables.insert(kept);
		}
		let page = world
			.spawn_template(rsx! { <main><UserRecordsControl/></main> })
			.unwrap()
			.id();
		world.entity_mut(page).insert(ChildOf(root));
		world.update_local();
		(world, page)
	}

	fn text(world: &mut World, page: Entity) -> String {
		world.update_local();
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				world,
				page,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	async fn submit(world: &mut World, page: Entity, site: &str) -> String {
		let form = world
			.query_once::<(Entity, &UserRecordsPart)>()
			.into_iter()
			.find(|(_, part)| **part == UserRecordsPart::Move)
			.unwrap()
			.0;
		let values = value!({ "site": site });
		world
			.entity_mut(form)
			.trigger(|form| Submit { form, values });
		AsyncRunner::settle_async_tasks(world).await;
		text(world, page)
	}

	fn kept() -> KeptRecords {
		KeptRecords {
			keeper: Some("todos.example".into()),
			copied: Some(Timestamp::from_secs(1_760_000_000)),
			..default()
		}
	}

	/// A visitor is shown nothing, a user who keeps their records and a form
	/// moving them, whose refusal is said beside it.
	#[beet_core::test]
	async fn moves_them_where_the_user_says() {
		let (mut world, page) = world(None, |_| OK);
		text(&mut world, page)
			.xpect_contains(r#"class="user-records" hidden"#)
			.xnot()
			.xpect_contains("keeps your records");

		let (mut world, page) = self::world(Some(kept()), |ev| {
			ev.is_gone.xpect_false();
			match ev.host.as_str() {
				"shed.example" => OK,
				host => bevybail!("`{host}` serves no such package"),
			}
		});
		text(&mut world, page)
			.xpect_contains("todos.example keeps your records here.")
			.xpect_contains("copied to your own account at 2025-10-09")
			.xnot()
			.xpect_contains("out of reach");
		submit(&mut world, page, "nowhere.example")
			.await
			.xpect_contains("serves no such package");
		submit(&mut world, page, " shed.example ")
			.await
			.xpect_contains("shed.example keeps them now.");
	}

	/// One out of reach is said so and moved from by the copy, and records
	/// that cannot move are offered no form.
	#[beet_core::test]
	async fn says_what_is_amiss() {
		let (mut world, page) = world(
			Some(KeptRecords {
				unreached: Some("no answer".into()),
				refused: vec!["it is too large".into()],
				..kept()
			}),
			|ev| {
				ev.is_gone.xpect_true();
				OK
			},
		);
		text(&mut world, page)
			.xpect_contains("waits on this device (no answer)")
			.xpect_contains("begins from the last copy")
			.xpect_contains("Some are on this device alone: it is too large.");
		submit(&mut world, page, "shed.example").await;

		let (mut world, page) = self::world(
			Some(KeptRecords {
				stays: Some("your host keeps no private space".into()),
				..kept()
			}),
			|_| OK,
		);
		text(&mut world, page)
			.xpect_contains("Your host keeps no private space.")
			.xpect_contains("<form hidden");
	}
}
