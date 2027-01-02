//! [`RowName`]: what a listed record is called, in words a person reads or hears.
use crate::input::is_text_control;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;
use bevy::ecs::system::SystemParam;

/// What the row of a record is called where its page speaks of it, ie
/// `Removed Order printer paper`. The first of these there is:
///
/// 1. The `aria-label` its page gives the row's own element, ie
///    `<li aria-label=$record:title>`.
/// 2. The first of the record's words it shows, typed in or read, in the order
///    of the page, never a tick, a number or what is hidden.
/// 3. The record's key where somebody chose it, a minted one saying nothing to
///    a person.
///
/// Read as it is asked for, so it follows an edit, and a row to be removed is
/// named before it goes.
#[derive(SystemParam)]
pub struct RowName<'w, 's> {
	rows: AncestorQuery<'w, 's, (Entity, &'static RecordRow)>,
	listed: Query<'w, 's, (Entity, &'static RecordRow, &'static ChildOf)>,
	lists: Query<'w, 's, &'static RecordRows>,
	surfaces: SurfaceQuery<'w, 's>,
	elements: ElementQuery<'w, 's>,
	tree: RenderTreeQuery<'w, 's>,
	texts: Query<'w, 's, (&'static Value, Has<FieldRef>)>,
}

impl RowName<'_, '_> {
	/// The most of a name that is listened to, in letters.
	const LENGTH: usize = 60;

	/// What the nearest row at or above `entity` is called, `None` where it is
	/// in none or the row has no name.
	pub fn of(&self, entity: Entity) -> Option<String> {
		let (row, record) = self.rows.get(entity).ok()?;
		let label = self
			.elements
			.get(row)
			.map(|element| element.attribute_string("aria-label"))
			.unwrap_or_default();
		Self::shortened(&label)
			.or_else(|| self.words(row))
			.or_else(|| match &record.entry {
				RowEntry::Record(key) => Self::of_key(key),
				RowEntry::File(_) => Self::shortened(&record.name),
			})
	}

	/// What a record whose row is not shown is called, its `key` where somebody
	/// chose it.
	pub fn of_key(key: &Rkey) -> Option<String> {
		match Tid::parse(key.as_str()) {
			Ok(_) => None,
			Err(_) => Self::shortened(key.as_str()),
		}
	}

	/// What the record `key` of `collection` is called on `surface`, by its row
	/// there or its key.
	pub fn of_record(
		&self,
		surface: Entity,
		collection: &Nsid,
		key: &Rkey,
	) -> Option<String> {
		self.listed
			.iter()
			.filter(|(_, row, list)| {
				row.entry == RowEntry::Record(key.clone())
					&& self.lists.get(list.parent()).is_ok_and(|rows| {
						rows.collection.as_ref() == Some(collection)
					})
			})
			.filter(|(row, ..)| self.surfaces.surface_of(*row) == Some(surface))
			.find_map(|(row, ..)| self.of(row))
			.or_else(|| Self::of_key(key))
	}

	/// The first of a record's words shown below `root`.
	fn words(&self, root: Entity) -> Option<String> {
		self.bound(root)
			.into_iter()
			.filter(|(entity, _)| {
				self.elements.get(*entity).map_or(true, |element| {
					is_text_control(&element)
						&& !["hidden", "password"]
							.contains(&&*element.attribute_string("type"))
				})
			})
			.find_map(|(_, value)| match value {
				Value::Str(text) => Self::shortened(text),
				_ => None,
			})
	}

	/// The row at or above `entity`, the nearest.
	pub(super) fn row_of(&self, entity: Entity) -> Option<Entity> {
		self.rows.get(entity).ok().map(|(row, _)| row)
	}

	/// Each thing of its record the row at or above `entity` shows, in the
	/// order of the page.
	pub(super) fn shown(&self, entity: Entity) -> Vec<Value> {
		self.row_of(entity)
			.map(|row| self.bound(row))
			.unwrap_or_default()
			.into_iter()
			.map(|(_, value)| value.clone())
			.collect()
	}

	/// What is bound to a record below `root` and not hidden, in the order of
	/// the page.
	fn bound(&self, root: Entity) -> Vec<(Entity, &Value)> {
		let mut bound = Vec::new();
		let mut stack = vec![self.tree.resolve(root)];
		while let Some(entity) = stack.pop() {
			if self
				.elements
				.get(entity)
				.is_ok_and(|element| element.attribute("hidden").is_some())
			{
				continue;
			}
			if let Ok((value, true)) = self.texts.get(entity) {
				bound.push((entity, value));
			}
			stack.extend(self.tree.children(entity).rev());
		}
		bound
	}

	/// `text` as it is said: on one line, cut at a space where it is longer
	/// than is listened to, `None` where it holds no word.
	pub fn shortened(text: &str) -> Option<String> {
		let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
		if text.is_empty() {
			return None;
		}
		let Some((end, _)) =
			TextLength::grapheme_indices(&text).nth(Self::LENGTH)
		else {
			return Some(text);
		};
		let end = match text[end..].starts_with(' ') {
			true => end,
			false => text[..end].rfind(' ').unwrap_or(end),
		};
		Some(format!("{}…", &text[..end]))
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The name of a row of `content`.
	fn name(key: &str, content: impl Bundle) -> Option<String> {
		let mut world = (TemplatePlugin, RecordPlugin).into_world();
		let row = world
			.spawn((
				RecordRow {
					name: key.into(),
					entry: RowEntry::Record(Rkey::parse(key).unwrap()),
				},
				content,
			))
			.id();
		world.flush();
		world.with_state::<RowName, _>(|names| names.of(row))
	}

	/// A minted key.
	const MINTED: &str = "3lf2a7kq3xc2a";

	/// What is bound to the record, as the page reads it.
	fn bound(text: &str) -> impl Bundle {
		(FieldRef::new("title"), Value::str(text))
	}

	#[beet_core::test]
	fn is_the_first_words_shown() {
		name(MINTED, rsx! {
			<li>
				<label>"What needs doing"</label>
				<input type="checkbox" {(FieldRef::new("done"), Value::Bool(true))}/>
				<p hidden=true><input {bound("kept aside")}/></p>
				<input {bound("  ")}/>
				<input {bound("Order\nprinter paper")}/>
				<input {bound("Bea")}/>
			</li>
		})
		.xpect_eq(Some("Order printer paper".into()));
	}

	#[beet_core::test]
	fn is_what_its_page_labels_it() {
		name(MINTED, rsx! {
			<li aria-label="The paper"><input {bound("Order paper")}/></li>
		})
		.xpect_eq(Some("The paper".into()));
	}

	#[beet_core::test]
	fn is_a_chosen_key_alone() {
		let blank = || rsx! { <li><input {bound("")}/></li> };
		name("lime", blank()).xpect_eq(Some("lime".into()));
		name(MINTED, blank()).xpect_none();
	}

	#[beet_core::test]
	fn is_cut_at_a_word() {
		RowName::shortened(&"word ".repeat(20))
			.unwrap()
			.xpect_eq(format!("{}…", ["word"; 12].join(" ")));
		RowName::shortened(&"o".repeat(70))
			.unwrap()
			.xpect_eq(format!("{}…", "o".repeat(60)));
	}
}
