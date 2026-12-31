//! The reactive transcript widget: a window's [`ThreadRecords`] rendered as a
//! scrollable list of posts, one row entity a loaded post, each its own
//! [`Record`].

use crate::prelude::*;
use beet_core::prelude::*;
// `ScrollPosition` is beet_ui's renderer-agnostic type; pin it explicitly so it wins
// over bevy's same-named ui type (reached via `beet_core::prelude` under
// `bevy_default`). The rest of beet_ui's prelude arrives via `crate::prelude`.
use beet_ui::prelude::RenderTreeQuery;
use beet_ui::prelude::ScrollPosition;
// styling for the transcript: an `inline_class!` per role keeps the rule colocated
// with the widget.
use beet_ui::prelude::Declaration;
use beet_ui::prelude::inline_class;
use beet_ui::prelude::material::colors;
use beet_ui::prelude::style;
use std::collections::BTreeMap;

// ═══════════════════════════════════════════════════════════════════════
// ThreadView: the reactive chat widget
// ═══════════════════════════════════════════════════════════════════════

/// A reactive view of a window, rendering its [`ThreadRecords`] as a scrollable
/// list of posts: one row entity a loaded post, in [`PostId`] order, each
/// carrying its own [`Record`] `{author, kind, status, text}` that the row's
/// fields bind to by ancestry. A change writes the documents of the posts that
/// changed and nothing else ([`ThreadRecords::changed_since`]), so streaming a
/// token costs one document however long the thread is, and a row keeps its
/// entity while its post streams.
///
/// Scrolled near its oldest row, the view reads the window's older posts
/// ([`ThreadStore::read_older`]), keeping the reader's place.
///
/// Host-agnostic content, not a host: spawn it under any render surface (a
/// charcell terminal host, a web page) and bind it to its window with an
/// [`ThreadRef`] relationship. A marker, so the bound window lives in the
/// relationship, not a stored field. From markup the view is the tag and its
/// binding a spread on the same entity, so the same view serves a local terminal
/// and a per-connection server surface alike:
///
/// ```rsx
/// <Thread bx:ref="thread" {Sequence}>..</Thread>
/// <ThreadView {ThreadRef($entity:thread)}/>
/// ```
///
/// A page each surface has its own of, and so its own view, scroll and
/// composer, is a [`PrefabPage`](beet_router::prelude::PrefabPage) whose
/// window is a [`PageWindow`]: its rows are drawn as the window's records
/// land, so a page rendered once, ie an http `GET`, holds them.
///
/// Oldest first by default, a chat read downward to its tail.
/// [`newest_first`](Self::newest_first) turns it over, a feed: the newest
/// post on top, the follow pinned to the top and older posts read in near the
/// bottom, `<ThreadView newest_first=true {ThreadRef($entity:feed)}/>`.
///
/// A message is drawn as the markdown it is ([`Prose`]), and a tool call and
/// its output each fold to a line naming the tool, opened by a click.
///
/// Log posts render as dividers, a join naming its actor. The view reads
/// what is shown ([`ThreadRecords::shown`]): an edited post shows its new
/// body and that it was edited, a deleted one that it was, with no body, and
/// neither log is a row of its own. A view whose page also holds a composer
/// of its window ([`CreatePostForm`]) is bound to it: the composer's actor's
/// own posts carry `edit` and `delete`, which the composer acts on, and an
/// unanswered [`Choice`] carries a button an option, the click answering it
/// as that actor ([`Chosen`]). With no composer, ie on a page rendered once,
/// a choice lists its options and is answered from another window.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
#[require(ThreadRows)]
#[component(on_add = thread_view_on_add)]
pub struct ThreadView {
	/// Draw the newest post first, ie a feed, rather than the oldest.
	#[reflect(default)]
	pub newest_first: bool,
}

impl ThreadView {
	/// A view bound to `thread`, oldest first. Its scroll container is
	/// attached in `on_add`, so the bundle works both as a direct spawn and
	/// as a markup spread.
	pub fn new(thread: Entity) -> impl Bundle {
		(Self::default(), ThreadRef(thread))
	}

	/// A view bound to `thread`, newest first.
	pub fn newest_first(thread: Entity) -> impl Bundle {
		(Self { newest_first: true }, ThreadRef(thread))
	}
}

/// A [`ThreadView`]'s rows: the row entity of each loaded post, and the
/// window and revision of its records the view last drew.
#[derive(Debug, Default, Component)]
pub struct ThreadRows {
	/// The window drawn and the thread it was on, so a view bound to another
	/// window, or to a window that joined another thread than it opened,
	/// draws it afresh.
	window: Option<(Entity, ThreadId)>,
	/// The revision of the window's records last drawn.
	read: Revision,
	/// The row entity of each loaded post.
	rows: BTreeMap<PostId, Entity>,
	/// The controls of each row that carries them ([`RowControls`]).
	controls: BTreeMap<PostId, Entity>,
}

impl ThreadRows {
	/// The row entity of `post`, if the view drew it.
	pub fn row(&self, post: PostId) -> Option<Entity> {
		self.rows.get(&post).copied()
	}
}

/// One row of a [`ThreadView`], the post it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub struct ThreadRow(pub PostId);

/// Merge the scroll container onto the view when a [`ThreadView`] is added,
/// so the view *is* the scrolling transcript its rows are children of.
fn thread_view_on_add(mut world: DeferredWorld, cx: HookContext) {
	// All styling goes through the cascade (`inline_class!`): `resolve_styles`
	// rebuilds `LayoutStyle`/`BoxStyle` from the cascade for every node of a
	// styled tree, so a set component would be clobbered.
	world.commands().entity(cx.entity).insert(rsx! {
		<div {(
			ThreadScroll::default(),
			ScrollPosition::default(),
			transcript_style(),
		)}/>
	});
}

/// The scrolling transcript: a padded column that grows to fill its host, scrolls
/// on overflow, and spaces messages apart.
fn transcript_style() -> OnSpawn {
	inline_class![
		(style::properties::DisplayProp, style::Display::Flex),
		(
			style::properties::FlexDirectionProp,
			style::Direction::Vertical
		),
		(style::properties::FlexGrowProp, 1_f32),
		(style::properties::OverflowYProp, style::Overflow::Auto),
		(style::properties::RowGapProp, style::Length::Rem(1.)),
		(
			style::properties::Padding,
			style::Spacing::all(style::Length::Rem(1.))
		),
	]
}

/// Marks a [`ThreadView`]'s transcript container, and carries the follow state
/// `follow_thread_scroll` uses to keep the latest post in view and a scrolled
/// up reader's place.
#[derive(Debug, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ThreadScroll {
	/// Whether the transcript tails the latest post. On by default, off while
	/// the reader has scrolled up, back on when they return to the bottom.
	following: bool,
	/// Frames of pinning left to apply, counted down as the follow re-asserts
	/// itself over the frames the new rows take to lay out.
	pending_follow: u8,
	/// Frames left to hold a scrolled up reader's place while older rows
	/// land above it and lay out.
	keep_place: u8,
	/// The scrollable extent last seen, so growing content is not mistaken for
	/// the reader scrolling.
	last_max: i32,
	/// The container that extent is of, which changes hands as a transcript
	/// outgrows its host.
	last_scroller: Option<Entity>,
}

impl Default for ThreadScroll {
	fn default() -> Self {
		Self {
			following: true,
			pending_follow: 0,
			keep_place: 0,
			last_max: 0,
			last_scroller: None,
		}
	}
}

/// The document of the row showing `view`, a post of `records` as shown:
/// `{author, label, kind, status, text}`, `label` the author line, which
/// says when the post was edited, or a tool row's fold line, and `kind` the
/// row's display role ([`row_kind`]). `offered` where the row offers a
/// choice's options as buttons, so its text leaves them out.
fn row_document(
	records: &ThreadRecords,
	view: &AuthoredPost,
	offered: bool,
) -> Record {
	let status = view.post.status().as_str();
	let edited = records.was_edited(view.post.id()) && !view.post.is_deleted();
	let label = match (RowShape::of(view.post), edited) {
		(RowShape::Fold, _) => fold_label(records, view.post),
		(_, true) => format!("{} (edited)", view.actor.name()),
		(_, false) => view.actor.name().to_string(),
	};
	Record::inline(Value::Map(
		[
			("author".into(), Value::new(view.actor.name())),
			("label".into(), Value::new(label)),
			("kind".into(), Value::new(row_kind(view))),
			("status".into(), Value::new(status)),
			("text".into(), Value::new(row_text(view, offered))),
		]
		.into_iter()
		.collect(),
	))
}

/// How a row is laid out, its post's kind's, which a post never changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowShape {
	/// A log, as a divider.
	Divider,
	/// A message, as markdown ([`Prose`]).
	Prose,
	/// A tool call or its output, folded to its label.
	Fold,
	/// Anything else, its text as written.
	Plain,
}

impl RowShape {
	fn of(post: &Post) -> Self {
		match post.kind() {
			kind if kind.is_log() => Self::Divider,
			PostKind::Text => Self::Prose,
			PostKind::ToolCall | PostKind::ToolOutput => Self::Fold,
			_ => Self::Plain,
		}
	}
}

/// The line a tool row folds to: a call its tool's name, an output its
/// call's, where the records hold it.
fn fold_label(records: &ThreadRecords, post: &Post) -> String {
	let name = |post: &Post| match post.as_agent_post() {
		Some(AgentPost::FunctionCall(call)) => Some(call.name().to_string()),
		_ => None,
	};
	match post.kind() {
		PostKind::ToolOutput => post
			.subject()
			.and_then(|call| records.post(call))
			.and_then(name)
			.map(|name| format!("{name} output"))
			.unwrap_or_else(|| "tool output".into()),
		_ => name(post).unwrap_or_else(|| "tool call".into()),
	}
}

/// Build one post row of `shape` from its document: a role-accented block
/// holding the author label and the post body, each bound through a
/// [`FieldRef`] to the row's own document, so streamed text re-syncs in
/// place, a [`Prose`] body drawn again as its text changes. Styling is keyed
/// on the row's `kind` (`system`/`user`/`agent`/`error`), which a post never
/// changes, so each speaker reads distinctly.
fn post_row(record: &Record, shape: RowShape) -> OnSpawn {
	let field = |name: &str| record_field(record, name).to_string();
	let (label, kind, text) = (field("label"), field("kind"), field("text"));
	// each seeded with its value at build time so a new row paints on the
	// first frame, bound so a change re-syncs in place
	match shape {
		RowShape::Divider => OnSpawn::insert(rsx! {
			<div {divider_style()}>{(Value::new(text), FieldRef::new("text"))}</div>
		}),
		RowShape::Prose => OnSpawn::insert(rsx! {
			<div {message_block(&kind)}>
				<div {author_label(&kind)}>{(Value::new(label), FieldRef::new("label"))}</div>
				<div {(prose_text(), Prose::new(text))}/>
			</div>
		}),
		RowShape::Fold => OnSpawn::insert(rsx! {
			<details {message_block(&kind)}>
				<summary {fold_style()}>{(Value::new(label), FieldRef::new("label"))}</summary>
				<div {body_text()}>{(Value::new(text), FieldRef::new("text"))}</div>
			</details>
		}),
		RowShape::Plain => OnSpawn::insert(rsx! {
			<div {message_block(&kind)}>
				<div {author_label(&kind)}>{(Value::new(label), FieldRef::new("label"))}</div>
				<div {body_text()}>{(Value::new(text), FieldRef::new("text"))}</div>
			</div>
		}),
	}
}

/// The text of `record`'s field `name`, empty where it holds none.
fn record_field<'a>(record: &'a Record, name: &str) -> &'a str {
	record
		.value
		.get(name)
		.and_then(|value| value.as_str().ok())
		.unwrap_or_default()
}

/// A log post: a dim, centered rule, ie an actor joining.
fn divider_style() -> OnSpawn {
	inline_class![
		(style::properties::TextAlignProp, style::TextAlign::Center),
		Declaration::token(style::properties::ForegroundColor, colors::Outline),
	]
}

/// The block wrapping one message: a role-tinted left accent bar with the body
/// padded off it (inter-message spacing is the scroll container's `row-gap`).
/// Each arm declares its own accent, so the roles resolve to distinct rules.
fn message_block(kind: &str) -> OnSpawn {
	match kind {
		"user" => inline_class![
			(style::properties::BorderLeftWidth, style::Length::Rem(1.)),
			Declaration::token(
				style::properties::BorderColorProp,
				colors::Primary
			),
			(style::properties::Padding, block_padding()),
		],
		"error" => inline_class![
			(style::properties::BorderLeftWidth, style::Length::Rem(1.)),
			Declaration::token(
				style::properties::BorderColorProp,
				colors::Error
			),
			(style::properties::Padding, block_padding()),
		],
		"system" | "developer" => inline_class![
			(style::properties::BorderLeftWidth, style::Length::Rem(1.)),
			Declaration::token(
				style::properties::BorderColorProp,
				colors::Outline
			),
			(style::properties::Padding, block_padding()),
		],
		// agent and any unknown role
		_ => inline_class![
			(style::properties::BorderLeftWidth, style::Length::Rem(1.)),
			Declaration::token(
				style::properties::BorderColorProp,
				colors::Tertiary
			),
			(style::properties::Padding, block_padding()),
		],
	}
}

/// Left padding holding a message's text off its accent bar, shared by every
/// [`message_block`] arm.
fn block_padding() -> style::Spacing {
	style::Spacing {
		left: style::Length::Rem(1.),
		..Default::default()
	}
}

/// The author label line: bold and tinted by role.
fn author_label(kind: &str) -> OnSpawn {
	match kind {
		"user" => inline_class![
			(style::properties::FontWeightProp, style::FontWeight::Bold),
			Declaration::token(
				style::properties::ForegroundColor,
				colors::Primary
			),
		],
		"error" => inline_class![
			(style::properties::FontWeightProp, style::FontWeight::Bold),
			Declaration::token(
				style::properties::ForegroundColor,
				colors::Error
			),
		],
		"system" | "developer" => inline_class![
			(style::properties::FontWeightProp, style::FontWeight::Bold),
			Declaration::token(
				style::properties::ForegroundColor,
				colors::Outline
			),
		],
		_ => inline_class![
			(style::properties::FontWeightProp, style::FontWeight::Bold),
			Declaration::token(
				style::properties::ForegroundColor,
				colors::Tertiary
			),
		],
	}
}

/// A tool row's line: dim, since what was said matters more than how.
fn fold_style() -> OnSpawn {
	inline_class![Declaration::token(
		style::properties::ForegroundColor,
		colors::Outline
	)]
}

/// A message drawn as markdown: long words wrap, its blocks its own.
fn prose_text() -> OnSpawn {
	inline_class![
		(
			style::properties::WordBreakProp,
			style::WordBreak::BreakWord
		),
		Declaration::token(
			style::properties::ForegroundColor,
			colors::OnSurface
		),
	]
}

/// The message body: wraps long lines and preserves authored newlines.
fn body_text() -> impl Bundle {
	inline_class![
		(
			style::properties::WhiteSpaceProp,
			style::WhiteSpace::PreWrap
		),
		(
			style::properties::WordBreakProp,
			style::WordBreak::BreakWord
		),
		Declaration::token(
			style::properties::ForegroundColor,
			colors::OnSurface
		),
	]
}

// ═══════════════════════════════════════════════════════════════════════
// Rows: ThreadRecords -> one Document a post
// ═══════════════════════════════════════════════════════════════════════

/// Draw what changed in each view's window since the view last looked
/// ([`ThreadRowsDraw::draw`]).
pub(crate) fn sync_thread_rows(
	mut draw: ThreadRowsDraw,
	views: Query<Entity, With<ThreadView>>,
) {
	for view in views.iter() {
		draw.draw(view);
	}
}

impl ThreadView {
	/// Draw the rows of every view of the window `window` now, as its
	/// records land from an open or a join, so a page rendered before the
	/// next frame, ie an http `GET`'s, holds them.
	pub(crate) fn draw_views_of(world: &mut World, window: Entity) {
		world.with_state::<(ThreadRowsDraw, Query<&ThreadRefs>), _>(
			|(mut draw, items)| {
				for item in
					items.get(window).into_iter().flat_map(|items| items.iter())
				{
					draw.draw(item);
				}
			},
		);
	}
}

/// The one drawing of a [`ThreadView`]'s rows, run each frame and as a
/// window's records land.
#[derive(SystemParam)]
pub(crate) struct ThreadRowsDraw<'w, 's> {
	commands: Commands<'w, 's>,
	windows: Query<'w, 's, (&'static Thread, &'static ThreadRecords)>,
	composers: ViewComposer<'w, 's>,
	views: Query<
		'w,
		's,
		(
			&'static ThreadView,
			&'static ThreadRef,
			&'static mut ThreadRows,
			Option<&'static mut ThreadScroll>,
		),
	>,
	documents: Query<'w, 's, &'static mut Record, With<ThreadRow>>,
}

impl ThreadRowsDraw<'_, '_> {
	/// Draw what changed in the window of `view`, if it is a view, since it
	/// last looked: a changed post's row has its [`Record`] written from
	/// the post as shown, a new post gets a row in [`PostId`] order, and
	/// nothing else is touched; an `edited` or `deleted` log gets none, the
	/// post it names showing the change, nor does reasoning its provider
	/// kept the words of. A row the view's composer may
	/// change carries its controls while it may. A view bound to another
	/// window draws it afresh.
	fn draw(&mut self, view: Entity) {
		let Self {
			commands,
			windows,
			composers,
			views,
			documents,
		} = self;
		let Ok((thread_view, thread_ref, mut rows, mut thread_scroll)) =
			views.get_mut(view)
		else {
			return;
		};
		let window = thread_ref.thread();
		let Ok((thread, records)) = windows.get(window) else {
			return;
		};
		if rows.window != Some((window, thread.id())) {
			for row in core::mem::take(&mut rows.rows).into_values() {
				commands.entity(row).despawn();
			}
			rows.controls.clear();
			rows.window = Some((window, thread.id()));
			rows.read = Revision::default();
		}
		if rows.read == records.revision() {
			return;
		}
		let since = core::mem::replace(&mut rows.read, records.revision());
		// the actor whose posts carry controls, its composer's
		let editor = composers
			.of(view, window)
			.and_then(|form| records.author(form.actor.as_ref()).ok());
		let mut spawned = Vec::new();
		let mut controlled = Vec::new();
		// an answer changes the row of the choice it answers
		let changed = records
			.changed_since(since)
			.filter(|(_, change)| change.post_after(since))
			.flat_map(|(id, _)| {
				let choice = records
					.post(id)
					.filter(|post| post.kind() == &PostKind::Chosen)
					.and_then(Post::subject);
				[Some(id), choice].into_iter().flatten()
			})
			.collect::<std::collections::BTreeSet<_>>();
		for id in changed {
			let Some(post) = records.authored(id) else {
				continue;
			};
			if matches!(post.kind(), PostKind::Edited | PostKind::Deleted)
				|| post.is_untold()
			{
				continue;
			}
			let shown = records.shown(id..=id);
			let shown = AuthoredPost::new(&shown[0], post.actor);
			let controls = editor.as_ref().and_then(|editor| {
				match post.post.log::<Choice>() {
					Some(choice) => records
						.chosen(id)
						.is_none()
						.then_some(RowControls::Choose(choice.options)),
					None => post
						.check_change(editor, thread.id())
						.is_ok()
						.then_some(RowControls::Change {
							edit: post.kind() == &PostKind::Text,
						}),
				}
			});
			let offered = matches!(controls, Some(RowControls::Choose(_)));
			let document = row_document(records, &shown, offered);
			controlled.push((id, controls));
			match rows.rows.get(&id).copied() {
				Some(row) => {
					let Ok(mut existing) = documents.get_mut(row) else {
						continue;
					};
					if existing.set_if_neq(document.clone())
						&& RowShape::of(post.post) == RowShape::Prose
					{
						commands.queue(move |world: &mut World| {
							let text = record_field(&document, "text");
							Prose::set_beneath(world, row, text);
						});
					}
				}
				None => spawned.push((id, document, RowShape::of(post.post))),
			}
		}
		// a row landing above one already drawn shifts what a scrolled
		// reader sees: an older one oldest first, a newer one newest first
		let newest_first = thread_view.newest_first;
		let lands_above = |id: PostId| match newest_first {
			false => {
				rows.rows.keys().next_back().is_some_and(|last| id < *last)
			}
			true => rows.rows.keys().next().is_some_and(|first| id > *first),
		};
		if spawned.iter().any(|(id, ..)| lands_above(*id))
			&& let Some(thread_scroll) = thread_scroll.as_mut()
		{
			thread_scroll.keep_place = FOLLOW_FRAMES;
		}
		// each row's successor is placed first: the newer row oldest first,
		// the older row newest first
		match newest_first {
			false => spawned.sort_by_key(|(id, ..)| core::cmp::Reverse(*id)),
			true => spawned.sort_by_key(|(id, ..)| *id),
		}
		for (id, document, shape) in spawned {
			let next = match newest_first {
				false => rows
					.rows
					.range((
						core::ops::Bound::Excluded(id),
						core::ops::Bound::Unbounded,
					))
					.next(),
				true => rows.rows.range(..id).next_back(),
			}
			.map(|(_, row)| *row);
			let row = commands
				.spawn((ThreadRow(id), post_row(&document, shape), document))
				.id();
			rows.rows.insert(id, row);
			commands.queue(move |world: &mut World| {
				place_row(world, view, row, next);
			});
		}
		// controls follow whether the composer may change the post, added
		// once the row's own content is in place
		for (id, controls) in controlled {
			match (controls, rows.controls.get(&id).copied()) {
				(Some(controls), None) => {
					let Some(row) = rows.row(id) else {
						continue;
					};
					let entity = commands.spawn_empty().id();
					rows.controls.insert(id, entity);
					commands.queue(move |world: &mut World| {
						if world.get_entity(row).is_ok()
							&& let Ok(mut entity) = world.get_entity_mut(entity)
						{
							entity.insert((ChildOf(row), controls.into_row()));
						}
					});
				}
				(None, Some(entity)) => {
					rows.controls.remove(&id);
					commands.entity(entity).try_despawn();
				}
				_ => {}
			}
		}
	}
}

/// What a row's composer may do to its post.
#[derive(Debug, Clone)]
enum RowControls {
	/// `delete` it, and `edit` it, a text post alone, since the composer
	/// takes text.
	Change {
		/// Whether it is a text post.
		edit: bool,
	},
	/// Answer the choice it puts, a button an option.
	Choose(Vec<ChoiceOption>),
}

impl RowControls {
	/// The controls as a row of buttons.
	fn into_row(self) -> OnSpawn {
		let delete = || {
			rsx! {
				<button type="button" {(control_style(), OnSpawn::observe(delete_on_click))}>"delete"</button>
			}
		};
		match self {
			Self::Change { edit: true } => OnSpawn::insert(rsx! {
				<div {controls_style()}>
					<button type="button" {(control_style(), OnSpawn::observe(edit_on_click))}>"edit"</button>
					{delete()}
				</div>
			}),
			Self::Change { edit: false } => OnSpawn::insert(rsx! {
				<div {controls_style()}>{delete()}</div>
			}),
			Self::Choose(options) => {
				let options = options
					.into_iter()
					.map(|option| {
						let label = option.label;
						rsx! {
							<button type="button" {(OfferedOption(option.id), OnSpawn::observe(choose_on_click))}>{label}</button>
						}
					})
					.collect::<Vec<_>>();
				OnSpawn::insert(rsx! {
					<div {controls_style()}>{options}</div>
				})
			}
		}
	}
}

/// The option of a [`Choice`] a button answers with, by its id.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
pub struct OfferedOption(pub SmolStr);

/// A row's controls: a gapped row of small buttons.
fn controls_style() -> OnSpawn {
	inline_class![
		(style::properties::DisplayProp, style::Display::Flex),
		(
			style::properties::FlexDirectionProp,
			style::Direction::Horizontal
		),
		(style::properties::ColumnGapProp, style::Length::Rem(1.)),
		(style::properties::FlexWrapProp, style::FlexWrap::Wrap),
	]
}

/// A row's control: dim until focused, beside the post it changes.
fn control_style() -> OnSpawn {
	inline_class![Declaration::token(
		style::properties::ForegroundColor,
		colors::Outline
	),]
}

/// Place `row` among `view`'s children before its successor `next`, else
/// last.
fn place_row(
	world: &mut World,
	view: Entity,
	row: Entity,
	next: Option<Entity>,
) {
	let index = next.and_then(|next| {
		world.get::<Children>(view).and_then(|children| {
			children.iter().position(|child| child == next)
		})
	});
	let Ok(mut view) = world.get_entity_mut(view) else {
		return;
	};
	match index {
		Some(index) => view.insert_children(index, &[row]),
		None => view.add_child(row),
	};
}

/// Read a window's older posts once a view of it is scrolled near its oldest
/// row, the reader not tailing the latest: one read at a time a window
/// ([`ReadingOlder`]), and none while the rows of the last are still landing,
/// before the view has drawn them and held the reader's place.
pub(crate) fn read_older_on_scroll(
	mut commands: Commands,
	views: Query<(Entity, &ThreadView, &ThreadRef, &ThreadScroll, &ThreadRows)>,
	windows: Query<
		&ThreadRecords,
		(
			Or<(With<ThreadStore>, With<TabWindow>)>,
			Without<ReadingOlder>,
		),
	>,
	tree: RenderTreeQuery,
	scrolls: Query<&ScrollPosition>,
) {
	for (view, thread_view, thread_ref, thread_scroll, rows) in views.iter() {
		let window = thread_ref.thread();
		if thread_scroll.keep_place > 0
			|| !windows.get(window).is_ok_and(|records| {
				records.has_older() && records.revision() == rows.read
			}) {
			continue;
		}
		// the innermost container with somewhere to scroll, as the follow
		// finds it
		let near_oldest = !thread_scroll.following
			&& tree
				.iter_ancestors_inclusive(view)
				.filter_map(|entity| scrolls.get(entity).ok())
				.find(|scroll| scroll.max.y > 0)
				.is_some_and(|scroll| match thread_view.newest_first {
					false => scroll.offset.y <= READ_OLDER_WITHIN,
					true => scroll.offset.y >= scroll.max.y - READ_OLDER_WITHIN,
				});
		if near_oldest {
			commands.entity(window).insert(ReadingOlder);
			commands.trigger(AskThread {
				window,
				asker: view,
				actor: None,
				request: ThreadRequest::ReadOlder,
			});
		}
	}
}

/// Observer: a window whose older posts were read may be asked again.
pub(crate) fn read_older_answered(
	ev: On<ThreadAnswer>,
	mut commands: Commands,
) -> Result {
	if ev.request != ThreadRequest::ReadOlder {
		return Ok(());
	}
	commands.entity(ev.window).try_remove::<ReadingOlder>();
	match &ev.refused {
		Some(refused) => bevybail!("older posts were not read: {refused}"),
		None => Ok(()),
	}
}

/// How near its oldest end, in cells, a view's scroll reads older posts.
const READ_OLDER_WITHIN: i32 = 2;

/// Marks a window reading its older posts, so a view asks once at a time.
#[derive(Debug, Default, Clone, Copy, Component)]
pub struct ReadingOlder;

/// Follow-on-append: when a [`ThreadView`]'s rows change (a post was added
/// or grew) *or* its rows spawn in, arm a follow, then for the next
/// few frames pin every scroll container showing the transcript to its tail,
/// the bottom or for a [`newest_first`](ThreadView::newest_first) view the
/// top, by parking its offset past that end. `clamp_scroll_positions` re-clamps that
/// to the true max against the laid-out content.
///
/// The follow spans frames rather than landing in one because the geometry
/// trails the content: rows spawn, then lay
/// out and clamp, so a container's extent only reflects them afterwards. It can
/// even change hands in that window, since a transcript that outgrows its host
/// takes over the scrolling from the host's scrollport. Pinning the whole path
/// for a few frames follows the tail whichever container ends up owning it, and
/// each container simply clamps to its own bottom.
///
/// A reader who scrolls up is left there from that frame on, a reply still
/// streaming or not, until they scroll back to the tail. Growing content
/// leaves an offset where it was, at the end of the extent last seen, so one
/// short of that extent is the reader's doing and never the content's, as long
/// as it is of the container it was seen on. Rows landing
/// above such a reader, older posts read in, grow the extent above them, and
/// the follow moves the reader's offset by that growth, so the rows they were
/// reading stay put.
pub(crate) fn follow_thread_scroll(
	views: Query<(Entity, &ThreadView, Ref<ThreadRows>, Option<Ref<Children>>)>,
	children: Query<&Children>,
	// the transcript and every container it renders inside, innermost first:
	// ancestry is visual, so a router page reaches the surface scrollport
	// hosting it across its transclusion, the walk the charcell wheel/key
	// scrolling uses to resolve its container.
	tree: RenderTreeQuery,
	mut transcripts: Query<&mut ThreadScroll>,
	mut scrolls: Query<&mut ScrollPosition>,
) {
	for (view, thread_view, drawn, rows) in views.iter() {
		// the transcript container is the view entity itself (the `<div>` merges
		// onto it on insert) or a descendant carrying `ThreadScroll`.
		let Some(transcript) = std::iter::once(view)
			.chain(children.iter_descendants(view))
			.find(|entity| transcripts.contains(*entity))
		else {
			continue;
		};
		let path = tree
			.iter_ancestors_inclusive(transcript)
			.collect::<Vec<_>>();
		// the innermost container with somewhere to scroll owns the reader's
		// position; with nothing scrollable yet there is nothing to follow.
		let scroller = path
			.iter()
			.filter_map(|entity| {
				scrolls.get(*entity).ok().map(|scroll| (*entity, *scroll))
			})
			.find(|(_, scroll)| scroll.max.y > 0);
		let max = scroller.map(|(_, scroll)| scroll.max.y).unwrap_or_default();
		// the tail is the bottom oldest first, the top newest first
		let at_tail =
			scroller.is_none_or(|(_, scroll)| match thread_view.newest_first {
				false => scroll.at_bottom(),
				true => scroll.offset.y <= 0,
			});
		let new_content =
			drawn.is_changed() || rows.is_some_and(|rows| rows.is_changed());
		let Ok(mut thread_scroll) = transcripts.get_mut(transcript) else {
			continue;
		};
		// the reader's own scroll, read whatever the content is doing
		let left_tail = scroller.is_some_and(|(entity, scroll)| {
			thread_scroll.last_scroller == Some(entity)
				&& match thread_view.newest_first {
					false => scroll.offset.y < max.min(thread_scroll.last_max),
					true => scroll.offset.y > 0,
				}
		});
		thread_scroll.last_scroller = scroller.map(|(entity, _)| entity);
		if at_tail {
			thread_scroll.following = true;
		} else if left_tail {
			thread_scroll.following = false;
			thread_scroll.pending_follow = 0;
		}
		// rows landed above a reader who scrolled up: move them by the growth
		if !thread_scroll.following && thread_scroll.keep_place > 0 {
			thread_scroll.keep_place -= 1;
			let grown = max - thread_scroll.last_max;
			if grown != 0
				&& let Some(mut scroll) = path
					.iter()
					.find(|entity| {
						scrolls
							.get(**entity)
							.is_ok_and(|scroll| scroll.max.y > 0)
					})
					.and_then(|entity| scrolls.get_mut(*entity).ok())
			{
				scroll.offset.y += grown;
			}
			thread_scroll.last_max = max;
			continue;
		}
		// new posts, or rows still laying out (the extent is still moving, and
		// which container scrolls can change hands as the transcript outgrows
		// its host), so re-assert the pin
		if thread_scroll.following
			&& (new_content || max != thread_scroll.last_max)
		{
			thread_scroll.pending_follow = FOLLOW_FRAMES;
		}
		thread_scroll.last_max = max;
		if thread_scroll.pending_follow == 0 {
			continue;
		}
		thread_scroll.pending_follow -= 1;
		// `clamp_scroll_positions` settles each of these to its own tail
		let tail = match thread_view.newest_first {
			false => ScrollPosition::END,
			true => ScrollPosition::START,
		};
		for entity in path {
			if let Ok(mut scroll) = scrolls.get_mut(entity) {
				scroll.offset.y = tail;
			}
		}
	}
}

/// How many frames a follow keeps pinning: enough to outlast the row spawn, the
/// layout pass and the clamp that gives the containers their extent.
const FOLLOW_FRAMES: u8 = 4;

/// The text a row shows: a log post as a divider line, a join, a voice
/// flip and a reconnect naming their actor, a change of model naming both, a choice its question and
/// options, which it leaves out where they are `offered` as buttons, an
/// answer the option chosen, a compaction how far it covers,
/// never its text, and any other kind by its name, and any other post as its
/// body.
fn row_text(view: &AuthoredPost, offered: bool) -> String {
	if view.post.is_deleted() {
		return "(deleted)".to_string();
	}
	if view.post.is_unsaid() {
		return "(interrupted)".to_string();
	}
	if SessionOpened::opens(view.post) {
		return format!("── {} joined ──", view.actor.name());
	}
	match view.post.kind() {
		PostKind::VoiceOpened => {
			return format!("── {} turned voice on ──", view.actor.name());
		}
		PostKind::VoiceClosed => {
			return format!("── {} turned voice off ──", view.actor.name());
		}
		PostKind::VoiceReconnecting => {
			return format!(
				"── {} is catching up, reconnecting ──",
				view.actor.name()
			);
		}
		PostKind::ModelChanged => {
			if let Some(change) = view.post.log::<ModelChanged>() {
				return format!(
					"── {} declined, {} answers instead ──",
					change.from, change.to
				);
			}
		}
		PostKind::Choice => {
			if let Some(choice) = view.post.log::<Choice>() {
				let options = choice
					.options
					.iter()
					.map(|option| option.label.as_str())
					.collect::<Vec<_>>()
					.join(" | ");
				let details = choice
					.details
					.map(|details| format!("\n{details}"))
					.unwrap_or_default();
				let options = match offered {
					true => String::new(),
					false => format!(" [{options}]"),
				};
				return format!(
					"── {} asks: {}{options} ──{details}",
					view.actor.name(),
					choice.question
				);
			}
		}
		PostKind::Chosen => {
			if let Some(chosen) = view.post.log::<Chosen>() {
				return format!(
					"── {} chose {} ──",
					view.actor.name(),
					chosen.option
				);
			}
		}
		_ => {}
	}
	if view.post.kind() == &PostKind::Compaction {
		let through = view
			.post
			.subject()
			.map(|subject| {
				format!(" up to {}", subject.created().format_iso8601_mins())
			})
			.unwrap_or_default();
		return format!(
			"── {} summarised the conversation{through} ──",
			view.actor.name()
		);
	}
	if view.post.is_log() {
		return format!("── {} ──", view.post.kind());
	}
	view.post.to_string()
}

/// The row kind of a log post, which [`post_row`] renders as a divider.
const LOG_ROW: &str = "log";

/// The display role of a post, used by [`post_row`] for styling: a log post
/// renders as [`LOG_ROW`], an error post as `error`, otherwise it follows the
/// authoring actor's kind.
fn row_kind(view: &AuthoredPost) -> &'static str {
	match view.post.kind() {
		kind if kind.is_log() => return LOG_ROW,
		PostKind::Error => return "error",
		_ => {}
	}
	match view.actor.kind() {
		ThreadActorKind::System => "system",
		ThreadActorKind::Developer => "developer",
		ThreadActorKind::User => "user",
		ThreadActorKind::Agent => "agent",
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::ui::test_ext;
	use beet_core::prelude::*;
	use beet_scene::prelude::*;
	use beet_ui::prelude::*;
	use bevy::math::UVec2;

	/// A log post's row is a divider in its own words, beside the posts of
	/// the conversation, a compaction saying how far it covers and never its
	/// text.
	#[beet_core::test]
	fn log_posts_are_dividers() {
		let mut records = ThreadRecords::new();
		let thread = ThreadId::now();
		let user = records.insert_actor(ThreadActor::user());
		records.upsert_post(AgentPost::new_text(
			user.clone(),
			thread,
			"hello",
			PostStatus::Completed,
		));
		records.join(thread, [user], &default()).unwrap();
		let hello = records.posts()[0].id();
		records.insert_actor(ThreadActor::agent());
		records.upsert_post(
			Post::new_log(ActorId::AGENT, thread, &Compaction {
				text: "SUMMARY-TEXT".into(),
				..default()
			})
			.unwrap()
			.with_subject(hello),
		);
		records.upsert_post(
			Post::new_log(ActorId::USER, thread, &VoiceOpened {}).unwrap(),
		);
		records.upsert_post(
			Post::new_log(ActorId::AGENT, thread, &VoiceReconnecting {})
				.unwrap(),
		);
		records.upsert_post(
			Post::new_log(ActorId::USER, thread, &VoiceClosed {}).unwrap(),
		);
		records.upsert_post(
			Post::new_log(ActorId::AGENT, thread, &ModelChanged {
				from: "large".into(),
				to: "small".into(),
				replay: None,
			})
			.unwrap(),
		);
		let rows = |field: &str| {
			records
				.authored_posts()
				.map(|view| {
					super::row_document(&records, &view, false)
						.value
						.get(field)
						.unwrap()
						.as_str()
						.unwrap()
						.to_string()
				})
				.collect::<Vec<_>>()
		};
		rows("kind").xpect_eq(
			["user", "log", "log", "log", "log", "log", "log"]
				.map(String::from)
				.to_vec(),
		);
		rows("text").xpect_eq(vec![
			"hello".to_string(),
			"── User joined ──".to_string(),
			format!(
				"── Agent summarised the conversation up to {} ──",
				hello.created().format_iso8601_mins()
			),
			"── User turned voice on ──".to_string(),
			"── Agent is catching up, reconnecting ──".to_string(),
			"── User turned voice off ──".to_string(),
			"── large declined, small answers instead ──".to_string(),
		]);
	}

	/// Reasoning with no words told gets no row until it has some.
	#[beet_core::test]
	fn untold_reasoning_has_no_row() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins).install_types::<(
			RecordPlugin,
			ThreadPlugin,
			ThreadUiPlugin,
		)>();
		let thread = app
			.world_mut()
			.spawn((Thread::default(), ThreadRecords::default()))
			.id();
		let view = app.world_mut().spawn(ThreadView::new(thread)).id();
		app.update();
		let thread_id = app.world().get::<Thread>(thread).unwrap().id();
		let agent = app
			.world_mut()
			.get_mut::<ThreadRecords>(thread)
			.unwrap()
			.insert_actor(ThreadActor::agent());
		let mut reasoning = Post::new(
			agent,
			thread_id,
			PostKind::Reasoning,
			PostStatus::InProgress,
			default(),
		);
		let upsert = |app: &mut App, reasoning: &Post| {
			app.world_mut()
				.get_mut::<ThreadRecords>(thread)
				.unwrap()
				.upsert_post(reasoning.clone());
			app.update();
			app.update();
			row_count(app, view)
		};
		upsert(&mut app, &reasoning).xpect_eq(0);
		reasoning.set_text("a thought");
		upsert(&mut app, &reasoning).xpect_eq(1);
	}

	/// The live tail: posts appended *after* the first rows are drawn reach
	/// the view too, as spawned rows. Regression for a transcript that
	/// renders its first batch and then freezes.
	#[beet_core::test]
	fn draws_appended_posts() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins).install_types::<(
			RecordPlugin,
			ThreadPlugin,
			ThreadUiPlugin,
		)>();
		let thread = app
			.world_mut()
			.spawn((Thread::default(), ThreadRecords::default()))
			.id();
		let view = app.world_mut().spawn(ThreadView::new(thread)).id();
		app.update();

		// rows are drawn in `Update`, their commands applied after it
		push_post(&mut app, thread, "first");
		app.update();
		app.update();
		row_count(&app, view).xpect_eq(1);

		push_post(&mut app, thread, "second");
		app.update();
		app.update();
		row_count(&app, view).xpect_eq(2);
	}

	/// A newest first view draws each row above the older ones, however
	/// the posts arrive.
	#[beet_core::test]
	fn draws_newest_first() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins).install_types::<(
			RecordPlugin,
			ThreadPlugin,
			ThreadUiPlugin,
		)>();
		let thread = app
			.world_mut()
			.spawn((Thread::default(), ThreadRecords::default()))
			.id();
		let view = app.world_mut().spawn(ThreadView::newest_first(thread)).id();
		push_post(&mut app, thread, "first");
		push_post(&mut app, thread, "second");
		app.update();
		app.update();
		push_post(&mut app, thread, "third");
		app.update();
		app.update();
		let world = app.world();
		world
			.entity(view)
			.get::<Children>()
			.unwrap()
			.iter()
			.filter_map(|child| world.get::<ThreadRow>(child))
			.map(|row| row.0)
			.collect::<Vec<_>>()
			.windows(2)
			.all(|pair| pair[0] > pair[1])
			.xpect_true();
		row_count(&app, view).xpect_eq(3);
	}

	/// The same live tail, but with the view built through the template
	/// substrate (`spawn_template`), the path a router page takes.
	#[beet_core::test]
	fn draws_appended_posts_through_template() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins).install_types::<(
			RecordPlugin,
			ThreadPlugin,
			ThreadUiPlugin,
		)>();
		let thread = app
			.world_mut()
			.spawn((Thread::default(), ThreadRecords::default()))
			.id();
		let page = app
			.world_mut()
			.spawn_template(Snippet::from_bundle(rsx! {
				<div><ThreadView {ThreadRef(thread)}/></div>
			}))
			.unwrap()
			.id();
		app.update();
		let view = app
			.world_mut()
			.query_filtered::<Entity, With<ThreadView>>()
			.single(app.world())
			.unwrap();
		app.world()
			.entity(view)
			.get::<ThreadRef>()
			.unwrap()
			.thread()
			.xpect_eq(thread);
		let _ = page;

		push_post(&mut app, thread, "first");
		app.update();
		app.update();
		row_count(&app, view).xpect_eq(1);

		push_post(&mut app, thread, "second");
		app.update();
		app.update();
		row_count(&app, view).xpect_eq(2);
	}

	/// The painted surface follows the tail: a post appended after the first
	/// frame is repainted, not just drawn as a row.
	#[beet_core::test]
	fn repaints_appended_posts() {
		let (mut app, thread, host) = live_host();
		push_post(&mut app, thread, "first post");
		settle(&mut app);
		frame(&app, host).xpect_contains("first post");

		push_post(&mut app, thread, "second post");
		settle(&mut app);
		frame(&app, host).xpect_contains("second post");
	}

	/// The tail stays visible when the transcript overflows its host, including
	/// when the very first drawing already overflows (a feed's opening page,
	/// rather than a chat's one-post-at-a-time growth).
	#[beet_core::test]
	fn follows_the_tail_when_overflowing() {
		let (mut app, thread, host) = live_host();
		// a burst that overflows the 12 row viewport in one drawing
		(0..20).for_each(|index| {
			push_post(&mut app, thread, &format!("post {index}"))
		});
		settle(&mut app);
		frame(&app, host).xpect_contains("post 19");

		// and it keeps following as later posts arrive
		push_post(&mut app, thread, "newest post");
		settle(&mut app);
		frame(&app, host).xpect_contains("newest post");
	}

	/// A reader who scrolls up while posts are still landing stays there, and
	/// follows again once back at the tail.
	#[beet_core::test]
	fn a_reader_scrolls_up_while_posts_land() {
		let (mut app, thread, host) = live_host();
		(0..20).for_each(|index| {
			push_post(&mut app, thread, &format!("post {index}"))
		});
		settle(&mut app);
		let scroller = app
			.world_mut()
			.query::<(Entity, &ScrollPosition)>()
			.iter(app.world())
			.find(|(_, scroll)| scroll.max.y > 0)
			.unwrap()
			.0;
		let offset = |app: &mut App, to: Option<i32>| {
			let mut scroll =
				app.world_mut().get_mut::<ScrollPosition>(scroller).unwrap();
			if let Some(to) = to {
				scroll.offset.y = to;
			}
			scroll.offset.y
		};
		// a post each frame, so no frame is a settled one
		push_post(&mut app, thread, "landing");
		app.update();
		offset(&mut app, Some(3));
		for index in 0..8 {
			push_post(&mut app, thread, &format!("landing {index}"));
			app.update();
			offset(&mut app, None).xpect_eq(3);
		}
		offset(&mut app, Some(ScrollPosition::END));
		settle(&mut app);
		push_post(&mut app, thread, "newest post");
		settle(&mut app);
		frame(&app, host).xpect_contains("newest post");
	}

	/// A streamed token over 10,000 loaded posts writes the one document of
	/// the post it grows, and the row keeps its entity as its post streams
	/// and completes.
	#[beet_core::test]
	fn a_token_writes_one_document() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins).install_types::<(
			RecordPlugin,
			ThreadPlugin,
			ThreadUiPlugin,
		)>();
		let thread = app
			.world_mut()
			.spawn((Thread::default(), ThreadRecords::default()))
			.id();
		let view = app.world_mut().spawn(ThreadView::new(thread)).id();
		for index in 0..10_000 {
			push_post(&mut app, thread, &format!("post {index}"));
		}
		let start = Instant::now();
		app.update();
		app.update();
		let drawn = start.elapsed();
		row_count(&app, view).xpect_eq(10_000);

		let thread_id = app.world().get::<Thread>(thread).unwrap().id();
		let mut streaming = AgentPost::new_text(
			ActorId::AGENT,
			thread_id,
			"hel",
			PostStatus::InProgress,
		);
		let upsert = |app: &mut App, post: &Post| {
			app.world_mut()
				.get_mut::<ThreadRecords>(thread)
				.unwrap()
				.upsert_post(post.clone());
		};
		upsert(&mut app, &streaming);
		app.update();
		app.update();
		let row = |app: &App, id| {
			app.world()
				.get::<ThreadRows>(view)
				.unwrap()
				.row(id)
				.unwrap()
		};
		let streamed_row = row(&app, streaming.id());
		// the tick each row's document last changed at, before the token
		let ticks = |app: &mut App| {
			app.world_mut()
				.query_filtered::<(Entity, Ref<Record>), With<ThreadRow>>()
				.iter(app.world())
				.map(|(entity, document)| (entity, document.last_changed()))
				.collect::<HashMap<_, _>>()
		};
		let before = ticks(&mut app);
		streaming.set_text("hello");
		upsert(&mut app, &streaming);
		let start = Instant::now();
		app.update();
		let token = start.elapsed();
		let after = ticks(&mut app);
		after
			.iter()
			.filter(|(entity, tick)| before.get(*entity) != Some(*tick))
			.map(|(entity, _)| *entity)
			.collect::<Vec<_>>()
			.xpect_eq(vec![streamed_row]);
		info!("10,000 rows drawn in {drawn:?}, a token in {token:?}");

		streaming.set_status(PostStatus::Completed);
		upsert(&mut app, &streaming);
		app.update();
		row(&app, streaming.id()).xpect_eq(streamed_row);
		app.world()
			.get::<Record>(streamed_row)
			.unwrap()
			.value
			.get("status")
			.unwrap()
			.as_str()
			.unwrap()
			.xpect_eq("completed");
	}

	/// A page-bound view of a fresh thread in the live-TUI render stack: the
	/// `App`, the thread entity and the host whose buffer is painted.
	fn live_host() -> (App, Entity, Entity) {
		let mut app = test_ext::render_app();
		let thread = app
			.world_mut()
			.spawn((Thread::default(), ThreadRecords::default()))
			.id();
		let (host, _) = test_ext::mount_page(
			&mut app,
			UVec2::new(40, 12),
			Snippet::from_bundle(rsx! { <ThreadView {ThreadRef(thread)}/> }),
		);
		(app, thread, host)
	}

	fn settle(app: &mut App) { test_ext::settle(app); }
	fn frame(app: &App, host: Entity) -> String { test_ext::frame(app, host) }

	/// Append one completed text post to the thread's records.
	fn push_post(app: &mut App, thread: Entity, text: &str) {
		let thread_id = app.world().get::<Thread>(thread).unwrap().id();
		let mut records =
			app.world_mut().get_mut::<ThreadRecords>(thread).unwrap();
		let actor = records.insert_actor(ThreadActor::agent());
		records.upsert_post(AgentPost::new_text(
			actor,
			thread_id,
			text,
			PostStatus::Completed,
		));
	}

	/// The rows the view has spawned for its posts.
	fn row_count(app: &App, view: Entity) -> usize {
		app.world()
			.entity(view)
			.get::<Children>()
			.map(|children| {
				children
					.iter()
					.filter(|child| {
						app.world().get::<ThreadRow>(*child).is_some()
					})
					.count()
			})
			.unwrap_or_default()
	}

	/// The declarative binding the scenes rely on: an `{(ThreadView, ThreadRef($entity:thread))}`
	/// spread resolves its `$entity:thread` reference to the `bx:ref="thread"` Thread entity
	/// (the relationship machinery remaps it), so the view renders the thread a sibling
	/// subtree declares, with no Rust glue. The thread then names the view through its
	/// `ThreadRefs`.
	#[beet_core::test]
	fn thread_view_binds_to_referenced_thread() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<(ThreadPlugin, ThreadUiPlugin)>();
		let source = r#"
<Entity>
	<Thread bx:ref="thread" {Sequence}/>
	<ThreadView {ThreadRef($entity:thread)}/>
</Entity>
"#;
		BsxParser::spawn(app.world_mut(), source).unwrap();
		app.world_mut().flush();

		let thread = app
			.world_mut()
			.query_filtered::<Entity, With<Thread>>()
			.single(app.world())
			.unwrap();
		let (view, thread_ref) = app
			.world_mut()
			.query_filtered::<(Entity, &ThreadRef), With<ThreadView>>()
			.single(app.world())
			.unwrap();
		// the `$entity:thread` placeholder remapped to the real Thread entity ...
		thread_ref.thread().xpect_eq(thread);
		// ... and the thread names the view back through its `ThreadRefs`.
		app.world()
			.entity(thread)
			.get::<ThreadRefs>()
			.unwrap()
			.iter()
			.any(|item| item == view)
			.xpect_true();
	}
}
