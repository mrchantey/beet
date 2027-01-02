//! The composer: the [`CreatePostForm`] widget, which posts to its thread the
//! moment it is submitted, edits and deletes its actor's own posts, and stops
//! the thread's turns on request.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_router::prelude::*;
use beet_ui::prelude::*;
// styling for the composer: an `inline_class!` per element keeps each rule
// colocated with the widget.
use beet_ui::prelude::material::colors;

/// An agnostic message-entry form posting to its thread: submitting appends
/// the typed post to the thread's records at once, whoever's turn it is, since
/// posting never requires holding a turn. An empty submit is ignored.
///
/// The post's author is the actor named by [`actor`](Self::actor), else the
/// thread's first actor of role User by id; a thread holding none raises
/// through the error handler. A person's turn ([`UserInput`]) is a wait on the
/// records, so the post passes it whichever window it came from.
///
/// What a person does here is asked of the window ([`AskThread`]): the input
/// empties once the text is posted, and a refusal is shown beneath it, the
/// text kept.
///
/// Its stop control, the `Stop` button or Escape in the focused input,
/// interrupts ([`InterruptTurn`]) every actor of its thread, in every window of
/// the runtime.
///
/// A [`ThreadView`] beside it on its page, bound to the same window, is bound
/// to it ([`ViewComposer`]): each post of the composer's actor that it may
/// change carries `edit` and `delete`. `edit` hands the post's text to the
/// composer, whose next submit edits that post ([`EditingPost`],
/// [`EditPost`]) and whose Escape leaves the edit rather than stopping;
/// `delete` deletes it ([`DeletePost`]).
///
/// Host-agnostic content bound to a window with an [`ThreadRef`] relationship.
/// From markup the two spread together onto one entity:
/// `<CreatePostForm {ThreadRef($entity:thread)}/>`, or
/// `<CreatePostForm actor="ann" {ThreadRef($entity:thread)}/>` to post as `ann`.
///
/// A page each surface has its own of, and so its own composer, is a
/// [`PrefabPage`]; a page rendered once,
/// ie an http `GET`, draws no composer and no row's controls.
///
/// Surface scoping is the host's job: the charcell host carries
/// `SurfaceRef(self)`, so this widget's whole subtree (its `<input>`, included)
/// resolves to it through [`SurfaceQuery`] with no per-widget wiring.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(SubmittedTexts)]
#[component(on_add = create_post_form_on_add)]
pub struct CreatePostForm {
	/// The author of its posts, else the first User actor the scene authors.
	pub actor: Option<ActorId>,
}

impl CreatePostForm {
	/// A form bound to `thread`, posting as its first User actor. Its `<form>`
	/// content is attached in `on_add`, so the bundle works both as a direct
	/// spawn and as a markup spread.
	pub fn new(thread: Entity) -> impl Bundle {
		(Self::default(), ThreadRef(thread))
	}
}

/// Build the widget's `<form>` when a [`CreatePostForm`] is added, so the
/// component works as a bare spawn or markup spread. A plain rust template
/// (`insert(rsx!{..})` merges the `<form>` element onto the entity, so the
/// widget *is* the form).
///
/// `{FocusOnAdd}` gives the input initial focus. The input surface is resolved from the host (which carries
/// `SurfaceRef(self)`), so this hook inserts no surface of its own.
///
/// One built for a request no surface holds is a page rendered once, which
/// nobody types into, so it draws nothing and is no composer. One in the
/// `<template>` a [`Prefab`] holds draws nothing either, each clone of it
/// drawing its own.
fn create_post_form_on_add(mut world: DeferredWorld, cx: HookContext) {
	let form = cx.entity;
	let one_shot = world
		.get_resource::<RequestContextStack>()
		.and_then(RequestContextStack::try_current)
		.is_some_and(|request| request.surface().is_none());
	world.commands().queue(move |world: &mut World| {
		if world.get_entity(form).is_err() || Prefab::holds(world, form) {
			return;
		}
		let mut entity = world.entity_mut(form);
		if one_shot {
			entity.remove::<(CreatePostForm, SubmittedTexts, ThreadRef)>();
			return;
		}
		entity.insert(rsx! {
			<form {form_style()}>
				<input name="message" type="text" {(FocusOnAdd, input_style())}/>
				<button {button_style()}>"Send"</button>
				<button type="button" {(button_style(), OnSpawn::observe(stop_on_click))}>"Stop"</button>
			</form>
		});
	});
}

/// System: hide each composer and voice bar on the page of somebody its
/// thread is closed to ([`ThreadReaders`]), who can ask nothing of it.
pub(super) fn hide_closed(
	items: Query<
		(
			Entity,
			&ThreadRef,
			Option<&HiddenControl>,
			Option<&InlineTokens>,
		),
		Or<(With<CreatePostForm>, With<VoiceControls>)>,
	>,
	readers: ThreadReaders,
	mut commands: Commands,
) -> Result {
	for (item, thread_ref, hidden, authored) in items.iter() {
		let is_closed =
			readers.may_read(item, thread_ref.thread()) != MayRead::Yes;
		match (is_closed, hidden) {
			(true, None) => {
				// above every class, whose own `display` outranks the
				// `hidden` attribute's
				let mut tokens = authored.cloned().unwrap_or_default();
				tokens.insert_value(
					style::properties::DisplayProp,
					style::Display::None,
				)?;
				commands
					.entity(item)
					.try_insert((HiddenControl(authored.cloned()), tokens));
			}
			(false, Some(HiddenControl(authored))) => {
				let mut item = commands.entity(item);
				item.try_remove::<(HiddenControl, InlineTokens)>();
				if let Some(authored) = authored {
					item.try_insert(authored.clone());
				}
			}
			_ => {}
		}
	}
	Ok(())
}

/// On a composer or a voice bar [`hide_closed`] hides, with the styling its
/// author gave it.
#[derive(Component)]
pub(super) struct HiddenControl(Option<InlineTokens>);

/// The post a [`CreatePostForm`] is editing, its text handed to the
/// composer's input: the next submit edits that post rather than posting,
/// and Escape leaves the edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub struct EditingPost(pub PostId);

/// The texts a [`CreatePostForm`] has asked to post or edit and not heard
/// back of, so one submitted again meanwhile, its input not yet emptied, is
/// asked once.
#[derive(Debug, Default, Clone, Component)]
pub(super) struct SubmittedTexts(Vec<ThreadRequest>);

/// The composer a [`ThreadView`] is bound to: a [`CreatePostForm`] beside it
/// on its page, bound to the same window.
#[derive(SystemParam)]
pub struct ViewComposer<'w, 's> {
	parents: Query<'w, 's, &'static ChildOf>,
	children: Query<'w, 's, &'static Children>,
	forms: Query<'w, 's, (&'static CreatePostForm, &'static ThreadRef)>,
	views: Query<'w, 's, &'static ThreadRef, With<ThreadView>>,
	rows: Query<'w, 's, &'static ThreadRow>,
	elements: Query<'w, 's, &'static Element>,
}

impl ViewComposer<'_, '_> {
	/// The composer of the view `view` of the window `window`, if its page
	/// holds one.
	pub fn of(&self, view: Entity, window: Entity) -> Option<&CreatePostForm> {
		self.form_of(view, window)
			.and_then(|form| self.forms.get(form).ok())
			.map(|(form, _)| form)
	}

	/// The entity of the composer of the view `view` of the window `window`.
	fn form_of(&self, view: Entity, window: Entity) -> Option<Entity> {
		let parent = self.parents.get(view).ok()?.parent();
		self.children.get(parent).ok()?.iter().find(|sibling| {
			self.forms
				.get(*sibling)
				.is_ok_and(|(_, thread_ref)| thread_ref.thread() == window)
		})
	}

	/// The post of the row holding `control`, the window its view shows and
	/// the entity of the view's composer, for a row's control acting on it.
	fn control(&self, control: Entity) -> Option<(PostId, Entity, Entity)> {
		let post = self
			.parents
			.iter_ancestors_inclusive(control)
			.find_map(|entity| self.rows.get(entity).ok())?
			.0;
		let (view, window) = self
			.parents
			.iter_ancestors_inclusive(control)
			.find_map(|entity| {
				self.views
					.get(entity)
					.ok()
					.map(|thread_ref| (entity, thread_ref.thread()))
			})?;
		(post, window, self.form_of(view, window)?).xsome()
	}

	/// `request` asked through the composer `form`, of its window as its actor.
	fn ask(&self, form: Entity, request: ThreadRequest) -> Result<AskThread> {
		let (composer, window) = self.forms.get(form)?;
		AskThread {
			window: window.thread(),
			asker: form,
			actor: composer.actor.clone(),
			request,
		}
		.xok()
	}

	/// The `<input>` of the composer `form`.
	fn input(&self, form: Entity) -> Option<Entity> {
		self.children.iter_descendants(form).find(|entity| {
			self.elements
				.get(*entity)
				.is_ok_and(|element| element.tag() == "input")
		})
	}
}

/// A row's `edit`: hand the post's text to the view's composer, focused,
/// its next submit editing the post.
pub(crate) fn edit_on_click(
	ev: On<PointerUp>,
	composers: ViewComposer,
	records: Query<&ThreadRecords>,
	mut commands: Commands,
) {
	let Some((post, window, form)) = composers.control(ev.event_target())
	else {
		return;
	};
	let text = records
		.get(window)
		.ok()
		.and_then(|records| records.post(post))
		.and_then(|post| post.text())
		.unwrap_or_default()
		.to_string();
	commands.entity(form).insert(EditingPost(post));
	if let Some(input) = composers.input(form) {
		commands
			.entity(input)
			.insert((Value::str(text), TypedIn, Focus));
	}
}

/// Observer: a composer of a reloaded page, taking the text of the one before
/// it, goes on editing the post that one was.
pub(super) fn carry_edit(
	ev: On<TextCarried>,
	parents: Query<&ChildOf>,
	editing: Query<&EditingPost>,
	composers: Query<(), With<CreatePostForm>>,
	mut commands: Commands,
) {
	let edited = parents
		.iter_ancestors(ev.typed_in)
		.find_map(|form| editing.get(form).ok());
	let form = parents
		.iter_ancestors(ev.field)
		.find(|form| composers.contains(*form));
	if let (Some(edited), Some(form)) = (edited, form) {
		commands.entity(form).insert(*edited);
	}
}

/// A row's `delete`: ask that the post be deleted.
pub(crate) fn delete_on_click(
	ev: On<PointerUp>,
	composers: ViewComposer,
	mut commands: Commands,
) -> Result {
	if let Some((post, _, form)) = composers.control(ev.event_target()) {
		commands.trigger(composers.ask(form, ThreadRequest::Delete { post })?);
	}
	Ok(())
}

/// An offered option's button: ask that the row's choice be answered with it.
pub(crate) fn choose_on_click(
	ev: On<PointerUp>,
	composers: ViewComposer,
	options: Query<&OfferedOption>,
	mut commands: Commands,
) -> Result {
	let button = ev.event_target();
	if let Some((choice, _, form)) = composers.control(button) {
		let OfferedOption(option) = options.get(button)?.clone();
		commands.trigger(
			composers.ask(form, ThreadRequest::Choose { choice, option })?,
		);
	}
	Ok(())
}

/// Ask that the submitted message of a [`CreatePostForm`] be posted, or, while
/// it is editing a post ([`EditingPost`]), that the post say it.
pub(super) fn post_on_submit(
	ev: On<Submit>,
	parents: Query<&ChildOf>,
	composers: ViewComposer,
	editing: Query<&EditingPost>,
	mut submitted: Query<&mut SubmittedTexts>,
	mut commands: Commands,
) -> Result {
	let Some(form) = parents
		.iter_ancestors_inclusive(ev.form)
		.find(|entity| composers.forms.contains(*entity))
	else {
		return Ok(());
	};
	let text = ev
		.values
		.get("message")
		.and_then(|message| message.as_str().ok())
		.unwrap_or_default()
		.to_string();
	if text.trim().is_empty() {
		return Ok(());
	}
	let request = match editing.get(form) {
		Ok(EditingPost(post)) => ThreadRequest::Edit { post: *post, text },
		Err(_) => ThreadRequest::Post { text },
	};
	let ask = composers.ask(form, request)?;
	if let Ok(mut submitted) = submitted.get_mut(form) {
		if submitted.0.contains(&ask.request) {
			return Ok(());
		}
		submitted.0.push(ask.request.clone());
	}
	commands.trigger(ask);
	Ok(())
}

/// Marks the line of a [`CreatePostForm`] saying why the last thing asked
/// through it was refused.
#[derive(Debug, Default, Clone, Copy, Component)]
pub struct ComposerRefusal;

/// Observer: a composer hears what became of what it asked. Its input empties
/// once its text is posted, unless the person typed on meanwhile, and a
/// refusal is shown beneath it, the text kept, until the next answer.
pub(super) fn show_answer(
	ev: On<ThreadAnswer>,
	composers: ViewComposer,
	editing: Query<&EditingPost>,
	refusals: Query<(), With<ComposerRefusal>>,
	values: Query<&Value>,
	mut submitted: Query<&mut SubmittedTexts>,
	mut commands: Commands,
) {
	let form = ev.asker;
	if !composers.forms.contains(form) {
		return;
	}
	if let Ok(mut submitted) = submitted.get_mut(form) {
		submitted.0.retain(|request| *request != ev.request);
	}
	for shown in composers
		.children
		.iter_descendants(form)
		.filter(|entity| refusals.contains(*entity))
	{
		commands.entity(shown).try_despawn();
	}
	if let Some(refused) = &ev.refused {
		commands.spawn((
			ChildOf(form),
			ComposerRefusal,
			rsx! { <p role="alert" {refusal_style()}>{refused.clone()}</p> },
		));
		return;
	}
	let text = match &ev.request {
		ThreadRequest::Edit { post, text } => {
			if editing.get(form) == Ok(&EditingPost(*post)) {
				commands.entity(form).remove::<EditingPost>();
			}
			text
		}
		ThreadRequest::Post { text } => text,
		_ => return,
	};
	if let Some(input) = composers.input(form)
		&& values
			.get(input)
			.is_ok_and(|value| value.as_str().is_ok_and(|held| held == text))
	{
		commands.entity(input).insert(Value::str(""));
	}
}

/// The `Stop` button: ask that every actor of its composer's thread stop.
fn stop_on_click(
	ev: On<PointerUp>,
	parents: Query<&ChildOf>,
	composers: ViewComposer,
	mut commands: Commands,
) -> Result {
	if let Some(form) = parents
		.iter_ancestors_inclusive(ev.event_target())
		.find(|entity| composers.forms.contains(*entity))
	{
		commands.trigger(composers.ask(form, ThreadRequest::Stop)?);
	}
	Ok(())
}

/// Observer: [`Dismiss`] on the surface of a composer's focused input leaves
/// the post it is editing, its input emptied, else asks that every actor of its
/// thread stop.
pub(super) fn stop_on_dismiss(
	ev: On<IntentEdge>,
	focused: Query<Entity, With<Focus>>,
	parents: Query<&ChildOf>,
	composers: ViewComposer,
	editing: Query<(), With<EditingPost>>,
	surfaces: SurfaceQuery,
	mut commands: Commands,
) -> Result {
	if !ev.pressed || !ev.is::<Dismiss>() {
		return Ok(());
	}
	for target in focused
		.iter()
		.filter(|target| surfaces.share_root(*target, ev.entity))
	{
		let Some(form) = parents
			.iter_ancestors_inclusive(target)
			.find(|entity| composers.forms.contains(*entity))
		else {
			continue;
		};
		if editing.contains(form) {
			commands.entity(form).remove::<EditingPost>();
			if let Some(input) = composers.input(form) {
				commands.entity(input).insert(Value::str(""));
			}
		} else {
			commands.trigger(composers.ask(form, ThreadRequest::Stop)?);
		}
	}
	Ok(())
}

/// The composer row: a stretched horizontal flex, gapped, separated from the
/// transcript by a top border.
fn form_style() -> OnSpawn {
	inline_class![
		(style::properties::DisplayProp, style::Display::Flex),
		(
			style::properties::FlexDirectionProp,
			style::Direction::Horizontal
		),
		(
			style::properties::AlignItemsProp,
			style::AlignItems::Stretch
		),
		(style::properties::ColumnGapProp, style::Length::Rem(1.)),
		(style::properties::BorderTopWidth, style::Length::Px(1.)),
		(style::properties::FlexWrapProp, style::FlexWrap::Wrap),
		Declaration::token(
			style::properties::BorderColorProp,
			colors::OutlineVariant
		),
	]
}

/// The message input: grows to fill the row, on the raised surface tint.
fn input_style() -> OnSpawn {
	inline_class![
		(style::properties::FlexGrowProp, 1_f32),
		Declaration::token(
			style::properties::BackgroundColor,
			colors::SurfaceContainerHigh
		),
		Declaration::token(
			style::properties::ForegroundColor,
			colors::OnSurface
		),
	]
}

/// Why something asked was refused, on a line of its own beneath the input.
fn refusal_style() -> OnSpawn {
	inline_class![
		(style::properties::Width, style::Length::Percent(100.)),
		Declaration::token(style::properties::ForegroundColor, colors::Error),
	]
}

/// A composer's button, and the voice bar's: bold on the primary tint.
pub(super) fn button_style() -> OnSpawn {
	inline_class![
		(style::properties::FontWeightProp, style::FontWeight::Bold),
		Declaration::token(style::properties::BackgroundColor, colors::Primary),
		Declaration::token(
			style::properties::ForegroundColor,
			colors::OnPrimary
		),
	]
}
