//! What is typed into a number field, where its value does not spell it.
use beet_core::prelude::*;

/// The text typed into a focused number field while it is not how its
/// [`Value`] spells: nothing, a lone `-`, or `3.` on the way to `3.5`.
///
/// The value stays the last number typed, so an emptied field left empty shows
/// it again. The draft goes as its field loses the [`Focus`](super::Focus).
#[derive(Debug, Clone, Component)]
pub struct NumberDraft {
	/// What is typed, a [`Value::Str`].
	text: Value,
	/// The number beneath it. A field whose value is another has been written
	/// since, and the draft no longer stands.
	number: Value,
}

impl NumberDraft {
	/// What the field shows in place of `value`, if this draft stands over it.
	pub fn over(&self, value: &Value) -> Option<&Value> {
		(&self.number == value).then_some(&self.text)
	}

	/// Apply `edit` to the text of the number `value`, `draft` what is typed
	/// over it. `None` where the edit is refused, reading as no number nor the
	/// start of one, else the number and any draft left over it.
	pub(super) fn edit(
		value: &Value,
		draft: Option<&Self>,
		edit: impl FnOnce(&mut String),
	) -> Option<(Value, Option<Self>)> {
		let mut text = draft
			.and_then(|draft| draft.over(value))
			.unwrap_or(value)
			.to_string();
		edit(&mut text);
		let read = |text: &str| {
			let mut number = value.clone();
			number
				.edit_text(|current| *current = text.to_string())
				.ok()
				.map(|_| number)
		};
		let number = match read(&text) {
			Some(number) => number,
			// the start of a number is one once a digit follows
			None if text.is_empty() || read(&format!("{text}0")).is_some() => {
				value.clone()
			}
			None => return None,
		};
		let draft = (number.to_string() != text).then(|| Self {
			text: Value::str(text),
			number: number.clone(),
		});
		Some((number, draft))
	}

	/// Observer: a field losing the focus drops what was typed over its value.
	pub(super) fn drop_on_blur(
		ev: On<Remove<super::Focus>>,
		drafts: Query<(), With<NumberDraft>>,
		mut commands: Commands,
	) {
		if drafts.contains(ev.entity) {
			commands.entity(ev.entity).try_remove::<Self>();
		}
	}
}

#[cfg(all(test, feature = "style"))]
mod test {
	use super::*;
	use crate::prelude::*;
	use beet_core::prelude::PostParseTree;
	use bevy::math::UVec2;

	/// A terminal shows what is typed over a number, and the number again once
	/// the draft goes.
	#[beet_core::test]
	fn paints_what_is_typed() {
		let mut world = CharcellPlugin::world();
		let root = world
			.spawn(Buffer::new(UVec2::new(20, 5)).into_double_buffer())
			.id();
		let field = world
			.spawn((ChildOf(root), Element::new("input"), Value::Int(52)))
			.id();
		let paint = |world: &mut World| {
			world.run_schedule(PostParseTree);
			world
				.get::<DoubleBuffer>(root)
				.unwrap()
				.current_buffer()
				.render_plain()
		};
		let draft = |text: &str| {
			NumberDraft::edit(&Value::Int(52), None, |current| {
				*current = text.to_string();
			})
			.unwrap()
			.1
			.unwrap()
		};
		paint(&mut world).xpect_contains("52");
		world.entity_mut(field).insert(draft(""));
		paint(&mut world).xnot().xpect_contains("52");
		world.entity_mut(field).insert(draft("-"));
		paint(&mut world)
			.xpect_contains("-")
			.xnot()
			.xpect_contains("52");
		world.entity_mut(field).remove::<NumberDraft>();
		paint(&mut world).xpect_contains("52");
	}
}
