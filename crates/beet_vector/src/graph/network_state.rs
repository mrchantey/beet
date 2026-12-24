//! [`NetworkState`], what a network's user chose to see.
use crate::prelude::*;
use beet_net::prelude::*;

/// What a [`NetworkView`]'s user chose to see, each thing named by its key:
/// a node's name as a slug (`ada-lee`), a link's ends and kind
/// (`ada-lee~knows~bo`) and a group's field and value (`street:harbor`).
///
/// A document takes it as a prop, so [`RequestProps`] makes it the page's
/// address and a link opens the same view, ie `?view.select=ada-lee`.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Reflect,
	serde::Serialize,
	serde::Deserialize,
)]
#[reflect(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkState {
	/// The node or link whose detail is shown, or the links from one group
	/// to another.
	pub select: SmolStr,
	/// The groups shown as their members.
	pub open: Vec<SmolStr>,
	/// The one node shown with its direct neighbors alone.
	pub around: SmolStr,
	/// The node imagined gone, to see what is no longer connected.
	pub without: SmolStr,
}

impl NetworkState {
	/// This with `key` selected, or nothing where it already is.
	pub fn selecting(&self, key: &str) -> Self {
		Self {
			select: match self.select == key {
				true => default(),
				false => key.into(),
			},
			..self.clone()
		}
	}

	/// This with the group `key` opened, or closed where it is open.
	pub fn toggling(&self, key: &str) -> Self {
		let mut next = self.clone();
		match next.open.iter().position(|open| open == key) {
			Some(index) => {
				next.open.remove(index);
			}
			None => next.open.push(key.into()),
		}
		next
	}

	/// This with the node `key` and its neighbors shown alone, or everything
	/// where `key` is empty.
	pub fn around(&self, key: &str) -> Self {
		Self {
			around: key.into(),
			..self.clone()
		}
	}

	/// This with the node `key` imagined gone, or none where it is empty.
	pub fn without(&self, key: &str) -> Self {
		Self {
			without: key.into(),
			..self.clone()
		}
	}
}

/// Where a [`NetworkView`]'s links lead: the page it is on, asked for again
/// with another [`NetworkState`].
#[derive(Debug, Clone, PartialEq)]
pub(super) struct NetworkAddress {
	/// What the page's address is written from.
	binding: RequestPropsBinding,
	/// The props the page was built with, an object.
	props: Map,
	/// Which of them is the view's state.
	prop: SmolStr,
}

impl NetworkAddress {
	/// The page `view` is on, its state the `prop` of its document, `None`
	/// where no address sets it, so a link would change nothing.
	pub fn of(world: &World, view: Entity, prop: &SmolStr) -> Option<Self> {
		let page = world.entity(Self::page(world, view)?);
		let binding = page.get::<RequestPropsBinding>()?;
		let Some(Props(Value::Map(props))) = page.get::<Props>() else {
			return None;
		};
		binding.reads(prop).then(|| Self {
			binding: binding.clone().with_absent(prop, Self::value(&default())),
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

	/// The link opening `state`, relative to the page and scrolled to the
	/// view.
	pub fn href(&self, state: &NetworkState) -> String {
		let mut props = self.props.clone();
		props.0.insert(self.prop.clone(), Self::value(state));
		let params = self
			.binding
			.params(&Value::Map(props))
			.expect("both props are objects");
		format!("?{}#{}", params.to_query(), Self::id(&self.prop))
	}

	/// `state` as the prop holds it.
	fn value(state: &NetworkState) -> Value {
		let open = state.open.iter().map(|open| Value::Str(open.clone()));
		value!({
			"select": state.select.clone(),
			"open": Value::List(open.collect()),
			"around": state.around.clone(),
			"without": state.without.clone(),
		})
	}

	/// The id a view whose state is `prop` is scrolled to by.
	pub fn id(prop: &str) -> String { format!("network-{prop}") }
}
