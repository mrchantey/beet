//! The [`AnalyticsConfig`] on-switch component.
use beet_core::prelude::*;

/// Per-router analytics settings, and the on-switch: spawning it resolves the
/// store, so a beet runtime records nothing until one is present.
///
/// A component on the router entity, authorable from markup as
/// `<AnalyticsConfig/>`. Terminal page views and web beacons persist once it
/// exists, each event a row the moment it happens; the fields tune the
/// [`AnalyticsEventKind::Request`] stream the router middleware records.
///
/// It records to its package's tables, the [`PackageTableStore`] the
/// runtime's own package designates, resolved from the config's entity, ie
///
/// ```html
/// <DynamoTableBlock label="events" {PackageTableStore}/>
/// <Router {AnalyticsConfig}>..</Router>
/// ```
///
/// A package declaring no tables is a loud error rather than a silent drop,
/// since a config with nowhere to record is the failure this design exists
/// to make unrepresentable. A config in a tree built to render rather than
/// run ([`Inert`]) records nothing and resolves nothing, and so does one in a
/// visitor's runtime, holding none of its package's runtime keys
/// ([`RuntimeKeyQuery::holds`]), ie a tab booting the page it was served,
/// whose page views its page's beacon reports to the origin.
///
/// Its tables are collections of its package, the config hoisting them
/// ([`AnalyticsStore::declare_collections`]).
///
/// [`PackageTableStore`]: crate::prelude::PackageTableStore
/// [`RuntimeKeyQuery::holds`]: crate::prelude::RuntimeKeyQuery::holds
/// [`AnalyticsStore::declare_collections`]: crate::prelude::AnalyticsStore::declare_collections
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(feature = "json", reflect(SceneMeta))]
pub struct AnalyticsConfig {
	/// Record a request event per routed request. On by default; set `false` to
	/// keep only the client-reported streams.
	pub record_requests: bool,
	/// Store the raw client ip on events. Off by default, so the default posture
	/// derives only a country and collects no personal data.
	pub store_ip: bool,
}

impl Default for AnalyticsConfig {
	fn default() -> Self {
		Self {
			record_requests: true,
			store_ip: false,
		}
	}
}
