//! What is typed into a page and not yet saved anywhere, kept as the page is
//! built again.
//!
//! A reload binds a page built afresh and despawns the one it replaces, and
//! what a user has typed in a field is often held by that field alone: a
//! message half written, a form not yet sent. [`CarriedText::carry`] takes it,
//! and which field has the focus, to the same fields of the new page.
//!
//! What is typed wins over what the reloaded file gives the field, since the
//! file still holds its own text and the typed has no other copy. A field
//! bound to a record takes its text from the record instead, a save being newer
//! than what was typed before it, unless the record is one that goes with the
//! page.
//!
//! It is the navigator's, which alone reloads a page, so a build with fields and
//! no navigator, ie a board's, holds none of it.
use beet_core::prelude::*;
use beet_ui::prelude::*;

/// Triggered on a field of a reloaded page as it takes the text typed in the
/// same field of the page it replaces, for whatever else that page knew of the
/// text, ie that it edits something already sent.
#[derive(Debug, Clone, EntityEvent)]
pub struct TextCarried {
	/// The field now holding the text.
	#[event_target]
	pub field: Entity,
	/// The field it was typed in, despawned with its page where the new one
	/// had the field only later.
	pub typed_in: Entity,
}

/// On the root of a reloaded page, what was typed in the page it replaces whose
/// field it is yet to have, ie one a later reload brings back.
#[derive(Debug, Clone, Component)]
pub struct CarriedText {
	fields: Vec<PageField>,
}

/// A text field of a page, as its user left it.
#[derive(Debug, Clone)]
struct PageField {
	field: Entity,
	key: FieldKey,
	/// What was typed in it and nothing but its page holds, if anything was.
	typed: Option<TypedValue>,
	is_focused: bool,
	/// Whether it has what its page gives it, which text put there before
	/// would lose to: a bound one is given its record's.
	is_ready: bool,
}

/// The value a user typed.
#[derive(Debug, Clone)]
struct TypedValue {
	value: Value,
	#[cfg(feature = "surface_input")]
	draft: Option<NumberDraft>,
}

/// Which field of a page a field is, in each build of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FieldKey {
	/// What its author calls it: its tag, `type`, `name` and `id`, a line each.
	called: String,
	/// Its place among those called the same.
	place: usize,
}

impl CarriedText {
	/// Take what is typed on the page `outgoing`, and its focus, to `incoming`,
	/// the same page built again, before `outgoing` is despawned.
	pub fn carry(world: &mut World, outgoing: Entity, incoming: Entity) {
		if outgoing == incoming {
			return;
		}
		let mut fields = PageField::of_page(world, outgoing);
		fields.retain(|field| field.typed.is_some() || field.is_focused);
		// what an earlier reload had no field for is still looked for
		if let Some(unplaced) = world.get::<Self>(outgoing) {
			for left in &unplaced.fields {
				if fields.iter().all(|field| field.key != left.key) {
					fields.push(left.clone());
				}
			}
		}
		if fields.is_empty() {
			return;
		}
		world.entity_mut(incoming).insert(Self { fields });
		Self::place(world, incoming, true);
	}

	/// Give each field of `page` that is there and ready what was typed in it.
	/// The focus moves only `as_shown`, or while the page has none: a user who
	/// has moved on since keeps their place.
	fn place(world: &mut World, page: Entity, as_shown: bool) {
		let Some(mut carried) = world.entity_mut(page).take::<Self>() else {
			return;
		};
		let present = PageField::of_page(world, page);
		let moves_focus =
			as_shown || !present.iter().any(|field| field.is_focused);
		carried.fields.retain_mut(|left| {
			let Some(PageField { field, .. }) = present
				.iter()
				.find(|field| field.is_ready && field.key == left.key)
			else {
				return true;
			};
			if let Some(typed) = left.typed.take() {
				typed.write(world, *field);
				world.trigger(TextCarried {
					field: *field,
					typed_in: left.field,
				});
			}
			if left.is_focused && moves_focus {
				world.trigger(RequestFocus { entity: *field });
			}
			false
		});
		if !carried.fields.is_empty() {
			world.entity_mut(page).insert(carried);
		}
		world.flush();
	}

	/// System: fields appearing on a reloaded page, or bound to their record,
	/// take what was typed in them.
	pub(super) fn place_appeared(
		carried: Query<Entity, With<Self>>,
		appeared: Query<(), Or<(Added<Element>, Added<ResolvedFieldPath>)>>,
		mut commands: Commands,
	) {
		if appeared.is_empty() {
			return;
		}
		for page in carried {
			commands.queue(move |world: &mut World| {
				Self::place(world, page, false);
			});
		}
	}
}

impl TypedValue {
	/// Land in `field` as though typed there.
	fn write(self, world: &mut World, field: Entity) {
		let mut entity = world.entity_mut(field);
		entity.insert(TypedIn);
		#[cfg(feature = "surface_input")]
		if let Some(draft) = self.draft {
			entity.insert(draft);
		}
		// in place, since an insert is no change of a bound field's
		match entity.get_mut::<Value>() {
			Some(mut value) => {
				value.set_if_neq(self.value);
			}
			None => {
				entity.insert(self.value);
			}
		}
	}
}

impl PageField {
	/// Every text field of `page` in document order.
	fn of_page(world: &mut World, page: Entity) -> Vec<Self> {
		world.with_state::<FieldQuery, _>(|query| query.fields(page))
	}
}

/// The text fields of a page and what each holds.
#[derive(SystemParam)]
struct FieldQuery<'w, 's> {
	tree: RenderTreeQuery<'w, 's>,
	elements: ElementQuery<'w, 's>,
	typed: Query<'w, 's, &'static Value, With<TypedIn>>,
	#[cfg(feature = "surface_input")]
	drafts: Query<'w, 's, &'static NumberDraft>,
	focused: Query<'w, 's, (), With<Focus>>,
	bound: Query<
		'w,
		's,
		(Option<&'static FieldOf>, Has<ResolvedFieldPath>),
		With<FieldRef>,
	>,
	records: Query<'w, 's, (&'static Record, Has<UnsavedRecord>)>,
}

impl FieldQuery<'_, '_> {
	/// Every text field of `page` in document order.
	fn fields(&self, page: Entity) -> Vec<PageField> {
		let mut fields = Vec::<PageField>::new();
		for view in self
			.tree
			.iter_descendants_inclusive_depth_first(page)
			.filter_map(|entity| self.elements.get(entity).ok())
			.filter(TypedIn::is_taken_by)
		{
			let called = ["type", "name", "id"].into_iter().fold(
				view.tag().to_string(),
				|mut called, key| {
					called.push('\n');
					called.push_str(&view.attribute_string(key));
					called
				},
			);
			let place = fields
				.iter()
				.filter(|field| field.key.called == called)
				.count();
			fields.push(self.field(view.entity, FieldKey { called, place }));
		}
		fields
	}

	/// The field `key` is, as it stands.
	fn field(&self, field: Entity, key: FieldKey) -> PageField {
		let bound = self.bound.get(field).ok();
		// held by nothing but the page: bound to no record, or to one with an
		// edit its store lacks or no store at all
		let goes_with_page = bound.is_none_or(|(record, _)| {
			record
				.and_then(|field_of| self.records.get(field_of.record).ok())
				.is_some_and(|(record, is_unsaved)| {
					is_unsaved || record.id.is_none()
				})
		});
		PageField {
			field,
			key,
			typed: self.typed.get(field).ok().filter(|_| goes_with_page).map(
				|value| TypedValue {
					value: value.clone(),
					#[cfg(feature = "surface_input")]
					draft: self.drafts.get(field).ok().cloned(),
				},
			),
			is_focused: self.focused.contains(field),
			is_ready: bound.is_none_or(|(_, is_resolved)| is_resolved),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A world whose fields are worked as a page's are.
	fn form_world() -> World {
		(TemplatePlugin, RecordPlugin, BsxDefaultsPlugin, FormPlugin)
			.into_world()
	}

	/// Run the frames a page's fields take to hold what they are given.
	fn settle(world: &mut World) {
		for _ in 0..4 {
			world.update_local();
		}
	}

	/// A page of `fields`, settled.
	fn page(world: &mut World, fields: impl Template<Output = ()>) -> Entity {
		let page = world.spawn_template(fields).unwrap().id();
		settle(world);
		page
	}

	/// The text fields of `page`, in document order.
	fn fields(world: &mut World, page: Entity) -> Vec<Entity> {
		PageField::of_page(world, page)
			.into_iter()
			.map(|field| field.field)
			.collect()
	}

	/// What each text field of `page` holds.
	fn texts(world: &mut World, page: Entity) -> Vec<String> {
		fields(world, page)
			.into_iter()
			.map(|field| world.get::<Value>(field).unwrap().to_string())
			.collect()
	}

	/// Type `text` in `field`.
	fn type_in(world: &mut World, field: Entity, text: &str) {
		*world.get_mut::<Value>(field).unwrap() = Value::str(text);
		world.entity_mut(field).insert(TypedIn);
	}

	/// What is typed is kept over what the new page gives the field, each
	/// field known by its name and its place among those named the same, and a
	/// field nobody typed in shows the new page's.
	#[beet_core::test]
	fn what_is_typed_wins() {
		let mut world = form_world();
		let before = page(&mut world, rsx! {
			<form>
				<input name="line" value="one"/>
				<input name="line" value="two"/>
				<input name="title" value="old"/>
			</form>
		});
		let typed = fields(&mut world, before);
		type_in(&mut world, typed[1], "typed");
		world.entity_mut(typed[1]).insert(Focus);
		world.flush();
		let after = page(&mut world, rsx! {
			<form>
				<input name="title" value="new"/>
				<input name="line" value="one"/>
				<input name="line" value="three"/>
			</form>
		});
		CarriedText::carry(&mut world, before, after);
		texts(&mut world, after).xpect_eq(vec![
			"new".to_string(),
			"one".to_string(),
			"typed".to_string(),
		]);
		let fields = fields(&mut world, after);
		world.entity(fields[2]).contains::<Focus>().xpect_true();
		world.entity(after).contains::<CarriedText>().xpect_false();
	}

	/// What is typed in a field a page does not have, ie while its file is
	/// half written, is there once a later build of the page has it again.
	#[beet_core::test]
	fn a_field_gone_for_a_while_keeps_its_text() {
		let mut world = form_world();
		let form = || rsx! { <form><textarea name="note"/></form> };
		let before = page(&mut world, form());
		let typed = fields(&mut world, before);
		type_in(&mut world, typed[0], "half a th");
		let broken = page(&mut world, rsx! { <p>"out of date"</p> });
		CarriedText::carry(&mut world, before, broken);
		let after = page(&mut world, form());
		CarriedText::carry(&mut world, broken, after);
		texts(&mut world, after).xpect_eq(vec!["half a th".to_string()]);
	}

	/// A field of a record its page alone holds keeps what is typed, written to
	/// the new page's record; one of a record kept elsewhere shows the record.
	#[beet_core::test]
	fn a_record_kept_elsewhere_is_shown() {
		let mut ends = Vec::new();
		for kept in [false, true] {
			let mut world = form_world();
			let build = |world: &mut World, name: &str| {
				let built = page(
					world,
					rsx! { <form><TextField field={FieldRef::new("name")}/></form> },
				);
				let mut record = Record::inline(value!({ "name": name }));
				if kept {
					record.id = Record::named(
						Nsid::parse("org.beet.beetmania.visits").unwrap(),
						Rkey::parse("self").unwrap(),
					)
					.id;
				}
				world.entity_mut(built).insert(record);
				settle(world);
				built
			};
			let before = build(&mut world, "ann");
			let typed = fields(&mut world, before);
			type_in(&mut world, typed[0], "anna");
			settle(&mut world);
			// written since by somebody else, where it is kept
			let after = build(&mut world, "bob");
			CarriedText::carry(&mut world, before, after);
			settle(&mut world);
			let record = world.get::<Record>(after).unwrap().value.clone();
			ends.push((texts(&mut world, after), record));
		}
		ends.xpect_eq(vec![
			(vec!["anna".to_string()], value!({ "name": "anna" })),
			(vec!["bob".to_string()], value!({ "name": "bob" })),
		]);
	}
}
