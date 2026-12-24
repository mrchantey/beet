//! [`HeldVerbs`]: each [`HeldVerb`] control shown to who holds its verb.
use super::named_record::PackageCollections;
use super::record_rows::RecordRows;
use crate::prelude::*;
use beet_core::prelude::*;

/// Hides and shows each [`HeldVerb`] control as its record is bound or
/// changes ([`Records::user_holds`](beet_net::prelude::Records::user_holds)).
pub(crate) struct HeldVerbs;

/// The record entity a [`HeldVerb`] was last asked of, asked again once its
/// control is bound to another, never cloned, so a control cloned from a
/// prefab asks for its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
#[component(clone_behavior = Ignore)]
pub(crate) struct AskedOf(Entity);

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
			let is_bound = asked == Some(&AskedOf(bound));
			if is_bound && !changed.contains(bound) {
				continue;
			}
			commands.queue(move |world: &mut World| -> Result {
				Self::ask(world, control, AskedOf(bound), !is_bound)
			});
		}
	}

	/// Ask whether `control`'s user holds its verb, hidden until answered
	/// where `is_new`.
	fn ask(
		world: &mut World,
		control: Entity,
		asked: AskedOf,
		is_new: bool,
	) -> Result {
		let Some(held) = world
			.get_entity(control)
			.ok()
			.and_then(|control| control.get::<HeldVerb>().cloned())
		else {
			return OK;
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
				let shown = PackageCollections::of(&control)
					.await?
					.records
					.user_holds(
						&collection,
						key.as_ref(),
						held.verb,
						held.field.as_deref(),
					)
					.await?;
				let entity = control.id();
				control
					.world()
					.with(move |world: &mut World| {
						Self::show(world, entity, shown)
					})
					.await;
				OK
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
mod test {
	use crate::instance::RecordRows;
	use crate::instance::inline_record::test::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A chat, its messages listed each with its author's controls, and the
	/// user's own drafts.
	const ENTRY: &str = r#"<main>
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

	/// The page as a visitor's runtime shows it, its package's server
	/// answering one message of ada's and that its user is `member`.
	async fn visit(member: Option<MemberAccess>) -> World {
		let client = RecordsClient::new("records:test", move |request| {
			let message = StoredRecord {
				key: Rkey::parse("3lf2a7kq3xc2a").unwrap(),
				value: value!({ "text": "hi" }),
				author: Some(ada()),
			};
			let is_list = request.url().path().last().map(SmolStr::as_str)
				== Some(RecordsClient::LIST_RECORDS.as_str());
			let member = member.clone();
			let answer = match is_list {
				true => Response::with_json(&RecordsPage {
					records: vec![message],
					cursor: None,
					member,
				}),
				false => Response::with_json(&RecordReply {
					record: Some(message),
					member,
				}),
			};
			Box::pin(async move { answer })
		});
		let mut world =
			unsettled_with(&[("main.bsx", ENTRY)], (), move |world| {
				world.spawn(RecordsRoute);
				world.insert_resource(OriginRecords::new(client));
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
		controls.len().xpect_eq(2);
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
			shown(&mut visit(member).await).xpect_eq(verbs);
		}
	}
}
