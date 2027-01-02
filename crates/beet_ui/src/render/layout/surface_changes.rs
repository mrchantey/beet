//! Whether anything a surface shows has moved since its last frame, so one
//! showing a still page decorates, lays out and paints nothing.
use super::*;
#[cfg(feature = "keyboard")]
use crate::input::Focus;
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;
use beet_net::prelude::RecordParamsFault;
use beet_net::prelude::RecordParamsStale;
use bevy::ecs::entity_disabling::Disabled;
use bevy::ecs::system::SystemParam;

/// The filter of whether anything an `<svg>` is drawn from changed: a node of its
/// tree, its looks or a theme, or `$own`, what a surface drawing one reads of its
/// own. One flat [`Or`], since another nested in it is compiled again.
#[cfg(any(feature = "pixel", feature = "tui"))]
macro_rules! svg_source_changed {
	($($own:ty),*) => {
		Or<(
			Changed<Element>,
			Changed<Value>,
			Changed<Children>,
			Changed<InlineTokens>,
			Changed<Classes>,
			Changed<ElementStateMap>,
			Changed<RuleSet>,
			Changed<ThemeTones>,
			Changed<UserDefaults>,
			$($own,)*
		)>
	};
}
#[cfg(any(feature = "pixel", feature = "tui"))]
pub(crate) use svg_source_changed;

/// Every component the decorations, the layout and a surface's paint read,
/// each written only where it differs, so a page that stops changing settles.
///
/// A query of those passes that reads another component adds it here, else its
/// change alone never reaches the surface.
#[derive(SystemParam)]
pub struct SurfaceChanges<'w, 's> {
	/// The tree: what is in it, in what order, and what of it renders. Naming
	/// [`Disabled`] and [`Prefab`] reads the entities they hide.
	tree: Query<
		'w,
		's,
		(),
		Or<(
			Changed<Element>,
			Changed<Children>,
			Changed<Portal>,
			Changed<Attributes>,
			Changed<Attribute>,
			Changed<Value>,
			Changed<Classes>,
			Changed<ElementStateMap>,
			Added<NotRendered>,
			Added<Disabled>,
			Added<Prefab>,
		)>,
	>,
	/// What the cascade resolved, and the rules a list's marker reads.
	styles: Query<
		'w,
		's,
		(),
		Or<(
			Changed<RuleSet>,
			Changed<VisualStyle>,
			Changed<VisualTransition>,
			Changed<LayoutStyle>,
			Changed<BoxStyle>,
			Changed<PositionStyle>,
			Changed<ScrollbarStyle>,
		)>,
	>,
	/// What a node draws beside its text, a view's subject included, and where
	/// it is scrolled to.
	content: Query<
		'w,
		's,
		(),
		Or<(
			Changed<Hyperlink>,
			Changed<Marker>,
			Changed<KittyImage>,
			Changed<CellDrawing>,
			Changed<CellEdit>,
			Changed<TextCaret>,
			Changed<IntrinsicAspect>,
			Changed<ScrollPosition>,
			Changed<PixelFrame>,
			Changed<CellGrid>,
			Changed<SubjectRef>,
		)>,
	>,
	/// What marks an element bound to a record.
	records: Query<
		'w,
		's,
		(),
		Or<(
			Changed<RecordFailure>,
			Changed<RecordParamsFault>,
			Changed<RowMark>,
			Changed<UnsavedRecord>,
			Changed<RecordParamsStale>,
		)>,
	>,
	/// The surfaces, and what the layout gave each node.
	surfaces: Query<
		'w,
		's,
		(),
		Or<(
			Changed<SurfaceSize>,
			Changed<SurfaceMetrics>,
			Changed<TextMeasure>,
			Changed<IntrinsicSize>,
			Changed<LayoutRect>,
			Changed<InlineRects>,
		)>,
	>,
	#[cfg(feature = "keyboard")]
	focused: Query<'w, 's, (), Changed<Focus>>,
	#[cfg(feature = "keyboard")]
	unfocused: RemovedComponents<'w, 's, Focus>,
	/// What is typed over a number, shown in its place.
	#[cfg(feature = "keyboard")]
	drafted: Query<'w, 's, (), Changed<NumberDraft>>,
	#[cfg(feature = "keyboard")]
	undrafted: RemovedComponents<'w, 's, NumberDraft>,
	#[cfg(feature = "pixel")]
	drawings: Query<'w, 's, (), Changed<SvgDrawing>>,
	removed: (
		RemovedComponents<'w, 's, Element>,
		RemovedComponents<'w, 's, Children>,
		RemovedComponents<'w, 's, Portal>,
		RemovedComponents<'w, 's, Attributes>,
		RemovedComponents<'w, 's, Value>,
		RemovedComponents<'w, 's, Classes>,
		RemovedComponents<'w, 's, ElementStateMap>,
		RemovedComponents<'w, 's, NotRendered>,
		RemovedComponents<'w, 's, Disabled>,
		RemovedComponents<'w, 's, Prefab>,
	),
	undrawn: (
		RemovedComponents<'w, 's, RuleSet>,
		RemovedComponents<'w, 's, VisualTransition>,
		RemovedComponents<'w, 's, Hyperlink>,
		RemovedComponents<'w, 's, Marker>,
		RemovedComponents<'w, 's, KittyImage>,
		RemovedComponents<'w, 's, CellDrawing>,
		RemovedComponents<'w, 's, CellEdit>,
		RemovedComponents<'w, 's, IntrinsicAspect>,
		RemovedComponents<'w, 's, PixelFrame>,
		RemovedComponents<'w, 's, CellGrid>,
		RemovedComponents<'w, 's, SubjectRef>,
		RemovedComponents<'w, 's, TextCaret>,
	),
	unmarked: (
		RemovedComponents<'w, 's, RecordFailure>,
		RemovedComponents<'w, 's, RecordParamsFault>,
		RemovedComponents<'w, 's, RowMark>,
		RemovedComponents<'w, 's, UnsavedRecord>,
		RemovedComponents<'w, 's, RecordParamsStale>,
	),
}

/// Drains each reader of a tuple, whether any held a removal.
macro_rules! any_removed {
	($readers:expr, $($index:tt)*) => {
		[$($readers.$index.read().count() > 0),*].contains(&true)
	};
}

/// Run condition: something a surface shows moved since this last ran.
///
/// A pass's own writes count, so the frame after a change runs once more and
/// finds nothing to write.
pub(crate) fn surfaces_changed(mut changes: SurfaceChanges) -> bool {
	// every reader drained, or a removal would outlive the frame it is read in
	let removed = [
		any_removed!(changes.removed, 0 1 2 3 4 5 6 7 8 9),
		any_removed!(changes.undrawn, 0 1 2 3 4 5 6 7 8 9 10 11),
		any_removed!(changes.unmarked, 0 1 2 3 4),
		#[cfg(feature = "keyboard")]
		(changes.unfocused.read().count() > 0),
		#[cfg(feature = "keyboard")]
		(changes.undrafted.read().count() > 0),
	]
	.contains(&true);
	#[cfg(feature = "keyboard")]
	let removed =
		removed || !changes.focused.is_empty() || !changes.drafted.is_empty();
	#[cfg(feature = "pixel")]
	let removed = removed || !changes.drawings.is_empty();
	removed
		|| !changes.tree.is_empty()
		|| !changes.styles.is_empty()
		|| !changes.content.is_empty()
		|| !changes.records.is_empty()
		|| !changes.surfaces.is_empty()
}
