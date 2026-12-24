//! The individual `beet` CLI commands, each implemented as an action.

mod analytics;
#[cfg(all(feature = "infra", not(target_arch = "wasm32")))]
mod build_extension;
mod build_runtimes;
mod check;
pub(crate) mod compile;
mod diff;
#[cfg(feature = "webdriver")]
mod diff_png;
mod edits;
mod export_pdf;
#[cfg(all(feature = "vector", not(target_arch = "wasm32")))]
mod export_video;
mod members;
mod package_arg;
#[cfg(feature = "pdf")]
pub mod pdf_ext;
mod permissions;
#[cfg(feature = "qrcode")]
mod qrcode;
mod render_package;
mod run_wasm;
mod run_wasm_browser;
mod schema;
mod screenshot;
mod store_sync;
// the committed page-driving browser checks and what they share: the
// bootstrap (`just check-wasm-boot`) and the render boot
// (`just check-wasm-render`).
#[cfg(test)]
mod browser_check;
// the package path against the test org's PDS (`just test-atproto-live`)
#[cfg(test)]
mod live_test;
#[cfg(test)]
mod wasm_boot_check;
#[cfg(test)]
mod wasm_render_check;

pub use analytics::*;
#[cfg(all(feature = "infra", not(target_arch = "wasm32")))]
pub use build_extension::*;
pub use build_runtimes::*;
pub use check::*;
pub use compile::*;
pub use diff::*;
pub use edits::*;
pub use export_pdf::*;
#[cfg(all(feature = "vector", not(target_arch = "wasm32")))]
pub use export_video::*;
pub use members::*;
pub(crate) use package_arg::*;
pub use permissions::*;
#[cfg(feature = "qrcode")]
pub use qrcode::*;
pub use render_package::*;
pub use run_wasm::*;
pub use schema::*;
pub use screenshot::*;
pub use store_sync::*;

use beet::prelude::*;

/// Registers reflection for every `beet` dev command, so a `main.bsx` can name
/// them as route actions. The binary spawns no host; these are inert capabilities
/// until an entry wires them.
pub struct CliCommandsPlugin;

impl Plugin for CliCommandsPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<AnalyticsReport>()
			.register_type::<BuildRuntimes>()
			.register_type::<Check>()
			.register_type::<RenderPackage>()
			.register_type::<Schema>()
			.register_type::<Compile>()
			.register_type::<Pull>()
			.register_type::<MembersList>()
			.register_type::<MembersAdd>()
			.register_type::<MembersRemove>()
			.register_type::<RolesList>()
			.register_type::<RolesSet>()
			.register_type::<RolesRemove>()
			.register_type::<RolesGrant>()
			.register_type::<Branches>()
			.register_type::<MergeBranch>()
			.register_type::<Release>()
			.register_type::<Publish>()
			.register_type::<Prune>()
			.register_type::<Verify>()
			.register_type::<Diff>()
			.register_type::<EditsList>()
			.register_type::<EditsSet>()
			.register_type::<EditsDiscard>()
			.register_type::<PermissionsList>()
			.register_type::<PermissionsRevoke>()
			.register_type::<RunWasm>()
			.register_type::<BuildWasm>()
			.register_type::<BuildWasmAction>()
			.register_type::<ExportPdf>()
			.register_type::<SyncStores>()
			.register_type::<CaptureScreenshot>();
		#[cfg(all(feature = "infra", not(target_arch = "wasm32")))]
		app.register_type::<BuildExtension>();
		#[cfg(feature = "qrcode")]
		app.register_type::<QrCode>();
		#[cfg(all(feature = "vector", not(target_arch = "wasm32")))]
		app.register_type::<ExportVideo>();
		// NOTE: deploy tags are NOT allowlisted here. Structure is universal: a
		// build without those features loads the same document and leaves an
		// inert entity holding each as `Unregistered`, instead of relying on a
		// hand-maintained list of tags to treat as inert — a list that silently
		// went stale every time an entry named a new one. Loudness is the
		// entry's own `bx:cfg` exclusion, reported at dispatch.
	}
}
