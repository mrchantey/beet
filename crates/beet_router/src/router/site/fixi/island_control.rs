//! [`IslandControl`]: the fixi options of a beet managed control, a server
//! island's placeholder or a control aimed at one, and the one place their
//! `fx-*` attributes are spelled.
use beet_core::prelude::*;

/// What a beet managed control asks fixi to do in a browser: which address
/// it requests, by which method, on which DOM event, and where and how the
/// answer lands. A [`ServerIsland`](crate::prelude::ServerIsland) builds one
/// from its own flat options for its placeholder, and a control aimed at an
/// island (a page-load recorder) is one outright.
///
/// Every option is browser only: a render that builds an island's content
/// inline (a terminal, a scoped render, any non-html response) ignores them,
/// and nothing simulates a CSS target off the web.
///
/// The swaps and methods are exactly those that keep a response inside the
/// island it lands in, so an `outerHTML` swap, which would replace the region
/// the page owns, cannot be authored. The rendered element carries this
/// component, which is how a page knows it needs the island script
/// ([`IslandScript`](crate::prelude::IslandScript)).
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct IslandControl {
	/// The address requested, `fx-action`, absent the control's own (an
	/// island's address).
	pub action: Option<SmolStr>,
	/// The request's method, `fx-method`.
	pub method: IslandMethod,
	/// The verbs a post sends, as json ([`RecordOp`](beet_core::prelude::RecordOp)s),
	/// its body's `ops` beside the page and the island it lands in, each
	/// page load's token its `Idempotency-Key`, `data-beet-ops`.
	pub ops: Option<SmolStr>,
	/// The one DOM event name that sends the request, `fx-trigger`, absent
	/// `fx:inited`, so the control requests once as fixi binds it.
	pub trigger: Option<SmolStr>,
	/// A CSS selector for where the answer lands, `fx-target`, absent the
	/// control itself. It must select a server island's placeholder, and one
	/// matching nothing sends nothing unless [`Self::optional_target`].
	pub target: Option<SmolStr>,
	/// Whether a [`Self::target`] matching nothing still sends the request,
	/// asking for no fragment and swapping nothing.
	pub optional_target: bool,
	/// How the answer lands in the target, `fx-swap`.
	pub swap: IslandSwap,
	/// Leave the control and everything inside it unbound, `fx-ignore`, so
	/// it keeps what it shows until another control swaps into it.
	pub ignore: bool,
	/// Swap inside a view transition, off by default so an island arriving
	/// never animates the whole page.
	pub transition: bool,
}

/// A beet managed control's request method, `fx-method`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum IslandMethod {
	/// A read, the island's own content.
	#[default]
	Get,
	/// A mutation, sent only to a route that accepts one.
	Post,
}

/// How a response lands in a beet managed control's target, `fx-swap`: only
/// the swaps that keep it inside the island.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum IslandSwap {
	/// Replace the island's children, the fallback included.
	#[default]
	InnerHtml,
	/// Insert before the island's first child.
	AfterBegin,
	/// Insert after the island's last child.
	BeforeEnd,
	/// Swap nothing, for a request sent only for its effect.
	None,
}

impl IslandControl {
	/// The attribute marking a control the island script manages, leaving
	/// any other fixi control to fixi alone.
	pub const MANAGED: &'static str = "data-beet-fx";
	/// The attribute letting a [`Self::target`] match nothing.
	pub const OPTIONAL_TARGET: &'static str = "data-beet-target";
	/// The attribute opting a control into a view transition.
	pub const TRANSITION: &'static str = "data-beet-transition";
	/// The attribute holding the verbs a post sends.
	pub const OPS: &'static str = "data-beet-ops";
	/// The DOM event a page load dispatches: once as a served document
	/// loads, and once per in-world navigation a booted tab commits.
	pub const PAGE_LOAD: &'static str = "beet:page-load";

	/// The control's attributes, its action `default_action` when it names
	/// none: the only place an `fx-*` name is spelled. A boolean attribute's
	/// value is [`Value::Null`], rendered bare.
	pub fn attributes(
		&self,
		default_action: Option<&str>,
	) -> Vec<(SmolStr, Value)> {
		let mut attributes =
			vec![(SmolStr::new_static(Self::MANAGED), Value::Null)];
		if let Some(action) = self.action.as_deref().or(default_action) {
			attributes.push(("fx-action".into(), action.into()));
		}
		attributes.push(("fx-method".into(), self.method.as_str().into()));
		if let Some(ops) = &self.ops {
			attributes.push((Self::OPS.into(), ops.as_str().into()));
		}
		attributes.push((
			"fx-trigger".into(),
			self.trigger.as_deref().unwrap_or("fx:inited").into(),
		));
		if let Some(target) = &self.target {
			attributes.push(("fx-target".into(), target.as_str().into()));
		}
		if self.optional_target {
			attributes.push((Self::OPTIONAL_TARGET.into(), "optional".into()));
		}
		attributes.push(("fx-swap".into(), self.swap.as_str().into()));
		if self.ignore {
			attributes.push(("fx-ignore".into(), Value::Null));
		}
		if self.transition {
			attributes.push((Self::TRANSITION.into(), Value::Null));
		}
		attributes
	}

	/// Spawn [`Self::attributes`] onto `element`, and the control itself,
	/// which marks the page as needing the island script.
	pub fn insert(
		self,
		element: &mut EntityWorldMut,
		default_action: Option<&str>,
	) {
		let id = element.id();
		let attributes = self.attributes(default_action);
		element.insert(self);
		element.world_scope(|world| {
			for (key, value) in attributes {
				world.spawn((AttributeOf::new(id), Attribute::new(key), value));
			}
		});
	}
}

impl IslandMethod {
	/// The method as fixi reads it.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Get => "GET",
			Self::Post => "POST",
		}
	}
}

impl IslandSwap {
	/// The swap as fixi reads it.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::InnerHtml => "innerHTML",
			Self::AfterBegin => "afterbegin",
			Self::BeforeEnd => "beforeend",
			Self::None => "none",
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn rendered(
		control: &IslandControl,
		default_action: Option<&str>,
	) -> String {
		control
			.attributes(default_action)
			.into_iter()
			.map(|(key, value)| match value {
				Value::Null => key.to_string(),
				value => format!("{key}={value}"),
			})
			.collect::<Vec<_>>()
			.join(" ")
	}

	/// The defaults request the default action once as fixi binds the
	/// control, swapping its children, never fixi's own `outerHTML`.
	#[beet_core::test]
	fn defaults_load_into_the_control() {
		rendered(&IslandControl::default(), Some("/_server-islands/visits"))
			.xpect_eq(
				"data-beet-fx fx-action=/_server-islands/visits fx-method=GET \
			 fx-trigger=fx:inited fx-swap=innerHTML",
			);
	}

	/// Every option spells its attribute, an authored action winning over
	/// the default.
	#[beet_core::test]
	fn every_option_spells_its_attribute() {
		rendered(
			&IslandControl {
				action: Some("/_records/org.beet.visits/self".into()),
				method: IslandMethod::Post,
				ops: Some(r#"[{"verb":"increment","field":"count"}]"#.into()),
				trigger: Some(IslandControl::PAGE_LOAD.into()),
				target: Some("beet-island[name=visits]".into()),
				optional_target: true,
				swap: IslandSwap::BeforeEnd,
				ignore: true,
				transition: true,
			},
			Some("/_server-islands/visits"),
		)
		.xpect_eq(
			"data-beet-fx fx-action=/_records/org.beet.visits/self \
			 fx-method=POST \
			 data-beet-ops=[{\"verb\":\"increment\",\"field\":\"count\"}] \
			 fx-trigger=beet:page-load fx-target=beet-island[name=visits] \
			 data-beet-target=optional fx-swap=beforeend fx-ignore \
			 data-beet-transition",
		);
		[IslandSwap::AfterBegin, IslandSwap::None]
			.map(|swap| swap.as_str())
			.xpect_eq(["afterbegin", "none"]);
	}
}
