use super::*;
#[cfg(feature = "tui")]
use crate::formats::RealtimeParsePlugin;
#[cfg(feature = "tui")]
use crate::style::ResolveStylesSet;
use beet_core::prelude::PostParseTree;
use beet_core::prelude::*;
use bevy::ecs::component::Mutable;
#[allow(unused)]
use bevy::ecs::schedule::common_conditions;

/// The single plugin a live, interactive terminal runtime adds: the charcell
/// render pipeline ([`CharcellPlugin`]) with per-frame repaint
/// ([`RealtimeParsePlugin`]), the reactive document chain
/// ([`DocumentUiPlugin`]) and what a page needs to be used
/// ([`SurfaceInputPlugin`]), driven by each terminal's bytes bridged to bevy's
/// input messages.
///
/// Each surface owns its own [`Pointer`] (required by [`Terminal`]), so input
/// routes per surface and many can coexist (one per SSH session).
#[cfg(feature = "tui")]
#[derive(Default)]
pub struct CharcellTuiPlugin;

#[cfg(feature = "tui")]
impl Plugin for CharcellTuiPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(
			CharcellPlugin,
			RealtimeParsePlugin,
			crate::prelude::DocumentUiPlugin,
			crate::prelude::SurfaceInputPlugin,
		)>()
		// terminal bytes to bevy input, before InputPlugin consumes the messages
		// this frame so `ButtonInput` reflects them immediately.
		.add_systems(
			PreUpdate,
			terminal_input_bridge.before(bevy::input::InputSystems),
		)
		// SIGWINCH-equivalent: poll the real tty size and resize stdio buffers.
		.add_systems(PreUpdate, resize_stdio_buffers)
		.add_systems(Update, exit_on_ctrl_c);
	}
}

/// The terminal's surfaces: the shared [`SurfaceLayoutPlugin`] with each
/// charcell buffer synced and painted, and under `tui` a live terminal's
/// output.
#[derive(Default)]
pub struct CharcellPlugin;

impl Plugin for CharcellPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<SurfaceLayoutPlugin>()
			.add_plugins((
				// paint per buffer type; each only acts on entities carrying its
				// own buffer component, so registering both is harmless.
				paint_plugin::<DoubleBuffer>,
				paint_plugin::<FlexBuffer>,
			))
			.add_systems(
				PostParseTree,
				(sync_surface::<DoubleBuffer>, sync_surface::<FlexBuffer>)
					.in_set(SyncSurfaceSet),
			)
			.configure_sets(
				PostParseTree,
				CharcellRenderSet.after(SurfaceLayoutSet),
			);

		// a picture with a form in cells draws itself, so it has its box
		// before the cascade and is never rasterized
		app.add_systems(
			PostParseTree,
			attach_cell_drawings
				.after(SyncSurfaceSet)
				.after(crate::style::DrawSet)
				.before(SvgRasterSet)
				.before(crate::style::ResolveStylesSet),
		);

		// Terminal output: render the diffed buffer, overlay kitty rasters,
		// flush, restore on exit. Input is bridged to bevy by
		// `CharcellTuiPlugin` (the live runtime), not here.
		// `KittyGraphicsSupport` is a per-surface component (each terminal detects
		// its own client's capability), not a global resource; the terminal hosts
		// insert it (a `StdioTerminal` from the env, an SSH session from its pty).
		// an inline svg's raster, beside the `<img>`s' and before the cascade
		// for the same reason, in a set whatever derives an svg's elements
		// orders before
		#[cfg(feature = "tui")]
		app.add_systems(
			PostParseTree,
			attach_svgs
				.run_if(svgs_may_have_changed)
				.in_set(SvgRasterSet)
				.after(attach_kitty_images)
				.before(render_image_errors),
		);
		#[cfg(feature = "tui")]
		app.init_resource::<KittyPlacements>()
			// a surface's placements are per-terminal state in a resource, so they
			// leave with their terminal rather than with its entity.
			.add_observer(clear_kitty_placements)
			// before the cascade so the `graphics` state (and the block box it
			// selects) resolves the same frame the raster attaches — no
			// one-frame alt-text flash.
			.add_systems(
				PostParseTree,
				(
					revisit_changed_images,
					attach_kitty_images,
					render_image_errors,
				)
					.chain()
					.before(ResolveStylesSet),
			)
			.register_type::<crate::prelude::Title>()
			.add_message::<crate::prelude::CopyToClipboard>()
			.add_systems(
				PostParseTree,
				(
					render_terminal,
					place_kitty_images,
					// reflect each surface's `<title>` onto its terminal title bar
					// before the flush carries its bytes to stdout: collect the
					// per-surface title, then write a changed one.
					collect_terminal_titles,
					flush_terminal_titles,
					// write any pending OSC-52 clipboard copies before the flush.
					flush_clipboard,
					flush_terminals,
					restore_terminals
						.run_if(common_conditions::on_message::<AppExit>),
				)
					.chain()
					.after(paint_nodes::<DoubleBuffer>)
					.in_set(CharcellRenderSet),
			);

		// transient toasts (the clipboard-copy confirmation `flush_clipboard`
		// pops) plus their self-despawn timer. The widget set installs this
		// too; repeated here (idempotently) so a charcell runtime that runs
		// without the widget set can still copy and expire the toast.
		#[cfg(all(feature = "tui", feature = "template"))]
		app.install_types::<crate::prelude::ToastPlugin>();
	}
}

impl SurfaceExtent for DoubleBuffer {
	fn extent(&self) -> UVec2 { self.size() }
}

impl SurfaceExtent for FlexBuffer {
	fn extent(&self) -> UVec2 { self.size() }
}

/// Register the charcell paint for buffer type `B` in the [`PostParseTree`]
/// schedule's [`CharcellRenderSet`].
fn paint_plugin<B: Component<Mutability = Mutable> + AsBuffer>(app: &mut App) {
	app.add_systems(PostParseTree, paint_nodes::<B>.in_set(CharcellRenderSet));
}

/// [`PostParseTree`] set containing charcell paint, terminal render, and flush.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct CharcellRenderSet;
