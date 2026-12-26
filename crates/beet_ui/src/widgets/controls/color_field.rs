//! `ColorField`: the color control, bound to a bevy `Color` field.
//!
//! Two controls over the one field. The browser shows its own
//! `<input type="color">`, the picker; a surface beet paints itself, which has
//! no picker, paints that input as a swatch in the color it holds (the
//! decorator's marker, see `decorate.rs`) beside a hex text field, the
//! [`PAINTED_ONLY`](classes::PAINTED_ONLY) half, typed into as any text field
//! is.
//!
//! A field holds a `Color`, the color space enum it is stored as, and a hex
//! is only how the two inputs show it: each input's own [`Value`] is that hex
//! ([`ColorInput`]), and a picked or typed one lands in the field converted
//! into the color space the field already holds, so an `Hsla` field stays
//! `Hsla`. A pick lands only when it names another color than the field's at
//! the input's own precision, so a control showing a color never rounds it.
//! A [`DynamicForm`](crate::prelude::DynamicForm) gives every field described
//! by [`ValueSchema::COLOR`] a `ColorField`.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::color::Alpha;

/// A color control, optionally bound to a `Color` field: the browser's
/// picker, and on a surface beet paints a swatch beside a hex text field.
///
/// `name` names the picker, the control a form submits, and `value` is an
/// unbound control's resting color, which markup spells as a hex
/// (`value="#006c4f"`). `write` is when an edit lands in the bound field,
/// [`Input`](WritePolicy::Input) when unset, so a picked color redraws
/// whatever reads the field as the picker moves.
///
/// `<ColorField field={FieldRef::new("primary")}/>`
#[template]
pub fn ColorField(
	name: Option<String>,
	value: Option<Color>,
	field: Option<FieldRef>,
	write: Option<WritePolicy>,
) -> impl Bundle {
	// a bound input shows its field through its own value, an unbound one
	// rests on the attribute
	let bound = |kind: ColorInputKind| {
		field
			.clone()
			.map(|field| (ColorInput::new(field, kind), Value::Str("".into())))
	};
	let resting = |kind: ColorInputKind| {
		Attribute::bundle_option(
			"value",
			value
				.filter(|_| field.is_none())
				.map(|color| kind.spell(color)),
		)
	};
	rsx! {
		<span {Classes::new([classes::COLOR_FIELD])}>
			<input
				type="color"
				{Classes::new([classes::COLOR_SWATCH])}
				{NoTextEntry}
				{bound(ColorInputKind::Picker)}
				{resting(ColorInputKind::Picker)}
				{write}
				{Attribute::bundle_option("name", name)}
			/>
			<input
				type="text"
				aria-label="Hex color"
				{Classes::new([
					classes::INPUT,
					classes::INPUT_OUTLINED,
					classes::COLOR_HEX,
					classes::PAINTED_ONLY,
				])}
				{bound(ColorInputKind::Hex)}
				{resting(ColorInputKind::Hex)}
				{write}
			/>
		</span>
	}
}

/// Marks an input of a bound [`ColorField`], whose own [`Value`] is the hex
/// its field's color shows as rather than the field's value.
///
/// Scoped to the widget set because [`write_color_input`] is registered by
/// [`FormPlugin`](crate::prelude::FormPlugin), as the variant select's is.
#[derive(Component)]
pub(in crate::widgets) struct ColorInput {
	/// The `Color` field this input shows and edits.
	field: FieldRef,
	/// How this input spells a color.
	kind: ColorInputKind,
	/// The field value last shown, so a half typed hex is left be until the
	/// field itself changes.
	shown: Option<Value>,
}

/// How a [`ColorInput`] spells a color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColorInputKind {
	/// The browser's picker, which holds `#rrggbb` and no alpha: a pick keeps
	/// the alpha the field held.
	Picker,
	/// The hex text field, `#rrggbb` or `#rrggbbaa` when translucent.
	Hex,
}

impl ColorInputKind {
	/// `color` as this input spells it, lowercase as the browser's picker
	/// reports one.
	fn spell(self, color: Color) -> String {
		let srgba = color.to_srgba();
		match self {
			Self::Picker => srgba.with_alpha(1.),
			Self::Hex => srgba,
		}
		.to_hex()
		.to_lowercase()
	}
}

impl ColorInput {
	fn new(field: FieldRef, kind: ColorInputKind) -> Self {
		Self {
			field,
			kind,
			shown: None,
		}
	}

	/// The color a field value holds, `None` for a value that is no `Color`.
	fn color_of(value: &Value) -> Option<Color> {
		value.clone().into_registered::<Color>().ok()
	}

	/// The color an input's hex names, `None` mid edit.
	fn parse(value: &Value) -> Option<Srgba> {
		value.as_str().ok().and_then(|hex| Srgba::hex(hex).ok())
	}

	/// `srgba` in the color space `current` holds, sRGB for a field holding
	/// no color yet.
	fn in_space_of(srgba: Srgba, current: Option<Color>) -> Color {
		match current {
			None | Some(Color::Srgba(_)) => Color::Srgba(srgba),
			Some(Color::LinearRgba(_)) => Color::LinearRgba(srgba.into()),
			Some(Color::Hsla(_)) => Color::Hsla(srgba.into()),
			Some(Color::Hsva(_)) => Color::Hsva(srgba.into()),
			Some(Color::Hwba(_)) => Color::Hwba(srgba.into()),
			Some(Color::Laba(_)) => Color::Laba(srgba.into()),
			Some(Color::Lcha(_)) => Color::Lcha(srgba.into()),
			Some(Color::Oklaba(_)) => Color::Oklaba(srgba.into()),
			Some(Color::Oklcha(_)) => Color::Oklcha(srgba.into()),
			Some(Color::Okhsla(_)) => Color::Okhsla(srgba.into()),
			Some(Color::Okhsva(_)) => Color::Okhsva(srgba.into()),
			Some(Color::Okhwba(_)) => Color::Okhwba(srgba.into()),
			Some(Color::Xyza(_)) => Color::Xyza(srgba.into()),
		}
	}

	/// Land the color `value` spells in the field, in the field's own color
	/// space, unless the field already holds that color at this input's
	/// precision: an input showing what the field holds is reporting, not
	/// asking.
	pub(in crate::widgets) fn write(
		&self,
		entity: Entity,
		value: &Value,
		docs: &mut RecordQuery,
	) -> Result {
		let Some(mut picked) = Self::parse(value) else {
			return OK;
		};
		let current = docs
			.field_value(entity, &self.field)
			.ok()
			.and_then(|value| Self::color_of(&value));
		if let Some(current) = current {
			if self.kind == ColorInputKind::Picker {
				picked.set_alpha(current.alpha());
			}
			if self.kind.spell(current) == self.kind.spell(picked.into()) {
				return OK;
			}
		}
		let next =
			Self::in_space_of(picked, current).xmap(Value::from_serde)?;
		docs.with_field(entity, &self.field, move |slot| *slot = next)?;
		OK
	}
}

/// System: a picked or typed color lands in the bound field, under the
/// input's [`WritePolicy`] exactly as the field write-back: a held edit waits
/// for its blur, an `Action` input is read by its action. Registered by
/// [`FormPlugin`](crate::prelude::FormPlugin).
pub(in crate::widgets) fn write_color_input(
	inputs: Populated<
		(Entity, &ColorInput, &Value, Option<&WritePolicy>),
		(Changed<Value>, Without<WriteHeld>),
	>,
	mut docs: RecordQuery,
) -> Result {
	for (entity, input, value, policy) in inputs.iter() {
		if policy == Some(&WritePolicy::Action) {
			continue;
		}
		input.write(entity, value, &mut docs)?;
	}
	OK
}

/// System: an input shows the color its field holds whenever the field
/// changes, however it came to: the read direction of the pair, run after
/// [`write_color_input`] so a pick just written reads back as itself. A hex
/// already naming the field's color stays as typed, and an input holding an
/// edit for its blur is left showing the edit.
pub(in crate::widgets) fn follow_color_input(
	mut inputs: Query<
		(Entity, &mut ColorInput, &mut Value),
		Without<WriteHeld>,
	>,
	mut docs: RecordQuery,
) {
	for (entity, mut input, mut value) in inputs.iter_mut() {
		let Ok(field) = docs.field_value(entity, &input.field) else {
			continue;
		};
		if input.shown.as_ref() == Some(&field) {
			continue;
		}
		let color = ColorInput::color_of(&field);
		input.shown = Some(field);
		let Some(color) = color else {
			continue;
		};
		let spelled = input.kind.spell(color);
		let typed = ColorInput::parse(&value)
			.map(|srgba| input.kind.spell(srgba.into()));
		if typed.as_ref() != Some(&spelled) {
			*value = Value::Str(spelled.into());
		}
	}
}

#[cfg(test)]
mod test {
	use super::ColorInput;
	use crate::prelude::*;
	use crate::widgets::test_ext;
	use beet_core::prelude::*;

	/// The field's value as stored, a `Color`.
	fn stored(color: Color) -> Value { Value::from_serde(color).unwrap() }

	fn record(color: Color) -> Record {
		Record::inline(value!({ "primary": stored(color) }))
	}

	fn primary(world: &World, root: Entity) -> Value {
		world
			.get::<Record>(root)
			.unwrap()
			.value
			.get("primary")
			.unwrap()
			.clone()
	}

	/// The browser's picker serves the bound color as its hex.
	#[beet_core::test]
	fn serves_a_picker_holding_the_color() {
		let mut world = test_ext::form_world();
		let root = world
			.spawn_template(rsx! {
				<div><ColorField name="primary" field={FieldRef::new("primary")}/></div>
			})
			.unwrap()
			.id();
		world
			.entity_mut(root)
			.insert(record(Color::srgb_u8(0, 108, 79)));
		test_ext::settle_world(&mut world);
		test_ext::render_world(&mut world, root)
			.xpect_contains("type=\"color\"")
			.xpect_contains("value=\"#006c4f\"")
			.xpect_contains("name=\"primary\"");
		// showing it rounded nothing
		primary(&world, root).xpect_eq(stored(Color::srgb_u8(0, 108, 79)));
	}

	/// A pick lands in the field's own color space, and one naming the color
	/// the field already holds leaves it unrounded.
	#[beet_core::test]
	fn a_pick_keeps_the_fields_color_space() {
		let hsla = Color::hsla(160., 1., 0.21, 1.);
		let mut world = test_ext::form_world();
		let root = world
			.spawn_template(rsx! {
				<div><ColorField field={FieldRef::new("primary")}/></div>
			})
			.unwrap()
			.id();
		world.entity_mut(root).insert(record(hsla));
		test_ext::settle_world(&mut world);
		let picker = test_ext::elements_in(&mut world, "input")[0];
		let shown = world.get::<Value>(picker).unwrap().clone();
		// the picker reporting the color it shows
		*world.entity_mut(picker).get_mut::<Value>().unwrap() = shown;
		test_ext::settle_world(&mut world);
		primary(&world, root).xpect_eq(stored(hsla));
		*world.entity_mut(picker).get_mut::<Value>().unwrap() =
			Value::str("#ff0000");
		test_ext::settle_world(&mut world);
		let picked = ColorInput::color_of(&primary(&world, root)).unwrap();
		matches!(picked, Color::Hsla(_)).xpect_true();
		picked.to_srgba().to_hex().xpect_eq("#FF0000");
	}

	/// An unbound control rests on the hex its color spells.
	#[beet_core::test]
	fn an_unbound_field_rests_on_its_color() {
		test_ext::render_html(rsx! {
			<ColorField value={Color::srgb_u8(240, 40, 168)}/>
		})
		.xpect_contains("value=\"#f028a8\"");
	}

	/// A painted surface shows a swatch and the hex beside it.
	#[beet_core::test]
	fn paints_a_swatch_and_its_hex() {
		test_ext::render_charcell(
			40,
			record(Color::srgb_u8(0, 108, 79)),
			rsx! { <div><ColorField field={FieldRef::new("primary")}/></div> },
		)
		.xpect_contains("██")
		.xpect_contains("#006c4f");
	}

	/// Typing into the terminal's hex field edits the bound color once the
	/// hex is whole, a half typed one left be, and a key on the swatch types
	/// nothing.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn typing_the_hex_edits_the_color() {
		let mut app = test_ext::form_app();
		let root = app
			.world_mut()
			.spawn_template(rsx! {
				<div><ColorField field={FieldRef::new("primary")}/></div>
			})
			.unwrap()
			.id();
		app.world_mut()
			.entity_mut(root)
			.insert(record(Color::srgb_u8(0, 108, 79)));
		test_ext::settle(&mut app);
		let (window, _) = test_ext::focus_element(&mut app, "input");
		test_ext::type_text(&mut app, window, "f");
		primary(app.world(), root).xpect_eq(stored(Color::srgb_u8(0, 108, 79)));
		let hex = test_ext::elements_in(app.world_mut(), "input")[1];
		app.world_mut()
			.entity_mut(hex)
			.insert((Focus, SurfaceRef(window)));
		test_ext::press_key(
			&mut app,
			window,
			bevy::input::keyboard::Key::Backspace,
		);
		test_ext::settle(&mut app);
		app.world()
			.get::<Value>(hex)
			.unwrap()
			.clone()
			.xpect_eq(Value::str("#006c4"));
		test_ext::type_text(&mut app, window, "0");
		test_ext::settle(&mut app);
		primary(app.world(), root).xpect_eq(stored(Color::srgb_u8(0, 108, 64)));
	}
}
