//! [`BackendSlot`], the one process global backend of a kind.
use crate::prelude::*;
use bevy::platform::sync::OnceLock;

/// The one process global backend of a kind, ie the http transport or the
/// audio devices: whatever was installed with [`Self::install`], else, on
/// first use, the default its owner's features select
/// ([`Self::get_or_install`]).
///
/// An installed backend always wins, whatever features a build's graph
/// enables, so an adapter crate can replace a default it never asked for.
/// No setup is needed where a default exists: the first use installs it.
/// Installing after first use is refused, since the default is in place.
///
/// ```
/// # use beet_core::prelude::*;
/// static GREETER: BackendSlot<fn() -> &'static str> =
/// 	BackendSlot::new("greeter");
///
/// GREETER.install(|| "hi").unwrap();
/// assert!(GREETER.install(|| "hello").is_err());
/// let greet = GREETER
/// 	.get_or_install(|| bevybail!("this build has no default"))
/// 	.unwrap();
/// assert_eq!(greet(), "hi");
/// ```
pub struct BackendSlot<T: 'static> {
	slot: OnceLock<T>,
	/// what the backend is, for errors, ie `http transport`
	label: &'static str,
}

impl<T: 'static + Send + Sync> BackendSlot<T> {
	/// An empty slot for backends labelled `label`, ie `http transport`.
	pub const fn new(label: &'static str) -> Self {
		Self {
			slot: OnceLock::new(),
			label,
		}
	}

	/// Install `backend`, used from now on.
	///
	/// ## Errors
	///
	/// Errors when one is already installed, or a first use installed the
	/// default: install at startup, before anything uses it.
	pub fn install(&self, backend: T) -> Result {
		self.slot.set(backend).map_err(|_| {
			bevyhow!(
				"{} is already installed: install at startup, before its \
				 first use installs the default",
				self.label
			)
		})
	}

	/// The installed backend, if any, without installing a default.
	pub fn get(&self) -> Option<&T> { self.slot.get() }

	/// The installed backend, else `default`'s, installed now.
	///
	/// ## Errors
	///
	/// Errors when none is installed and `default` has none, naming what was
	/// wanted.
	pub fn get_or_install(
		&self,
		default: impl FnOnce() -> Result<T>,
	) -> Result<&T> {
		if let Some(backend) = self.slot.get() {
			return Ok(backend);
		}
		let backend = default().map_err(|err| {
			bevyhow!("no {} is installed, and {err}", self.label)
		})?;
		// a racing first use may have installed one already, which wins
		let _ = self.slot.set(backend);
		self.slot
			.get()
			.ok_or_else(|| bevyhow!("{} vanished as it installed", self.label))
	}
}
