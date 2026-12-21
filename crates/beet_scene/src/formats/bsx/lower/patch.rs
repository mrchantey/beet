//! Attributes and literals to the value of the type they name.
use super::lowering::*;
use crate::body::KeySentinels;
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::reflect::TypeInfo;
use bevy::reflect::TypeRegistration;
use bevy::reflect::structs::DynamicStruct;

impl Lowering<'_> {
	/// The value of `el`'s attributes as the registered type: its fields
	/// among them, a binding being no field's value but its `=init`.
	pub fn attributes_value(
		&self,
		el: &BsxElement,
		registration: &TypeRegistration,
	) -> Result<Value> {
		let info = match registration.type_info() {
			TypeInfo::Struct(info) => Some(info),
			_ => None,
		};
		let values = self.values();
		let mut keys = KeySentinels::default();
		let mut patch = DynamicStruct::default();
		let fields = info
			.map(|info| {
				el.plain_attributes()
					.filter(|attr| info.field(&attr.key).is_some())
					// a binding's field holds its `=init` until its source lands
					.filter(|attr| {
						!attr.is_binding() || Self::bound_init(attr).is_some()
					})
					.collect::<Vec<_>>()
			})
			.unwrap_or_default();
		for attr in &fields {
			let reflected = Self::bound_init(attr)
				.cloned()
				.map_or_else(|| attr.value.literal(), Ok)
				.and_then(|literal| {
					LiteralReflect::resolve(
						&literal,
						info.and_then(|info| info.field(&attr.key))
							.and_then(|field| field.type_info()),
						self.types,
						&mut values.resolver(&mut keys),
					)
				})
				.map_err(|error| {
					attr.span.locate(bevyhow!("`{}`: {error}", attr.key))
				})?;
			patch.insert_boxed(&attr.key, reflected);
		}
		// only a struct target is represented by this patch: a bare tag of any
		// other type is its default, an empty value
		if info.is_none() {
			return match registration.type_info() {
				TypeInfo::Enum(_) | TypeInfo::Opaque(_) => {
					values.default_value(registration)
				}
				_ => Value::List(default()).xok(),
			};
		}
		patch.set_represented_type(Some(registration.type_info()));
		LiteralValues::assert_required(&patch, registration.type_info())?;
		values.patch_value(&patch, keys, || {
			fields
				.iter()
				.filter_map(|attr| {
					Self::bound_init(attr)
						.cloned()
						.map_or_else(|| attr.value.literal(), Ok)
						.ok()
						.map(|literal| {
							(
								SmolStr::from(attr.key.as_str()),
								values.literal_to_held(&literal),
							)
						})
				})
				.collect::<Map>()
				.xmap(Value::Map)
		})
	}

	/// The `=init` of `attr`'s binding, which its field holds until the
	/// source lands.
	pub(super) fn bound_init(attr: &BsxAttribute) -> Option<&DataLiteral> {
		match &attr.value {
			AttrValue::Expr(ValueExpr::Binding(binding)) => {
				binding.init.as_ref()
			}
			_ => None,
		}
	}

	/// Refuse an attribute naming no field of a struct component or resource,
	/// beyond the `allowed` keys the caller lowers elsewhere.
	///
	/// A template forwards the attributes beyond its props, but a component
	/// or a resource has nowhere to forward one.
	pub fn assert_attributes_are_fields(
		el: &BsxElement,
		info: &TypeInfo,
		allowed: &[&str],
	) -> Result {
		let TypeInfo::Struct(info) = info else {
			return Ok(());
		};
		let unknown = el
			.plain_attributes()
			.filter(|attr| !attr.is_binding())
			.filter(|attr| !allowed.contains(&attr.key.as_str()))
			.filter(|attr| info.field(&attr.key).is_none())
			.map(|attr| format!("`{}`", attr.key))
			.collect::<Vec<_>>();
		match (unknown.is_empty(), info.field_names()) {
			(true, _) => Ok(()),
			(false, []) => bevybail!(
				"`<{}>` has no field {}: it has none",
				el.tag,
				unknown.join(", ")
			),
			(false, names) => bevybail!(
				"`<{}>` has no field {}: its fields are {}",
				el.tag,
				unknown.join(", "),
				names.join(", ")
			),
		}
	}
}
