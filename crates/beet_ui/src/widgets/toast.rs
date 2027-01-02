//! A transient [`Toast`] overlay: a styled box that floats above all page
//! content for a moment then despawns itself.
//!
//! Popped imperatively with [`Toast::show`] (eg "Copied to clipboard" after a
//! clipboard write). The overlay paints on top via [`toast_style`]'s
//! [`Position::Fixed`] + high z-index, and a [`DespawnAfter`] timer removes it
//! after [`Toast::DURATION`]. A screen reader says one as it pops, in the
//! [`ToastRegion`] its surface holds.
//!
//! What must not go by itself, ie work that was not saved, is a [`Notice`].
use crate::prelude::*;
use crate::style::material::*;
use crate::style::properties::*;
use crate::style::*;
use beet_core::prelude::*;

/// A transient overlay box showing a short message, painted above all page
/// content and self-despawning after [`Toast::DURATION`].
///
/// A marker on a `<div>` styled by [`toast_style`] and queryable, so
/// [`show`](Self::show) keeps at most one toast per surface.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Element = Element::new("div"))]
pub struct Toast;

/// Where a surface's toasts pop, one a screen reader speaks out of: a reader
/// says what is added to a `status` it already knows of, and may say nothing
/// of one that arrives with its words in it, so the surface's host places one
/// ahead of any toast. A surface without one, ie a terminal, pops them itself.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Element = Element::new("div"))]
pub struct ToastRegion;

impl ToastRegion {
	/// The region, for the host of a surface to hold.
	pub fn bundle() -> impl Bundle {
		(Self, Attribute::bundle("role", "status"))
	}

	/// The region `surface` holds.
	fn of(
		surface: Entity,
		children: &Query<&Children>,
		regions: &Query<(), With<Self>>,
	) -> Option<Entity> {
		children
			.get(surface)
			.ok()?
			.iter()
			.find(|child| regions.contains(*child))
	}
}

impl Toast {
	/// How long a toast lingers before [`despawn_after`] removes it.
	pub const DURATION: Duration = Duration::from_secs(2);

	/// How long a toast offering an action lingers, long enough to reach it.
	pub const ACTION_DURATION: Duration = Duration::from_secs(8);

	/// Pop a toast under `surface` as [`show`](Self::show) does, offering
	/// `action` beside its message, ie an undo button, for
	/// [`ACTION_DURATION`](Self::ACTION_DURATION).
	pub fn show_with(
		commands: &mut Commands,
		surface: Entity,
		message: impl Into<String>,
		action: impl Bundle,
	) {
		commands.run_system_cached_with(despawn_toasts, surface);
		let toast = commands
			.spawn((
				Toast,
				toast_style(),
				DespawnAfter::new(Self::ACTION_DURATION),
				children![Value::str(message.into()), action],
			))
			.id();
		commands.run_system_cached_with(place_toast, (surface, toast));
	}

	/// Pop a toast under `surface` (the buffer-root host carrying the
	/// `DoubleBuffer`), replacing any toast already there so only one shows at a
	/// time. The toast spawns as a child of `surface`, so its overlay paints over
	/// the surface's other children, and despawns after [`DURATION`].
	pub fn show(
		commands: &mut Commands,
		surface: Entity,
		message: impl Into<String>,
	) {
		// clear the surface's existing toast first, so the next show replaces it
		// rather than stacking a second.
		commands.run_system_cached_with(despawn_toasts, surface);
		let toast = commands
			.spawn((
				Toast,
				toast_style(),
				DespawnAfter::new(Self::DURATION),
				children![Value::str(message.into())],
			))
			.id();
		commands.run_system_cached_with(place_toast, (surface, toast));
	}

	/// Say `message` on `surface`, of something its user didn't do themselves:
	/// a line of the toast already there, ie one offering an undo, which it
	/// takes no place of, else a toast of its own for as long as one offering
	/// an action ([`ACTION_DURATION`](Self::ACTION_DURATION)).
	pub fn tell(
		commands: &mut Commands,
		surface: Entity,
		message: impl Into<String>,
	) {
		commands.run_system_cached_with(tell_toast, (surface, message.into()));
	}

	/// Pop a toast under `surface` as [`show`](Self::show) does, saying
	/// something went wrong: it lingers long enough to read
	/// ([`ACTION_DURATION`](Self::ACTION_DURATION)) and is an `alert`, so a
	/// screen reader says it at once.
	pub fn alert(
		commands: &mut Commands,
		surface: Entity,
		message: impl Into<String>,
	) {
		commands.run_system_cached_with(despawn_toasts, surface);
		commands.spawn((
			ChildOf(surface),
			Toast,
			toast_style(),
			DespawnAfter::new(Self::ACTION_DURATION),
			Attribute::bundle("role", "alert"),
			children![Value::str(message.into())],
		));
	}
}

/// A message over the page that waits for something in place of a time, ie for
/// an edit to be saved or its user to close it: despawned by whatever showed
/// it, and by no [`Toast`] shown since. Those of a surface share one box, one
/// above another, so none covers another.
#[derive(Debug, Default, Clone, Component)]
#[require(Element = Element::new("div"))]
pub struct Notice;

/// The box holding a surface's [`Notice`]s, there while it has any.
#[derive(Debug, Component)]
#[require(Element = Element::new("div"))]
struct NoticeBox;

impl Notice {
	/// Show `notice` on `surface` until it is despawned: its markers and what
	/// it holds.
	pub fn show(commands: &mut Commands, surface: Entity, notice: impl Bundle) {
		let notice = commands.spawn((Self, notice)).id();
		commands.queue(move |world: &mut World| {
			let held = world
				.query_filtered::<(Entity, &ChildOf), With<NoticeBox>>()
				.iter(world)
				.find(|(_, parent)| parent.parent() == surface)
				.map(|(entity, _)| entity);
			let container = match held {
				Some(container) => container,
				// its surface may be gone by now
				None if world.get_entity(surface).is_err() => {
					world.despawn(notice);
					return;
				}
				None => world
					.spawn((
						ChildOf(surface),
						NoticeBox,
						overlay_style((
							style::properties::InsetLeft,
							Length::Rem(1.),
						)),
					))
					.id(),
			};
			world.entity_mut(notice).insert(ChildOf(container));
		});
	}

	/// Observer: the last of a surface's notices takes its box with it.
	fn closed(
		ev: On<Remove<Self>>,
		parents: Query<&ChildOf>,
		mut commands: Commands,
	) {
		let Ok(container) = parents.get(ev.event_target()).map(ChildOf::parent)
		else {
			return;
		};
		// counted once the notice has left it
		commands.queue(move |world: &mut World| {
			if let Ok(container) = world.get_entity_mut(container)
				&& container.contains::<NoticeBox>()
				&& !container.contains::<Children>()
			{
				container.despawn();
			}
		});
	}
}

/// The toast's overlay style, at the viewport's bottom right.
fn toast_style() -> impl Bundle {
	overlay_style((style::properties::InsetRight, Length::Rem(1.)))
}

/// The style of a box over all page content, what a runtime itself says: fixed
/// to the bottom of the viewport at `side` and lifted above the page (the
/// z-index clears the `.select-dropdown`'s 1000), on the inverse-surface palette
/// MD3 reserves for snackbars.
pub(super) fn overlay_style(side: impl IntoDeclaration) -> impl Bundle {
	inline_class![
		(style::properties::PositionProp, Position::Fixed),
		(style::properties::InsetBottom, Length::Rem(1.)),
		side,
		(style::properties::ZIndexProp, 1100),
		Declaration::token(
			style::properties::BackgroundColor,
			colors::InverseSurface
		),
		Declaration::token(
			style::properties::ForegroundColor,
			colors::InverseOnSurface
		),
		Declaration::token(ShapeProps, geometry::ShapeExtraSmall),
		Declaration::token(TypographyProps, typography::BodyMedium),
		(style::properties::Padding, Spacing {
			top: Length::Rem(0.5),
			bottom: Length::Rem(0.5),
			left: Length::Rem(1.),
			right: Length::Rem(1.),
		}),
	]
}

/// Say a message in the [`Toast`] of a surface, else in one of its own.
fn tell_toast(
	In((surface, message)): In<(Entity, String)>,
	mut commands: Commands,
	children: Query<&Children>,
	regions: Query<(), With<ToastRegion>>,
	toasts: Query<(), With<Toast>>,
) {
	let line = (Element::new("div"), children![Value::str(message)]);
	match toasts_of(surface, &children, &regions, &toasts).next() {
		Some(toast) => {
			commands.entity(toast).with_child(line);
		}
		None => {
			let toast = commands
				.spawn((
					Toast,
					toast_style(),
					DespawnAfter::new(Toast::ACTION_DURATION),
					children![line],
				))
				.id();
			commands.run_system_cached_with(place_toast, (surface, toast));
		}
	}
}

/// Every [`Toast`] of `surface`, in its [`ToastRegion`] or not.
fn toasts_of(
	surface: Entity,
	children: &Query<&Children>,
	regions: &Query<(), With<ToastRegion>>,
	toasts: &Query<(), With<Toast>>,
) -> impl Iterator<Item = Entity> {
	let region = ToastRegion::of(surface, children, regions);
	[Some(surface), region]
		.into_iter()
		.flatten()
		.filter_map(|parent| children.get(parent).ok())
		.flat_map(Children::iter)
		.filter(|child| toasts.contains(*child))
		.collect::<Vec<_>>()
		.into_iter()
}

/// Despawn every existing [`Toast`] of `surface`, in its [`ToastRegion`] or
/// not, so a fresh toast is the only one on that surface.
fn despawn_toasts(
	surface: In<Entity>,
	mut commands: Commands,
	children: Query<&Children>,
	regions: Query<(), With<ToastRegion>>,
	toasts: Query<(), With<Toast>>,
) {
	for toast in toasts_of(*surface, &children, &regions, &toasts) {
		commands.entity(toast).despawn();
	}
}

/// Pop `toast` in the [`ToastRegion`] of `surface`, else on the surface
/// itself.
fn place_toast(
	In((surface, toast)): In<(Entity, Entity)>,
	mut commands: Commands,
	children: Query<&Children>,
	regions: Query<(), With<ToastRegion>>,
) {
	let parent =
		ToastRegion::of(surface, &children, &regions).unwrap_or(surface);
	commands.entity(toast).insert(ChildOf(parent));
}

/// Registers the [`Toast`] component as a name-resolved tag, the
/// [`despawn_after`] lifecycle system that expires shown toasts and the box of
/// a surface's [`Notice`]s.
#[derive(Default)]
pub struct ToastPlugin;

impl Plugin for ToastPlugin {
	fn build(&self, app: &mut App) {
		// the widget set installs this on every target, including a world with no
		// time source (an authoring/test `ui_world`), where there is nothing to
		// tick and `Res<Time>` would otherwise fail parameter validation.
		app.register_type::<Toast>()
			.register_type::<ToastRegion>()
			.add_message::<RequestFrame>()
			.add_observer(Notice::closed)
			.add_systems(Update, despawn_after.run_if(resource_exists::<Time>));
	}
}

#[cfg(all(test, feature = "tui"))]
mod test {
	use super::*;
	use crate::style::material::MaterialStylePlugin;
	use bevy::math::UVec2;

	/// Render `content` into a `size` buffer with the charcell pipeline and the
	/// material rules active (so the toast's tokens resolve and paint), returning
	/// the painted [`Buffer`] for cell inspection.
	fn toast_buffer(size: UVec2, content: impl Bundle) -> Buffer {
		let mut world =
			(CharcellPlugin, MaterialStylePlugin::default()).into_world();
		let root = world
			.spawn((Buffer::new(size).into_double_buffer(), content))
			.id();
		world.run_schedule(PostParseTree);
		world
			.entity_mut(root)
			.take::<DoubleBuffer>()
			.unwrap()
			.into_buffer()
	}

	/// The (col, row) of the first cell of `needle` in a plain frame.
	fn cell_of(frame: &str, needle: char) -> (usize, usize) {
		for (row, line) in frame.lines().enumerate() {
			if let Some(col) = line.find(needle) {
				return (col, row);
			}
		}
		panic!("'{needle}' not found in frame:\n{frame}");
	}

	/// A [`Toast`] carrying `message` as its child text, styled by
	/// [`toast_style`], ready to spawn under a buffer root.
	fn toast(message: &str) -> impl Bundle {
		(Toast, toast_style(), children![Value::str(message)])
	}

	/// A toast paints its message text.
	#[beet_core::test]
	fn renders_message() {
		toast_buffer(UVec2::new(30, 6), toast("Saved"))
			.render_plain()
			.xpect_contains("Saved");
	}

	/// The toast box carries its overlay fill: every painted glyph cell sits on
	/// the toast's inverse-surface background, not a bare cell.
	#[beet_core::test]
	fn box_has_overlay_background() {
		let buffer = toast_buffer(UVec2::new(30, 6), toast("Hi"));
		buffer
			.iter_cells()
			.filter(|(_, cell)| cell.symbol_str() != " ")
			.all(|(_, cell)| cell.style.background.is_some())
			.xpect_true();
	}

	/// The toast floats low and to the right, not in normal flow at the top: the
	/// page text keeps the first row while the fixed toast sits in the
	/// bottom-right region of the viewport.
	#[beet_core::test]
	fn floats_bottom_right_off_flow() {
		let buffer = toast_buffer(UVec2::new(20, 8), children![
			rsx! { <div>"page"</div> },
			toast("T")
		]);
		let frame = buffer.render_plain();
		let (page_col, page_row) = cell_of(&frame, 'p');
		let (toast_col, toast_row) = cell_of(&frame, 'T');
		// page stays at the top-left in flow
		page_row.xpect_eq(0);
		page_col.xpect_eq(0);
		// the toast floats below the page (bottom region) and to the right
		(toast_row > page_row).xpect_true();
		(toast_row >= 4).xpect_true();
		(toast_col > 10).xpect_true();
	}

	/// Stacking: a toast overlapping the in-flow page wins the cells it covers,
	/// since its `Position::Fixed` lifts it into a high-z stacking context above
	/// the page. Proven by the painted cell carrying the toast's inverse-surface
	/// fill rather than the page's surface fill.
	#[beet_core::test]
	fn paints_on_top_of_page_content() {
		let buffer = toast_buffer(UVec2::new(16, 6), children![
			rsx! { <div class="page">"page"</div> },
			toast("X")
		]);
		// the toast glyph paints over the page ...
		let (toast_pos, toast_cell) = buffer
			.iter_cells()
			.find(|(_, cell)| cell.symbol_str() == "X")
			.expect("toast glyph painted");
		toast_cell.symbol_str().xpect_eq("X");
		let toast_bg = toast_cell.style.background.expect("toast fill");
		// the page's fill differs, so the covered cell is the overlay's
		let page_bg = buffer
			.iter_cells()
			.find(|(pos, cell)| {
				*pos != toast_pos && cell.style.background.is_some()
			})
			.and_then(|(_, cell)| cell.style.background);
		(page_bg.is_some() && page_bg != Some(toast_bg)).xpect_true();
	}

	/// How many `Toast` children `surface` currently has.
	fn toast_count(world: &mut World, surface: Entity) -> usize {
		world
			.query_filtered::<&ChildOf, With<Toast>>()
			.iter(world)
			.filter(|child_of| child_of.parent() == surface)
			.count()
	}

	/// Queue a `Toast::show` onto `world` and apply it.
	fn show(world: &mut World, surface: Entity, message: &'static str) {
		world.commands().queue(move |world: &mut World| {
			Toast::show(&mut world.commands(), surface, message)
		});
		world.flush();
	}

	/// `Toast::show` spawns exactly one toast under a surface, and a second
	/// `show` replaces it, keeping a single toast per surface.
	#[beet_core::test]
	fn show_keeps_one_toast_per_surface() {
		let mut world = CharcellPlugin::world();
		let surface = world.spawn_empty().id();

		show(&mut world, surface, "first");
		toast_count(&mut world, surface).xpect_eq(1);

		// a second show replaces the first: still exactly one
		show(&mut world, surface, "second");
		toast_count(&mut world, surface).xpect_eq(1);
	}

	/// A toast pops in the region its surface holds, which a screen reader
	/// speaks out of, and the next takes its place there. What went wrong is
	/// an `alert` of its own, so beside it.
	#[beet_core::test]
	fn pops_in_the_surfaces_region() {
		let mut world = CharcellPlugin::world();
		let surface = world.spawn(children![ToastRegion::bundle()]).id();
		let region = world.get::<Children>(surface).unwrap()[0];
		show(&mut world, surface, "first");
		show(&mut world, surface, "second");
		toast_count(&mut world, region).xpect_eq(1);
		toast_count(&mut world, surface).xpect_eq(0);

		world.commands().queue(move |world: &mut World| {
			Toast::alert(&mut world.commands(), surface, "Not saved")
		});
		world.flush();
		toast_count(&mut world, region).xpect_eq(0);
		toast_count(&mut world, surface).xpect_eq(1);
	}

	/// A shown toast despawns once its [`Toast::DURATION`] elapses.
	#[beet_core::test]
	fn shown_toast_self_despawns() {
		let mut world = CharcellPlugin::world();
		world.init_resource::<Time>();
		let surface = world.spawn_empty().id();
		show(&mut world, surface, "bye");
		let advance = |world: &mut World, delta: Duration| {
			world.resource_mut::<Time>().advance_by(delta);
			world.run_system_cached(despawn_after).unwrap();
		};
		// alive just before the duration
		advance(&mut world, Toast::DURATION - Duration::from_millis(1));
		toast_count(&mut world, surface).xpect_eq(1);
		// despawned once it elapses
		advance(&mut world, Duration::from_millis(2));
		toast_count(&mut world, surface).xpect_eq(0);
	}
}

/// The widget set, not one renderer, owns the toast lifecycle.
#[cfg(all(test, feature = "scene"))]
mod widget_set_test {
	use super::*;

	/// Notices share a box that no toast takes away, gone with the last.
	#[beet_core::test]
	fn notices_outlast_toasts() {
		let mut world = world_ext::ui_world();
		let surface = world.spawn_empty().id();
		for words in ["one", "two"] {
			Notice::show(&mut world.commands(), surface, children![
				Value::str(words)
			]);
		}
		Toast::show(&mut world.commands(), surface, "Saved");
		world.flush();
		let boxes = |world: &mut World| {
			world
				.query_once::<(&NoticeBox, &Children)>()
				.into_iter()
				.map(|(_, notices)| notices.to_vec())
				.collect::<Vec<_>>()
		};
		let [notices] = boxes(&mut world).try_into().unwrap();
		world.query_once::<&DespawnAfter>().len().xpect_eq(1);
		world.despawn(notices[0]);
		world.flush();
		boxes(&mut world).xpect_eq(vec![vec![notices[1]]]);
		world.despawn(notices[1]);
		world.flush();
		boxes(&mut world).xpect_empty();
	}

	/// A toast shown on a plain UI world (no terminal renderer) still expires,
	/// because [`ToastPlugin`] is installed by the widget set rather than by the
	/// charcell renderer that happens to pop toasts today.
	#[beet_core::test]
	fn default_widget_set_expires_a_toast() {
		let mut world = world_ext::ui_world();
		world.init_resource::<Time>();
		let surface = world.spawn_empty().id();
		world.commands().queue(move |world: &mut World| {
			Toast::show(&mut world.commands(), surface, "hi")
		});
		world.flush();
		world
			.query_filtered::<(), With<Toast>>()
			.iter(&world)
			.count()
			.xpect_eq(1);
		world.resource_mut::<Time>().advance_by(Toast::DURATION);
		world.update_local();
		world
			.query_filtered::<(), With<Toast>>()
			.iter(&world)
			.count()
			.xpect_eq(0);
	}
}
