//! The plugin every surface installs: its size synced, its tree styled,
//! decorated, measured and laid out before its own paint.
use super::*;
use crate::prelude::MediaViewport;
use crate::prelude::Medium;
use crate::style::DrawSet;
use crate::style::ResolveStylesSet;
use crate::style::StylePlugin;
use beet_core::prelude::PostParseTree;
use beet_core::prelude::*;

/// The cascade, decorations and layout every surface runs, a terminal's
/// cells or a panel's pixels: each root carrying [`SurfaceMetrics`] has its
/// size synced in [`SyncSurfaceSet`], its tree styled and decorated, then
/// measured and laid out in [`SurfaceLayoutSet`] before its own paint. A frame
/// in which nothing it shows moved does none of it ([`SurfaceChanges`]).
#[derive(Default)]
pub struct SurfaceLayoutPlugin;

impl Plugin for SurfaceLayoutPlugin {
	fn build(&self, app: &mut App) {
		#[cfg(feature = "views")]
		app.install_types::<crate::prelude::ViewPlugin>();
		app.install_types::<StylePlugin>()
			.register_type::<crate::prelude::ScrollPosition>()
			.register_type::<MediaViewport>()
			.register_type::<Medium>()
			.register_type::<SurfaceMetrics>()
			.register_type::<SurfaceSize>()
			.register_type::<TextMeasure>()
			.register_type::<IntrinsicAspect>()
			.add_message::<ContentReflowed>()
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
					SyncSurfaceSet.before(DrawSet).before(ResolveStylesSet),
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
					.run_if(surfaces_changed)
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

/// [`PostParseTree`] set between the layout and the paint, for content fitted
/// to the width it was laid out at, which nothing before the layout knows: a
/// text diagram's art, a [`CellDrawing`]. A system here that changes how many
/// rows its content takes writes [`ContentReflowed`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct SurfaceReflowSet;

/// Content fitted in [`SurfaceReflowSet`] takes other rows than the layout
/// gave it, so the layout settles again beneath them before the paint.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Message)]
pub struct ContentReflowed;

/// Measures and lays out again, so the paint reads rects that hold what was
/// fitted in [`SurfaceReflowSet`].
fn settle_layout(world: &mut World) -> Result {
	world.run_system_cached::<(), _, _>(measure_nodes)?;
	world.run_system_cached::<(), _, _>(layout_nodes)?;
	Ok(())
}

/// Register the `prepare → measure → layout` pipeline every surface root runs
/// in the [`PostParseTree`] schedule's [`SurfaceLayoutSet`], whatever it
/// paints into.
fn layout_plugin(app: &mut App) {
	#[cfg(feature = "serde")]
	app.register_type::<RevealClaims>();
	app.add_systems(
		PostParseTree,
		(
			(prepare_charcell_tree, measure_nodes, layout_nodes)
				.chain()
				.run_if(surfaces_changed),
			// the rects settle again beneath content that took other rows
			// than they gave it
			settle_layout.run_if(on_message::<ContentReflowed>),
			// re-clamp scroll offsets against the freshly laid-out geometry before
			// paint reads them to translate descendants.
			clamp_scroll_positions.run_if(surfaces_changed),
		)
			.chain()
			.in_set(SurfaceLayoutSet),
	);
	app.configure_sets(
		PostParseTree,
		SurfaceReflowSet
			.after(layout_nodes)
			.before(settle_layout)
			.in_set(SurfaceLayoutSet),
	);
	#[cfg(feature = "mermaid")]
	app.add_systems(PostParseTree, fit_text_diagrams.in_set(SurfaceReflowSet));
	// focus, and a claim where the surface reveals them, pulls its element into
	// view, against this frame's fresh rects and before the clamp settles the
	// offset it writes.
	#[cfg(feature = "serde")]
	app.add_systems(
		PostParseTree,
		(scroll_into_view, scroll_to_element)
			.chain()
			.after(layout_nodes)
			.before(clamp_scroll_positions)
			.in_set(SurfaceLayoutSet),
	);
}
