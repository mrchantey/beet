//! [`RemovedFields`]: what is written in place of a field a type no longer has.
use crate::prelude::*;
use bevy::reflect::structs::StructInfo;

/// Reflect attribute naming a field a struct had once and what is written in
/// its place, so markup still writing it is told that rather than only which
/// fields there are.
///
/// ```
/// # use beet_core::prelude::*;
/// # use bevy::reflect::Typed;
/// #[derive(Reflect)]
/// #[reflect(@RemovedFields::new("height", "write `size` in its place"))]
/// struct Plot {
/// 	size: f32,
/// }
/// let plot = Plot::type_info().as_struct().unwrap();
/// RemovedFields::explain(plot, ["height"]).xpect_eq("write `size` in its place");
/// RemovedFields::explain(plot, ["depth"]).xpect_eq("its fields are size");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Reflect)]
pub struct RemovedFields(Vec<(SmolStr, SmolStr)>);

impl RemovedFields {
	/// `field`, and what is written `instead` of it.
	pub fn new(field: impl Into<SmolStr>, instead: impl Into<SmolStr>) -> Self {
		Self(vec![(field.into(), instead.into())])
	}

	/// What to tell whoever wrote `fields`, which the struct `info` does not
	/// have: what is written in place of each it had once, else the fields it
	/// has.
	pub fn explain<'a>(
		info: &StructInfo,
		fields: impl IntoIterator<Item = &'a str>,
	) -> String {
		let removed = info
			.get_attribute::<Self>()
			.map(|removed| removed.0.as_slice())
			.unwrap_or_default();
		let instead = fields
			.into_iter()
			.filter_map(|field| {
				removed.iter().find(|(removed, _)| removed == field)
			})
			.map(|(_, instead)| instead.as_str())
			.collect::<Vec<_>>();
		match (instead.is_empty(), info.field_names()) {
			(false, _) => instead.join(", "),
			(true, []) => "it has none".into(),
			(true, names) => format!("its fields are {}", names.join(", ")),
		}
	}
}
