//! [`HeldVerbs`]: each [`HeldVerb`] control shown to who holds its verb.
use super::named_record::PackageCollections;
use super::record_rows::RecordRows;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::UserAccountChanged;
use bevy::ecs::change_detection::Tick;

/// Hides and shows each [`HeldVerb`] control as its record is bound or
/// changes and as its user signs in or out
/// ([`Records::user_holds`](beet_net::prelude::Records::user_holds)).
pub(crate) struct HeldVerbs;

/// What a [`HeldVerb`] was last asked, asked again once its control is bound
/// to another record or its user is another, never cloned, so a control
/// cloned from a prefab asks for its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
#[component(clone_behavior = Ignore)]
pub(crate) struct AskedOf {
	/// The entity of the record it was asked of.
	record: Entity,
	/// When, so an answer to an ask since replaced is dropped.
	asked: Tick,
}

/// Marks a control a [`HeldVerb`] hid, so one its author hid stays so.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
#[component(clone_behavior = Ignore)]
pub(crate) struct HiddenVerb;

impl HeldVerbs {
	/// System: ask of each control bound to a record it was not asked of, or
	/// whose record changed.
	pub(crate) fn ask_changed(
		controls: Populated<(Entity, Option<&AskedOf>), With<HeldVerb>>,
		changed: Query<(), Changed<Record>>,
		records: RecordResolver,
		mut commands: Commands,
	) {
		for (control, asked) in controls.iter() {
			let bound = records.entity(control, &RecordPath::Ancestor);
			let is_bound = asked.is_some_and(|asked| asked.record == bound);
			if is_bound && !changed.contains(bound) {
				continue;
			}
			commands.queue(move |world: &mut World| -> Result {
				Self::ask(world, control, bound, !is_bound)
			});
		}
	}

	/// Observer: ask of each control shown to a user again, now that they are
	/// another account or none.
	pub(crate) fn user_account_changed(
		ev: On<UserAccountChanged>,
		controls: Query<Entity, With<AskedOf>>,
		users: AncestorQuery,
		mut commands: Commands,
	) {
		for control in controls
			.iter()
			.filter(|control| users.lineage(*control).contains(&ev.entity))
		{
			commands.entity(control).try_remove::<AskedOf>();
		}
	}

	/// Ask whether `control`'s user holds its verb, hidden until answered
	/// where `is_new`.
	fn ask(
		world: &mut World,
		control: Entity,
		record: Entity,
		is_new: bool,
	) -> Result {
		let Some(held) = world
			.get_entity(control)
			.ok()
			.and_then(|control| control.get::<HeldVerb>().cloned())
		else {
			return OK;
		};
		let asked = AskedOf {
			record,
			asked: world.increment_change_tick(),
		};
		world.entity_mut(control).insert(asked);
		let subject = match held.verb {
			RecordVerb::Create => RecordRows::list_of(world, control)
				.and_then(|(list, _)| {
					world.get::<RecordRows>(list)?.collection.clone()
				})
				.map(|collection| (collection, None)),
			_ => RecordRows::named_of(world, control, "a held verb")
				.ok()
				.map(|(_, collection, key)| (collection, Some(key))),
		};
		// a control acting on no record of the package's withholds nothing
		let Some((collection, key)) = subject else {
			Self::show(world, control, true);
			return OK;
		};
		let is_package = world
			.with_state::<LinkedPackageQuery, _>(|linked| linked.get(control))?
			.package()
			.body()
			.try_get::<Collections>()?
			.unwrap_or_default()
			.get(&collection)
			.is_some_and(CollectionDecl::is_package_kept);
		if !is_package {
			Self::show(world, control, true);
			return OK;
		}
		if is_new {
			Self::show(world, control, false);
		}
		world.entity_mut(control).run_async_local(
			async move |control: AsyncEntity| -> Result {
				let held = async {
					PackageCollections::of(&control)
						.await?
						.records
						.user_holds(
							&collection,
							key.as_ref(),
							held.verb,
							held.field.as_deref(),
						)
						.await
				}
				.await;
				let entity = control.id();
				control
					.world()
					.with(move |world: &mut World| -> Result {
						// else a later ask answers, maybe for another user
						if world.get::<AskedOf>(entity) == Some(&asked) {
							Self::show(world, entity, held?);
						}
						OK
					})
					.await
			},
		);
		OK
	}

	/// Show `control`, or hide it, leaving one its author hid as it is.
	fn show(world: &mut World, control: Entity, shown: bool) {
		let Ok(control) = world.get_entity_mut(control) else {
			return;
		};
		let is_hidden = control.contains::<HiddenVerb>();
		let mut control = ElementWorldMut::new(control);
		match shown {
			true if is_hidden => {
				control.remove_attribute("hidden");
				control.into_inner().remove::<HiddenVerb>();
			}
			false if !is_hidden && control.attribute("hidden").is_none() => {
				control.set_attribute_with("hidden", true, Derived);
				control.into_inner().insert(HiddenVerb);
			}
			_ => {}
		}
	}
}

#[cfg(all(test, feature = "compile", feature = "bsx"))]
pub(super) mod test {
	use crate::instance::RecordRows;
	use crate::instance::inline_record::test::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A chat, its messages listed each with its author's controls, and the
	/// user's own drafts.
	pub(in crate::instance) const ENTRY: &str = r#"<main>
	<Collection name="org.beet.beetmania.message" owner="package" key="tid"
		read="anyone" create="signed-in" delete="author, role:moderator" set="author">
		<StringField name="text"/>
	</Collection>
	<Collection name="org.beet.beetmania.draft" key="tid">
		<StringField name="text"/>
	</Collection>
	<InMemoryTableStore {PackageTableStore}/>
	<ul {RecordRows{collection:"org.beet.beetmania.message"}}>
		<template><li>
			<button class="delete" {HeldVerb{verb:RecordVerb::Delete}}>Delete</button>
			<button class="edit" {HeldVerb{verb:RecordVerb::Set, field:"text"}}>Edit</button>
		</li></template>
	</ul>
</main>"#;

	fn ada() -> Did { Did::parse("did:web:ada.example").unwrap() }
	fn bob() -> Did { Did::parse("did:web:bob.example").unwrap() }

	/// The package's records, its server answering one message of ada's and
	/// that its user is `member`, and refusing every change.
	fn origin(member: Option<MemberAccess>) -> OriginRecords {
		OriginRecords::new(RecordsClient::new("records:test", move |request| {
			let message = StoredRecord {
				key: Rkey::parse("3lf2a7kq3xc2a").unwrap(),
				value: value!({ "text": "hi" }),
				author: Some(ada()),
				labels: Vec::new(),
			};
			let method = request.url().path().last().map(SmolStr::as_str);
			if method == Some(RecordsClient::CHANGE_RECORD.as_str()) {
				let refusal = RecordsClient::refusal(&GrantRefusal {
					collection: nsid!("org.beet.beetmania.message"),
					key: message.key,
					verb: RecordVerb::Set,
					field: None,
					caller: Caller::Anonymous,
					kind: GrantRefusalKind::NotHeld {
						holders: vec![Grantee::Author],
					},
				});
				return Box::pin(async move { refusal });
			}
			let is_held =
				request.get_param("rkey") == Some(message.key.as_str());
			let is_list = method == Some(RecordsClient::LIST_RECORDS.as_str());
			let member = member.clone();
			let answer = match is_list {
				true => Response::with_json(&RecordsPage {
					records: vec![message],
					cursor: None,
					member,
				}),
				false => Response::with_json(&RecordReply {
					record: is_held.then_some(message),
					member,
				}),
			};
			Box::pin(async move { answer })
		}))
	}

	/// The page `entry` is as a visitor's runtime shows it, its user
	/// `member`.
	pub(in crate::instance) async fn visit(
		entry: &str,
		member: Option<MemberAccess>,
	) -> World {
		visit_origin(entry, origin(member)).await
	}

	/// The page `entry` is as a runtime reading its package's records from
	/// `origin` shows it.
	async fn visit_origin(entry: &str, origin: OriginRecords) -> World {
		let mut world =
			unsettled_with(&[("main.bsx", entry)], (), move |world| {
				world.spawn(RecordsRoute);
				world.insert_resource(origin);
			})
			.await
			.unwrap();
		// its package's key refused it, as one opened from its origin lands
		let page = world.query_once::<(Entity, &PackageStore)>()[0].0;
		let key = world.spawn((ChildOf(page), RuntimeKey::default())).id();
		world.entity_mut(key).insert(RuntimeKeyring::refusing(
			RuntimeKey::LABEL,
			"a visitor's runtime",
		));
		RecordRows::list_every(&mut world);
		settle(&mut world).await;
		world
	}

	/// The verb of each control shown.
	fn shown(world: &mut World) -> Vec<RecordVerb> {
		let controls = world.query_once::<(Entity, &HeldVerb)>();
		let controls = controls
			.into_iter()
			.map(|(control, held)| (control, held.verb))
			.collect::<Vec<_>>();
		world.with_state::<ElementQuery, _>(move |elements| {
			controls
				.into_iter()
				.filter(|(control, _)| {
					elements
						.get(*control)
						.unwrap()
						.attribute("hidden")
						.is_none()
				})
				.map(|(_, verb)| verb)
				.collect()
		})
	}

	/// A message's delete is shown to its author and a moderator, its edit to
	/// its author alone, and neither to a member who is neither or to who is
	/// not signed in.
	#[beet_core::test]
	async fn shows_a_control_to_who_holds_its_verb() {
		let moderator = MemberAccess {
			roles: vec![RoleId::parse("moderator").unwrap()],
			..MemberAccess::none(bob())
		};
		for (member, verbs) in [
			(None, vec![]),
			(Some(MemberAccess::listed(bob(), true, true)), vec![]),
			(Some(moderator), vec![RecordVerb::Delete]),
			(Some(MemberAccess::none(ada())), vec![
				RecordVerb::Delete,
				RecordVerb::Set,
			]),
		] {
			shown(&mut visit(ENTRY, member).await).xpect_eq(verbs);
		}
	}

	/// Someone the records are refused to is shown no control, and nothing is
	/// raised but each record's own refusal.
	#[beet_core::test]
	async fn shows_none_to_who_may_not_read() {
		let entry = ENTRY.replace("read=\"anyone\"", "read=\"members\"").replace(
			"</template>\n\t</ul>",
			"</template>\n\t\t<li><button {HeldVerb{verb:RecordVerb::Create}}>New</button></li>\n\t</ul>\n\t<p {Record{id:\"org.beet.beetmania.message/3lf2a7kq3xc2a\"}}><button {HeldVerb{verb:RecordVerb::Delete}}>Delete</button></p>",
		).replace("create=\"signed-in\"", "create=\"members\"");
		let refuses =
			OriginRecords::new(RecordsClient::new("records:test", |request| {
				let key = request.get_param("rkey").unwrap_or("self");
				let refusal = RecordsClient::refusal(&GrantRefusal {
					collection: nsid!("org.beet.beetmania.message"),
					key: Rkey::parse(key).unwrap(),
					verb: RecordVerb::Read,
					field: None,
					caller: Caller::Account(bob()),
					kind: GrantRefusalKind::NotHeld {
						holders: vec![Grantee::Members],
					},
				});
				Box::pin(async move { refusal })
			}));
		let mut world = visit_origin(&entry, refuses).await;
		world.query_once::<&HeldVerb>().len().xpect_eq(2);
		for fault in RaisedErrors::take() {
			fault.xfmt_debug().xpect_contains("RecordFailures");
		}
		shown(&mut world).xpect_eq(vec![]);
	}

	/// Signing in shows at once what the account holds, a list's own control
	/// among its rows', and signing out hides it again.
	#[beet_core::test]
	async fn follows_the_signed_in_user() {
		let entry = ENTRY
			.replace("create=\"signed-in\"", "create=\"role:moderator\"")
			.replace("</template>\n\t</ul>", "</template>\n\t\t<li><button {HeldVerb{verb:RecordVerb::Create}}>New</button></li>\n\t</ul>");
		let mut world = visit(&entry, None).await;
		shown(&mut world).xpect_eq(vec![]);
		let moderator = MemberAccess {
			roles: vec![RoleId::parse("moderator").unwrap()],
			..MemberAccess::none(bob())
		};
		for (member, verbs) in [
			(Some(moderator), vec![
				RecordVerb::Create,
				RecordVerb::Delete,
			]),
			(None, vec![]),
		] {
			world.insert_resource(origin(member));
			world
				.global_mut()
				.trigger(|entity| UserAccountChanged { entity });
			settle(&mut world).await;
			let mut shown = shown(&mut world);
			shown.sort();
			shown.xpect_eq(verbs);
		}
	}
}
