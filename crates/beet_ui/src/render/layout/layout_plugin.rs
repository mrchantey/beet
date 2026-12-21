//! The plugin every surface installs: its size synced, its tree styled,
//! decorated, measured and laid out before its own paint.
use super::*;
use crate::prelude::MediaViewport;
use crate::prelude::Medium;
use crate::style::DiagramSet;
use crate::style::ResolveStylesSet;
use crate::style::StylePlugin;
use beet_core::prelude::PostParseTree;
use beet_core::prelude::*;

/// The cascade, decorations and layout every surface runs, a terminal's
/// cells or a panel's pixels: each root carrying [`SurfaceMetrics`] has its
/// size synced in [`SyncSurfaceSet`], its tree styled and decorated, then
/// measured and laid out in [`SurfaceLayoutSet`] before its own paint.
#[derive(Default)]
pub struct SurfaceLayoutPlugin;

impl Plugin for SurfaceLayoutPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<StylePlugin>()
			.register_type::<crate::prelude::ScrollPosition>()
			.register_type::<MediaViewport>()
			.register_type::<Medium>()
			.register_type::<SurfaceMetrics>()
			.register_type::<SurfaceSize>()
			.register_type::<TextMeasure>()
			.register_type::<IntrinsicAspect>()
			.add_plugins(layout_plugin)
			// a surface's size reaches `MediaViewport` before the cascade reads
			// it (and before `resolve_styles`'s `Changed` trigger scans it this
			// frame), and before the diagram passes read the surface for their
			// sink; decorations run after styles resolve, and only while a
			// surface exists to paint them, so an html render pays nothing for
			// them; the layout after both decorations and the style transitions
			// it reads displayed values from
			.configure_sets(
				PostParseTree,
				(
					SyncSurfaceSet.before(DiagramSet).before(ResolveStylesSet),
					DecorateSet
						.after(ResolveStylesSet)
						.run_if(any_with_component::<SurfaceMetrics>),
					SurfaceLayoutSet
						.after(DecorateSet)
						.after(crate::style::AnimateStylesSet)
						.run_if(any_with_component::<SurfaceMetrics>),
				),
			)
			// post-resolve decorations the layout and every paint read
			.add_systems(
				PostParseTree,
				(
					apply_hyperlinks,
					apply_markers,
					apply_color_swatches,
					apply_table_vertical_borders,
					apply_disclosure,
				)
					.in_set(DecorateSet),
			);
	}
}

/// Mirror each surface buffer's size onto its [`SurfaceSize`] and the
/// [`MediaViewport`] width-gated media rules resolve against
/// ([`SurfaceMetrics::media_px`]). `set_if_neq`, so paint's per-frame buffer
/// writes never dirty the cascade, only a real resize fires
/// `Changed<MediaViewport>`, which `resolve_styles` picks up to re-cascade the
/// surface's tree, ahead of which this is ordered.
pub(crate) fn sync_surface<B: Component + SurfaceExtent>(
	mut buffers: Query<(
		&B,
		&SurfaceMetrics,
		&mut SurfaceSize,
		&mut MediaViewport,
	)>,
) {
	for (buffer, metrics, mut size, mut viewport) in buffers.iter_mut() {
		size.set_if_neq(SurfaceSize(buffer.extent()));
		let media = metrics.media_px(buffer.extent());
		viewport.set_if_neq(MediaViewport::new(media.x, media.y));
	}
}

/// [`PostParseTree`] set writing each surface's [`SurfaceSize`] and
/// [`MediaViewport`] from its buffer, before the cascade.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct SyncSurfaceSet;

/// [`PostParseTree`] set laying out every surface root's tree, after styles
/// resolve and before any surface paints.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct SurfaceLayoutSet;

/// [`PostParseTree`] set for post-resolve structural decorations: list/quote
/// markers and hyperlinks, run only while a surface (any root carrying
/// [`SurfaceMetrics`]) exists. A natural extension point, add
/// your own [`Marker`]-inserting systems here.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct DecorateSet;

/// Register the `prepare → measure → layout` pipeline every surface root runs
/// in the [`PostParseTree`] schedule's [`SurfaceLayoutSet`], whatever it
/// paints into.
fn layout_plugin(app: &mut App) {
	app.add_systems(
		PostParseTree,
		(
			prepare_charcell_tree,
			measure_nodes,
			layout_nodes,
			// a text diagram's art fits the columns layout gave it, the rects
			// settling again beneath its new rows
			#[cfg(feature = "mermaid")]
			reflow_diagrams,
			// re-clamp scroll offsets against the freshly laid-out geometry before
			// paint reads them to translate descendants.
			clamp_scroll_positions,
		)
			.chain()
			.in_set(SurfaceLayoutSet),
	);
	// keyboard focus pulls its element into view, against this frame's fresh
	// rects and before the clamp settles the offset it writes.
	#[cfg(feature = "keyboard")]
	app.add_systems(
		PostParseTree,
		scroll_focus_into_view
			.after(layout_nodes)
			.before(clamp_scroll_positions)
			.in_set(SurfaceLayoutSet),
	);
}
