//! The widgets a list of records ([`RecordRows`]) shows: [`RowLabel`], a
//! row's name, [`RowMarkLabel`], where it lives, the toast undoing a delete
//! ([`UndoDelete`]) and the box of one not undone ([`UndoFailed`]).
use super::save_place_told::SaveFailureTold;
use crate::prelude::Button;
use crate::prelude::*;
use crate::style::material::colors;
use crate::style::properties::ForegroundColor;
use beet_core::prelude::*;
use beet_net::prelude::*;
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

/// Undoes the delete of a listed record from the toast announcing it, which
/// closes only once the record is back.
#[derive(Debug, Clone, Component)]
#[component(on_add = hook_ext::observe(UndoDelete::undo))]
pub struct UndoDelete {
	/// What puts the record back.
	pub restore: RestoreRecord,
	/// Whether it was pressed and has yet to be answered.
	is_asked: bool,
}

/// The [`Notice`] saying a deleted record could not be put back, and why,
/// holding what the record held, which is nowhere else, until its user closes
/// it or it is asked again and put back.
#[derive(Debug, Clone, Component)]
pub struct UndoFailed {
	/// What was asked.
	pub restore: RestoreRecord,
	/// Whether it was asked again and has yet to be answered.
	is_asked: bool,
}

/// Installs the list widgets: each [`RowLabel`] labelled once its row lands,
/// each [`RowMarkLabel`] as its row's mark changes, and a deleted record's
/// toast offering its undo, a box in its place where that fails. The labels are written inside the sync pass
/// ([`RecordSyncSet::Rebuild`]), so a settle, and the render it precedes,
/// reads them as the rows now stand.
#[derive(Default)]
pub(crate) struct RecordListPlugin;

impl Plugin for RecordListPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<RowLabel>()
			.register_type::<RowMarkLabel>()
			.add_observer(UndoDelete::offer)
			.add_observer(UndoDelete::restored)
			.add_observer(UndoFailed::show)
			.add_observer(UndoFailed::restored)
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
				restore: RestoreRecord { entity, collection, key, value },
				is_asked: false,
			}} {inline_class![Declaration::token(
				ForegroundColor,
				colors::InversePrimary
			)]}>"Undo"</Button>
		});
	}

	/// Observer: an activated undo puts the record back, its toast staying
	/// until it is answered.
	fn undo(
		ev: On<PointerUp>,
		mut undos: Query<&mut UndoDelete>,
		toasts: AncestorQuery<(), With<Toast>>,
		mut commands: Commands,
	) {
		let Ok(mut undo) = undos.get_mut(ev.event_target()) else {
			return;
		};
		if core::mem::replace(&mut undo.is_asked, true) {
			return;
		}
		if let Ok(toast) = toasts.get_entity(ev.event_target()) {
			commands.entity(toast).try_remove::<DespawnAfter>();
		}
		commands.trigger(undo.restore.clone());
	}

	/// Observer: a record put back closes the toast that offered it.
	fn restored(
		ev: On<RecordRestored>,
		undos: Query<(Entity, &Self)>,
		toasts: AncestorQuery<(), With<Toast>>,
		mut commands: Commands,
	) {
		Self::close(&ev.restore, &undos, &toasts, &mut commands);
	}

	/// Close each toast offering to undo what `restore` names.
	fn close(
		restore: &RestoreRecord,
		undos: &Query<(Entity, &Self)>,
		toasts: &AncestorQuery<(), With<Toast>>,
		commands: &mut Commands,
	) {
		for (button, _) in undos.iter().filter(|(_, undo)| {
			undo.restore.collection == restore.collection
				&& undo.restore.key == restore.key
		}) {
			if let Ok(toast) = toasts.get_entity(button) {
				commands.entity(toast).try_despawn();
			}
		}
	}
}

impl UndoFailed {
	/// Observer: a record not put back takes the place of the toast that
	/// offered it, on the surface it was asked from.
	fn show(
		ev: On<RecordNotRestored>,
		surfaces: SurfaceQuery,
		undos: Query<(Entity, &UndoDelete)>,
		toasts: AncestorQuery<(), With<Toast>>,
		boxes: Query<(Entity, &Self)>,
		mut commands: Commands,
	) {
		let RecordNotRestored { restore, error } = ev.event();
		UndoDelete::close(restore, &undos, &toasts, &mut commands);
		Self::close_of(restore, &boxes, &mut commands);
		let why = format!("This can't be put back: {}", Self::reason(error));
		let held = Self::words(&restore.value)
			.into_iter()
			.map(|words| rsx! { <li>{words}</li> })
			.collect::<Vec<_>>();
		let surface = surfaces.render_root(restore.entity);
		Notice::show(
			&mut commands,
			surface,
			(
				Self {
					restore: restore.clone(),
					is_asked: false,
				},
				rsx! {
					<div role="alertdialog" aria-label="Not put back">
						<p>{why}</p>
						<p>"Copy what you want to keep of it:"</p>
						<ul>{held}</ul>
						<button type="button" {OnSpawn::observe(Self::again)}>"Try again"</button>
						" "<button type="button" {OnSpawn::observe(Self::close)}>"Close"</button>
					</div>
				},
			),
		);
	}

	/// Why, as a person is told it.
	fn reason(error: &BevyError) -> String {
		match CloneError::find::<HttpError>(error) {
			// said to who sent a request, naming what a person never saw
			Some(error) if error.status_code == StatusCode::BAD_REQUEST => {
				"this list no longer takes an entry like it".into()
			}
			Some(error) if error.status_code == StatusCode::CONFLICT => {
				"there is another in its place".into()
			}
			_ => SaveFailureTold::reason(error),
		}
	}

	/// What each field of `record` held, one a line, those empty left out.
	fn words(record: &Value) -> Vec<String> {
		match record {
			Value::Map(map) => map
				.iter()
				.map(|(field, value)| (field, value.to_string()))
				.filter(|(_, value)| !value.is_empty())
				.map(|(field, value)| format!("{field}: {value}"))
				.collect(),
			record => vec![record.to_string()],
		}
	}

	/// Observer: ask for the record again, this box staying until it is
	/// answered.
	fn again(
		ev: On<PointerUp>,
		parents: Query<&ChildOf>,
		mut boxes: Query<&mut Self>,
		mut commands: Commands,
	) {
		let Some(entity) = parents
			.iter_ancestors(ev.event_target())
			.find(|entity| boxes.contains(*entity))
		else {
			return;
		};
		if let Ok(mut failed) = boxes.get_mut(entity)
			&& !core::mem::replace(&mut failed.is_asked, true)
		{
			commands.trigger(failed.restore.clone());
		}
	}

	/// Observer: a record put back after all closes its box.
	fn restored(
		ev: On<RecordRestored>,
		boxes: Query<(Entity, &Self)>,
		mut commands: Commands,
	) {
		Self::close_of(&ev.restore, &boxes, &mut commands);
	}

	/// Close each box of what `restore` names.
	fn close_of(
		restore: &RestoreRecord,
		boxes: &Query<(Entity, &Self)>,
		commands: &mut Commands,
	) {
		for (entity, _) in boxes.iter().filter(|(_, failed)| {
			failed.restore.collection == restore.collection
				&& failed.restore.key == restore.key
		}) {
			commands.entity(entity).try_despawn();
		}
	}

	/// Observer: its user is done with it.
	fn close(
		ev: On<PointerUp>,
		boxes: AncestorQuery<Entity, With<Self>>,
		mut commands: Commands,
	) {
		if let Ok(entity) = boxes.get(ev.event_target()) {
			commands.entity(entity).try_despawn();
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

	/// Press the button reading `words`, the latest drawn.
	fn press(world: &mut World, words: &str) {
		let button = world
			.query_once::<(&Value, &ChildOf)>()
			.into_iter()
			.rfind(|(value, _)| **value == Value::str(words))
			.unwrap()
			.1
			.parent();
		world.entity_mut(button).trigger(PointerUp::new(button));
		world.flush();
	}

	/// A refused undo closes its toast only for the box holding what the
	/// record held, which no toast after it takes away, and which goes once
	/// the record is back or its user closes it.
	#[beet_core::test]
	fn a_refused_undo_keeps_what_was_removed() {
		let mut world =
			(TemplatePlugin, RecordPlugin, ToastPlugin, RecordListPlugin)
				.into_world();
		let asked = Store::<Vec<RestoreRecord>>::default();
		world.add_observer(move |ev: On<RestoreRecord>| {
			asked.push(ev.event().clone());
		});
		let surface = world.spawn_empty().id();
		world.spawn(SurfaceRef(surface));
		world.trigger(RecordDeleted {
			entity: surface,
			collection: nsid!("com.example.todo"),
			key: Rkey::parse("3lf2a7kq3xc2a").unwrap(),
			value: value!({ "title": "plant the beans", "done": true, "notes": "" }),
		});
		world.flush();
		let toasts = |world: &mut World| world.query_once::<&Toast>().len();
		let boxes = |world: &mut World| world.query_once::<&UndoFailed>().len();
		// pressed twice it asks once, its toast waiting however long
		press(&mut world, "Undo");
		press(&mut world, "Undo");
		asked.len().xpect_eq(1);
		toasts(&mut world).xpect_eq(1);
		world.query_once::<&DespawnAfter>().xpect_empty();

		let refuse = |world: &mut World| {
			world.trigger(RecordNotRestored {
				restore: asked.get()[0].clone(),
				error: CloneError::new(HttpError::bad_request(
					"`title`: unknown field",
				)),
			});
			world.flush();
		};
		refuse(&mut world);
		toasts(&mut world).xpect_eq(0);
		let words = world
			.query_once::<&Value>()
			.into_iter()
			.map(ToString::to_string)
			.collect::<Vec<_>>();
		words
			.contains(
				&"This can't be put back: this list no longer takes an entry \
				  like it"
					.to_string(),
			)
			.xpect_true();
		words
			.contains(&"title: plant the beans".to_string())
			.xpect_true();
		words
			.iter()
			.any(|words| words.contains("notes"))
			.xpect_false();

		// a toast since leaves it, asked again it waits, one box however often
		Toast::show(&mut world.commands(), surface, "Saved on this device");
		world.flush();
		press(&mut world, "Try again");
		press(&mut world, "Try again");
		asked.len().xpect_eq(2);
		refuse(&mut world);
		boxes(&mut world).xpect_eq(1);
		press(&mut world, "Close");
		boxes(&mut world).xpect_eq(0);

		refuse(&mut world);
		world.trigger(RecordRestored {
			restore: asked.get()[0].clone(),
		});
		world.flush();
		boxes(&mut world).xpect_eq(0);
	}
}
