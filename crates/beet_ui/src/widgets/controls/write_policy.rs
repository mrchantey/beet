//! The controls' side of the [`WritePolicy`]: holding a `Blur` control's
//! write while it has the focus, and releasing it the moment it loses it.
//!
//! The write-back (`sync_local_to_record`) knows nothing of focus; it
//! leaves a [`WriteHeld`] control alone. The focus model is what marks one:
//! focusing a [`WritePolicy::Blur`] control holds its write, and the blur
//! releases it *synchronously*, in the observer of the focus leaving, so on
//! every surface the write has landed before whatever took the focus acts.
//! On the terminal a click is `PointerDown` (focus moves) then `PointerUp`
//! (the button's handler); in the browser `focusout` is dispatched before
//! the `click` it precedes. Either way an action reading the document reads
//! the blurred edit.
//!
//! The two projection selects, whose local value is not their field's
//! ([`EntityPicker`], [`VariantSelect`]), release through their own write
//! rather than the field write-back, so a held pick lands as the reference or
//! variant it names.
use super::color_field::ColorInput;
use crate::prelude::*;
use crate::widgets::schema_ui::entity_picker::EntityPicker;
use crate::widgets::schema_ui::variant_select::VariantSelect;
use beet_core::prelude::*;

/// Observer: a [`WritePolicy::Blur`] control taking the focus holds its
/// write until the blur. Watches the policy too, since a generated control's
/// spread lands a frame after the element it is on.
pub(super) fn hold_write_on_focus(
	ev: On<Insert<(Focus, WritePolicy)>>,
	controls: Query<&WritePolicy, With<Focus>>,
	mut commands: Commands,
) {
	if controls
		.get(ev.entity)
		.is_ok_and(|policy| *policy == WritePolicy::Blur)
	{
		commands.entity(ev.entity).insert(WriteHeld);
	}
}

/// Observer: a held control losing the focus releases its write, landing the
/// edit in its document at once. A despawn removes the focus too, so a
/// control taken away mid-edit lands what it held rather than losing it.
pub(super) fn release_write_on_blur(
	ev: On<Remove<Focus>>,
	held: Query<
		(
			&Value,
			Option<&FieldRef>,
			Option<&SyncedValue>,
			Option<&EntityPicker>,
			Option<&VariantSelect>,
			Option<&ColorInput>,
		),
		With<WriteHeld>,
	>,
	mut docs: RecordQuery,
	mut commands: Commands,
) -> Result {
	let entity = ev.entity;
	let Ok((value, field, synced, picker, variant, color)) = held.get(entity)
	else {
		return OK;
	};
	commands.entity(entity).try_remove::<WriteHeld>();
	match (picker, variant, color, field) {
		(Some(picker), _, _, _) => picker.write(entity, value, &mut docs),
		(_, Some(variant), _, _) => variant.write(entity, value, &mut docs),
		(_, _, Some(color), _) => color.write(entity, value, &mut docs),
		(_, _, _, Some(field)) => docs.write_back(entity, field, value, synced),
		_ => OK,
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::Button;
	use crate::prelude::*;
	use crate::widgets::test_ext;
	use beet_core::prelude::*;

	/// A `Blur` text field over `count`, and an action button whose press
	/// records what the document held when it read it.
	fn build() -> (World, Entity, Entity, Store<Value>) {
		let mut world = test_ext::form_world();
		let seen = Store::new(Value::Null);
		let root = world
			.spawn_template(rsx! {
				<div>
					<NumberField field={FieldRef::new("count")} write={WritePolicy::Blur}/>
					<Button action=true>"Act"</Button>
				</div>
			})
			.unwrap()
			.id();
		world
			.entity_mut(root)
			.insert(Record::inline(value!({ "count": 1 })));
		test_ext::settle_world(&mut world);
		let button = test_ext::element_in(&mut world, "button");
		let read = seen.clone();
		world.entity_mut(button).observe(
			move |ev: On<PointerUp>, mut docs: RecordQuery| -> Result {
				let scene =
					docs.field_value(ev.event_target(), &FieldRef::default())?;
				read.set(scene);
				OK
			},
		);
		(world, root, button, seen)
	}

	fn document(world: &mut World, root: Entity) -> Value {
		world.entity(root).get::<Record>().unwrap().value.clone()
	}

	/// What the record of an ordinary page holds.
	#[derive(Default, Reflect)]
	struct Visit {
		count: i64,
		name: String,
		seen: i64,
	}

	/// What became of `typed` in the control bound to `field`, in a form of
	/// `fields` under a page's record: there beside it from the first or, where
	/// `late`, opened once the page showed something of the record. Something
	/// else writes `seen` in the frame after it is typed, then the field is left.
	fn typed_beside_a_write(
		fields: impl Template<Output = ()>,
		late: bool,
		field: &str,
		typed: Value,
	) -> &'static str {
		let record = |seen: i64| {
			Record::inline(value!({ "count": 1, "name": "ann", "seen": seen }))
		};
		let mut world = test_ext::form_world();
		let page = match late {
			true => {
				let page = world.spawn(record(0)).id();
				world.spawn((
					ChildOf(page),
					Value::default(),
					FieldRef::new("seen"),
				));
				test_ext::settle_world(&mut world);
				world.spawn(ChildOf(page)).insert_template(fields).unwrap();
				page
			}
			false => {
				let page = world.spawn_template(fields).unwrap().id();
				world.entity_mut(page).insert(record(0));
				page
			}
		};
		test_ext::settle_world(&mut world);
		let held = |world: &World| {
			let record = &world.get::<Record>(page).unwrap().value;
			record.as_map().unwrap().get(field).unwrap().clone()
		};
		let input = world
			.query::<(Entity, &Element, &ResolvedFieldPath)>()
			.iter(&world)
			.find(|(_, element, path)| {
				element.tag() == "input" && path.field_path.to_string() == field
			})
			.map(|(entity, ..)| entity)
			.expect("no input is bound to the field");
		if world.get::<Value>(input) != Some(&held(&world)) {
			return "never showed the record";
		}
		world.entity_mut(input).insert(Focus);
		test_ext::settle_world(&mut world);
		*world.get_mut::<Value>(input).unwrap() = typed.clone();
		world.get_mut::<Record>(page).unwrap().value = record(1).value;
		test_ext::settle_world(&mut world);
		if world.get::<Value>(input) != Some(&typed) {
			return "lost";
		}
		world.entity_mut(input).remove::<Focus>();
		test_ext::settle_world(&mut world);
		match held(&world) == typed {
			true => "kept",
			false => "never written",
		}
	}

	/// What is typed on an ordinary page outlives a write to another field of
	/// its record, in a form there from the first and in one opened later,
	/// authored or generated from a schema.
	#[beet_core::test]
	fn typing_outlives_a_write_beside_it() {
		let authored = || {
			rsx! {
				<form>
					<NumberField field={FieldRef::new("count")} write={WritePolicy::Blur}/>
					<TextField field={FieldRef::new("name")}/>
				</form>
			}
		};
		let generated = || {
			rsx! { <div><DynamicForm schema={ValueSchema::of::<Visit>()}/></div> }
		};
		let mut ends = Vec::new();
		for late in [false, true] {
			for (field, typed) in
				[("count", Value::Int(12)), ("name", Value::str("anna"))]
			{
				ends.push((
					"authored",
					late,
					field,
					typed_beside_a_write(
						authored(),
						late,
						field,
						typed.clone(),
					),
				));
				ends.push((
					"generated",
					late,
					field,
					typed_beside_a_write(generated(), late, field, typed),
				));
			}
		}
		let kept = ends
			.iter()
			.map(|(form, late, field, _)| (*form, *late, *field, "kept"))
			.collect::<Vec<_>>();
		ends.xpect_eq(kept);
	}

	/// A focused `Blur` control's edit stays local, and the blur lands it.
	#[beet_core::test]
	fn a_held_edit_lands_on_blur() {
		let (mut world, root, _, _) = build();
		let input = test_ext::element_in(&mut world, "input");
		world.entity_mut(input).insert(Focus);
		*world.entity_mut(input).get_mut::<Value>().unwrap() = Value::Int(2);
		test_ext::settle_world(&mut world);
		document(&mut world, root).xpect_eq(value!({ "count": 1 }));

		world.entity_mut(input).remove::<Focus>();
		document(&mut world, root).xpect_eq(value!({ "count": 2 }));
		world.entity(input).contains::<WriteHeld>().xpect_false();
	}

	/// A held control despawned mid-edit (its generation replaced under it)
	/// lands what it held on the way out.
	#[beet_core::test]
	fn a_despawned_control_lands_its_held_edit() {
		let (mut world, root, _, _) = build();
		let input = test_ext::element_in(&mut world, "input");
		world.entity_mut(input).insert(Focus);
		*world.entity_mut(input).get_mut::<Value>().unwrap() = Value::Int(2);
		test_ext::settle_world(&mut world);
		world.entity_mut(input).despawn();
		test_ext::settle_world(&mut world);
		document(&mut world, root).xpect_eq(value!({ "count": 2 }));
	}

	/// The terminal's ordering: a click on a button is the press that moves
	/// the focus, then the release that runs the button, queued as the hit
	/// test queues them, so the handler reads the edit the press blurred.
	#[beet_core::test]
	fn a_click_lands_the_held_edit_before_the_handler_reads() {
		let (mut world, _, button, seen) = build();
		let input = test_ext::element_in(&mut world, "input");
		world.entity_mut(input).insert(Focus);
		*world.entity_mut(input).get_mut::<Value>().unwrap() = Value::Int(2);
		test_ext::settle_world(&mut world);

		let pointer = world.spawn_empty().id();
		world
			.commands()
			.entity(button)
			.trigger(PointerDown::new(pointer));
		world
			.commands()
			.entity(button)
			.trigger(PointerUp::new(pointer));
		world.flush();
		seen.get().xpect_eq(value!({ "count": 2 }));
		world.entity(button).contains::<Focus>().xpect_true();
		world.entity(input).contains::<Focus>().xpect_false();
	}
}
