//! [`ViewAddress`], what a figure's links open.
use crate::prelude::*;
use beet_net::prelude::*;

/// Where a figure's links lead: the page it is on, asked for again with the
/// prop holding what its user chose replaced.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ViewAddress {
	/// What the page's address is written from.
	binding: RequestPropsBinding,
	/// The props the page was built with, an object.
	props: Map,
	/// Which of them holds the choice.
	prop: SmolStr,
}

impl ViewAddress {
	/// The page `view` is on, its choice the `prop` of its document, `None`
	/// where no address sets it, so a link would change nothing. `absent` is
	/// the choice an address says nothing of.
	pub fn of(
		world: &World,
		view: Entity,
		prop: &SmolStr,
		absent: impl Into<Value>,
	) -> Option<Self> {
		let page = world.entity(Self::page(world, view)?);
		let binding = page.get::<RequestPropsBinding>()?;
		let Some(Props(Value::Map(props))) = page.get::<Props>() else {
			return None;
		};
		binding.reads(prop).then(|| Self {
			binding: binding.clone().with_absent(prop, absent.into()),
			props: props.clone(),
			prop: prop.clone(),
		})
	}

	/// The nearest instance `view` is within that a request built.
	pub fn page(world: &World, view: Entity) -> Option<Entity> {
		AncestorQuery::world_lineage(world, view)
			.into_iter()
			.find(|entity| {
				world.entity(*entity).contains::<RequestPropsBinding>()
			})
	}

	/// The link choosing `choice`, relative to the page and scrolled to the
	/// figure.
	pub fn href(&self, choice: impl Into<Value>) -> String {
		let mut props = self.props.clone();
		props.0.insert(self.prop.clone(), choice.into());
		let params = self
			.binding
			.params(&Value::Map(props))
			.expect("both props are objects");
		format!("?{}#{}", params.to_query(), Self::id(&self.prop))
	}

	/// The id a figure whose choice is `prop` is scrolled to by.
	pub fn id(prop: &str) -> String { format!("figure-{prop}") }
}
