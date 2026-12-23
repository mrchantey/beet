//! A component's values as the records of its type's collection: a listed
//! row applied to the component ([`ApplyRecord`]), and the component kept
//! as a new row ([`CaptureRecord`]), ie a user's named palettes of the page's
//! [`Theme`].
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;
use core::any::TypeId;

/// Answers [`ApplyRecord`] and [`CaptureRecord`]. A row applied becomes the
/// user's fields of the component where it stands at once, the fields it
/// holds beyond its collection's defaults set and every other unset, as the
/// inspector's edits write them ([`UserFields`]), so a palette and a hand
/// edit are one write and reset alike.
///
/// ```html
/// <Collection name="org.beet.ui.theme"/>
/// <ul bx:ref="palettes" {RecordRows{collection:"org.beet.ui.theme"}}>
/// 	<template><li><RowLabel/><Button {RecordAction::Apply}>Apply</Button></li></template>
/// </ul>
/// <div {RecordRef($entity:palettes)}>
/// 	<RecordName/><Button {RecordAction::Capture}>Keep this palette</Button>
/// </div>
/// ```
#[derive(Default)]
pub(crate) struct ComponentRecordPlugin;

impl Plugin for ComponentRecordPlugin {
	fn build(&self, app: &mut App) {
		app.add_observer(apply).add_observer(capture);
	}
}

/// The component a list's collection stores, found where it stands.
struct InReach {
	/// The entity carrying it.
	target: Entity,
	/// Its def id, its collection's def.
	def: DefId,
	/// Its type, to reflect it.
	type_id: TypeId,
}

impl InReach {
	/// The component type `collection` stores and the nearest at or above
	/// `subject` carrying one.
	///
	/// ## Errors
	/// Errors where the collection stores no registered component type, or
	/// nothing in reach carries one.
	fn find(
		world: &mut World,
		subject: Entity,
		collection: &Nsid,
	) -> Result<Self> {
		let def_ids = DefIds::of_world(world);
		let (def, type_id) = {
			let registry = world.resource::<AppTypeRegistry>().read();
			registry
				.iter()
				.filter(|registration| {
					registration.data::<ReflectComponent>().is_some()
				})
				.find_map(|registration| {
					def_ids
						.def_of(registration)
						.ok()
						.flatten()
						.filter(|def| def.collection() == *collection)
						.map(|def| (def, registration.type_id()))
				})
				.ok_or_else(|| {
					bevyhow!(
						"the collection `{collection}` stores no registered \
						 component type"
					)
				})?
		};
		let component_id = world
			.components()
			.get_id(type_id)
			.ok_or_else(|| bevyhow!("no `{def}` is in reach of {subject}"))?;
		let target = AncestorQuery::<()>::world_lineage(world, subject)
			.into_iter()
			.find(|ancestor| world.entity(*ancestor).contains_id(component_id))
			.ok_or_else(|| bevyhow!("no `{def}` is in reach of {subject}"))?;
		Self {
			target,
			def,
			type_id,
		}
		.xok()
	}

	/// The component's fields as its entity carries them now, every layer
	/// laid.
	fn fields(&self, world: &World) -> Result<Map> {
		let registry = world.resource::<AppTypeRegistry>().read();
		let reflected = registry
			.get_type_data::<ReflectComponent>(self.type_id)
			.and_then(|reflect| reflect.reflect(world.entity(self.target)))
			.ok_or_else(|| {
				bevyhow!("{} carries no `{}`", self.target, self.def)
			})?;
		reflect_value_ext::reflect_to_value(
			reflected.as_partial_reflect(),
			&registry,
		)
		.ok_or_else(|| bevyhow!("`{}` does not serialize", self.def))?
		.into_map()?
		.xok()
	}

	/// Copy the scheme a write to a [`Theme`] sets to the browser's
	/// [`SchemePin`], as every writer of the theme does.
	async fn pinned(&self, subject: &AsyncEntity) -> Result {
		match self.type_id == TypeId::of::<Theme>() {
			true => SchemePin::copy(subject).await,
			false => OK,
		}
	}
}

/// The collection the list `subject` acts on stores, with the list and the
/// row it is bound to.
fn listed(
	world: &mut World,
	subject: Entity,
) -> Result<(Entity, Option<Entity>, Nsid)> {
	let Some((list, row)) = RecordRows::list_of(world, subject) else {
		bevybail!("{subject} is bound to no list of records");
	};
	let Some(collection) = world
		.get::<RecordRows>(list)
		.and_then(|rows| rows.collection.clone())
	else {
		bevybail!("the list of {subject} names no collection");
	};
	(list, row, collection).xok()
}

/// Observer: apply the row an [`ApplyRecord`] reaches to the component its
/// collection stores, the fields it sets becoming the user's at once.
fn apply(ev: On<ApplyRecord>, mut commands: Commands) {
	let subject = ev.entity;
	commands.queue(move |world: &mut World| -> Result {
		let (_, row, collection) = listed(world, subject)?;
		let Some(row) = row else {
			bevybail!("{subject} is bound to no listed record to apply");
		};
		let Some(value) =
			world.get::<Record>(row).map(|record| record.value.clone())
		else {
			bevybail!("the row of {subject} holds no record to apply");
		};
		let default = world
			.get::<RecordDefault>(row)
			.map(|default| default.0.clone())
			.unwrap_or_default();
		let fields = set_fields(value, &default)?;
		let reach = InReach::find(world, subject, &collection)?;
		let user = UserFields::new(
			world,
			reach.target,
			reach.def.clone(),
			UserReach::Site,
		)?;
		world.run_async_local(async move |world: AsyncWorld| -> Result {
			let target = world.entity(reach.target);
			user.replace(&target, fields).await?;
			reach.pinned(&target).await
		});
		OK
	});
}

/// The fields of a listed `record` its user set: each whose value is not
/// its collection's `default`, as a record listed whole holds no trace of
/// a field left unset, ie a theme's `scheme`, which pins the browser's.
fn set_fields(record: Value, default: &Value) -> Result<Map> {
	let mut fields = record.into_map()?;
	if let Value::Map(default) = default {
		fields
			.0
			.retain(|key, value| default.get(key).ok() != Some(&*value));
	}
	fields.xok()
}

/// Observer: save the component a [`CaptureRecord`]'s list's collection
/// stores, as it stands, as a new record of the list.
fn capture(ev: On<CaptureRecord>, mut commands: Commands) {
	let CaptureRecord {
		entity: subject,
		key,
	} = ev.event().clone();
	commands.queue(move |world: &mut World| -> Result {
		let (_, _, collection) = listed(world, subject)?;
		let reach = InReach::find(world, subject, &collection)?;
		let value = Value::Map(reach.fields(world)?);
		world.entity_mut(subject).trigger(|entity| CreateRecord {
			entity,
			collection,
			value,
			key,
		});
		OK
	});
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::widgets::scene_editor::test_ext::editor_world;
	use crate::widgets::scene_editor::test_ext::settle;
	use crate::widgets::scene_editor::test_ext::user_entry_of;
	use crate::widgets::test_ext::click_world;
	use crate::widgets::test_ext::element_in;
	use beet_core::prelude::*;
	use beet_net::prelude::Records;
	use beet_scene::prelude::*;

	/// A page themed plum by its `<main>`, its palettes listed and kept.
	const MAIN: &str = r##"<main {Theme{color:"#9c1f4a"}}>
	<Collection name="org.beet.ui.theme"/>
	<ul bx:ref="palettes" {RecordRows{collection:"org.beet.ui.theme"}}>
		<template><li>palette <RowLabel/> <button {RecordAction::Apply}>Apply</button></li></template>
	</ul>
	<div {RecordRef($entity:palettes)}>
		<RecordName/>
		<button {RecordAction::Capture}>Keep</button>
	</div>
</main>"##;

	const PLUM: Color = Color::srgb_u8(0x9c, 0x1f, 0x4a);

	/// The page's theme color.
	fn color(world: &mut World) -> Color {
		let main = element_in(world, "main");
		world.get::<Theme>(main).unwrap().color
	}

	/// The control asking for `action`.
	fn control(world: &mut World, action: RecordAction) -> Entity {
		world
			.query_once::<(Entity, &RecordAction)>()
			.into_iter()
			.find(|(_, found)| **found == action)
			.map(|(entity, _)| entity)
			.unwrap_or_else(|| panic!("no {action:?}"))
	}

	/// The theme kept under a name is listed, and applied after an edit
	/// recolors the page back, as the user's own fields at this site.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_palette_is_kept_then_applied() {
		let mut world = editor_world();
		RaisedErrors::record(&mut world);
		let (mut world, _) = user_entry_of(world, &[("main.bsx", MAIN)]).await;
		let name = world
			.query_once::<(Entity, &RecordNameField)>()
			.into_iter()
			.next()
			.unwrap()
			.0;
		*world.get_mut::<Value>(name).unwrap() = Value::str("plum");
		let keep = control(&mut world, RecordAction::Capture);
		click_world(&mut world, keep);
		settle(&mut world).await;
		RaisedErrors::take().xpect_empty();
		world
			.query_once::<&RecordRow>()
			.into_iter()
			.map(|row| row.name.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["plum".to_string()]);
		// an edit as the inspector makes it recolors the page
		let main = element_in(&mut world, "main");
		let fields = UserFields::new(
			&mut world,
			main,
			DefId::of::<Theme>(),
			UserReach::Site,
		)
		.unwrap();
		world
			.run_async_local_then(async move |world| {
				fields
					.set(
						&world.entity(main),
						value!({ "color": { "Srgba": { "red": 1.0, "green": 0.0, "blue": 0.0, "alpha": 1.0 } } })
							.into_map()
							.unwrap(),
					)
					.await
			})
			.await
			.unwrap();
		settle(&mut world).await;
		color(&mut world).xpect_eq(Color::srgb(1.0, 0.0, 0.0));
		let apply = control(&mut world, RecordAction::Apply);
		click_world(&mut world, apply);
		settle(&mut world).await;
		RaisedErrors::take().xpect_empty();
		color(&mut world).xpect_eq(PLUM);
		// a field the palette holds at its default stays unset, so applying
		// one pins no scheme the user never chose
		let fields = UserFields::new(
			&mut world,
			main,
			DefId::of::<Theme>(),
			UserReach::Site,
		)
		.unwrap();
		world
			.run_async_local_then(async move |world| {
				let records = Records::of(&world.entity(main)).await?.unwrap();
				fields.read(&records).await
			})
			.await
			.unwrap()
			.into_iter()
			.map(|(key, _)| key.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["color".to_string()]);
	}
}
