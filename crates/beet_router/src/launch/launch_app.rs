//! [`LaunchApp`]: how a runtime builds a second `App` of its own binary.
use alloc::sync::Arc;
use beet_core::prelude::*;

/// Builds another `App` of this binary, all it links and nothing that drives
/// it, for a runtime launching a second beside itself (`CopyServer`). The
/// binary alone knows its plugins, so it inserts this as it builds its own.
#[derive(Clone, Resource)]
pub struct LaunchApp(Arc<dyn 'static + Send + Sync + Fn() -> App>);

impl LaunchApp {
	/// Each `App` built by `build`.
	pub fn new(build: impl 'static + Send + Sync + Fn() -> App) -> Self {
		Self(Arc::new(build))
	}

	/// Another of them.
	pub fn build(&self) -> App { (self.0)() }
}
