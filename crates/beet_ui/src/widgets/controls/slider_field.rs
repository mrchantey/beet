//! `SliderField`: a ranged number, dragged on a [`Slider`] or typed into the
//! [`NumberField`] beside it.
use crate::prelude::*;
use beet_core::prelude::*;

/// A [`Slider`] beside a typed [`NumberField`], both bound to the one field
/// and carrying the same bounds, so a drag and a typed number edit the same
/// value. The slider grows to the room the row gives it, the number sized to
/// a number.
///
/// `name` names the typed field, the control a form submits, and `value` is
/// an unbound field's resting number, as an input's attribute is. `write` is when
/// an edit lands in the bound field; when unset the slider writes on
/// [`Input`](WritePolicy::Input), so a drag redraws whatever reads the field,
/// and the number on [`Blur`](WritePolicy::Blur), a number mid edit not yet
/// being the number.
///
/// `<SliderField field={FieldRef::new("gap")} min=0.0 max=0.5 step=0.005/>`
#[template]
pub fn SliderField(
	name: Option<String>,
	field: Option<FieldRef>,
	value: Option<f64>,
	write: Option<WritePolicy>,
	min: Option<f64>,
	max: Option<f64>,
	step: Option<f64>,
) -> impl Bundle {
	let slider = Slider {
		name: None,
		field: field.clone(),
		write: Some(write.unwrap_or(WritePolicy::Input)),
		min,
		max,
		step,
	};
	let number = NumberField {
		name,
		field,
		write: Some(write.unwrap_or(WritePolicy::Blur)),
		min,
		max,
		step,
		..default()
	};
	let value = || {
		Attribute::bundle_option("value", value.map(|value| value.to_string()))
	};
	rsx! {
		<div {Classes::new([classes::SLIDER_FIELD])}>
			{(slider.into_snippet_bundle(), value())}
			{(number.into_snippet_bundle(), value())}
		</div>
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::widgets::test_ext;
	use beet_core::prelude::*;

	/// Both controls carry the bounds and bind the one field: a drag lands
	/// at once and the typed field reads it back.
	#[beet_core::test]
	fn the_slider_and_its_number_share_the_field() {
		let mut world = test_ext::form_world();
		let root = world
			.spawn_template(rsx! {
				<div><SliderField field={FieldRef::new("count")} min=0.0 max=10.0/></div>
			})
			.unwrap()
			.id();
		world
			.entity_mut(root)
			.insert(Record::inline(value!({ "count": 3 })));
		world.update_local();
		test_ext::render_world(&mut world, root)
			.xpect_contains("type=\"range\"")
			.xpect_contains("type=\"number\"")
			.xpect_contains("max=\"10\"");
		let inputs = test_ext::elements_in(&mut world, "input");
		*world.entity_mut(inputs[0]).get_mut::<Value>().unwrap() =
			Value::Int(7);
		test_ext::settle_world(&mut world);
		world
			.get::<Record>(root)
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "count": 7 }));
		world
			.get::<Value>(inputs[1])
			.unwrap()
			.clone()
			.xpect_eq(Value::Int(7));
	}
}
