//! [`KeyedPage`], the page showing what a route opened.
#[cfg(feature = "workspace")]
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(feature = "workspace")]
use beet_ui::prelude::*;

/// The page a route sends its caller to for what it opened, ie a shell or a
/// program with windows, the key of that at the end of its url.
#[derive(Debug, Clone, PartialEq, Eq, Reflect)]
pub struct KeyedPage(SmolStr);

impl KeyedPage {
	/// The page served at `url`, a key after it.
	pub fn new(url: impl Into<SmolStr>) -> Self { Self(url.into()) }

	/// Sends a caller to the page of what `key` names.
	pub fn see_other(&self, key: impl core::fmt::Display) -> Response {
		Response::see_other(format!("{}/{key}", self.0.trim_end_matches('/')))
	}

	/// What makes the route opening it one a workspace offers, called
	/// `label`. A runtime without workspaces has nothing to offer it to.
	pub fn opener(&self, label: SmolStr) -> impl Bundle + use<> {
		#[cfg(feature = "workspace")]
		return (PaneOpener, RouteMeta {
			sidebar_label: Some(label.into()),
			..default()
		});
		#[cfg(not(feature = "workspace"))]
		{
			let _ = label;
		}
	}
}
