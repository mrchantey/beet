//! A widget held as data: the element it builds, its classes and its props,
//! every one built by the one [`SceneWidgetHost`] and checked by the schema its
//! props declare, so another widget is a row and compiles nothing.
#![allow(missing_docs)]
use crate::prelude::*;

/// A widget with no rust type of its own, named by its def id
/// ([`DefIds::declare_widget`]).
#[derive(Debug)]
pub struct SceneWidget {
	/// The def id it is saved under, its tag the def's name as a type.
	pub def: &'static str,
	/// The tag of the element it builds.
	pub element: &'static str,
	/// The classes it always has.
	pub classes: &'static [&'static str],
	/// The props it takes.
	pub props: &'static [WidgetProp],
}

/// A prop of a [`SceneWidget`].
#[derive(Debug)]
pub struct WidgetProp {
	/// The attribute it is authored as.
	pub name: &'static str,
	/// What it does.
	pub kind: WidgetPropKind,
}

/// What a [`WidgetProp`] does to the element.
#[derive(Debug)]
pub enum WidgetPropKind {
	/// Adds the class of the variant chosen, the first where none is.
	Class(&'static [(&'static str, &'static str)]),
	/// Gives `attribute` the value `value` where it is true.
	Flag {
		/// The attribute given.
		attribute: &'static str,
		/// Its value.
		value: &'static str,
	},
	/// Gives the attribute of its own name its value, empty where unset.
	Attribute,
}

impl SceneWidget {
	/// Whether `name` is a prop.
	pub fn has_prop(&self, name: &str) -> bool {
		self.props.iter().any(|prop| prop.name == name)
	}

	/// The schema its props are checked against.
	pub fn schema(&self) -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			allow_additional: true,
			fields: self
				.props
				.iter()
				.map(|prop| {
					NamedFieldSchema::new(prop.name, match &prop.kind {
						WidgetPropKind::Class(variants) => {
							ValueSchema::unit_enum(
								prop.name,
								variants.iter().map(|(variant, _)| *variant),
							)
						}
						WidgetPropKind::Flag { .. } => {
							ValueSchema::Bool(default())
						}
						WidgetPropKind::Attribute => {
							ValueSchema::String(default())
						}
					})
					.optional()
				})
				.collect(),
			..default()
		})
	}
}

/// What builds each [`SceneWidget`], named by `widget` with its `props`.
#[template(system)]
pub fn SceneWidgetHost(
	#[prop] widget: SmolStr,
	#[prop] props: Value,
	def_ids: Res<DefIds>,
) -> Result<impl Bundle> {
	let (_, widget) = def_ids
		.widget_named(&widget)
		.ok_or_else(|| bevyhow!("no widget is declared `{widget}`"))?;
	let passed = |name: &str| -> Option<Value> {
		props.as_map().ok()?.get(name).ok().cloned()
	};
	let mut classes = widget.classes.to_vec();
	let mut attributes = Vec::<(&'static str, Value)>::new();
	for prop in widget.props {
		let value = passed(prop.name);
		match &prop.kind {
			WidgetPropKind::Class(variants) => {
				let chosen =
					value.as_ref().and_then(|value| value.as_str().ok());
				let class = variants
					.iter()
					.find(|(variant, _)| Some(*variant) == chosen)
					.or(variants.first());
				classes.extend(class.map(|(_, class)| *class));
			}
			WidgetPropKind::Flag {
				attribute,
				value: given,
			} => {
				if value == Some(Value::Bool(true)) {
					attributes.push((attribute, Value::str(*given)));
				}
			}
			WidgetPropKind::Attribute => attributes
				.push((prop.name, value.unwrap_or_else(|| Value::str("")))),
		}
	}
	(
		Element::new(widget.element),
		Classes::new(classes.into_iter().map(ClassName::new_static)),
		OnSpawn::new(move |entity| {
			let element = entity.id();
			entity.world_scope(move |world| {
				for (key, value) in attributes {
					world.spawn((
						AttributeOf::new(element),
						Attribute::new(key),
						value,
					));
				}
				world.spawn((SlotTarget::new(), ChildOf(element)));
			});
		}),
	)
		.xok()
}
