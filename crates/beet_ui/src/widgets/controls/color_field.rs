//! `ColorField`: the colour control, a hex string bound to a document field.
//!
//! Two controls over the one field. The browser shows its own
//! `<input type="color">`, the picker; the terminal, which has no picker,
//! paints that input as a swatch cell in the colour it holds (the
//! decorator's marker, see `decorate.rs`) beside a hex text field, the
//! [`TERMINAL_ONLY`](classes::TERMINAL_ONLY) half, typed into as any text
//! field is.
//!
//! The value is a hex string, which is what a
//! [`StringConstraint::HexColor`] field holds and what a bevy `Color`
//! serializes to in a document ([`DocumentSerde`]), so a
//! [`DynamicForm`](crate::prelude::DynamicForm) gives every colour field a
//! `ColorField`. A browser's picker reports `#rrggbb`, so a picked colour
//! drops the alpha a translucent value held.
use crate::prelude::*;
use beet_core::prelude::*;

/// A hex colour control, optionally bound to a document field: the
/// browser's picker, and on the terminal a swatch beside a hex text field.
///
/// `name` names the picker, the control a form submits, and `value` is an
/// unbound field's resting colour, as an input's attribute is. `write` is
/// when an edit lands in the bound field, [`Input`](WritePolicy::Input) when
/// unset, so a picked colour redraws whatever reads the field as the picker
/// moves.
///
/// `<ColorField field={FieldRef::new("primary")}/>`
#[template]
pub fn ColorField(
	name: Option<String>,
	value: Option<String>,
	field: Option<FieldRef>,
	write: Option<WritePolicy>,
) -> impl Bundle {
	rsx! {
		<span {Classes::new([classes::COLOR_FIELD])}>
			<input
				type="color"
				{Classes::new([classes::COLOR_SWATCH])}
				{NoTextEntry}
				{field.clone()}
				{write}
				{Attribute::bundle_option("name", name)}
				{Attribute::bundle_option("value", value.clone())}
			/>
			<input
				type="text"
				aria-label="Hex colour"
				{Classes::new([
					classes::INPUT,
					classes::INPUT_OUTLINED,
					classes::COLOR_HEX,
					classes::TERMINAL_ONLY,
				])}
				{field}
				{write}
				{Attribute::bundle_option("value", value)}
			/>
		</span>
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::widgets::test_ext;
	use beet_core::prelude::*;

	fn document() -> Document {
		Document::new(value!({ "primary": "#006c4f" }))
	}

	/// The browser's picker serves the bound colour.
	#[beet_core::test]
	fn serves_a_picker_holding_the_value() {
		let mut world = test_ext::form_world();
		let root = world
			.spawn_template(rsx! {
				<div><ColorField name="primary" field={FieldRef::new("primary")}/></div>
			})
			.unwrap()
			.id();
		world.entity_mut(root).insert(document());
		world.update_local();
		test_ext::render_world(&mut world, root)
			.xpect_contains("type=\"color\"")
			.xpect_contains("value=\"#006c4f\"")
			.xpect_contains("name=\"primary\"");
	}

	/// The terminal paints a swatch and the hex beside it.
	#[beet_core::test]
	fn paints_a_swatch_and_its_hex() {
		test_ext::render_charcell(
			40,
			document(),
			rsx! { <div><ColorField field={FieldRef::new("primary")}/></div> },
		)
		.xpect_contains("██")
		.xpect_contains("#006c4f");
	}

	/// Typing into the terminal's hex field edits the bound colour, and a
	/// key on the swatch types nothing.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn typing_the_hex_edits_the_colour() {
		let mut app = test_ext::form_app();
		let root = app
			.world_mut()
			.spawn_template(rsx! {
				<div><ColorField field={FieldRef::new("primary")}/></div>
			})
			.unwrap()
			.id();
		app.world_mut().entity_mut(root).insert(document());
		app.update();
		let primary = |app: &App| {
			app.world()
				.get::<Document>(root)
				.unwrap()
				.0
				.get("primary")
				.unwrap()
				.clone()
		};
		let (window, _) = test_ext::focus_element(&mut app, "input");
		test_ext::type_text(&mut app, window, "f");
		primary(&app).xpect_eq(Value::str("#006c4f"));
		let hex = test_ext::elements_in(app.world_mut(), "input")[1];
		app.world_mut()
			.entity_mut(hex)
			.insert((Focus, RenderSurface(window)));
		test_ext::press_key(
			&mut app,
			window,
			bevy::input::keyboard::Key::Backspace,
		);
		test_ext::type_text(&mut app, window, "0");
		primary(&app).xpect_eq(Value::str("#006c40"));
	}
}
