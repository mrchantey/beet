//! [`RecordChanges`]: a params-bound record as its changes from the defaults,
//! one param per line, edited and exported as text.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The record of the [`RecordParams`] above it as its changes from the fields'
/// defaults, one param per line as a command line spells it, the same changes
/// a share link encodes (design item 309): `--stem.height=0.8`, `--label:=`.
///
/// Editing the text lays its params over the defaults, an edit of the record
/// like any other, so its url follows. Text that does not read, half typed or
/// wrong, never reaches the record: the error shows beneath and the record
/// keeps its value until the text reads again. Selecting the text is its
/// export.
///
/// ```html
/// <div {Record{value:{count:3}}} {RecordParams}>
/// 	<RecordChanges/>
/// </div>
/// ```
#[template]
pub fn RecordChanges() -> impl Bundle {
	rsx! {
		<div {ChangesEditor}>
			<textarea
				{Classes::new([classes::INPUT, classes::INPUT_OUTLINED])}
				{ChangesText}
				{Value::str("")}
				rows="4"
				spellcheck="false"
			/>
			<p {ChangesError}/>
		</div>
	}
}

/// Marks a [`RecordChanges`]' own element.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ChangesEditor;

/// Marks a [`RecordChanges`]' `<textarea>`, its [`Value`] the text.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ChangesText;

/// Marks the element a [`RecordChanges`] shows its text's error in.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ChangesError;

/// Keeps each [`RecordChanges`] and its record together, see its docs.
#[derive(Default)]
pub struct RecordChangesPlugin;

impl Plugin for RecordChangesPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<ChangesEditor>()
			.register_type::<ChangesText>()
			.register_type::<ChangesError>()
			.add_systems(Update, (apply_text, follow_record).chain());
	}
}

/// The text of `changes`, one param per line.
fn text_of(changes: &RequestParams) -> String { changes.to_argv().join("\n") }

/// The params `text` spells, one per line, a line's leading `--` optional.
///
/// ## Errors
///
/// Errors naming the first line that is no param.
fn parse_text(text: &str) -> Result<RequestParams> {
	let mut params = RequestParams::new();
	for (index, line) in text
		.lines()
		.map(str::trim)
		.enumerate()
		.filter(|(_, line)| !line.is_empty())
	{
		let token = match line.starts_with('-') {
			true => line.to_string(),
			false => format!("--{line}"),
		};
		let entry = RequestParams::parse_cli_token(&token)
			.filter(|entry| !entry.key.is_empty())
			.ok_or_else(|| {
				bevyhow!(
					"line {} is no param, ie `--stem.height=0.8`",
					index + 1
				)
			})?;
		params.extend([entry]);
	}
	params.xok()
}

/// The params-bound record above `entity`, with what its text is read against.
type Bound<'a> = (
	Entity,
	&'a RecordParams,
	&'a Record,
	&'a RecordParamsBinding,
);

/// System: an edited text lays its params over the defaults of the record
/// above it, or shows why it does not read.
fn apply_text(
	edited: Populated<
		(Entity, Ref<Value>),
		(Changed<Value>, With<ChangesText>),
	>,
	record_params_query: AncestorQuery<Bound>,
	editors: AncestorQuery<Entity, With<ChangesEditor>>,
	errors: Query<(Entity, &ChildOf), With<ChangesError>>,
	registry: Res<AppTypeRegistry>,
	mut commands: Commands,
) {
	let types = registry.read();
	let resolver = SchemaResolver::default().with_types(&types);
	// a text just spawned is empty, never its user's edit
	for (text_entity, text) in
		edited.iter().filter(|(_, text)| !text.is_added())
	{
		let Ok((record_entity, record_params, record, binding)) =
			record_params_query.get(text_entity)
		else {
			continue;
		};
		let value = text
			.as_str()
			.map_err(BevyError::from)
			.and_then(parse_text)
			.and_then(|params| {
				record_params.apply(
					resolver,
					&binding.schema,
					binding.defaults.clone(),
					&params,
				)
			});
		let message = match value {
			Ok(value) => {
				if value != record.value {
					commands.entity(record_entity).queue(
						move |mut entity: EntityWorldMut| {
							if let Some(mut record) = entity.get_mut::<Record>()
							{
								record.value = value;
							}
						},
					);
				}
				String::new()
			}
			Err(err) => err.to_string(),
		};
		if let Ok(editor) = editors.get(text_entity)
			&& let Some((error, _)) =
				errors.iter().find(|(_, parent)| parent.parent() == editor)
		{
			commands.queue(move |world: &mut World| {
				show_error(world, error, message)
			});
		}
	}
}

/// System: a record whose text no longer reads as it writes its changes
/// there, a text still reading as it left alone so a line being typed is
/// never rewritten.
fn follow_record(
	changed: Populated<
		(&Record, &RecordParams, &RecordParamsBinding),
		Or<(Changed<Record>, Changed<RecordParamsBinding>)>,
	>,
	texts: Query<(Entity, &Value), With<ChangesText>>,
	record_params_query: AncestorQuery<Bound>,
	registry: Res<AppTypeRegistry>,
	mut commands: Commands,
) {
	let types = registry.read();
	let resolver = SchemaResolver::default().with_types(&types);
	for (text_entity, text) in texts.iter() {
		let Ok((record_entity, record_params, record, binding)) =
			record_params_query.get(text_entity)
		else {
			continue;
		};
		if !changed.contains(record_entity) {
			continue;
		}
		let reads_as = text
			.as_str()
			.ok()
			.and_then(|text| parse_text(text).ok())
			.and_then(|params| {
				record_params
					.apply(
						resolver,
						&binding.schema,
						binding.defaults.clone(),
						&params,
					)
					.ok()
			});
		if reads_as.as_ref() == Some(&record.value) {
			continue;
		}
		let Ok(changes) = record_params.encode(
			resolver,
			&binding.schema,
			&record.value,
			&binding.defaults,
		) else {
			continue;
		};
		commands
			.entity(text_entity)
			.insert(Value::str(text_of(&changes)));
	}
}

/// Show `message` in the error element `error`, its one text child, or
/// nothing where it is empty.
fn show_error(world: &mut World, error: Entity, message: String) {
	let child = world
		.get::<Children>(error)
		.and_then(|children| children.first().copied());
	match child {
		Some(child) => {
			world.entity_mut(child).insert(Value::str(message));
		}
		None if !message.is_empty() => {
			world.spawn((ChildOf(error), Value::str(message)));
		}
		None => {}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::widgets::test_ext;

	/// The text of the editor's `<textarea>`.
	fn text(world: &mut World) -> Value {
		let textarea = test_ext::element_in(world, "textarea");
		world.get::<Value>(textarea).unwrap().clone()
	}

	fn set_text(world: &mut World, text: &str) {
		let textarea = test_ext::element_in(world, "textarea");
		world.entity_mut(textarea).insert(Value::str(text));
		test_ext::settle_world(world);
	}

	/// What the error element shows, empty where nothing.
	fn error(world: &mut World) -> String {
		let error = world
			.query_filtered::<Entity, With<ChangesError>>()
			.single(world)
			.unwrap();
		world
			.get::<Children>(error)
			.and_then(|children| children.first().copied())
			.and_then(|child| world.get::<Value>(child))
			.map(|value| value.to_string())
			.unwrap_or_default()
	}

	/// The editor shows the record's changes from the defaults, its edits
	/// lay over them, and text that does not read leaves the record as it
	/// was, saying why.
	#[beet_core::test]
	fn edits_the_changes_as_text() {
		let mut world = test_ext::form_world();
		let defaults = value!({ "count": 0, "name": "beets" });
		let root = world
			.spawn_template(rsx! { <div><RecordChanges/></div> })
			.unwrap()
			.id();
		world.entity_mut(root).insert((
			Record::inline(value!({ "count": 3, "name": "beets" })),
			RecordParams::default(),
			RecordParamsBinding {
				schema: ValueSchema::shaped_by(&defaults),
				defaults: defaults.clone(),
				base: defaults,
				selected: None,
			},
		));
		test_ext::settle_world(&mut world);
		text(&mut world).xpect_eq(Value::str("--count=3"));

		set_text(&mut world, "count=5\nname=carrots");
		world
			.get::<Record>(root)
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "count": 5, "name": "carrots" }));
		error(&mut world).xpect_eq("");

		set_text(&mut world, "count=five");
		world
			.get::<Record>(root)
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "count": 5, "name": "carrots" }));
		error(&mut world).xpect_contains("count");
		// a text being typed is never rewritten
		text(&mut world).xpect_eq(Value::str("count=five"));
	}

	#[beet_core::test]
	fn text_round_trips_its_params() {
		let params = RequestParams::parse_query("stem.height=0.8&label=");
		parse_text(&text_of(&params)).unwrap().xpect_eq(params);
		parse_text("stem.height=0.8\n\n  --label=  ")
			.unwrap()
			.to_query()
			.xpect_eq("stem.height=0.8&label=");
		parse_text("count=1\n=x")
			.unwrap_err()
			.to_string()
			.xpect_contains("line 2");
	}
}
