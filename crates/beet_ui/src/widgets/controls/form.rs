//! Form-control widgets: `TextField`, `TextArea`, `NumberField`, `Select`,
//! `Form` (and the `Checkbox` next door, which carries its own toggle systems).
//!
//! Values bind through the [`document`](crate::document) module — an input
//! attached to a [`FieldRef`] reads/writes its value via the resolved
//! [`Record`] entity, regardless of target. This replaces the legacy
//! `FormData → DynamicStruct` web-only path.
//!
//! Variants are mapped one-to-one onto a class name (e.g. `Filled →
//! [`classes::INPUT_FILLED`]). The active rule set (Material Design 3 today)
//! styles these classes via [`RuleSet`]; widget files never hand-roll CSS.
//!
//! [`FormPlugin`] makes a form behave like a browser form: each control is
//! editable by default, and activating the submit button fires a [`Submit`]
//! event on the `<form>` carrying its named fields as a [`Value`] map, the
//! native analogue of a web form's `submit` event + `FormData`.
//!
//! *When* a bound control's edit reaches its document is the control's
//! [`WritePolicy`], carried as its `write` prop and enforced by the plugin
//! ([`write_policy`](super::write_policy)).
use crate::prelude::*;
use beet_core::prelude::*;

/// Variant style for a [`TextField`] or [`TextArea`], mapped onto a class
/// (`input-outlined`, `input-filled`, `input-text`).
#[derive(Default, Clone, Reflect)]
pub enum TextFieldVariant {
	#[default]
	Outlined,
	Filled,
	Text,
}

impl TextFieldVariant {
	/// The semantic class name for this variant.
	pub fn class(&self) -> ClassName {
		match self {
			TextFieldVariant::Outlined => classes::INPUT_OUTLINED,
			TextFieldVariant::Filled => classes::INPUT_FILLED,
			TextFieldVariant::Text => classes::INPUT_TEXT,
		}
	}
}

// impl SceneComponent

/// A styled `<input>` text field. Optionally binds to a document field via
/// `field`; when set, the [`FieldRef`] component attaches to the input and it
/// syncs with the resolved [`Record`](beet_core::prelude::Record).
///
/// `name` and `placeholder` are optional — when unset their attributes are
/// omitted rather than rendered empty. `sensitive` renders a masked
/// `type="password"`, the widget side of [`StringSchema::sensitive`]. `write`
/// is when an edit lands in the bound field, [`Input`](WritePolicy::Input)
/// when unset.
#[template]
pub fn TextField(
	variant: TextFieldVariant,
	name: Option<String>,
	placeholder: Option<String>,
	field: Option<FieldRef>,
	write: Option<WritePolicy>,
	#[prop] sensitive: bool,
) -> impl Bundle {
	let class = variant.class();
	let input_type = if sensitive { "password" } else { "text" };
	rsx! {
		<input
			{Classes::new([classes::INPUT, class])}
			{field}
			{write}
			type={input_type}
			{Attribute::bundle_option("name", name)}
			{Attribute::bundle_option("placeholder", placeholder)}
		/>
	}
}

/// A styled numeric `<input type="number">`, the widget for an integer or float
/// schema. `min`/`max`/`step` mirror the schema's numeric constraints and are
/// omitted when unbounded.
///
/// Typing preserves the bound value's numeric kind: [`Value::edit_text`]
/// stringifies, edits and re-parses into the same variant, so an `i64` field
/// never degrades into a string. In a terminal it can be emptied and retyped, the
/// value the last number typed meanwhile (`NumberDraft`). A generated one writes on
/// [`Blur`](WritePolicy::Blur), a number mid-edit not yet being the number;
/// an authored one with no `write` writes as typed.
#[template]
pub fn NumberField(
	variant: TextFieldVariant,
	name: Option<String>,
	field: Option<FieldRef>,
	write: Option<WritePolicy>,
	min: Option<f64>,
	max: Option<f64>,
	step: Option<f64>,
) -> impl Bundle {
	let class = variant.class();
	let number = |value: Option<f64>| value.map(|value| value.to_string());
	rsx! {
		<input
			{Classes::new([classes::INPUT, class])}
			{field}
			{write}
			type="number"
			{Attribute::bundle_option("name", name)}
			{Attribute::bundle_option("min", number(min))}
			{Attribute::bundle_option("max", number(max))}
			{Attribute::bundle_option("step", number(step))}
		/>
	}
}

/// A styled `<textarea>`. Same variant set, optional `field` binding and
/// `write` policy as [`TextField`]; `name` and `placeholder` are likewise
/// optional.
#[template]
pub fn TextArea(
	variant: TextFieldVariant,
	name: Option<String>,
	placeholder: Option<String>,
	field: Option<FieldRef>,
	write: Option<WritePolicy>,
) -> impl Bundle {
	let class = variant.class();
	rsx! {
		<textarea
			{Classes::new([classes::INPUT, class])}
			{field}
			{write}
			{Attribute::bundle_option("name", name)}
			{Attribute::bundle_option("placeholder", placeholder)}
		/>
	}
}

/// Variant style for a [`Select`].
#[derive(Default, Clone, Reflect)]
pub enum SelectVariant {
	#[default]
	Outlined,
	Filled,
	Text,
}

impl SelectVariant {
	pub fn class(&self) -> ClassName {
		match self {
			SelectVariant::Outlined => classes::SELECT_OUTLINED,
			SelectVariant::Filled => classes::SELECT_FILLED,
			SelectVariant::Text => classes::SELECT_TEXT,
		}
	}
}

/// A styled `<select>` element. The options are supplied via the default
/// slot (typically `<option>` children). Optionally binds to a document field
/// via `field`, writing per `write`; `name` is omitted when unset.
#[template]
pub fn Select(
	variant: SelectVariant,
	name: Option<String>,
	field: Option<FieldRef>,
	write: Option<WritePolicy>,
) -> impl Bundle {
	let class = variant.class();
	rsx! {
		<select {Classes::new([classes::SELECT, class])} {field} {write} {Attribute::bundle_option("name", name)}>
			<slot/>
		</select>
	}
}

/// A `<form>` element. Inputs inside the form bind to the form's parent
/// [`Record`](beet_core::prelude::Record) via [`FieldRef`]; the optional
/// `field` prop attaches a [`FieldRef`] to the form itself (eg the document
/// root the nested inputs resolve against). The legacy WASM
/// `FormData → DynamicStruct` path is gone.
#[template]
pub fn Form(name: Option<String>, field: Option<FieldRef>) -> impl Bundle {
	rsx! {
		<form {field} {Attribute::bundle_option("name", name)}>
			<slot/>
		</form>
	}
}

/// Fired on a `<form>` element when its submit button is activated, the native
/// analogue of a web form's `submit` event.
///
/// [`Submit::values`] carries the gathered named controls as a [`Value`] map
/// (`name -> value`), the equivalent of the browser's `FormData`. An untouched
/// `<select>` falls back to its first `<option>`'s value, like a browser.
#[derive(Debug, EntityEvent)]
pub struct Submit {
	/// The `<form>` the submit targets.
	#[event_target]
	pub form: Entity,
	/// The named field values, `name -> value`, as a [`Value::Map`].
	pub values: Value,
}

/// Marks the pointer of a surface whose own document submits its forms, a
/// browser page's mount root: a submit button's activation there is the
/// document's to submit, so [`Submit`] lands from the `submit` event it fires
/// (a click, Enter in a field, a page script's `requestSubmit(button)`) rather
/// than from the activation, once either way.
#[derive(Debug, Default, Clone, Copy, Component)]
pub struct NativeSubmit;

/// Makes [`Form`] controls behave like a browser form: editable by default, and
/// a submit-button activation fires [`Submit`] on the `<form>`, but on a
/// surface whose document submits its forms itself ([`NativeSubmit`]).
///
/// Backend-agnostic: the generic gathering and firing live here; a consumer
/// observes [`Submit`] to do something with the values (eg render them).
/// Installed by a renderer delivering input; the controls following their
/// fields is [`FormSyncPlugin`]'s, which it installs.
#[derive(Default)]
pub struct FormPlugin;

/// Makes a bound control follow its field and write it back, where no
/// ordinary binding does (a color field's inputs, a payload-enum's select,
/// an entity picker), in [`FormSyncSet`]. Installed by the widget set, so a
/// form renders filled wherever it renders, a server's or a service
/// worker's page as much as a tab's or a terminal's.
#[derive(Default)]
pub struct FormSyncPlugin;

/// The [`Update`] set in which a bound control writes and follows its
/// field, for a system generating a form to order before, so the frame
/// that builds a control fills it and a page rendered after that frame
/// shows its values.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct FormSyncSet;

/// The [`FormSyncSet`] systems alone, for a caller that needs what a form
/// holds in its record before the next [`Update`].
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct FormSync;

impl FormSync {
	/// Write what every bound control holds to its record now, where a
	/// runtime registers the form systems. A [held](WriteHeld) control keeps
	/// its edit.
	pub fn run(world: &mut World) {
		// a part reaches its own record before the whole it is a part of
		RecordSync::settle(world);
		world.try_run_schedule(Self).ok();
		RecordSync::settle(world);
	}
}

impl Plugin for FormSyncPlugin {
	fn build(&self, app: &mut App) {
		app.add_systems(Update, form_sync_systems().in_set(FormSyncSet))
			.add_systems(FormSync, form_sync_systems());
	}
}

/// The payload-enum control's select edits which variant its field carries,
/// the entity picker's which entity its field references, a color field's
/// inputs the color as a hex, and a field view's parts their whole value:
/// writes no ordinary binding makes for them.
fn form_sync_systems()
-> bevy::ecs::schedule::ScheduleConfigs<bevy::ecs::system::ScheduleSystem> {
	(
		bind_authored_state,
		crate::widgets::schema_ui::variant_select::write_selected_variant,
		crate::widgets::schema_ui::entity_picker::write_picked_entity,
		crate::widgets::schema_ui::entity_picker::follow_picked_entity,
		super::color_field::write_color_input,
		super::color_field::follow_color_input,
		crate::widgets::schema_ui::field_view_field::sync_field_views,
	)
		.chain()
		.into_configs()
}

impl Plugin for FormPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<FormSyncPlugin>()
			.add_observer(fire_form_submit)
			.add_observer(super::checkbox::toggle_checkbox_on_activate)
			// a `Blur` control's write is held while it has the focus and
			// released, at once, by the blur that ends it: the policy rides
			// the focus model, so the plugin gating writes by it declares it
			.install_types::<FocusPlugin>()
			.add_observer(super::write_policy::hold_write_on_focus)
			.add_observer(super::write_policy::release_write_on_blur)
			.add_systems(Update, ensure_form_field_value.after(FormSyncSet))
			// a `Submit` handler doing real work is async by nature, so the
			// plugin that fires the event declares the bridge that carries it.
			.install_types::<AsyncPlugin>();
		// a text control's submit and the slider's keys and drag are of a
		// surface Beet paints
		#[cfg(feature = "surface_input")]
		app.install_types::<(bevy::input::InputPlugin, super::SliderPlugin)>()
			.add_observer(submit_form_on_activate);
	}
}

/// Bind a control whose `value`, or a checkbox's `checked`, is a record's field
/// (`<input value=$record:title/>`) to that field itself, as its `field` prop
/// does a [`TextField`], so what a user types is written where it was read
/// rather than lost.
///
/// An instance's props are its author's to write, so a control showing one
/// keeps what is typed to itself.
fn bind_authored_state(
	bound: Populated<(&Attribute, &AttributeOf, &FieldRef), Added<FieldRef>>,
	controls: Query<(), (With<Element>, Without<FieldRef>)>,
	elements: ElementQuery,
	mut commands: Commands,
) {
	for (attribute, owner, field) in bound
		.iter()
		.filter(|(_, owner, _)| controls.contains(***owner))
		.filter(|(_, _, field)| !field.record.is_props())
	{
		let Ok(view) = elements.get(**owner) else {
			continue;
		};
		let mut control = commands.entity(view.entity);
		match (view.tag(), attribute.as_str()) {
			("input", "checked") if view.is_checkbox() => {
				// an absent field is an unticked box, as a `Checkbox`'s is
				control.insert((
					super::CheckboxInput,
					field.clone().with_init(false),
				));
			}
			("input" | "textarea" | "select", "value")
				if !view.is_checkbox() =>
			{
				control.insert(field.clone());
			}
			_ => {}
		}
	}
}

/// Give each form control a default editable [`Value`] so typing lands on it,
/// its authored `value` attribute where it has one, as a browser's default
/// value, so the terminal paints what the web shows.
///
/// A control bound by `name` alone (not a [`FieldRef`]/[`Record`]) has no
/// `Value` for `write_focus_input` to edit
/// without this. A [`Checkbox`] never reaches here: it requires its own
/// `Value::Bool(false)`, since its resting state is a boolean, not text.
///
/// A **bound** control is skipped, because its value is its field's: the empty
/// string is a value, and seeding one over the [`FieldRef`]'s null would write
/// `""` into every absent optional field a generated form touched, ie invent
/// data by rendering. An absent field's null is typable (it promotes to a
/// string) and displays as empty, which is what nothing-typed looks like.
///
/// A system rather than an `On<Add<Element>>` observer for that same reason: a
/// widget's `{field}` spread lands as a deferred insert, so at the moment the
/// element is added a bound control does not yet look like one.
fn ensure_form_field_value(
	controls: Populated<
		Entity,
		(With<Element>, Without<Value>, Without<FieldRef>),
	>,
	elements: ElementQuery,
	mut commands: Commands,
) {
	for view in controls
		.iter()
		.filter_map(|entity| elements.get(entity).ok())
	{
		if matches!(view.tag(), "input" | "textarea" | "select") {
			commands
				.entity(view.entity)
				.insert(Value::str(view.attribute_string("value")));
		}
	}
}

/// On a button activation inside a form, gather the named fields and fire
/// [`Submit`] on the `<form>` carrying their values, unless the pointer's
/// document submits it ([`NativeSubmit`]).
fn fire_form_submit(
	ev: On<PointerUp>,
	elements: ElementQuery,
	parents: Query<&ChildOf>,
	values: Query<&Value>,
	native: Query<(), With<NativeSubmit>>,
	mut commands: Commands,
) {
	if native.contains(ev.pointer) {
		return;
	}
	// `PointerUp` propagates up the tree, firing this global observer per
	// ancestor; act exactly once, at the activated `<button>` itself.
	let target = ev.event_target();
	let is_submit = elements
		.get(target)
		.map(|view| {
			// the browser's own rule: `type="button"` is an action button that
			// does nothing to its form, which is what lets a form carry the
			// per-row add and remove controls a list field needs.
			view.tag() == "button" && view.attribute_string("type") != "button"
		})
		.unwrap_or(false);
	if !is_submit {
		return;
	}
	let Some(form) = ancestor_form(&elements, &parents, target) else {
		return;
	};
	trigger_form_submit(form, Some(target), &elements, &values, &mut commands);
}

/// Observer: activating a focused text control inside a form fires [`Submit`]
/// on the form, as a browser submits one on `Enter`. Any other control is
/// activated by it instead ([`fire_form_submit`]).
#[cfg(feature = "surface_input")]
fn submit_form_on_activate(
	ev: On<IntentEdge>,
	elements: ElementQuery,
	parents: Query<&ChildOf>,
	values: Query<&Value>,
	mut commands: Commands,
) {
	if ev.pressed
		&& ev.is::<Activate>()
		&& elements.get(ev.entity).is_ok_and(|view| {
			matches!(view.tag(), "input" | "textarea")
				&& crate::input::is_text_control(&view)
		}) && let Some(form) = ancestor_form(&elements, &parents, ev.entity)
	{
		trigger_form_submit(form, None, &elements, &values, &mut commands);
	}
}

/// Gather a form's named controls in document order and fire [`Submit`] on it,
/// or where a `required` one is empty focus that instead, as a browser does,
/// each control carrying its typed [`Value`] (an untouched `<select>` falls back
/// to its first option, like a browser), and the `submitter`, the button
/// activated, its `name` carrying its `value` as a browser's form data does, so
/// one form's buttons say which was pressed. Shared by the button, Enter and
/// page paths.
pub(crate) fn trigger_form_submit(
	form: Entity,
	submitter: Option<Entity>,
	elements: &ElementQuery,
	values: &Query<&Value>,
	commands: &mut Commands,
) {
	if let Some(entity) = missing_field(form, elements, values) {
		commands.trigger(RequestFocus { entity });
		return;
	}
	let pressed = submitter
		.and_then(|submitter| elements.get(submitter).ok())
		.and_then(|view| {
			let name = view.attribute("name")?.value.as_str().ok()?.into();
			(name, Value::str(view.attribute_string("value"))).xsome()
		});
	let gathered = elements
		.iter_descendants_inclusive(form)
		.filter(|view| matches!(view.tag(), "input" | "textarea" | "select"))
		.filter_map(|view| {
			let name = view.attribute("name")?.value.as_str().ok()?.into();
			(name, field_value(elements, values, &view)).xsome()
		})
		.chain(pressed)
		.collect::<Map>()
		.xmap(Value::Map);
	commands.trigger(Submit {
		form,
		values: gathered,
	});
}

/// The first control of `form` that is `required` and holds nothing, an unticked
/// checkbox among them. A `novalidate` form is submitted however it is filled.
fn missing_field(
	form: Entity,
	elements: &ElementQuery,
	values: &Query<&Value>,
) -> Option<Entity> {
	if elements.get(form).ok()?.attribute("novalidate").is_some() {
		return None;
	}
	elements
		.iter_descendants_inclusive(form)
		.filter(|view| {
			matches!(view.tag(), "input" | "textarea" | "select")
				&& view.attribute("required").is_some()
				&& view.attribute("disabled").is_none()
		})
		.find(|view| match field_value(elements, values, view) {
			Value::Null => true,
			Value::Str(text) => text.is_empty(),
			Value::Bool(is_ticked) => view.is_checkbox() && !is_ticked,
			_ => false,
		})
		.map(|view| view.entity)
}

/// The current value of a form field: its edited [`Value`], else its authored
/// `value` attribute, or for an untouched `<select>` its first `<option>`'s
/// value (the browser's default selection).
///
/// The control's own [`Value`] passes through untouched rather than being
/// stringified, so a [`Checkbox`] submits a `Bool` and a [`NumberField`] an
/// `Int`/`Float` — [`Submit::values`] is a typed map, which is what lets a
/// schema-driven form's submission validate against that schema.
fn field_value(
	elements: &ElementQuery,
	values: &Query<&Value>,
	view: &ElementView,
) -> Value {
	// one drawn this frame has no value of its own yet, only its authored one
	let edited = values.get(view.entity).cloned().unwrap_or_else(|_| {
		view.attribute("value")
			.map(|_| Value::str(view.attribute_string("value")))
			.unwrap_or_default()
	});
	// a bound select whose field is absent holds a null rather than an empty
	// string, and is untouched in exactly the same sense
	let untouched_select = view.tag() == "select"
		&& (edited.is_null()
			|| edited.as_str().is_ok_and(|edited| edited.is_empty()));
	if !untouched_select {
		return edited;
	}
	elements
		.iter_descendants_inclusive(view.entity)
		.find(|child| child.tag() == "option")
		.map(|option| option.option_value())
		.unwrap_or_default()
		.xmap(Value::str)
}

/// The nearest `<form>` ancestor of `start` (inclusive), if any.
fn ancestor_form(
	elements: &ElementQuery,
	parents: &Query<&ChildOf>,
	start: Entity,
) -> Option<Entity> {
	let mut current = Some(start);
	while let Some(entity) = current {
		if elements
			.get(entity)
			.map(|view| view.tag() == "form")
			.unwrap_or(false)
		{
			return Some(entity);
		}
		current = parents.get(entity).ok().map(|child_of| child_of.parent());
	}
	None
}

#[cfg(test)]
mod test {
	// the one `<Button>` is in a tui test
	#[cfg(feature = "tui")]
	use crate::prelude::Button;
	use crate::prelude::*;
	use crate::widgets::test_ext;
	use beet_core::prelude::*;

	// A literal attribute (`type`) and multiple block attributes
	// (`optional_attr` for `name`/`placeholder`) must all survive: each `attr`
	// adds a related attribute entity rather than clobbering the set.
	#[beet_core::test]
	fn text_field_keeps_all_attributes() {
		test_ext::render_html(rsx! {
			<TextField name="email" placeholder="ada@example.com"/>
		})
		.xpect_contains("type=\"text\"")
		.xpect_contains("name=\"email\"")
		.xpect_contains("placeholder=\"ada@example.com\"");
	}

	#[beet_core::test]
	fn text_area_keeps_all_attributes() {
		test_ext::render_html(
			rsx! { <TextArea name="message" placeholder="hi"/> },
		)
		.xpect_contains("name=\"message\"")
		.xpect_contains("placeholder=\"hi\"");
	}

	/// The numeric control carries only the bounds it is given, so an
	/// unconstrained number renders no `min`/`max`/`step` at all.
	#[beet_core::test]
	fn number_field_omits_absent_bounds() {
		test_ext::render_html(rsx! { <NumberField name="count" min=0.0/> })
			.xpect_contains("type=\"number\"")
			.xpect_contains("min=\"0\"")
			.xnot()
			.xpect_contains("max=");
	}

	/// An unbound control's authored `value` is its default, seeded as its
	/// [`Value`] so the terminal paints it, and written once to the web.
	#[beet_core::test]
	fn authored_value_seeds_unbound_control() {
		let mut world = test_ext::form_world();
		let root = world
			.spawn_template(
				rsx! { <div><input type="number" value="3"/></div> },
			)
			.unwrap()
			.id();
		world.update_local();
		world
			.query_once::<(&Element, &Value)>()
			.into_iter()
			.find(|(element, _)| element.tag() == "input")
			.map(|(_, value)| value.clone())
			.unwrap()
			.xpect_eq(Value::str("3"));
		let html = test_ext::render_world(&mut world, root);
		html.matches("value=\"3\"").count().xpect_eq(1);
	}

	/// REGRESSION: a page's own `<input value=$record:name/>` showed its field
	/// and lost what was typed into it, and a box ticked by `$record:done`
	/// was always ticked.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn authored_state_binds_its_control() {
		let mut app = test_ext::form_app();
		let root = app
			.world_mut()
			.spawn(Record::inline(value!({ "name": "", "done": false })))
			.id();
		let form = app.world_mut().spawn(ChildOf(root)).id();
		beet_scene::prelude::ParseContext::new(
			&mut app.world_mut().entity_mut(form),
			&MediaBytes::new_bsx(
				r#"<form><input value=$record:name/><input type="checkbox" checked=$record:done/></form>"#,
			),
		)
		.parse()
		.unwrap();
		app.update();
		test_ext::render_world(app.world_mut(), form)
			.xnot()
			.xpect_contains("checked");

		let (window, _) = test_ext::focus_element(&mut app, "input");
		test_ext::type_text(&mut app, window, "hi");
		let checkbox = app
			.world_mut()
			.query_filtered_once::<Entity, With<CheckboxInput>>()[0];
		test_ext::click(&mut app, checkbox);
		app.update();
		app.world()
			.get::<Record>(root)
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "name": "hi", "done": true }));
		test_ext::render_world(app.world_mut(), form)
			.xpect_contains("value=\"hi\"")
			.xpect_contains("checked");
	}

	/// A focused `TextField` widget bound to a document field is editable: typing
	/// updates its `Value`, and the document sync chain carries the edit back into
	/// the field. This is the widget-as-template form of the old `TuiTextBox`,
	/// now actually editable.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn input_widget_edits_bound_document_field() {
		let mut app = test_ext::form_app();
		// a document with a `name` field, and a TextField bound to it.
		let root = app
			.world_mut()
			.spawn_template(rsx! {
				<div>
					<TextField field={FieldRef::new("name")}/>
				</div>
			})
			.unwrap()
			.id();
		app.world_mut()
			.entity_mut(root)
			.insert(Record::inline(value!({ "name": "" })));
		app.update();

		let (window, _) = test_ext::focus_element(&mut app, "input");
		test_ext::type_text(&mut app, window, "hi");
		// the document's `name` field now holds the typed text.
		app.world()
			.get::<Record>(root)
			.unwrap()
			.read_field::<String>(&[FieldSegment::key("name")])
			.unwrap()
			.xpect_eq("hi".to_string());
	}

	/// Activating a form's submit button fires [`Submit`] on the `<form>`,
	/// carrying its named controls as a [`Value`] map: the typed `name`, and an
	/// untouched `<select>` falling back to its first `<option>`'s value.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn submit_fires_with_field_values() {
		let mut app = test_ext::form_app();
		// capture the carried values when Submit fires.
		let captured = Store::new(None::<Value>);
		app.world_mut().add_observer(move |ev: On<Submit>| {
			captured.set(Some(ev.values.clone()));
		});
		app.world_mut()
			.spawn_template(rsx! {
				<Form name="demo">
					<TextField name="name"/>
					<Select name="role">
						<option value="engineer">"Engineer"</option>
						<option value="designer">"Designer"</option>
					</Select>
					<Button>"Submit"</Button>
				</Form>
			})
			.unwrap();
		app.update();

		// focus the input and type a name.
		let (window, _) = test_ext::focus_element(&mut app, "input");
		test_ext::type_text(&mut app, window, "Ada");

		// click Submit, firing Submit on the form.
		let button = test_ext::element(&mut app, "button");
		test_ext::click(&mut app, button);

		let values = captured.get().unwrap();
		values
			.get("name")
			.unwrap()
			.as_str()
			.unwrap()
			.xpect_eq("Ada");
		// the untouched select defaults to its first option's value.
		values
			.get("role")
			.unwrap()
			.as_str()
			.unwrap()
			.xpect_eq("engineer");
	}

	/// A form whose required field is empty is not submitted, by its button or
	/// by Enter, and the field takes the focus to be filled in.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn a_required_field_is_filled_before_a_submit() {
		let mut app = test_ext::form_app();
		let captured = Store::new(None::<Value>);
		app.world_mut().add_observer(move |ev: On<Submit>| {
			captured.set(Some(ev.values.clone()));
		});
		app.world_mut()
			.spawn_template(rsx! {
				<Form>
					<TextField name="note"/>
					<input type="text" name="title" required/>
					<Button>"Add"</Button>
				</Form>
			})
			.unwrap();
		app.update();
		let button = test_ext::element(&mut app, "button");
		test_ext::click(&mut app, button);
		app.update();
		captured.get().xpect_none();

		let title = test_ext::elements_in(app.world_mut(), "input")[1];
		app.world().entity(title).contains::<Focus>().xpect_true();
		app.world_mut()
			.entity_mut(title)
			.insert(Value::str("leaks"));
		test_ext::click(&mut app, button);
		captured
			.get()
			.unwrap()
			.get("title")
			.cloned()
			.xpect_eq(Some(Value::str("leaks")));
	}

	/// A form submitted in the frame that drew it carries what it was authored
	/// with, its controls holding no value of their own yet.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn submits_as_soon_as_it_is_drawn() {
		let mut app = test_ext::form_app();
		let captured = Store::new(None::<Value>);
		app.world_mut().add_observer(move |ev: On<Submit>| {
			captured.set(Some(ev.values.clone()));
		});
		app.world_mut()
			.spawn_template(rsx! {
				<form>
					<input type="hidden" name="plan" value="chat"/>
					<button type="submit">"send"</button>
				</form>
			})
			.unwrap();
		let button = test_ext::element(&mut app, "button");
		test_ext::click(&mut app, button);
		captured.get().unwrap().xpect_eq(value!({ "plan": "chat" }));
	}

	/// The button pressed is carried by its name, as a browser's form data
	/// carries it, so one form's buttons each answer differently, and a
	/// button of no name adds nothing.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn submit_carries_the_button_pressed() {
		let mut app = test_ext::form_app();
		let captured = Store::new(Vec::<Value>::new());
		app.world_mut().add_observer(move |ev: On<Submit>| {
			captured.push(ev.values.clone());
		});
		app.world_mut()
			.spawn_template(rsx! {
				<form>
					<input type="hidden" name="decision" value="2"/>
					<button type="submit" name="option" value="b">"b)"</button>
					<button type="submit">"none"</button>
				</form>
			})
			.unwrap();
		app.update();
		let buttons = test_ext::elements_in(app.world_mut(), "button");
		test_ext::click(&mut app, buttons[0]);
		test_ext::click(&mut app, buttons[1]);
		captured.get().xpect_eq(vec![
			value!({ "decision": "2", "option": "b" }),
			value!({ "decision": "2" }),
		]);
	}

	/// Pressing Enter while a text field is focused fires [`Submit`] on its form,
	/// like a browser submitting a single-field form on Enter, so a terminal chat
	/// composer needs no submit button.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn submit_fires_on_enter_in_input() {
		let mut app = test_ext::form_app();
		let captured = Store::new(None::<Value>);
		app.world_mut().add_observer(move |ev: On<Submit>| {
			captured.set(Some(ev.values.clone()));
		});
		app.world_mut()
			.spawn_template(rsx! {
				<Form name="demo">
					<TextField name="message"/>
				</Form>
			})
			.unwrap();
		app.update();

		// focus the input on a surface and type a message.
		let (window, _) = test_ext::focus_element(&mut app, "input");
		test_ext::type_text(&mut app, window, "hi");

		// press Enter on the focused field: Submit fires with the typed value.
		test_ext::press_enter(&mut app, window);

		captured
			.get()
			.unwrap()
			.get("message")
			.unwrap()
			.as_str()
			.unwrap()
			.xpect_eq("hi");
	}

	/// Enter on a focused checkbox toggles it rather than submitting: activation
	/// is Enter's job for every non-text control.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn enter_on_a_checkbox_does_not_submit() {
		let mut app = test_ext::form_app();
		let captured = Store::new(None::<Value>);
		app.world_mut().add_observer(move |ev: On<Submit>| {
			captured.set(Some(ev.values.clone()));
		});
		app.world_mut()
			.spawn_template(rsx! {
				<Form><Checkbox name="done"/></Form>
			})
			.unwrap();
		app.update();

		let (window, input) = test_ext::focus_element(&mut app, "input");
		test_ext::press_enter(&mut app, window);
		captured.get().is_none().xpect_true();
		// it toggled instead, and a later submit carries the `Bool`
		app.world()
			.get::<Value>(input)
			.unwrap()
			.xpect_eq(Value::Bool(true));
	}
}

/// Provenance conformance: the properties the schema-driven form and view layers
/// are built on, asserted against the controls they will spawn.
///
/// Provenance here is *structural*, not evented. Every editing widget binds
/// exactly one `(document, field path)` through a [`FieldRef`] and writes only
/// its own local [`Value`]; the bidirectional syncs carry the
/// `(target, field path, new value)` triple, so nothing holds a copy of a
/// document and no edit is ever reconstructed by diffing.
#[cfg(test)]
mod conformance {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Build `template` under a root carrying `document`, settled.
	fn build(
		document: Value,
		template: impl bevy::ecs::template::Template<Output = ()>,
	) -> (World, Entity) {
		let mut world = world_ext::ui_world();
		let root = world.spawn_template(template).unwrap().id();
		world.entity_mut(root).insert(Record::inline(document));
		world.update_local();
		(world, root)
	}

	/// A form with one control per leaf, the shape a schema-driven form emits.
	fn form() -> impl bevy::ecs::template::Template<Output = ()> {
		rsx! {
			<Form>
				<TextField field={FieldRef::new("label")}/>
				<TextArea field={FieldRef::new("notes")}/>
				<Select field={FieldRef::new("role")}>
					<option value="engineer">"Engineer"</option>
				</Select>
			</Form>
		}
	}

	/// The bound path and element tag of every [`FieldRef`] in the world, sorted
	/// by path (a query iterates archetypes, not document order).
	fn bindings(world: &mut World) -> Vec<(FieldPath, String)> {
		world
			.query_once::<(&Element, &FieldRef)>()
			.into_iter()
			.map(|(element, field)| {
				(field.field_path.clone(), element.tag().to_string())
			})
			.collect::<Vec<_>>()
			.xtap(|bindings| bindings.sort())
	}

	/// The entity of the first element with `tag`.
	fn element(world: &mut World, tag: &str) -> Entity {
		world
			.query_once::<(Entity, &Element)>()
			.into_iter()
			.find(|(_, element)| element.tag() == tag)
			.map(|(entity, _)| entity)
			.unwrap()
	}

	/// The local [`Value`] of the first element with `tag`.
	fn value_of(world: &mut World, tag: &str) -> Value {
		let entity = element(world, tag);
		world.entity(entity).get::<Value>().unwrap().clone()
	}

	/// Overwrite a control's local [`Value`], the only thing a widget writes.
	fn edit(world: &mut World, tag: &str, value: Value) {
		let entity = element(world, tag);
		*world.entity_mut(entity).get_mut::<Value>().unwrap() = value;
		world.update_local();
	}

	/// The document on `entity`.
	fn document(world: &mut World, entity: Entity) -> Value {
		world.entity(entity).get::<Record>().unwrap().value.clone()
	}

	/// One field entity per editable leaf, the binding contract a schema-driven
	/// form walks a schema to produce: the ref sits on the control itself, one per
	/// control, and never on a wrapper or an `<option>` child.
	#[beet_core::test]
	fn each_control_binds_exactly_one_leaf() {
		let (mut world, _) = build(
			value!({ "label": "buy milk", "notes": "", "role": "engineer" }),
			form(),
		);
		bindings(&mut world).xpect_eq(vec![
			(FieldPath::new(["label"]), "input".to_string()),
			(FieldPath::new(["notes"]), "textarea".to_string()),
			(FieldPath::new(["role"]), "select".to_string()),
		]);
	}

	/// No widget holds a copy of a document: the authored root is the only entity
	/// carrying one, and each control reads through its own local [`Value`].
	#[beet_core::test]
	fn no_widget_holds_a_document() {
		let (mut world, root) = build(
			value!({ "label": "buy milk", "notes": "", "role": "engineer" }),
			form(),
		);
		world
			.query_once::<(Entity, &Record)>()
			.into_iter()
			.map(|(entity, _)| entity)
			.collect::<Vec<_>>()
			.xpect_eq(vec![root]);
		value_of(&mut world, "input").xpect_eq(Value::Str("buy milk".into()));
	}

	/// A widget's only write is its local [`Value`]; the sync carries it to the
	/// bound field and leaves every sibling leaf alone, which is what lets a
	/// schema-driven form spawn one control per leaf and own no state itself.
	#[beet_core::test]
	fn an_edit_reaches_only_its_own_leaf() {
		let (mut world, root) = build(
			value!({
				"label": "buy milk",
				"notes": "later",
				"role": "engineer"
			}),
			form(),
		);
		edit(&mut world, "input", Value::Str("buy bread".into()));

		document(&mut world, root).xpect_eq(value!({
			"label": "buy bread",
			"notes": "later",
			"role": "engineer"
		}));
	}

	/// Clearing a control reaches the document: an emptied widget writes `null`
	/// rather than silently leaving the old value in place.
	#[beet_core::test]
	fn clearing_a_control_reaches_the_document() {
		let (mut world, root) = build(
			value!({ "label": "buy milk", "notes": "", "role": "engineer" }),
			form(),
		);
		edit(&mut world, "input", Value::Null);

		document(&mut world, root).xpect_eq(value!({
			"label": null,
			"notes": "",
			"role": "engineer"
		}));
	}

	/// A [`RecordRef`] retargets a whole form at a document it is not nested under,
	/// which is how an editor form binds the document it edits from anywhere in
	/// the tree. The host document it sits inside is never touched.
	#[beet_core::test]
	fn a_doc_ref_form_edits_the_targeted_document() {
		let mut world = world_ext::ui_world();
		let foreign = world
			.spawn(Record::inline(value!({ "label": "foreign" })))
			.id();
		let root = world
			.spawn_template(rsx! {
				<Form {RecordRef(foreign)}>
					<TextField field={FieldRef::new("label")}/>
				</Form>
			})
			.unwrap()
			.id();
		world
			.entity_mut(root)
			.insert(Record::inline(value!({ "label": "host" })));
		world.update_local();

		// the control read the targeted document, not the one it is nested under
		value_of(&mut world, "input").xpect_eq(Value::Str("foreign".into()));

		edit(&mut world, "input", Value::Str("edited".into()));
		document(&mut world, foreign).xpect_eq(value!({ "label": "edited" }));
		document(&mut world, root).xpect_eq(value!({ "label": "host" }));
	}
}
