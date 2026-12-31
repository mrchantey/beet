//! The individual `beet` CLI commands, each implemented as an action.

mod analytics;
mod branches;
#[cfg(all(feature = "infra", not(target_arch = "wasm32")))]
mod build_extension;
mod build_runtimes;
mod check;
pub(crate) mod compile;
mod concept_diff;
mod diff;
#[cfg(feature = "webdriver")]
mod diff_png;
mod edits;
mod export_pdf;
#[cfg(all(feature = "vector", not(target_arch = "wasm32")))]
mod export_video;
#[cfg(feature = "atproto")]
mod groups;
#[cfg(feature = "atproto")]
mod members;
mod package_account;
mod package_params;
mod package_server;
#[cfg(feature = "pdf")]
pub mod pdf_ext;
mod permissions;
#[cfg(feature = "qrcode")]
mod qrcode;
mod redirect_package;
mod render_package;
mod run_wasm;
mod run_wasm_browser;
mod runtimes;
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
pub use branches::*;
#[cfg(all(feature = "infra", not(target_arch = "wasm32")))]
pub use build_extension::*;
pub use build_runtimes::*;
pub use check::*;
pub use compile::*;
pub use concept_diff::*;
pub use diff::*;
pub use edits::*;
pub use export_pdf::*;
#[cfg(all(feature = "vector", not(target_arch = "wasm32")))]
pub use export_video::*;
#[cfg(feature = "atproto")]
pub use groups::*;
#[cfg(feature = "atproto")]
pub use members::*;
pub(crate) use package_account::*;
pub(crate) use package_params::*;
pub(crate) use package_server::*;
pub use permissions::*;
#[cfg(feature = "qrcode")]
pub use qrcode::*;
pub use redirect_package::*;
pub use render_package::*;
pub use run_wasm::*;
pub use runtimes::*;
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
			.register_type::<Runtimes>()
			.register_type::<Check>()
			.register_type::<RenderPackage>()
			.register_type::<Schema>()
			.register_type::<Compile>()
			.register_type::<Pull>()
			.register_type::<Branches>()
			.register_type::<MergeBranch>()
			.register_type::<Release>()
			.register_type::<Publish>()
			.register_type::<Prune>()
			.register_type::<RedirectPackage>()
			.register_type::<Verify>()
			.register_type::<Diff>()
			.register_type::<ConceptDiff>()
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
		// a group's members and roles, and a person's groups: atproto's own
		#[cfg(feature = "atproto")]
		app.register_type::<MembersList>()
			.register_type::<MembersAdd>()
			.register_type::<MembersRemove>()
			.register_type::<MembersInvite>()
			.register_type::<MembersRequests>()
			.register_type::<MembersDeny>()
			.register_type::<GroupsCreate>()
			.register_type::<GroupsList>()
			.register_type::<GroupsInvites>()
			.register_type::<GroupsJoin>()
			.register_type::<GroupsLeave>()
			.register_type::<GroupsPolicy>()
			.register_type::<GroupsMove>()
			.register_type::<RolesList>()
			.register_type::<RolesSet>()
			.register_type::<RolesRemove>()
			.register_type::<RolesGrant>()
			.register_type::<RulesList>()
			.register_type::<RulesAdd>()
			.register_type::<RulesRemove>();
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
