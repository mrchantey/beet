//! Reflection helpers built on `bevy_reflect`.
use crate::prelude::*;
use alloc::boxed::Box;
use bevy_reflect::PartialReflect;
use bevy_reflect::ReflectFromReflect;
use bevy_reflect::TypeInfo;
use bevy_reflect::TypeRegistration;
use bevy_reflect::TypeRegistry;
use bevy_reflect::enums::DynamicEnum;
use bevy_reflect::enums::DynamicVariant;
use bevy_reflect::enums::EnumInfo;
use bevy_reflect::enums::VariantInfo;
use bevy_reflect::tuple::DynamicTuple;

/// Clones a [`PartialReflect`] value, trying [`PartialReflect::reflect_clone`],
/// then [`ReflectFromReflect::from_reflect`], then [`PartialReflect::to_dynamic`].
///
/// This retains the original type and type data where possible, only returning
/// a dynamic type if the first two fail.
///
/// # Errors
///
/// Errors if all three fail, ie the value holds a field that cannot be cloned.
pub fn clone_reflect_value(
	value: &dyn PartialReflect,
	type_registration: &TypeRegistration,
) -> Result<Box<dyn PartialReflect>> {
	value
		.reflect_clone()
		.map(PartialReflect::into_partial_reflect)
		.or_else(|_| {
			type_registration
				.data::<ReflectFromReflect>()
				.and_then(|from_reflect| {
					from_reflect.from_reflect(value.as_partial_reflect())
				})
				.map(PartialReflect::into_partial_reflect)
				.map_or_else(|| value.to_dynamic(), Ok)
		})?
		.xok()
}

/// A whole value of `registration`'s type built from `patch`, which may name
/// only some of its fields: applied over the type's reflected default where it
/// has one, else built by [`ReflectFromReflect`], so a document declaring a
/// component's authored fields alone reads as that component.
///
/// # Errors
///
/// Errors where the patch does not apply, or, for a type with no default,
/// where [`assert_constructible`] refuses it.
pub fn construct_reflect_value(
	patch: &dyn PartialReflect,
	registration: &TypeRegistration,
) -> Result<Box<dyn bevy_reflect::Reflect>> {
	use bevy_reflect::std_traits::ReflectDefault;
	if let Some(default) = registration.data::<ReflectDefault>() {
		let mut value = default.default();
		value.try_apply(patch)?;
		return value.xok();
	}
	assert_constructible(patch, registration)?;
	registration
		.data::<ReflectFromReflect>()
		.and_then(|from_reflect| from_reflect.from_reflect(patch))
		.ok_or_else(|| {
			bevyhow!(
				"`{}` does not build from what the document declares",
				registration.type_info().type_path_table().short_path()
			)
		})
}

/// Refuse `value` where bevy's reflected insert would panic: a partial value
/// of a type with no `#[reflect(Default)]` or `#[reflect(FromWorld)]` to fill
/// the fields it lacks, which [`ReflectFromReflect`] cannot build whole. A
/// type whose fields have no meaningful default, ie a `Did`, has none either,
/// so every field without `#[reflect(default)]` must be present.
///
/// # Errors
///
/// Errors naming the type and the fields `value` lacks.
pub fn assert_constructible(
	value: &dyn PartialReflect,
	registration: &TypeRegistration,
) -> Result {
	use bevy_ecs::reflect::ReflectFromWorld;
	use bevy_reflect::ReflectRef;
	use bevy_reflect::std_traits::ReflectDefault;
	if registration.data::<ReflectDefault>().is_some()
		|| registration.data::<ReflectFromWorld>().is_some()
		|| registration.data::<ReflectFromReflect>().is_some_and(
			|from_reflect| from_reflect.from_reflect(value).is_some(),
		) {
		return OK;
	}
	let absent = match (registration.type_info(), value.reflect_ref()) {
		(TypeInfo::Struct(info), ReflectRef::Struct(value)) => info
			.iter()
			.filter(|field| value.field(field.name()).is_none())
			.map(|field| format!("`{}`", field.name()))
			.collect::<Vec<_>>(),
		_ => Vec::new(),
	};
	bevybail!(
		"`{}` has no default to complete it from, so it names every field \
		 without `#[reflect(default)]`, absent: {}",
		registration.type_info().type_path_table().short_path(),
		match absent.is_empty() {
			true => "none, but a field could not be built".to_string(),
			false => absent.join(", "),
		}
	)
}

/// The `Some` variant's inner [`TypeInfo`] when `info` is an `Option<T>`, else
/// `None`.
///
/// Every seam that reads a *declared* type has to see through the wrapper: an
/// `Option<u16>` port is authored, validated and documented as a `u16`, its
/// optionality carried by whether the value is present at all.
pub fn option_some_inner(info: &TypeInfo) -> Option<&'static TypeInfo> {
	let TypeInfo::Enum(info) = info else {
		return None;
	};
	if !info.type_path().starts_with("core::option::Option<") {
		return None;
	}
	match info.variant("Some")? {
		VariantInfo::Tuple(tuple) => tuple.field_at(0)?.type_info(),
		_ => None,
	}
}

/// The variant of `enum_info` that `name` spells, as
/// [`unit_variant_value`] reads a unit one: exactly, else the only one it
/// matches case-insensitively.
pub fn variant_by_name<'a>(
	enum_info: &'a EnumInfo,
	name: &str,
) -> Option<&'a VariantInfo> {
	enum_info.variant(name).or_else(|| {
		let mut matches = enum_info
			.iter()
			.filter(|variant| variant.name().eq_ignore_ascii_case(name));
		matches.next().filter(|_| matches.next().is_none())
	})
}

/// The unit variant of `enum_info` that `name` spells, as the value to write
/// into the field. A tuple variant whose every field is `()` reads as unit
/// too, so `Fail` spells beet_action's `Outcome::Fail(())`, which carries
/// nothing to write.
///
/// The one place a human's word becomes a variant, shared by markup (a
/// `kind="user"` attribute) and the cli (a `--format=jsonl` flag), so the two
/// never drift.
///
/// An exact match wins outright, so a lookup costs one probe and an enum whose
/// variants differ only by case still resolves each one exactly. Failing that,
/// the match is case-insensitive: authored input is prose, where
/// `visibility="draft"` is what a human writes, while the Rust variant is
/// `Draft`.
///
/// # Errors
/// A name that spells no unit variant, listing the ones it could have spelt:
/// falling through to a `String` would miss in `from_reflect` and leave the
/// field's DEFAULT in place, so a mistyped variant would read as a working
/// declaration. Also errors when a case-insensitive spelling matches more than
/// one variant, since quietly picking one would make the declaration mean
/// whichever variant happened to be declared first.
pub fn unit_variant_value(
	enum_info: &EnumInfo,
	name: &str,
) -> Result<DynamicEnum> {
	let is_unit = |variant: &&VariantInfo| match variant {
		VariantInfo::Unit(_) => true,
		VariantInfo::Tuple(tuple) => tuple
			.iter()
			.all(|field| field.type_id() == core::any::TypeId::of::<()>()),
		VariantInfo::Struct(_) => false,
	};
	let unit_variants =
		|| enum_info.iter().filter(is_unit).map(VariantInfo::name);
	let unit = |name: &str| -> DynamicEnum {
		let variant = match enum_info.variant(name) {
			Some(VariantInfo::Tuple(tuple)) => {
				let mut fields = DynamicTuple::default();
				for _ in 0..tuple.field_len() {
					fields.insert(());
				}
				DynamicVariant::Tuple(fields)
			}
			_ => DynamicVariant::Unit,
		};
		DynamicEnum::new(name, variant)
	};
	if let Some(variant) = enum_info.variant(name)
		&& is_unit(&variant)
	{
		return unit(variant.name()).xok();
	}
	if let Some(variant) = enum_info
		.iter()
		.find(|variant| variant.name().eq_ignore_ascii_case(name))
		&& !is_unit(&variant)
	{
		bevybail!(
			"`{name}` of `{}` holds a value, so it is written with one, ie `{{ {name} = .. }}` in frontmatter",
			enum_info.type_path_table().short_path()
		);
	}
	let matches = unit_variants()
		.filter(|variant| variant.eq_ignore_ascii_case(name))
		.collect::<Vec<_>>();
	match matches.as_slice() {
		[variant] => unit(variant).xok(),
		[] => bevybail!(
			"`{name}` names no unit variant of `{}`; expected one of: {}",
			enum_info.type_path_table().short_path(),
			unit_variants().collect::<Vec<_>>().join(", ")
		),
		ambiguous => bevybail!(
			"`{name}` matches {} variants of `{}` case-insensitively: {}; spell one exactly",
			ambiguous.len(),
			enum_info.type_path(),
			ambiguous.join(", ")
		),
	}
}

/// Look up a registered type by the name a human wrote, whether in markup or in
/// a script.
///
/// A generic type's short path keeps its arguments (eg `Repeat<(), ()>`), so a bare
/// `{Repeat}` spread, `<Repeat>` tag or `"Repeat"` script identifier misses the
/// exact lookup; it then falls back to the unique generic instantiation whose
/// base name matches (the `<` boundary guards against prefix collisions like
/// `Repeat` vs `RepeatTimes`).
pub fn registration_by_name<'a>(
	registry: &'a TypeRegistry,
	name: &str,
) -> Option<&'a TypeRegistration> {
	if let Some(registration) = registry.get_with_short_type_path(name) {
		return Some(registration);
	}
	// a `::`-qualified name may be a fully-qualified type path: the way to name a
	// type whose short path is ambiguous (eg the two registered `Transform`s,
	// `bevy::transform::components::Transform` vs the CSS one). A bare ambiguous
	// short path resolves to nothing above rather than guessing.
	if name.contains("::")
		&& let Some(registration) = registry.get_with_type_path(name)
	{
		return Some(registration);
	}
	// an ambiguous short path resolves in favour of a sole template candidate,
	// whose short path is the only name it has.
	if let Some(registration) =
		ReflectTemplate::registration_named(registry, name)
	{
		return Some(registration);
	}
	let mut matches = registry.iter().filter(|registration| {
		let short = registration.type_info().type_path_table().short_path();
		short.len() > name.len()
			&& short.starts_with(name)
			&& short.as_bytes()[name.len()] == b'<'
	});
	let first = matches.next()?;
	matches.next().is_none().then_some(first)
}

/// [`registration_by_name`] for a name an entity carries, a tag or a scene
/// body's key: only a component, a resource or a template, so an ambiguous
/// short path resolves to its sole carried type, and a name only a plain
/// value type answers resolves to none. A plain value sharing the name
/// (registered by `bevy/reflect_auto_register`, ie the data `Rule` beside
/// the `<Rule>` component, or the css `Transform` beside bevy's) is no
/// candidate for a slot only a component fills, so a binary lacking the
/// component holds the name unregistered rather than misreading it.
pub fn carried_registration_by_name<'a>(
	registry: &'a TypeRegistry,
	name: &str,
) -> Option<&'a TypeRegistration> {
	if let Some(registration) = registration_by_name(registry, name) {
		return is_carried(registration).then_some(registration);
	}
	if !registry.is_ambiguous(name) {
		return None;
	}
	let mut carried = registry.iter().filter(|registration| {
		registration.type_info().type_path_table().short_path() == name
			&& is_carried(registration)
	});
	let first = carried.next()?;
	carried.next().is_none().then_some(first)
}

/// Whether an entity carries `registration`'s type: a component, a resource
/// or a template.
fn is_carried(registration: &TypeRegistration) -> bool {
	registration.data::<ReflectComponent>().is_some()
		|| registration.data::<ReflectResource>().is_some()
		|| registration
			.data::<crate::template::ReflectTemplate>()
			.is_some()
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use bevy_reflect::TypeRegistry;

	/// A component and a plain value sharing one short path, as bevy's
	/// `Transform` and the css one do.
	mod component {
		use crate::prelude::*;
		/// The component.
		#[derive(Default, Component, Reflect)]
		#[reflect(Component, Default)]
		pub struct Turn;
	}
	mod plain {
		use crate::prelude::*;
		/// The plain value.
		#[derive(Default, Reflect)]
		#[allow(dead_code)]
		pub enum Turn {
			#[default]
			None,
		}
	}

	/// The type path a name carried on an entity resolves to.
	fn carried(registry: &TypeRegistry) -> Option<&'static str> {
		reflect_ext::carried_registration_by_name(registry, "Turn")
			.map(|registration| registration.type_info().type_path())
	}

	/// An ambiguous name resolves to its component, and a name only a plain
	/// value answers to none, so a binary lacking the component holds it.
	#[beet_core::test]
	fn a_carried_name_is_never_a_plain_value() {
		let mut registry = TypeRegistry::default();
		registry.register::<plain::Turn>();
		carried(&registry).xpect_none();
		registry.register::<component::Turn>();
		carried(&registry)
			.unwrap()
			.xpect_contains("component::Turn");
	}
}
