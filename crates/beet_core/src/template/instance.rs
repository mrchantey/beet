//! [`Instance`]: another document's scene, instantiated at an instance.
use crate::prelude::*;

/// Instantiate another document's scene here: the target is loaded through its
/// parser and built under this entity, the instance, each instance with its own
/// entities, state and references.
///
/// The instance is the props document the target's `@prop` bindings read
/// ([`PropsDocument`]), and the children authored under it are its slot
/// children, moved into the target's `<slot>`s. Activation lives where
/// documents are read (`beet_scene`), so a binary without it holds the
/// reference as the data it is.
///
/// The props are one value of any shape, checked against the target's
/// [`DocumentSchema`] and completed from its fields' defaults: an object passing
/// named fields, a scalar, a list, or one whole binding.
///
/// ```html
/// <Instance document="./Card.bsx" props={{title:"Intro", count:@doc:count}}>
/// 	<p>slotted</p>
/// </Instance>
/// <Instance document="./Badge.bsx" props={"beta"}/>
/// <Instance document="./Tags.bsx" props={@doc:tags}/>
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
		entity.try_insert((Document::new(props), PropsDocument));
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
