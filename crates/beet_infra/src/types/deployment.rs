//! The one-launch mechanics of a deploy: where its state lives, where it works,
//! and the id its run is known by.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Everything about THIS deploy run, as [`BootstrapConfig`] is everything about
/// this process launch. Deliberately not `Reflect`: none of it is authored, so
/// none of it belongs in markup. Identity is the other half and lives on
/// [`Stack`].
///
/// One per world, beside however many stacks a document declares: a stage stack
/// and a shared stack share this launch's id and work directory, and still
/// compose distinct state paths, since every path composes through the stack's
/// own identity.
#[derive(Debug, Clone, Resource, Get, Set, SetWith)]
pub struct Deployment {
	/// Unique deploy identifier, minted for each deployment, ie the tag of a
	/// data volume snapshot taken before it.
	deploy_id: Uuid,
	/// Where the tofu state for every stack in this deploy is kept.
	#[set_with(into)]
	backend: StackBackend,
	/// State/plan encryption for this deploy's tofu config, off by default. See
	/// [`StateEncryption`].
	#[set_with(into)]
	state_encryption: StateEncryption,
	/// The opentofu working directory, `target/infra/<stack-name>` when unset
	/// (see [`Self::work_directory`]). A test points it at a temp dir.
	#[get(skip)]
	#[set_with(unwrap_option)]
	work_directory: Option<WsPath>,
	/// A suffix appended to the state backend key, making the final key
	/// `name--stage--tofu.tfstate`.
	state_suffix: SmolStr,
}

impl Default for Deployment {
	fn default() -> Self {
		Self {
			deploy_id: uuid_ext::now_v7(),
			backend: default(),
			state_encryption: default(),
			work_directory: None,
			state_suffix: "tofu.tfstate".into(),
		}
	}
}

impl Deployment {
	/// The opentofu working directory for `stack`, ie `target/infra/beet-site`.
	/// Per name rather than per stage, since one name's stacks share a
	/// checkout.
	///
	/// # Errors
	/// Errors when the stack's name is no path within the workspace.
	pub fn work_directory(&self, stack: &ResolvedStack) -> Result<WsPath> {
		match &self.work_directory {
			Some(dir) => dir.clone().xok(),
			None => {
				WsPath::from(fwd_path!("target/infra")).try_join(stack.name())
			}
		}
	}

	/// The state backend path for `stack`, ie `beetmania--prod--tofu.tfstate`.
	/// It composes through the stack's identity, so two stacks sharing this
	/// launch still write distinct state.
	///
	/// # Errors
	/// Errors when the stack's name is no file name.
	pub fn backend_path(&self, stack: &ResolvedStack) -> Result<FwdPath> {
		FwdPath::new(self.backend_name(stack))
	}

	/// The name of [`backend_path`](Self::backend_path), as the backend
	/// block renders it.
	pub fn backend_name(&self, stack: &ResolvedStack) -> String {
		stack.resource_name(self.state_suffix.clone()).to_string()
	}

	/// Initialize `stack`'s config with the corresponding backend and state
	/// encryption.
	/// Everything about `stack`'s config this launch knows from its
	/// declarations. The backend block is not in it: that needs the resolved
	/// backend, so `Project::new` renders it.
	pub fn create_config(&self, _stack: &ResolvedStack) -> terra::Config {
		terra::Config::default().with_state_encryption(self.state_encryption())
	}

	/// A deploy with a local backend and a temporary work directory for testing,
	/// removed when the returned [`TempDir`] drops.
	#[cfg(test)]
	pub(crate) fn default_local() -> (Self, TempDir) {
		let dir = TempDir::new_ws().unwrap();
		let path = dir.path().into_ws_path().unwrap();
		(
			Self {
				backend: LocalBackend::default().into(),
				work_directory: Some(path),
				..default()
			},
			dir,
		)
	}
}
