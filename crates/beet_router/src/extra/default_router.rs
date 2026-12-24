use crate::prelude::*;
use beet_core::prelude::*;

impl Router {
	/// A [`Router`] with the standard middleware and no routes of its own:
	/// - [`RequestLogger`] middleware dumping a non-ok exchange (always).
	/// - [`HelpHandler`] / [`NavigateHandler`] middleware for `--help` /
	///   `--navigate` support (std-only: they render through the scene
	///   pipeline).
	///
	/// Every route is opted into where it is declared, the runtime's own as
	/// much as a page, ie `route::new("status", Status)`, `route::new("analytics",
	/// AnalyticsBeacon)`, or `ClientIoRoute`, which its clients reach at
	/// `/__client_io`.
	pub fn with_defaults() -> impl Bundle {
		(
			Router,
			RequestLogger::default(),
			#[cfg(feature = "std")]
			HelpHandler::default(),
			#[cfg(feature = "std")]
			NavigateHandler::default(),
		)
	}
}
