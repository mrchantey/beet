//! [`Instance`]: one document referencing another, whose scene builds under it.
use crate::prelude::*;

/// Instantiate another document's scene here: the target is loaded through its
/// parser and built under this entity, each instance with its own entities,
/// state and references.
///
/// The instance holds the props the target's `$prop` bindings read
/// ([`Props`]), and the children authored under it are its slot
/// children, moved into the target's `<slot>`s. Activation lives where
/// documents are read (`beet_scene`), so a binary without it holds the
/// reference as the data it is.
///
/// The props are one value of any shape, checked against the target's
/// [`DocumentSchema`] and completed from its fields' defaults: an object passing
/// named fields, a scalar, a list, or one whole binding.
///
/// ```html
/// <Instance document="./Card.bsx" props={title:"Intro", count:$record:count}>
/// 	<p>slotted</p>
/// </Instance>
/// <Instance document="./Badge.bsx" props="beta"/>
/// <Instance document="./Tags.bsx" props=$record:tags/>
/// ```
///
/// An instance is a builder: activation consumes it, so a snapshot holds what
/// it built and one not yet activated stays the reference it is.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
#[cfg_attr(
	feature = "serde",
	derive(Serialize, Deserialize),
	reflect(Serialize, Deserialize)
)]
// a document is serde's, so a build without it holds the reference as data
#[cfg_attr(feature = "serde", component(on_insert = hook_ext::component_hook(|instance: &Instance| {
	let props = instance.props.clone().unwrap_or_default();
	// an instance despawned before the queue applies (a per-request layout
	// released after its render) takes nothing with it
	move |entity: &mut EntityCommands| {
		entity.try_insert(Props(props));
	}
})))]
pub struct Instance {
	/// The document to instantiate.
	pub document: DocPath,
	/// The whole input, `None` when the instance passes nothing and
	/// `Some(Value::Null)` when it passes null: an absent key and a present
	/// `null` in every serde form, never folded together.
	#[reflect(default)]
	#[cfg_attr(
		feature = "serde",
		serde(
			default,
			skip_serializing_if = "Option::is_none",
			deserialize_with = "serde_ext::present"
		)
	)]
	pub props: Option<Value>,
}

impl Instance {
	/// An instance of the document at `document` passing nothing.
	pub fn new(document: impl Into<DocPath>) -> Self {
		Self {
			document: document.into(),
			props: None,
		}
	}

	/// This instance passing `props` whole.
	pub fn with_props(mut self, props: impl Into<Value>) -> Self {
		self.props = Some(props.into());
		self
	}

	/// This instance with `value` passed as the field `name` of an object.
	pub fn with_prop(
		mut self,
		name: impl Into<SmolStr>,
		value: impl Into<Value>,
	) -> Self {
		let mut map = match self.props.take() {
			Some(Value::Map(map)) => map,
			_ => Map::default(),
		};
		map.insert(name.into(), value.into());
		self.props = Some(Value::Map(map));
		self
	}

	/// The props of the instance it is spawned with follow the field `field`
	/// of the record in reach, the whole record for an empty path: the Rust
	/// form of `props=$record:field`, a bound attribute of the instance as
	/// markup lowers one, so a template builds what a document writes.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let preview = (
	/// 	Instance::new(DocPath::parse("design/Logo.bsx").unwrap()),
	/// 	Instance::record_props(FieldPath::default()),
	/// );
	/// ```
	#[cfg(feature = "serde")]
	pub fn record_props<M>(field: impl IntoFieldPath<M>) -> OnSpawn {
		let field = field.into_field_path();
		OnSpawn::new(move |entity| {
			let instance = entity.id();
			entity.world_scope(|world| {
				world.spawn((
					AttributeOf::new(instance),
					Value::default(),
					FieldRef::new(FieldPath::default())
						.with_record(RecordPath::PropsOf(instance)),
					SourceFieldRef::new(field)
						.with_record(RecordPath::Ancestor)
						.with_subject(instance),
				));
			});
		})
	}
}

#[cfg(all(test, feature = "json"))]
mod test {
	use crate::prelude::*;

	/// An omitted props and an explicit null are two facts, told apart
	/// through every serde form.
	#[crate::test]
	fn absent_and_null_props_are_two_facts() {
		let absent = Instance::new(DocPath::parse("Card.bsx").unwrap());
		let null = absent.clone().with_props(Value::Null);
		for instance in [absent, null] {
			let value = Value::from_serde(&instance).unwrap();
			value.into_serde::<Instance>().unwrap().xpect_eq(instance);
		}
		Value::from_serde(&Instance::new(DocPath::parse("Card.bsx").unwrap()))
			.unwrap()
			.get("props")
			.xpect_none();
	}
}
