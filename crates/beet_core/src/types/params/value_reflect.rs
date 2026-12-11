//! A resolved params [`Value`] read into the reflected type its contract was
//! declared by, and a reflected value read back as the base a resolution
//! applies over, both by the type's own [`TypeInfo`] with no type registry.

use super::decode::reason;
use crate::prelude::*;
use bevy::reflect::FromReflect;
use bevy::reflect::PartialReflect;
use bevy::reflect::ReflectRef;
use bevy::reflect::TypeInfo;
use bevy::reflect::Typed;
use bevy::reflect::array::DynamicArray;
use bevy::reflect::enums::DynamicEnum;
use bevy::reflect::enums::DynamicVariant;
use bevy::reflect::enums::VariantInfo;
use bevy::reflect::list::DynamicList;
use bevy::reflect::map::DynamicMap;
use bevy::reflect::structs::DynamicStruct;
use bevy::reflect::tuple::DynamicTuple;
use bevy::reflect::tuple_struct::DynamicTupleStruct;
use core::any::TypeId;

impl ParamResolution {
	/// The resolved value read into `T`, the params type the contract was
	/// declared by.
	///
	/// ## Errors
	///
	/// Errors when a value has no reflected form in `T`, the route author's
	/// error since resolution checked every value the caller supplied.
	pub fn into_reflect<T: FromReflect + Typed>(self) -> Result<T> {
		let info = T::type_info();
		let dynamic = ValueReflect::build(&Value::Map(self.value), info)?;
		T::from_reflect(dynamic.as_partial_reflect()).ok_or_else(|| {
			bevyhow!("cannot build `{}` from its params", info.type_path())
		})
	}

	/// `base` with each param the resolution holds written over it, a removed
	/// optional param `None`, and every other field as it was.
	///
	/// ## Errors
	///
	/// Errors as [`into_reflect`](Self::into_reflect) does.
	pub fn apply_to<T: Reflect + FromReflect + Typed>(
		self,
		base: &mut T,
	) -> Result {
		let TypeInfo::Struct(info) = T::type_info() else {
			bevybail!("`{}` is no params type", T::type_info().type_path());
		};
		let ReflectRef::Struct(current) = base.reflect_ref() else {
			bevybail!("`{}` is no params type", info.type_path());
		};
		let mut dynamic = DynamicStruct::default();
		dynamic.set_represented_type(Some(T::type_info()));
		for (index, field) in info.iter().enumerate() {
			let name = field.name().trim_start_matches("r#");
			let value = match self.value.0.get(name) {
				Some(value) => ValueReflect::build(
					value,
					field
						.type_info()
						.ok_or_else(|| bevyhow!("`{name}` has no type info"))?,
				)?,
				None if self.removed.iter().any(|path| path == &[name]) => {
					ValueReflect::build(
						&Value::Null,
						field.type_info().ok_or_else(|| {
							bevyhow!("`{name}` has no type info")
						})?,
					)?
				}
				None => PartialReflect::to_dynamic(
					current
						.field_at(index)
						.ok_or_else(|| bevyhow!("`{name}` is missing"))?,
				)?,
			};
			dynamic.insert_boxed(field.name(), value);
		}
		*base = T::from_reflect(&dynamic).ok_or_else(|| {
			bevyhow!("cannot build `{}` from its params", info.type_path())
		})?;
		Ok(())
	}
}

impl ParamResolver<'_> {
	/// Resolve `params` over `base` and write the result back, the
	/// presence-aware read of a value with its own declared values, ie a
	/// markup-authored component request params override.
	///
	/// No default refills a field `base` already holds, and none is required,
	/// since `base` is complete.
	///
	/// ## Errors
	///
	/// Errors with a [`ParamError`] for what the caller got wrong.
	pub fn apply<T: Reflect + FromReflect + Typed>(
		self,
		params: &RequestParams,
		base: &mut T,
	) -> Result {
		self.with_base(ValueReflect::read_struct(base))
			.with_defaults(false)
			.with_complete(false)
			.resolve(params)?
			.apply_to(base)
	}
}

impl RequestParams {
	/// These params read into `T` through the contract its fields declare
	/// ([`ParamContract::of`]), defaults filled and every required param
	/// present.
	///
	/// ## Errors
	///
	/// Errors with a [`ParamError`] for what the caller got wrong, and with
	/// an internal error for a `T` that declares no contract.
	pub fn parse<T: FromReflect + Typed>(&self) -> Result<T> {
		ParamContract::of::<T>()?
			.resolver()
			.resolve(self)?
			.into_reflect()
	}

	/// These params written over `base`, see [`ParamResolver::apply`].
	///
	/// ## Errors
	///
	/// Errors as [`parse`](Self::parse) does.
	pub fn apply<T: Reflect + FromReflect + Typed>(
		&self,
		base: &mut T,
	) -> Result {
		ParamContract::of::<T>()?.resolver().apply(self, base)
	}
}

/// The reads between a [`Value`] and a reflected type, by its [`TypeInfo`].
struct ValueReflect;

impl ValueReflect {
	/// `value` as the type `info` describes.
	fn build(
		value: &Value,
		info: &'static TypeInfo,
	) -> Result<Box<dyn PartialReflect>> {
		let id = info.type_id();
		if id == TypeId::of::<Value>() {
			return Ok(Box::new(value.clone()));
		}
		if let Value::Bool(bool) = value
			&& id == TypeId::of::<bool>()
		{
			return Ok(Box::new(*bool));
		}
		if let Some(parsed) = LiteralParser::parse_type(id, value)
			.map_err(|err| bevyhow!("{}", reason(err)))?
		{
			return Ok(parsed);
		}
		let mismatch = || {
			bevyhow!(
				"cannot read {} as `{}`",
				value.kind(),
				info.type_path_table().short_path()
			)
		};
		match (info, value) {
			(TypeInfo::Struct(info_struct), Value::Map(map)) => {
				let mut dynamic = DynamicStruct::default();
				dynamic.set_represented_type(Some(info));
				for field in info_struct.iter() {
					let name = field.name().trim_start_matches("r#");
					let Some(field_info) = field.type_info() else {
						continue;
					};
					match map.0.get(name) {
						Some(value) => dynamic.insert_boxed(
							field.name(),
							Self::build(value, field_info)?,
						),
						None if reflect_ext::option_some_inner(field_info)
							.is_some() =>
						{
							dynamic.insert_boxed(
								field.name(),
								Self::build(&Value::Null, field_info)?,
							)
						}
						// a flattened group no param set, ie one of only
						// optional fields, builds from nothing
						None if matches!(field_info, TypeInfo::Struct(_)) => {
							dynamic.insert_boxed(
								field.name(),
								Self::build(
									&Value::Map(default()),
									field_info,
								)?,
							)
						}
						None => {}
					}
				}
				Ok(Box::new(dynamic))
			}
			(TypeInfo::TupleStruct(newtype), value)
				if newtype.field_len() == 1 =>
			{
				let inner = newtype
					.field_at(0)
					.and_then(|field| field.type_info())
					.ok_or_else(mismatch)?;
				let mut dynamic = DynamicTupleStruct::default();
				dynamic.set_represented_type(Some(info));
				dynamic.insert_boxed(Self::build(value, inner)?);
				Ok(Box::new(dynamic))
			}
			(TypeInfo::TupleStruct(tuple), Value::List(items))
				if items.len() == tuple.field_len() =>
			{
				let mut dynamic = DynamicTupleStruct::default();
				dynamic.set_represented_type(Some(info));
				for (field, item) in tuple.iter().zip(items) {
					let field_info = field.type_info().ok_or_else(mismatch)?;
					dynamic.insert_boxed(Self::build(item, field_info)?);
				}
				Ok(Box::new(dynamic))
			}
			(TypeInfo::Tuple(tuple), Value::List(items))
				if items.len() == tuple.field_len() =>
			{
				let mut dynamic = DynamicTuple::default();
				dynamic.set_represented_type(Some(info));
				for (field, item) in tuple.iter().zip(items) {
					let field_info = field.type_info().ok_or_else(mismatch)?;
					dynamic.insert_boxed(Self::build(item, field_info)?);
				}
				Ok(Box::new(dynamic))
			}
			(TypeInfo::List(list), Value::List(items)) => {
				let item_info = list.item_info().ok_or_else(mismatch)?;
				let mut dynamic = DynamicList::default();
				dynamic.set_represented_type(Some(info));
				for item in items {
					dynamic.push_box(Self::build(item, item_info)?);
				}
				Ok(Box::new(dynamic))
			}
			(TypeInfo::Array(array), Value::List(items)) => {
				let item_info = array.item_info().ok_or_else(mismatch)?;
				let items = items
					.iter()
					.map(|item| Self::build(item, item_info))
					.collect::<Result<Vec<_>>>()?;
				let mut dynamic = DynamicArray::new(items.into_boxed_slice());
				dynamic.set_represented_type(Some(info));
				Ok(Box::new(dynamic))
			}
			(TypeInfo::Map(map_info), Value::Map(map)) => {
				let key_info = map_info.key_info().ok_or_else(mismatch)?;
				let value_info = map_info.value_info().ok_or_else(mismatch)?;
				let mut dynamic = DynamicMap::default();
				dynamic.set_represented_type(Some(info));
				for (key, value) in map.0.iter() {
					bevy::reflect::map::Map::insert_boxed(
						&mut dynamic,
						Self::build(&Value::Str(key.clone()), key_info)?,
						Self::build(value, value_info)?,
					);
				}
				Ok(Box::new(dynamic))
			}
			(TypeInfo::Enum(info_enum), value) => {
				if let Some(inner) = reflect_ext::option_some_inner(info) {
					let mut dynamic = match value {
						Value::Null => {
							DynamicEnum::new("None", DynamicVariant::Unit)
						}
						value => {
							let mut tuple = DynamicTuple::default();
							tuple.insert_boxed(Self::build(value, inner)?);
							DynamicEnum::new(
								"Some",
								DynamicVariant::Tuple(tuple),
							)
						}
					};
					dynamic.set_represented_type(Some(info));
					return Ok(Box::new(dynamic));
				}
				let mut dynamic = match value {
					Value::Str(name) => {
						reflect_ext::unit_variant_value(info_enum, name)?
					}
					Value::Map(map) if map.len() == 1 => {
						let (name, payload) = map.0.iter().next().unwrap();
						let variant =
							info_enum.variant(name).ok_or_else(mismatch)?;
						DynamicEnum::new(
							name.as_str(),
							Self::variant(variant, payload)?,
						)
					}
					_ => return Err(mismatch()),
				};
				dynamic.set_represented_type(Some(info));
				Ok(Box::new(dynamic))
			}
			(TypeInfo::Opaque(_), _) => bevybail!(
				"no authored form for `{}`: give the type a `LiteralParser`",
				info.type_path()
			),
			_ => Err(mismatch()),
		}
	}

	/// A payload variant's fields from the `payload` value.
	fn variant(
		variant: &VariantInfo,
		payload: &Value,
	) -> Result<DynamicVariant> {
		match (variant, payload) {
			(VariantInfo::Unit(_), _) => DynamicVariant::Unit.xok(),
			(VariantInfo::Tuple(tuple), value) if tuple.field_len() == 1 => {
				let info = tuple
					.field_at(0)
					.and_then(|field| field.type_info())
					.ok_or_else(|| {
						bevyhow!("variant field has no type info")
					})?;
				let mut fields = DynamicTuple::default();
				fields.insert_boxed(Self::build(value, info)?);
				DynamicVariant::Tuple(fields).xok()
			}
			(VariantInfo::Tuple(tuple), Value::List(items)) => {
				let mut fields = DynamicTuple::default();
				for (field, item) in tuple.iter().zip(items) {
					let info = field.type_info().ok_or_else(|| {
						bevyhow!("variant field has no type info")
					})?;
					fields.insert_boxed(Self::build(item, info)?);
				}
				DynamicVariant::Tuple(fields).xok()
			}
			(VariantInfo::Struct(info), Value::Map(map)) => {
				let mut fields = DynamicStruct::default();
				for field in info.iter() {
					let Some(value) = map.0.get(field.name()) else {
						continue;
					};
					let field_info = field.type_info().ok_or_else(|| {
						bevyhow!("variant field has no type info")
					})?;
					fields.insert_boxed(
						field.name(),
						Self::build(value, field_info)?,
					);
				}
				DynamicVariant::Struct(fields).xok()
			}
			_ => bevybail!(
				"cannot read {} as `{}`",
				payload.kind(),
				variant.name()
			),
		}
	}

	/// Every field of the struct `base` a value can hold, keyed by its name:
	/// the base a resolution applies over. A field of a type with no value
	/// form is left out, and kept from `base` as it was.
	fn read_struct(base: &dyn PartialReflect) -> Map {
		let ReflectRef::Struct(base) = base.reflect_ref() else {
			return Map::default();
		};
		(0..base.field_len())
			.filter_map(|index| {
				let name = base.name_at(index)?.trim_start_matches("r#");
				let value = Self::read(base.field_at(index)?)?;
				Some((SmolStr::from(name), value))
			})
			.collect()
	}

	/// A reflected value as a [`Value`], `None` for one with no value form.
	fn read(reflect: &dyn PartialReflect) -> Option<Value> {
		macro_rules! primitives {
			($($ty:ty),*) => {$(
				if let Some(value) = reflect.try_downcast_ref::<$ty>() {
					return Some(Value::from(value.clone()));
				}
			)*};
		}
		primitives!(
			bool, u8, u16, u32, u64, usize, i8, i16, i32, i64, isize, f32, f64,
			String
		);
		if let Some(value) = reflect.try_downcast_ref::<SmolStr>() {
			return Some(Value::Str(value.clone()));
		}
		if let Some(value) = reflect.try_downcast_ref::<Value>() {
			return Some(value.clone());
		}
		match reflect.reflect_ref() {
			ReflectRef::Struct(_) => {
				Some(Value::Map(Self::read_struct(reflect)))
			}
			ReflectRef::TupleStruct(newtype) if newtype.field_len() == 1 => {
				Self::read(newtype.field(0)?)
			}
			ReflectRef::List(list) => list
				.iter()
				.map(Self::read)
				.collect::<Option<Vec<_>>>()
				.map(Value::List),
			ReflectRef::Enum(value) => {
				let is_option =
					value.get_represented_type_info().is_some_and(|info| {
						reflect_ext::option_some_inner(info).is_some()
					});
				match (is_option, value.variant_name(), value.field_len()) {
					(true, "None", _) => Some(Value::Null),
					(true, _, _) => Self::read(value.field_at(0)?),
					(false, name, 0) => Some(Value::str(name)),
					_ => None,
				}
			}
			_ => None,
		}
	}
}
