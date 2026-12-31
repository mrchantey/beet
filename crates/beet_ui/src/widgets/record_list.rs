//! The widgets a list of records ([`RecordRows`]) shows: [`RowLabel`], a
//! row's name, [`RowMarkLabel`], where it lives, and the toast undoing a
//! delete ([`UndoDelete`]).
use crate::prelude::Button;
use crate::prelude::*;
use crate::style::material::colors;
use crate::style::properties::ForegroundColor;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// The name of the listed row it is in, as text: a file's stem, or its path
/// in a deep list, and a record's key.
///
/// ```html
/// <ul bx:for="$folder:design/logo"><li><RowLabel/></li></ul>
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Element = Element::new("span"))]
pub struct RowLabel;

/// Where the listed row it is in lives, as words: its [`RowMark`],
/// `upstream`, `changed` or `created`, followed by `unsaved` while a draft
/// holds an edit of it, so a row's mark reads without its styling.
///
/// ```html
/// <li><RowLabel/> <RowMarkLabel/></li>
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Element = Element::new("span"))]
pub struct RowMarkLabel;

/// Undoes the delete of a listed record from the toast announcing it: a
/// create under the same key and value, from the entity that deleted it.
#[derive(Debug, Clone, PartialEq, Component)]
#[component(on_add = hook_ext::observe(UndoDelete::undo))]
pub struct UndoDelete {
	/// The entity that deleted it, whose package keeps the collection.
	pub subject: Entity,
	/// The record's collection.
	pub collection: Nsid,
	/// The record's key.
	pub key: Rkey,
	/// The record's value as it was stored.
	pub value: Value,
}

/// Installs the list widgets: each [`RowLabel`] labelled once its row lands,
/// each [`RowMarkLabel`] as its row's mark changes, and a deleted record's
/// toast offering its undo. The labels are written inside the sync pass
/// ([`RecordSyncSet::Rebuild`]), so a settle, and the render it precedes,
/// reads them as the rows now stand.
#[derive(Default)]
pub(crate) struct RecordListPlugin;

impl Plugin for RecordListPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<RowLabel>()
			.register_type::<RowMarkLabel>()
			.add_observer(UndoDelete::offer)
			.add_systems(
				RecordSync,
				(RowLabel::label, RowMarkLabel::label)
					.in_set(RecordSyncSet::Rebuild),
			);
	}
}

impl RowLabel {
	/// System: give each unlabelled [`RowLabel`] its row's name.
	fn label(
		labels: Populated<Entity, (With<RowLabel>, Without<Children>)>,
		rows: AncestorQuery<&RecordRow>,
		mut commands: Commands,
	) {
		for (label, row) in labels
			.iter()
			.filter_map(|label| rows.get(label).ok().map(|row| (label, row)))
		{
			commands
				.entity(label)
				.with_child(Value::str(row.name.to_string()));
		}
	}
}

impl RowMarkLabel {
	/// System: give each [`RowMarkLabel`] the words of its row's mark, as
	/// they now stand.
	fn label(
		labels: Populated<(Entity, Option<&Children>), With<RowMarkLabel>>,
		rows: AncestorQuery<(&RowMark, Has<UnsavedRecord>), With<RecordRow>>,
		mut values: Query<&mut Value>,
		mut commands: Commands,
	) {
		for (label, children) in labels.iter() {
			let Ok((mark, unsaved)) = rows.get(label) else {
				continue;
			};
			let words = match unsaved {
				true => format!("{} unsaved", mark.as_str()),
				false => mark.as_str().to_string(),
			};
			match children
				.and_then(|children| children.first())
				.and_then(|child| values.get_mut(*child).ok())
			{
				Some(mut value) => {
					value.set_if_neq(Value::str(words));
				}
				None => {
					commands.entity(label).with_child(Value::str(words));
				}
			}
		}
	}
}

impl UndoDelete {
	/// What the toast of the record `key` says: a key somebody chose is its
	/// name, and a minted one says nothing to a person.
	fn message(key: &Rkey) -> String {
		match Tid::parse(key.as_str()) {
			Ok(_) => "Removed".into(),
			Err(_) => format!("Removed {key}"),
		}
	}

	/// Observer: a deleted record's toast, offering its undo on the surface
	/// it was deleted from.
	fn offer(
		ev: On<RecordDeleted>,
		surfaces: SurfaceQuery,
		mut commands: Commands,
	) {
		let RecordDeleted {
			entity,
			collection,
			key,
			value,
		} = ev.event().clone();
		let surface = surfaces.render_root(entity);
		let message = Self::message(&key);
		Toast::show_with(&mut commands, surface, message, rsx! {
			<Button variant={ButtonVariant::Text} {UndoDelete {
				subject: entity,
				collection,
				key,
				value,
			}} {inline_class![Declaration::token(
				ForegroundColor,
				colors::InversePrimary
			)]}>"Undo"</Button>
		});
	}

	/// Observer: an activated undo creates the record again and closes its
	/// toast.
	fn undo(
		ev: On<PointerUp>,
		undos: Query<&UndoDelete>,
		toasts: AncestorQuery<(), With<Toast>>,
		mut commands: Commands,
	) {
		let Ok(undo) = undos.get(ev.event_target()) else {
			return;
		};
		let UndoDelete {
			subject,
			collection,
			key,
			value,
		} = undo.clone();
		commands.entity(subject).trigger(|entity| CreateRecord {
			entity,
			collection,
			value,
			key: Some(key),
		});
		if let Ok(toast) = toasts.get_entity(ev.event_target()) {
			commands.entity(toast).despawn();
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A sync settle alone, as a server runs before it renders, labels a
	/// row with its name and its mark.
	///
	/// REGRESSION: the labels followed their rows only on a frame, so a
	/// server painted a shared url's unsaved row as `upstream` alone.
	#[beet_core::test]
	fn a_settle_labels_the_row() {
		let mut world =
			(TemplatePlugin, RecordPlugin, RecordListPlugin).into_world();
		let row = world
			.spawn((
				RecordRow {
					name: "default".into(),
					entry: RowEntry::File(fwd_path!(
						"design/logo/default.json"
					)),
				},
				RowMark::Upstream,
				UnsavedRecord,
			))
			.id();
		let labels = [
			world.spawn((RowLabel, ChildOf(row))).id(),
			world.spawn((RowMarkLabel, ChildOf(row))).id(),
		];
		RecordSync::settle(&mut world);
		labels
			.map(|label| {
				let text = world.get::<Children>(label).unwrap()[0];
				world.get::<Value>(text).unwrap().to_string()
			})
			.xpect_eq(["default", "upstream unsaved"].map(String::from));
	}

	#[beet_core::test]
	fn a_toast_names_only_a_chosen_key() {
		["3lf2a7kq3xc2a", "garden"]
			.map(|key| UndoDelete::message(&Rkey::parse(key).unwrap()))
			.xpect_eq(["Removed", "Removed garden"].map(String::from));
	}
}
