//! The reactive transcript widget: a window's [`ThreadRecords`] rendered as a
//! scrollable list of posts, one row entity a drawn post, each its own
//! [`Record`].

use super::row_places::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_router::prelude::RequestContextStack;
// `ScrollPosition` is beet_ui's renderer-agnostic type; pin it explicitly so it wins
// over bevy's same-named ui type (reached via `beet_core::prelude` under
// `bevy_default`). The rest of beet_ui's prelude arrives via `crate::prelude`.
use beet_ui::prelude::Focus;
use beet_ui::prelude::InlineTokens;
use beet_ui::prelude::LayoutAxis;
use beet_ui::prelude::LayoutRect;
use beet_ui::prelude::LengthRole;
use beet_ui::prelude::RenderOnce;
use beet_ui::prelude::RenderTreeQuery;
use beet_ui::prelude::ScrollPosition;
use beet_ui::prelude::ScrollerQuery;
use beet_ui::prelude::SurfaceContexts;
use beet_ui::prelude::SurfaceQuery;
// styling for the transcript: an `inline_class!` per role keeps the rule colocated
// with the widget.
use beet_ui::prelude::Declaration;
use beet_ui::prelude::inline_class;
use beet_ui::prelude::material::colors;
use beet_ui::prelude::style;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

// ═══════════════════════════════════════════════════════════════════════
// ThreadView: the reactive chat widget
// ═══════════════════════════════════════════════════════════════════════

/// A reactive view of a window, rendering its [`ThreadRecords`] as a scrollable
/// list of posts: one row entity a drawn post, in [`PostId`] order, each
/// carrying its own [`Record`] `{author, kind, status, text}` that the row's
/// fields bind to by ancestry. A change writes the documents of the posts that
/// changed and nothing else ([`ThreadRecords::changed_since`]), so streaming a
/// token costs one document however long the thread is, and a row keeps its
/// entity while its post streams.
///
/// Scrolled near its oldest row, the view reads the window's older posts
/// ([`ThreadStore::read_older`]), keeping the reader's place.
///
/// On a surface beet lays out, a terminal's or a window's, only the rows about
/// the screen are drawn, a space as tall standing for the rest, so a frame costs
/// the same however many posts are loaded. A row the user left focus in, or
/// opened, stays drawn. Anywhere else every loaded post is: a browser finds and
/// selects text only in a page that holds it, and a page rendered once is read
/// whole ([`RenderOnce`]).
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
/// Whose page it is on decides whether the thread is drawn at all
/// ([`ThreadReaders`]): where they may not read it one line says so, the same
/// where there is no thread, and the rest of the page is as it was.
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
#[require(ThreadRows, ThreadScroll)]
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

/// A [`ThreadView`]'s rows: the row entity of each drawn post, where the rest
/// would be, and the window and revision of its records the view last drew.
#[derive(Debug, Default, Component)]
pub struct ThreadRows {
	/// The window drawn and the thread it was on, so a view bound to another
	/// window, or to a window that joined another thread than it opened,
	/// draws it afresh.
	window: Option<(Entity, ThreadId)>,
	/// The revision of the window's records last drawn.
	read: Revision,
	/// The row entity of each drawn post.
	rows: BTreeMap<PostId, Entity>,
	/// The controls of each row that carries them ([`RowControls`]).
	controls: BTreeMap<PostId, Entity>,
	/// Where each loaded post's row is, drawn or not.
	places: RowPlaces,
	/// The spaces standing for rows not drawn.
	spaces: Vec<RowSpace>,
	/// The screen the rows were chosen for, `None` where every row is drawn.
	screen: Option<RowScreen>,
	/// The row at the top of the reader's screen and where it was before the
	/// rows about it changed, to be held there once they are laid out.
	held: Option<(PostId, i32)>,
	/// Whether the rows drawn are yet to be laid out.
	unsettled: bool,
	/// Whether the rows were laid out elsewhere than they were chosen by.
	is_stale: bool,
	/// The line standing where the thread would be, for somebody it is closed
	/// to.
	closed: Option<Entity>,
}

/// An element standing for the rows between two drawn ones.
#[derive(Debug, Clone, Copy)]
struct RowSpace {
	entity: Entity,
	height: u32,
	/// The post whose row follows it, `None` for the last.
	before: Option<PostId>,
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
/// so the view *is* the scrolling transcript its rows are children of, and
/// have a page a request builds wait until its reader is judged.
fn thread_view_on_add(mut world: DeferredWorld, cx: HookContext) {
	let view = cx.entity;
	let is_requested = world
		.get_resource::<RequestContextStack>()
		.is_some_and(|stack| stack.try_current().is_some());
	if is_requested {
		let root = TemplateBuildRoot::resolve(&world, view);
		world.commands().queue(move |world: &mut World| {
			let guard = TemplatePending::park_on(
				world,
				root,
				PendingKind::Passive,
				"who a thread is shown to",
			);
			world.run_async_local(async move |world: AsyncWorld| {
				ThreadReaders::settle(&world, view).await;
				world
					.with(move |world: &mut World| guard.resolve(world))
					.await;
			});
		});
	}
	// All styling goes through the cascade (`inline_class!`): `resolve_styles`
	// rebuilds `LayoutStyle`/`BoxStyle` from the cascade for every node of a
	// styled tree, so a set component would be clobbered.
	world.commands().entity(cx.entity).insert(rsx! {
		<div {(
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
		(style::properties::RowGapProp, ROW_GAP),
		(
			style::properties::Padding,
			style::Spacing::all(style::Length::Rem(1.))
		),
	]
}

/// The space between two rows.
const ROW_GAP: style::Length = style::Length::Rem(1.);

/// Marks a [`ThreadView`]'s transcript container, and carries the follow state
/// `follow_thread_scroll` uses to keep the latest post in view and a scrolled
/// up reader's place. Derived ([`ReflectDerived`]): each surface follows by
/// what it lays out itself, so none is told how far another had got.
#[derive(Debug, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default, Derived)]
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

impl ThreadScroll {
	/// Whether the reader scrolled `scroller` off the tail of a transcript it
	/// was following. Growing content leaves an offset where it was, at the end
	/// of the extent last seen, so one short of that extent is the reader's
	/// doing, as long as it is of the container it was seen on.
	fn left_tail(
		&self,
		scroller: Entity,
		scroll: &ScrollPosition,
		newest_first: bool,
	) -> bool {
		self.last_scroller == Some(scroller)
			&& match newest_first {
				false => scroll.offset.y < scroll.max.y.min(self.last_max),
				true => scroll.offset.y > 0,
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

/// How a row is laid out, its post's content's, which a post never changes.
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
	fn of(post: &LoadedPost) -> Self {
		match post.as_agent_post() {
			_ if post.is::<PostText>() => Self::Prose,
			_ if post.is::<ToolCall>() || post.is::<ToolOutput>() => Self::Fold,
			None => Self::Divider,
			_ => Self::Plain,
		}
	}
}

/// The line a tool row folds to: a call its tool's name, an output its
/// call's, where the records hold it.
fn fold_label(records: &ThreadRecords, post: &LoadedPost) -> String {
	let name = |post: &LoadedPost| match post.as_agent_post() {
		Some(AgentPost::FunctionCall(call)) => Some(call.name().to_string()),
		_ => None,
	};
	match post.is::<ToolOutput>() {
		true => post
			.subject()
			.and_then(|call| records.post(call))
			.and_then(name)
			.map(|name| format!("{name} output"))
			.unwrap_or_else(|| "tool output".into()),
		false => name(post).unwrap_or_else(|| "tool call".into()),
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
		draw.draw(view, false);
	}
}

/// Observer: draw every row of the views in a tree about to be rendered once,
/// ie an http `GET` of a page a terminal is showing.
pub(crate) fn draw_whole(
	ev: On<RenderOnce>,
	mut draw: ThreadRowsDraw,
	tree: RenderTreeQuery,
) {
	for entity in tree.iter_descendants_inclusive(ev.entity) {
		draw.draw(entity, true);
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
					draw.draw(item, false);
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
	readers: ThreadReaders<'w, 's>,
	composers: ViewComposer<'w, 's>,
	views: Query<
		'w,
		's,
		(
			&'static ThreadView,
			&'static ThreadRef,
			&'static mut ThreadRows,
			&'static mut ThreadScroll,
		),
	>,
	documents: Query<'w, 's, &'static mut Record, With<ThreadRow>>,
	screens: RowScreens<'w, 's>,
	kept: KeptRows<'w, 's>,
}

impl ThreadRowsDraw<'_, '_> {
	/// Draw what changed in the window of `view`, if it is a view, since it
	/// last looked, and the rows its scroll brought near the screen, or every
	/// row where `whole`: a changed post's row has its [`Record`] written
	/// from the post as shown, a post now near the screen gets a row in
	/// [`PostId`] order, one long off it gives its up, and nothing else is
	/// touched. A view bound to another window draws it afresh, and one on the
	/// page of somebody who may not read the thread draws none of it.
	fn draw(&mut self, view: Entity, whole: bool) {
		let Ok((_, thread_ref, rows, _)) = self.views.get(view) else {
			return;
		};
		let window = thread_ref.thread();
		let may_read = self.readers.may_read(view, window);
		// read before it is written, since a write is told of as a change
		let is_closed = may_read == MayRead::No;
		if may_read != MayRead::Yes || rows.closed.is_some() {
			let is_drawn =
				rows.window.is_none() && rows.closed.is_some() == is_closed;
			if !is_drawn
				&& let Ok((_, _, mut rows, _)) = self.views.get_mut(view)
			{
				rows.close(view, is_closed, &mut self.commands);
			}
			if may_read != MayRead::Yes {
				return;
			}
		}
		let Ok((thread_view, _, rows, thread_scroll)) = self.views.get(view)
		else {
			return;
		};
		let Ok((thread, records)) = self.windows.get(window) else {
			return;
		};
		let newest_first = thread_view.newest_first;
		let screen = match whole {
			true => None,
			false => self.screens.of(view, newest_first, thread_scroll),
		};
		let is_other = rows.window != Some((window, thread.id()));
		if !is_other
			&& !rows.is_stale
			&& rows.read == records.revision()
			&& rows.screen == screen
		{
			return;
		}
		let Ok((_, _, mut rows, mut thread_scroll)) = self.views.get_mut(view)
		else {
			return;
		};
		let rows = &mut *rows;
		let commands = &mut self.commands;
		if is_other {
			rows.clear(commands);
			rows.window = Some((window, thread.id()));
		}
		let was = core::mem::replace(&mut rows.screen, screen);
		let since = core::mem::replace(&mut rows.read, records.revision());
		rows.is_stale = false;
		// the row at the top of the reader's screen before anything changes
		// about it
		rows.held = rows
			.held
			.or_else(|| rows.places.topmost(was.and(screen.as_ref())?));

		// the actor whose posts carry controls, its composer's
		let editor = self
			.composers
			.of(view, window)
			.and_then(|form| records.author(form.actor.as_ref()).ok());
		let content = |post: PostId| {
			RowContent::of(records, thread.id(), post, editor.as_ref())
		};
		// an answer changes the row of the choice it answers
		let changed = records
			.changed_since(since)
			.filter(|(_, change)| change.post_after(since))
			.flat_map(|(id, _)| {
				let choice = records
					.post(id)
					.filter(|post| post.is::<Chosen>())
					.and_then(LoadedPost::subject);
				[Some(id), choice].into_iter().flatten()
			})
			.collect::<BTreeSet<_>>();
		for (id, content) in changed
			.into_iter()
			.filter_map(|id| Some((id, content(id)?)))
		{
			// a drawn row keeps its height until it is laid out again
			let height = rows
				.row(id)
				.and_then(|_| rows.places.height(id))
				.or_else(|| Some(content.estimate(screen.as_ref()?)))
				.unwrap_or_default();
			rows.places.insert(id, RowPlace {
				height,
				may_focus: content.may_focus(),
			});
			let Some(row) = rows.row(id) else {
				continue;
			};
			let document = content.document();
			if let Ok(mut existing) = self.documents.get_mut(row)
				&& existing.set_if_neq(document.clone())
				&& content.shape == RowShape::Prose
			{
				commands.queue(move |world: &mut World| {
					let text = record_field(&document, "text");
					Prose::set_beneath(world, row, text);
				});
			}
			rows.set_controls(id, row, content.controls, commands);
		}
		// a height is of the width and the text it was laid out in
		if let Some(screen) = &screen
			&& was.map(|was| (was.width, was.cell))
				!= Some((screen.width, screen.cell))
		{
			for id in rows.places.posts().collect::<Vec<_>>() {
				if let Some(content) = content(id) {
					rows.places.measure(id, content.estimate(screen));
				}
			}
		}

		// the rows about the screen, wherever the one held at its top is now
		let drawn = match &screen {
			Some(screen) => {
				let moved = rows.held.and_then(|(post, was)| {
					Some(rows.places.start(screen, post)? - was)
				});
				let screen = RowScreen {
					offset: screen
						.offset
						.map(|offset| offset + moved.unwrap_or_default()),
					..*screen
				};
				let mut drawn =
					rows.places.near(&screen, |post| rows.row(post).is_some());
				drawn.extend(
					rows.rows
						.iter()
						.filter(|(_, row)| self.kept.contains(**row))
						.map(|(post, _)| *post),
				);
				drawn
			}
			None => {
				rows.held = None;
				// every row drawn and none new, as each token of a reply
				if was.is_none() && rows.places.len() == rows.rows.len() {
					return;
				}
				rows.places.posts().collect()
			}
		};
		let items = rows.places.items(
			screen.map(|screen| screen.gap).unwrap_or_default(),
			newest_first,
			&drawn,
		);
		// a row landing above one already drawn shifts what a scrolled reader
		// sees, which a view drawing every row moves them by once it knows how
		// far
		let has_row = |item: &RowItem| match item {
			RowItem::Row(post) => rows.row(*post).is_some(),
			RowItem::Space(_) => false,
		};
		if screen.is_none()
			&& was.is_none()
			&& items
				.iter()
				.skip_while(|item| has_row(item))
				.any(|item| has_row(item))
		{
			thread_scroll.keep_place = FOLLOW_FRAMES;
		}
		rows.unsettled = screen.is_some();
		rows.leave(&drawn, commands);
		rows.place(view, items, screen.as_ref(), content, commands);
	}
}

impl ThreadRows {
	/// Despawn every row, drawing nothing of the window they were of.
	fn clear(&mut self, commands: &mut Commands) {
		let Self {
			rows,
			spaces,
			closed,
			..
		} = core::mem::take(self);
		for entity in rows
			.into_values()
			.chain(spaces.into_iter().map(|space| space.entity))
			.chain(closed)
		{
			commands.entity(entity).despawn();
		}
	}

	/// Draw nothing of the window, and where somebody is known not to read it
	/// the line saying so.
	fn close(
		&mut self,
		view: Entity,
		is_closed: bool,
		commands: &mut Commands,
	) {
		self.clear(commands);
		if is_closed {
			self.closed = commands
				.spawn((ChildOf(view), rsx! { <p>{ThreadReaders::CLOSED}</p> }))
				.id()
				.xsome();
		}
	}

	/// Despawn each row of a post not in `drawn`.
	fn leave(&mut self, drawn: &BTreeSet<PostId>, commands: &mut Commands) {
		for (post, row) in
			self.rows.extract_if(.., |post, _| !drawn.contains(post))
		{
			self.controls.remove(&post);
			commands.entity(row).despawn();
		}
	}

	/// Make the children of `view` be `items`, in order: a post with no row
	/// gets one of its `content`, and a space is as tall as the rows it stands
	/// for.
	fn place<'a>(
		&mut self,
		view: Entity,
		items: Vec<RowItem>,
		screen: Option<&RowScreen>,
		content: impl Fn(PostId) -> Option<RowContent<'a>>,
		commands: &mut Commands,
	) {
		let mut spaces = core::mem::take(&mut self.spaces);
		// the last first, so each is placed before one already there
		let mut next = None;
		for (index, item) in items.iter().enumerate().rev() {
			let height = match *item {
				RowItem::Space(height) => height,
				RowItem::Row(post) => {
					if let Some(row) = self.row(post) {
						next = Some(row);
					} else if let Some(content) = content(post) {
						next = self
							.spawn_row(view, post, content, next, commands)
							.xsome();
					}
					continue;
				}
			};
			// no row is off the screen where there is none
			let Some(screen) = screen else {
				continue;
			};
			let before = match items.get(index + 1) {
				Some(RowItem::Row(post)) => Some(*post),
				_ => None,
			};
			let kept = spaces
				.iter()
				.position(|space| space.before == before)
				.map(|index| spaces.swap_remove(index));
			let entity = match kept {
				Some(space) => {
					if space.height != height {
						commands
							.entity(space.entity)
							.insert(space_style(height, screen));
					}
					space.entity
				}
				None => {
					let entity = commands
						.spawn((
							Element::new("div"),
							space_style(height, screen),
						))
						.id();
					place_child(commands, view, entity, next);
					entity
				}
			};
			next = Some(entity);
			self.spaces.push(RowSpace {
				entity,
				height,
				before,
			});
		}
		for space in spaces {
			commands.entity(space.entity).despawn();
		}
	}

	/// Spawn the row of `post` before `next`, answering its entity.
	fn spawn_row(
		&mut self,
		view: Entity,
		post: PostId,
		content: RowContent,
		next: Option<Entity>,
		commands: &mut Commands,
	) -> Entity {
		let document = content.document();
		let row = commands
			.spawn((
				ThreadRow(post),
				post_row(&document, content.shape),
				document,
			))
			.id();
		self.rows.insert(post, row);
		place_child(commands, view, row, next);
		self.set_controls(post, row, content.controls, commands);
		row
	}

	/// Have `row`, of `post`, carry `controls` where the composer may change
	/// the post, and none where it may not, added once the row's own content
	/// is in place.
	fn set_controls(
		&mut self,
		post: PostId,
		row: Entity,
		controls: Option<RowControls>,
		commands: &mut Commands,
	) {
		match (controls, self.controls.get(&post).copied()) {
			(Some(controls), None) => {
				let entity = commands.spawn_empty().id();
				self.controls.insert(post, entity);
				commands.queue(move |world: &mut World| {
					if world.get_entity(row).is_ok()
						&& let Ok(mut entity) = world.get_entity_mut(entity)
					{
						entity.insert((ChildOf(row), controls.into_row()));
					}
				});
			}
			(None, Some(entity)) => {
				self.controls.remove(&post);
				commands.entity(entity).try_despawn();
			}
			_ => {}
		}
	}
}

/// The look of a space as tall as `height` units of `screen`, held to it by
/// neither growing nor shrinking.
fn space_style(height: u32, screen: &RowScreen) -> InlineTokens {
	let declare = || -> Result<InlineTokens> {
		let mut tokens = InlineTokens::default();
		tokens
			.insert_value(
				style::properties::Height,
				style::Length::Px(height as f32 * screen.unit_px),
			)?
			.insert_value(style::properties::FlexShrinkProp, 0_f32)?;
		tokens.xok()
	};
	declare().expect("a height is a length, and a factor a number")
}

/// The screen a view's rows are drawn for, where beet lays it out.
#[derive(SystemParam)]
struct RowScreens<'w, 's> {
	surfaces: SurfaceQuery<'w, 's>,
	contexts: SurfaceContexts<'w, 's>,
	scrollers: ScrollerQuery<'w, 's>,
	rects: Query<'w, 's, &'static LayoutRect>,
}

impl RowScreens<'_, '_> {
	/// The screen of `view`, `None` on no surface beet lays out, ie in a
	/// browser's page or one rendered once.
	fn of(
		&self,
		view: Entity,
		newest_first: bool,
		thread_scroll: &ThreadScroll,
	) -> Option<RowScreen> {
		let surface = self.contexts.get(self.surfaces.surface_of(view)?)?;
		let laid_out = |entity: Entity| {
			self.rects
				.get(entity)
				.ok()
				.map(|rect| rect.0.size().as_uvec2())
				.filter(|size| size.x > 0 && size.y > 0)
		};
		let scroller = self.scrollers.of(view);
		let metrics = surface.metrics;
		RowScreen {
			width: laid_out(view).unwrap_or(surface.size).x,
			height: scroller
				.and_then(|(entity, _)| laid_out(entity))
				.map(|size| size.y.min(surface.size.y))
				.unwrap_or(surface.size.y),
			offset: scroller
				.filter(|(entity, scroll)| {
					!thread_scroll.following
						|| thread_scroll.left_tail(
							*entity,
							scroll,
							newest_first,
						)
				})
				.map(|(_, scroll)| scroll.offset.y.clamp(0, scroll.max.y)),
			cell: surface.line(),
			gap: metrics
				.resolve_extent(
					ROW_GAP,
					LengthRole::Size,
					LayoutAxis::Vertical,
					surface.size,
					None,
				)
				.unwrap_or_default(),
			unit_px: 1. / metrics.size.y.per_px,
			newest_first,
		}
		.xsome()
	}
}

/// The rows that stay drawn however far off the screen, what the user did to
/// each being its entity's alone: the one they left focus in, and those they
/// opened.
#[derive(SystemParam)]
struct KeptRows<'w, 's> {
	focused: Query<'w, 's, Entity, With<Focus>>,
	parents: Query<'w, 's, &'static ChildOf>,
	elements: ElementQuery<'w, 's>,
}

impl KeptRows<'_, '_> {
	fn contains(&self, row: Entity) -> bool {
		self.elements
			.get(row)
			.is_ok_and(|element| element.attribute("open").is_some())
			|| self.focused.iter().any(|focused| {
				self.parents
					.iter_ancestors_inclusive(focused)
					.any(|entity| entity == row)
			})
	}
}

/// What the row of a post shows, or would where it is not drawn.
struct RowContent<'a> {
	records: &'a ThreadRecords,
	/// The post as shown.
	post: std::sync::Arc<LoadedPost>,
	actor: &'a ThreadActor,
	shape: RowShape,
	controls: Option<RowControls>,
}

impl<'a> RowContent<'a> {
	/// What the row of the post `id` of `thread` shows a view whose composer
	/// posts as `editor`, `None` for a post with no row of its own: an
	/// `edited` or `deleted` log, the post it names showing the change, and
	/// reasoning its provider kept the words of.
	fn of(
		records: &'a ThreadRecords,
		thread: ThreadId,
		id: PostId,
		editor: Option<&ActorId>,
	) -> Option<Self> {
		let post = records.authored(id)?;
		if post.is_change() || post.is_untold() {
			return None;
		}
		let controls =
			editor.and_then(|editor| match post.post.content::<Choice>() {
				Some(choice) => records
					.chosen(id)
					.is_none()
					.then_some(RowControls::Choose(choice.options)),
				None => post.check_change(editor, thread).is_ok().then_some(
					RowControls::Change {
						edit: post.is::<PostText>(),
					},
				),
			});
		Self {
			records,
			post: records.shown(id..=id).first()?.clone(),
			actor: post.actor,
			shape: RowShape::of(post.post),
			controls,
		}
		.xsome()
	}

	/// Whether the row offers a choice's options as buttons.
	fn is_offered(&self) -> bool {
		matches!(self.controls, Some(RowControls::Choose(_)))
	}

	fn document(&self) -> Record {
		row_document(
			self.records,
			&AuthoredPost::new(&self.post, self.actor),
			self.is_offered(),
		)
	}

	fn text(&self) -> String {
		row_text(
			&AuthoredPost::new(&self.post, self.actor),
			self.is_offered(),
		)
	}

	/// The height the row is laid out near on `screen`.
	fn estimate(&self, screen: &RowScreen) -> u32 {
		let above = match self.shape {
			RowShape::Divider => 0,
			RowShape::Fold => return screen.cell.y,
			RowShape::Prose | RowShape::Plain => 1,
		};
		screen.estimate(above + self.controls.iter().count(), &self.text())
	}

	/// Whether a user may step focus into the row: its controls, a fold's
	/// line or a link.
	fn may_focus(&self) -> bool {
		self.controls.is_some()
			|| match self.shape {
				RowShape::Fold => true,
				RowShape::Prose => {
					let text = self.post.text().unwrap_or_default();
					text.contains("](") || text.contains("://")
				}
				RowShape::Divider | RowShape::Plain => false,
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

/// Queue placing `row` as [`place_row`] does.
fn place_child(
	commands: &mut Commands,
	view: Entity,
	row: Entity,
	next: Option<Entity>,
) {
	commands.queue(move |world: &mut World| {
		place_row(world, view, row, next);
	});
}

/// Place `row`, or a space, among `view`'s children before its successor
/// `next`, else last.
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
	scrollers: ScrollerQuery,
) {
	for (view, thread_view, thread_ref, thread_scroll, rows) in views.iter() {
		let window = thread_ref.thread();
		if thread_scroll.keep_place > 0
			|| rows.unsettled
			|| !windows.get(window).is_ok_and(|records| {
				records.has_older() && records.revision() == rows.read
			}) {
			continue;
		}
		let near_oldest = !thread_scroll.following
			&& scrollers
				.of(view)
				.is_some_and(|(_, scroll)| match thread_view.newest_first {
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

/// Read where the drawn rows were laid out, before they are painted, and move
/// a scrolled up reader with the row at the top of their screen
/// ([`ThreadRows::held`]), which moved as the rows above it changed or were
/// drawn at another height than estimated.
pub(crate) fn settle_thread_rows(
	mut views: Query<(Entity, &mut ThreadRows, &ThreadScroll)>,
	rects: Query<&LayoutRect>,
	mut scrollers: ScrollerQuery,
) {
	for (view, mut rows, thread_scroll) in views.iter_mut() {
		if rows.screen.is_none() {
			continue;
		}
		let span = |entity: Entity| {
			rects
				.get(entity)
				.ok()
				.map(|rect| (rect.0.min.y, rect.0.height().max(0) as u32))
				.filter(|(_, height)| *height > 0)
		};
		let measured = rows
			.rows
			.iter()
			.filter_map(|(post, row)| {
				let (start, height) = span(*row)?;
				Some((*post, start, height))
			})
			.collect::<Vec<_>>();
		let scroller = scrollers.of(view);
		// a view nothing scrolls is its own screen
		let top = span(scroller.map_or(view, |(entity, _)| entity))
			.map(|(start, _)| start)
			.unwrap_or_default();
		let origin = measured
			.iter()
			.map(|(_, start, _)| *start)
			.chain(
				rows.spaces
					.iter()
					.filter_map(|space| Some(span(space.entity)?.0)),
			)
			.min()
			.map(|start| start - top);
		let is_moved = origin
			.is_some_and(|origin| rows.places.origin != origin)
			|| measured.iter().any(|(post, _, height)| {
				rows.places.height(*post) != Some(*height)
			});
		if !is_moved && !rows.unsettled {
			continue;
		}
		if let Some((post, was)) = rows.held.take()
			&& !thread_scroll.following
			&& let Some((_, start, _)) =
				measured.iter().find(|(id, ..)| *id == post)
			&& let Some((scroller, scroll)) = scroller
		{
			scrollers.scroll_to(scroller, scroll.offset.y + start - top - was);
		}
		if let Some(origin) = origin {
			rows.places.origin = origin;
		}
		for (post, _, height) in measured {
			rows.places.measure(post, height);
		}
		rows.unsettled = false;
		// rows shorter than estimated may leave some of the screen bare
		rows.is_stale |= is_moved;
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
	mut views: Query<(
		Entity,
		&ThreadView,
		Ref<ThreadRows>,
		Option<Ref<Children>>,
		&mut ThreadScroll,
	)>,
	mut scrollers: ScrollerQuery,
) {
	for (view, thread_view, drawn, rows, mut thread_scroll) in views.iter_mut()
	{
		// the innermost scrolling container owns the reader's position; with
		// nothing scrollable yet there is nothing to follow.
		let scroller = scrollers.of(view);
		let max = scroller.map(|(_, scroll)| scroll.max.y).unwrap_or_default();
		// the tail is the bottom oldest first, the top newest first
		let at_tail =
			scroller.is_none_or(|(_, scroll)| match thread_view.newest_first {
				false => scroll.at_bottom(),
				true => scroll.offset.y <= 0,
			});
		let new_content =
			drawn.is_changed() || rows.is_some_and(|rows| rows.is_changed());
		// the reader's own scroll, read whatever the content is doing
		let left_tail = scroller.is_some_and(|(entity, scroll)| {
			thread_scroll.left_tail(entity, &scroll, thread_view.newest_first)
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
			if let Some((entity, scroll)) = scroller {
				scrollers.scroll_to(entity, scroll.offset.y + grown);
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
		for (entity, _) in scrollers.containers(view).collect::<Vec<_>>() {
			scrollers.scroll_to(entity, tail);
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
	if view.post.is::<VoiceOpened>() {
		return format!("── {} turned voice on ──", view.actor.name());
	}
	if view.post.is::<VoiceClosed>() {
		return format!("── {} turned voice off ──", view.actor.name());
	}
	if view.post.is::<VoiceReconnecting>() {
		return format!(
			"── {} is catching up, reconnecting ──",
			view.actor.name()
		);
	}
	if let Some(change) = view.post.content::<ModelChanged>() {
		return format!(
			"── {} declined, {} answers instead ──",
			change.from, change.to
		);
	}
	if let Some(choice) = view.post.content::<Choice>() {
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
	if let Some(chosen) = view.post.content::<Chosen>() {
		return format!("── {} chose {} ──", view.actor.name(), chosen.option);
	}
	if view.post.is::<Compaction>() {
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
		return format!("── {} ──", view.post.content_label());
	}
	view.post.to_string()
}

/// The row kind of a log post, which [`post_row`] renders as a divider.
const LOG_ROW: &str = "log";

/// The display role of a post, used by [`post_row`] for styling: a log post
/// renders as [`LOG_ROW`], an error post as `error`, otherwise it follows the
/// authoring actor's kind.
fn row_kind(view: &AuthoredPost) -> &'static str {
	if view.post.is_log() {
		return LOG_ROW;
	}
	if view.post.is::<ResponseError>() {
		return "error";
	}
	match view.actor.role() {
		ActorRole::System => "system",
		ActorRole::Developer => "developer",
		ActorRole::User => "user",
		ActorRole::Agent => "agent",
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
			LoadedPost::new_log(ActorId::AGENT, thread, &Compaction {
				text: "SUMMARY-TEXT".into(),
				..default()
			})
			.unwrap()
			.with_subject(hello),
		);
		records.upsert_post(
			LoadedPost::new_log(ActorId::USER, thread, &VoiceOpened {})
				.unwrap(),
		);
		records.upsert_post(
			LoadedPost::new_log(ActorId::AGENT, thread, &VoiceReconnecting {})
				.unwrap(),
		);
		records.upsert_post(
			LoadedPost::new_log(ActorId::USER, thread, &VoiceClosed {})
				.unwrap(),
		);
		records.upsert_post(
			LoadedPost::new_log(ActorId::AGENT, thread, &ModelChanged {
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
		let mut reasoning = LoadedPost::new(
			agent,
			thread_id,
			&Reasoning::default(),
			PostStatus::InProgress,
		)
		.unwrap();
		let upsert = |app: &mut App, reasoning: &LoadedPost| {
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

	/// A streamed token over 1,000 loaded posts writes the one document of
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
		for index in 0..1_000 {
			push_post(&mut app, thread, &format!("post {index}"));
		}
		app.update();
		app.update();
		row_count(&app, view).xpect_eq(1_000);

		let thread_id = app.world().get::<Thread>(thread).unwrap().id();
		let mut streaming = AgentPost::new_text(
			ActorId::AGENT,
			thread_id,
			"hel",
			PostStatus::InProgress,
		);
		let upsert = |app: &mut App, post: &LoadedPost| {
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
		app.update();
		let after = ticks(&mut app);
		after
			.iter()
			.filter(|(entity, tick)| before.get(*entity) != Some(*tick))
			.map(|(entity, _)| *entity)
			.collect::<Vec<_>>()
			.xpect_eq(vec![streamed_row]);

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

	/// A post of one of six shapes, from a line to a page.
	fn varied_text(index: usize) -> String {
		match index % 6 {
			0 => format!("post {index}: could you look at this?"),
			1 => {
				format!("post {index}: {}", "a few **bold** words. ".repeat(9))
			}
			2 => format!(
				"post {index}:\n\n- one thing\n- another thing\n\n```rust\nfn main() {{\n\tlet value = 3;\n}}\n```\n\nand so on."
			),
			3 => format!("post {index}: yes"),
			4 => format!(
				"post {index}:\n\n{}\n\n{}",
				"Some words about the first part of it. ".repeat(12),
				"And a [link](https://example.com). ".repeat(8)
			),
			_ => format!("post {index}: ok, go on then"),
		}
	}

	/// A view of `count` posts of very different heights on a host of `size`.
	fn varied_host(size: UVec2, count: usize) -> (App, Entity, Entity) {
		let (mut app, thread) = varied_thread(count);
		let (host, _) = mount_thread(&mut app, thread, size, false, 1.);
		(app, thread, host)
	}

	/// A thread of `count` posts of very different heights.
	fn varied_thread(count: usize) -> (App, Entity) {
		let mut app = test_ext::render_app();
		let thread = app
			.world_mut()
			.spawn((Thread::default(), ThreadRecords::default()))
			.id();
		for index in 0..count {
			push_post(&mut app, thread, &varied_text(index));
		}
		(app, thread)
	}

	/// A view of `thread` on a host of `size`, a rem of whose heights is
	/// `rem_cells` cells, answering the host and the page.
	fn mount_thread(
		app: &mut App,
		thread: Entity,
		size: UVec2,
		newest_first: bool,
		rem_cells: f32,
	) -> (Entity, Entity) {
		let (host, page) = test_ext::mount_page(
			app,
			size,
			Snippet::from_bundle(rsx! {
				<ThreadView newest_first={newest_first} {ThreadRef(thread)}/>
			}),
		);
		app.world_mut()
			.get_mut::<SurfaceMetrics>(host)
			.unwrap()
			.size
			.y
			.per_px *= rem_cells;
		settle(app);
		(host, page)
	}

	fn scroller(app: &mut App) -> Entity {
		app.world_mut()
			.query::<(Entity, &ScrollPosition)>()
			.iter(app.world())
			.find(|(_, scroll)| scroll.max.y > 0)
			.unwrap()
			.0
	}

	fn drawn_rows(app: &mut App) -> usize {
		app.world_mut()
			.query::<&ThreadRow>()
			.iter(app.world())
			.count()
	}

	/// The painted lines of `host`, its scrollbar's column aside.
	fn lines(app: &App, host: Entity) -> Vec<String> {
		frame(app, host)
			.lines()
			.map(|line| {
				line.chars().take(40).collect::<String>().trim_end().into()
			})
			.collect()
	}

	/// A chat of posts of very different heights scrolls line for line as
	/// it would with every row drawn, each frame the slice of the whole it is
	/// scrolled to, while few of its rows are drawn.
	fn assert_scrolls_as_whole(newest_first: bool, rem_cells: f32) {
		const COUNT: usize = 24;
		const HEIGHT: usize = 12;
		// short of the screen, so each frame overlaps the last
		const STEP: usize = 7;
		let (mut app, thread) = varied_thread(COUNT);
		// tall enough to overflow nothing, so every row is on its screen,
		// and a scrollbar narrower
		let (host, page) = mount_thread(
			&mut app,
			thread,
			UVec2::new(40, 400),
			newest_first,
			rem_cells,
		);
		drawn_rows(&mut app).xpect_eq(COUNT);
		let mut whole = lines(&app, host);
		let end = whole.iter().rposition(|line| !line.is_empty()).unwrap();
		whole.truncate(end + 1);
		app.world_mut().despawn(host);
		app.world_mut().despawn(page);

		let (host, _) = mount_thread(
			&mut app,
			thread,
			UVec2::new(41, HEIGHT as u32),
			newest_first,
			rem_cells,
		);
		let scroller = scroller(&mut app);
		// the end the follow holds, a row of padding past the rows
		let mut top = match newest_first {
			false => whole.len() + 1 - HEIGHT,
			true => 0,
		};
		loop {
			let screen = lines(&app, host);
			let expected = (top..top + HEIGHT)
				.map(|row| whole.get(row).cloned().unwrap_or_default())
				.collect::<Vec<_>>();
			if screen != expected {
				panic!(
					"at row {top} of the whole\nexpected:\n{}\nshown:\n{}",
					expected.join("\n"),
					screen.join("\n")
				);
			}
			drawn_rows(&mut app).xpect_less_than(COUNT / 2);
			let next = match newest_first {
				false => top.checked_sub(STEP),
				true => Some(top + STEP)
					.filter(|top| top + HEIGHT <= whole.len() + 1),
			};
			let Some(next) = next else {
				break;
			};
			let mut scroll =
				app.world_mut().get_mut::<ScrollPosition>(scroller).unwrap();
			scroll.offset.y += next as i32 - top as i32;
			top = next;
			app.update();
		}
	}

	#[beet_core::test]
	fn scrolls_as_the_whole_would() { assert_scrolls_as_whole(false, 1.); }

	#[beet_core::test]
	fn newest_first_scrolls_as_the_whole_would() {
		assert_scrolls_as_whole(true, 1.);
	}

	/// A rem of two rows, so a row's estimated height is another than its cells.
	#[beet_core::test]
	fn a_taller_rem_scrolls_as_the_whole_would() {
		assert_scrolls_as_whole(false, 2.);
	}

	/// A jump to the far end paints rows in the frame it lands, and one back
	/// to the tail follows it.
	#[beet_core::test]
	fn jumps_to_either_end() {
		let (mut app, thread, host) = varied_host(UVec2::new(41, 12), 300);
		let scroller = scroller(&mut app);
		let jump = |app: &mut App, offset: i32| {
			app.world_mut()
				.get_mut::<ScrollPosition>(scroller)
				.unwrap()
				.offset
				.y = offset;
			app.update();
		};
		jump(&mut app, ScrollPosition::START);
		frame(&app, host).xpect_contains("post 0: could you look");
		let middle =
			app.world().get::<ScrollPosition>(scroller).unwrap().max.y / 2;
		jump(&mut app, middle);
		frame(&app, host).trim().is_empty().xpect_false();
		jump(&mut app, ScrollPosition::END);
		settle(&mut app);
		frame(&app, host).xpect_contains("post 299: ok");
		push_post(&mut app, thread, "newest post");
		app.update();
		frame(&app, host).xpect_contains("newest post");
	}

	/// A reply streams beneath a reader far above it, moving nothing they
	/// see, and is whole once they come back to it.
	#[beet_core::test]
	fn a_reply_grows_off_the_screen() {
		let (mut app, thread, host) = varied_host(UVec2::new(41, 12), 120);
		let scroller = scroller(&mut app);
		app.world_mut()
			.get_mut::<ScrollPosition>(scroller)
			.unwrap()
			.offset
			.y -= 200;
		settle(&mut app);
		// all but the scrollbar, whose thumb the longer chat moves
		let read = lines(&app, host);
		read.iter().all(|line| line.is_empty()).xpect_false();
		let thread_id = app.world().get::<Thread>(thread).unwrap().id();
		let mut reply = AgentPost::new_text(
			ActorId::AGENT,
			thread_id,
			"",
			PostStatus::InProgress,
		);
		for index in 0..30 {
			reply.set_text(&"a line\n\n".repeat(index));
			app.world_mut()
				.get_mut::<ThreadRecords>(thread)
				.unwrap()
				.upsert_post(reply.clone());
			app.update();
			lines(&app, host).xpect_eq(read.clone());
		}
		reply.set_text("the last of it");
		app.world_mut()
			.get_mut::<ThreadRecords>(thread)
			.unwrap()
			.upsert_post(reply);
		app.world_mut()
			.get_mut::<ScrollPosition>(scroller)
			.unwrap()
			.offset
			.y = ScrollPosition::END;
		settle(&mut app);
		frame(&app, host).xpect_contains("the last of it");
	}

	/// A row the user opened, or left focus in, is the same row once
	/// scrolled away from and back to.
	#[beet_core::test]
	fn keeps_what_the_user_did_to_a_row() {
		let (mut app, _, _) = varied_host(UVec2::new(41, 12), 300);
		let rows = |app: &mut App| {
			app.world_mut()
				.query::<(Entity, &ThreadRow)>()
				.iter(app.world())
				.map(|(entity, row)| (row.0, entity))
				.collect::<std::collections::BTreeMap<_, _>>()
		};
		let drawn = rows(&mut app);
		let mut tail = drawn.values().rev().copied();
		let (focused, opened) = (tail.next().unwrap(), tail.next().unwrap());
		app.world_mut().spawn((ChildOf(focused), Focus));
		app.world_mut()
			.with_state::<ElementQueryMut, _>(|mut elements| {
				elements.get_mut(opened).unwrap().toggle_attribute("open");
			});
		let scroller = scroller(&mut app);
		app.world_mut()
			.get_mut::<ScrollPosition>(scroller)
			.unwrap()
			.offset
			.y = ScrollPosition::START;
		settle(&mut app);
		let kept = rows(&mut app);
		kept.values().any(|row| *row == focused).xpect_true();
		kept.values().any(|row| *row == opened).xpect_true();
		drawn
			.values()
			.filter(|row| kept.values().any(|kept| kept == *row))
			.count()
			.xpect_eq(2);
	}

	/// A page a terminal shows is rendered once whole, and the terminal's
	/// screen is as it was after.
	#[beet_core::test]
	fn renders_whole_what_a_screen_shows_part_of() {
		let (mut app, _, host) = varied_host(UVec2::new(41, 12), 300);
		let shown = frame(&app, host);
		drawn_rows(&mut app).xpect_less_than(100);
		let view = app
			.world_mut()
			.query_filtered::<Entity, With<ThreadView>>()
			.single(app.world())
			.unwrap();
		let html = DocRenderers::render(
			app.world_mut(),
			view,
			&beet_net::prelude::RequestParts::default(),
		)
		.unwrap()
		.to_string();
		html.contains("post 0: could you look").xpect_true();
		html.contains("post 150: could you look").xpect_true();
		html.contains("post 299: ok").xpect_true();
		settle(&mut app);
		drawn_rows(&mut app).xpect_less_than(100);
		frame(&app, host).xpect_eq(shown);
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
