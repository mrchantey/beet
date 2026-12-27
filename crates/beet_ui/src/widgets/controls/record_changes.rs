//! [`RecordChanges`]: a params-bound record as its changes from the defaults,
//! one param per line, edited and exported as text.
use crate::prelude::Button;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The record of the [`RecordParams`] it binds as its changes from the fields'
/// defaults, one param per line as a command line spells it, the same changes
/// a share link encodes (design item 309): `--stem.height=0.8`, `--label:=`.
///
/// Editing the text lays its params over the defaults, an edit of the record
/// like any other, so its url follows. Text that does not read, half typed or
/// wrong, never reaches the record: the error shows beneath and the record
/// keeps its value until the text reads again. Copying the text, by its
/// button to the [`Clipboard`] of whoever the surface is shown to (a
/// terminal's client over ssh too) or by selecting it, is its export, and
/// pasting changes is the import: how a user with nowhere to save, ie an
/// anonymous terminal's, keeps a record past their session. It is also the
/// recovery from a url that stopped following the record
/// ([`RecordParamsStale`], ie past [`RecordParams::MAX_URL_LENGTH`]): a note
/// beneath says why while it is stale, so its user copies the changes to
/// keep or share them. The record is the one its fields would bind, so a
/// [`RecordRef`] above it, ie to a list's open row, retargets it.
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
			<Button variant=ButtonVariant::Text action {ChangesCopy}>"Copy"</Button>
			<p {ChangesError}/>
			<p {ChangesStale}/>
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

/// Marks a [`RecordChanges`]' copy button, which copies its text.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ChangesCopy;

/// Marks the element a [`RecordChanges`] shows its text's error in.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ChangesError;

/// Marks the element a [`RecordChanges`] says its url is stale in.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ChangesStale;

/// Keeps each [`RecordChanges`] and its record together, see its docs. A
/// typed text reaches its record each frame, and the record reaches its text
/// and stale note inside the sync pass ([`RecordSyncSet::Rebuild`]), so a
/// settle, and the render it precedes, shows the changes a record holds.
#[derive(Default)]
pub struct RecordChangesPlugin;

impl Plugin for RecordChangesPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<ChangesEditor>()
			.register_type::<ChangesText>()
			.register_type::<ChangesCopy>()
			.register_type::<ChangesError>()
			.register_type::<ChangesStale>()
			.add_observer(copy_text)
			.add_systems(Update, apply_text)
			.add_systems(
				RecordSync,
				(
					follow_record,
					show_stale.run_if(any_with_component::<ChangesStale>),
				)
					.chain()
					.in_set(RecordSyncSet::Rebuild),
			);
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

/// Observer: a copy button copies its editor's text to the clipboard of
/// whoever the surface is shown to.
fn copy_text(
	ev: On<PointerUp>,
	copies: Query<&ChildOf, With<ChangesCopy>>,
	texts: Query<(&Value, &ChildOf), With<ChangesText>>,
	surfaces: SurfaceQuery,
	mut commands: Commands,
) -> Result {
	// the event bubbles; act only at the button itself
	let button = ev.event_target();
	let Ok(editor) = copies.get(button).map(ChildOf::parent) else {
		return OK;
	};
	let Some(text) = texts
		.iter()
		.find(|(_, parent)| parent.parent() == editor)
		.map(|(text, _)| text.as_str().map(SmolStr::new))
		.transpose()?
	else {
		return OK;
	};
	Clipboard::copy(&mut commands, surfaces.render_root(button), text);
	OK
}

/// A params-bound record, with what its text is read against.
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
	records: RecordResolver,
	bound: Query<Bound>,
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
			bound.get(records.entity(text_entity, &RecordPath::Ancestor))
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
/// never rewritten. A retargeted [`RecordRef`] rereads every text, its
/// record being another.
fn follow_record(
	changed: Query<
		(),
		(
			With<RecordParams>,
			Or<(Changed<Record>, Changed<RecordParamsBinding>)>,
		),
	>,
	retargeted: Query<(), Changed<RecordRef>>,
	texts: Query<(Entity, &Value), With<ChangesText>>,
	records: RecordResolver,
	bound: Query<Bound>,
	registry: Res<AppTypeRegistry>,
	mut commands: Commands,
) {
	let retargeted = !retargeted.is_empty();
	if !retargeted && changed.is_empty() {
		return;
	}
	let types = registry.read();
	let resolver = SchemaResolver::default().with_types(&types);
	for (text_entity, text) in texts.iter() {
		let Ok((record_entity, record_params, record, binding)) =
			bound.get(records.entity(text_entity, &RecordPath::Ancestor))
		else {
			continue;
		};
		if !retargeted && !changed.contains(record_entity) {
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

/// System: each stale note says why the url of its record stopped
/// following it, and empties once it follows again.
fn show_stale(
	notes: Query<Entity, With<ChangesStale>>,
	records: RecordResolver,
	stale: Query<Option<&RecordParamsStale>, With<RecordParams>>,
	children: Query<&Children>,
	values: Query<&Value>,
	mut commands: Commands,
) {
	for note in notes.iter() {
		let Ok(stale) = stale.get(records.entity(note, &RecordPath::Ancestor))
		else {
			continue;
		};
		let message = stale
			.map(|stale| {
				format!(
					"The address stopped following this edit, {}. Copy the \
					 changes above to keep or share it.",
					stale.message
				)
			})
			.unwrap_or_default();
		let shown = children
			.get(note)
			.ok()
			.and_then(|children| children.first())
			.and_then(|child| values.get(*child).ok())
			.map(|value| value.to_string())
			.unwrap_or_default();
		if shown != message {
			commands.queue(move |world: &mut World| {
				show_error(world, note, message)
			});
		}
	}
}

/// Show `message` in the element `error`, its one text child, or nothing
/// where it is empty.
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
				is_shareable: true,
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

	/// A sync settle alone, as a server runs before it renders, writes the
	/// record's changes into the text.
	///
	/// REGRESSION: the text followed its record only on a frame, so a
	/// server painted a shared url's edit with an empty changes text.
	#[beet_core::test]
	fn a_settle_shows_the_changes() {
		let mut world = test_ext::form_world();
		let defaults = value!({ "count": 0 });
		world
			.spawn_template(rsx! {
				<div
					{Record::inline(value!({ "count": 3 }))}
					{RecordParams::default()}
					{RecordParamsBinding {
						schema: ValueSchema::shaped_by(&defaults),
						defaults: defaults.clone(),
						is_shareable: true,
						base: defaults,
						selected: None,
					}}
				><RecordChanges/></div>
			})
			.unwrap();
		RecordSync::settle(&mut world);
		text(&mut world).xpect_eq(Value::str("--count=3"));
	}

	/// The record a [`RecordRef`] above the editor binds is the one it
	/// shows, its text following the ref to another.
	#[beet_core::test]
	fn follows_a_retargeted_ref() {
		let mut world = test_ext::form_world();
		let defaults = value!({ "count": 0 });
		let bound = |count: i64| {
			(
				Record::inline(value!({ "count": count })),
				RecordParams::default(),
				RecordParamsBinding {
					schema: ValueSchema::shaped_by(&defaults),
					defaults: defaults.clone(),
					is_shareable: true,
					base: defaults.clone(),
					selected: None,
				},
			)
		};
		let first = world.spawn(bound(3)).id();
		let second = world.spawn(bound(7)).id();
		let root = world
			.spawn_template(rsx! { <div><RecordChanges/></div> })
			.unwrap()
			.id();
		world.entity_mut(root).insert(RecordRef(first));
		test_ext::settle_world(&mut world);
		text(&mut world).xpect_eq(Value::str("--count=3"));

		world.entity_mut(root).insert(RecordRef(second));
		test_ext::settle_world(&mut world);
		text(&mut world).xpect_eq(Value::str("--count=7"));

		set_text(&mut world, "count=9");
		world
			.get::<Record>(second)
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "count": 9 }));
	}

	/// A url too long to say the record is noted beneath the text, the
	/// note gone once the url follows again.
	#[beet_core::test]
	fn notes_a_stale_url() {
		let mut world = test_ext::form_world();
		let defaults = value!({ "count": 0 });
		let root = world
			.spawn_template(rsx! { <div><RecordChanges/></div> })
			.unwrap()
			.id();
		world.entity_mut(root).insert((
			Record::inline(value!({ "count": 3 })),
			RecordParams::default(),
			RecordParamsBinding {
				schema: ValueSchema::shaped_by(&defaults),
				defaults: defaults.clone(),
				is_shareable: true,
				base: defaults,
				selected: None,
			},
		));
		test_ext::settle_world(&mut world);
		let note = |world: &mut World| {
			let note = world
				.query_filtered::<Entity, With<ChangesStale>>()
				.single(world)
				.unwrap();
			world
				.get::<Children>(note)
				.and_then(|children| children.first().copied())
				.and_then(|child| world.get::<Value>(child))
				.map(|value| value.to_string())
				.unwrap_or_default()
		};
		note(&mut world).xpect_eq("");

		world.entity_mut(root).insert(RecordParamsStale::new(
			RecordParamsStaleKind::Overflow,
			"the url would be 2100 characters, past 2048",
		));
		test_ext::settle_world(&mut world);
		note(&mut world)
			.xpect_contains("past 2048")
			.xpect_contains("Copy the changes");

		world.entity_mut(root).remove::<RecordParamsStale>();
		test_ext::settle_world(&mut world);
		note(&mut world).xpect_eq("");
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
