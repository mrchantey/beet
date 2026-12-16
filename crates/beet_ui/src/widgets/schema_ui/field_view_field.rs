//! The field view arm: a value whose type has a [`FieldView`], ie a rotation
//! or a color, edited by its parts.
use super::composite_field;
use super::field_layout::FieldCaption;
use crate::prelude::*;
use beet_core::prelude::*;

/// The field view of the type `schema` describes, where `resolver`'s type
/// registry marks it with one ([`ReflectFieldView`]): a struct or enum
/// schema by the def id or short type path it is named by, a reference by
/// def id, and a color by the name it is described by.
pub(super) fn view_of(
	resolver: SchemaResolver,
	schema: &ValueSchema,
) -> Option<ReflectFieldView> {
	let types = resolver.types()?;
	// among the few types with a view, the one `def` names
	let by_def = |def: &DefId| {
		let def_ids = resolver.def_ids()?;
		types
			.iter_with_data::<ReflectFieldView>()
			.find(|(registration, _)| {
				def_ids.def_of(registration).ok().flatten().as_ref()
					== Some(def)
			})
			.map(|(_, view)| *view)
	};
	match schema {
		#[cfg(feature = "style")]
		ValueSchema::Ref(SchemaRef::Name(name))
			if name.as_str() == ValueSchema::COLOR =>
		{
			types
				.get_type_data::<ReflectFieldView>(core::any::TypeId::of::<
					bevy::color::Color,
				>())
				.copied()
		}
		ValueSchema::Ref(SchemaRef::Def(def)) => by_def(def),
		ValueSchema::Struct(StructSchema {
			name: Some(name), ..
		})
		| ValueSchema::Enum(EnumSchema {
			name: Some(name), ..
		}) => DefId::parse(name)
			.ok()
			.and_then(|def| by_def(&def))
			// a type of a crate with no lexicon is named by its short path
			.or_else(|| {
				types
					.get_with_short_type_path(name)?
					.data::<ReflectFieldView>()
					.copied()
			}),
		_ => None,
	}
}

/// A value whose type has a field view, edited by its parts: a form over
/// the parts struct, each part edited as a field of its type over a record
/// of the parts alone, and an edit of any written back as the whole value
/// composed through the view, one write ([`sync_field_views`]). A color
/// keeps its picker above its parts, the two editing one value.
pub(super) fn view_field(
	resolver: SchemaResolver,
	schema: &ValueSchema,
	view: ReflectFieldView,
	field: FieldRef,
	caption: FieldCaption,
	write: Option<WritePolicy>,
	depth: usize,
) -> Snippet {
	let ValueSchema::Struct(mut parts) =
		ValueSchema::from_type_info(view.parts_type_info())
	else {
		unreachable!("a field view's parts are a struct");
	};
	// the parts are the field's, never captioned as a type of their own
	parts.name = None;
	parts.description = None;
	let whole_control = match schema {
		ValueSchema::Ref(SchemaRef::Name(name))
			if name.as_str() == ValueSchema::COLOR =>
		{
			Some(super::scalar_field::color_field(
				field.clone(),
				caption.clone(),
				write,
			))
		}
		_ => None,
	};
	// the parts group wears the field's caption unless the picker does
	let parts_caption = match whole_control {
		Some(_) => default(),
		None => caption,
	};
	rsx! {
		{whole_control}
		<div {(FieldViewEdit::new(field, view), Record::inline(Value::Null))}>
			{composite_field::struct_field(
				resolver,
				&parts,
				FieldRef::default(),
				parts_caption,
				write,
				depth.max(1),
			)}
		</div>
	}
	.any_snippet()
}

/// On the record of a field view's parts: the whole field they compose,
/// bound from the record's parent, and what the two last agreed on, so a
/// part being edited holds the value typed and never the one read back,
/// since a part need not read back as written, ie an angle past a half turn.
#[derive(Component)]
pub(in crate::widgets) struct FieldViewEdit {
	/// The whole field, resolved from the parent.
	whole: FieldRef,
	/// How its type is seen as parts.
	view: ReflectFieldView,
	/// The whole value the parts were last read from or composed into.
	seen: Option<Value>,
	/// The parts as last read or written.
	shown: Value,
}

impl FieldViewEdit {
	fn new(whole: FieldRef, view: ReflectFieldView) -> Self {
		Self {
			whole,
			view,
			seen: None,
			shown: Value::Null,
		}
	}
}

/// System: each field view's parts follow their whole field, and an edit of
/// a part writes the whole composed through the view, so the document sees
/// one write of the whole and one undo reverts it.
pub(in crate::widgets) fn sync_field_views(
	mut edits: Query<(Entity, &ChildOf, &mut FieldViewEdit)>,
	mut records: RecordQuery,
	types: Res<AppTypeRegistry>,
) -> Result {
	let types = types.read();
	for (holder, parent, mut edit) in edits.iter_mut() {
		let parent = parent.parent();
		let whole = records
			.field_value(parent, &edit.whole)
			.unwrap_or(Value::Null);
		let parts = records
			.field_value(holder, &FieldRef::default())
			.unwrap_or(Value::Null);
		// 1. a part was edited: the whole composed through the view
		if parts != edit.shown && !parts.is_null() {
			match edit.view.compose_value(&whole, &parts, &types) {
				Ok(composed) => {
					records.with_field(parent, &edit.whole, |value| {
						*value = composed.clone();
					})?;
					edit.seen = Some(composed);
				}
				Err(err) => {
					debug!("a field view's parts compose nothing: {err}")
				}
			}
			edit.shown = parts;
			continue;
		}
		// 2. the whole changed elsewhere: its parts read again
		if edit.seen.as_ref() != Some(&whole) {
			match edit.view.parts_value(&whole, &types) {
				Ok(parts) => {
					records.with_field(
						holder,
						&FieldRef::default(),
						|value| {
							*value = parts.clone();
						},
					)?;
					edit.shown = parts;
				}
				Err(err) => debug!("a field view reads no parts: {err}"),
			}
			edit.seen = Some(whole);
		}
	}
	Ok(())
}
