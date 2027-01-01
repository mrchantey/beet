//! The voice bar: [`VoiceControls`], beside the composer, turning a thread's
//! voice on and off, muting its microphone, metering it and showing what it
//! is doing.

use crate::prelude::*;
use crate::ui::input::button_style;
use beet_core::prelude::*;
use beet_router::prelude::*;
use beet_ui::prelude::material::colors;
use beet_ui::prelude::*;

/// A thread's voice, beside its composer: a voice toggle, a mute toggle,
/// the microphone's and the speaker's meters, and what the voice is doing
/// ([`VoiceActivity`]), ie `listening`, `speaking`, or
/// `catching up, reconnecting` while a compacted agent reconnects.
///
/// Each reads and flips the thread's voice through its canonical window,
/// whichever window it is bound to, a page's included ([`SetVoice`],
/// [`SetMuted`]), since voice is live state on the canonical window and
/// never a record. Its buttons are buttons, so a terminal reaches them by
/// `Tab` and presses them by `Enter`, as it does the composer's.
///
/// Host-agnostic content bound to a window with an [`ThreadRef`]
/// relationship, as the composer is:
/// `<VoiceControls {ThreadRef($entity:thread)}/>`, or
/// `<VoiceControls actor="ann" {ThreadRef($entity:thread)}/>` to flip voice as `ann`.
/// A page rendered once, ie an http `GET`, which nobody speaks into, draws
/// none.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = voice_controls_on_add)]
pub struct VoiceControls {
	/// The person flipping voice, the author of what they say into the
	/// microphone, else the thread's first User actor.
	pub actor: Option<ActorId>,
}

impl VoiceControls {
	/// Controls bound to `thread`, flipping voice as its first User actor.
	pub fn new(thread: Entity) -> impl Bundle {
		(Self::default(), ThreadRef(thread))
	}
}

/// Build the bar when a [`VoiceControls`] is added, its labels bound through
/// a [`FieldRef`] to the [`Record`] the bar carries, which
/// [`sync_voice_controls`] writes. One built for a request no surface
/// holds, or in the `<template>` a [`Prefab`] holds, draws nothing, as the
/// composer does.
fn voice_controls_on_add(mut world: DeferredWorld, cx: HookContext) {
	let controls = cx.entity;
	let one_shot = world
		.get_resource::<RequestContextStack>()
		.and_then(RequestContextStack::try_current)
		.is_some_and(|request| request.surface().is_none());
	world.commands().queue(move |world: &mut World| {
		if world.get_entity(controls).is_err() || Prefab::holds(world, controls)
		{
			return;
		}
		let mut entity = world.entity_mut(controls);
		if one_shot {
			entity.remove::<(VoiceControls, ThreadRef)>();
			return;
		}
		let document = VoiceView::default().document();
		let field = |name: &str| {
			let value = document.value.get(name).cloned().unwrap_or_default();
			(value, FieldRef::new(name))
		};
		entity.insert((
			rsx! {
				<div {bar_style()}>
					<button type="button" {(button_style(), OnSpawn::observe(toggle_voice))}>{field("voice")}</button>
					<button type="button" {(button_style(), OnSpawn::observe(toggle_mute))}>{field("mute")}</button>
					<span {meter_style()}>{field("microphone")}</span>
					<span {meter_style()}>{field("speaker")}</span>
					<span>{field("activity")}</span>
				</div>
			},
			document,
		));
	});
}

/// What the bar shows of a thread's voice.
#[derive(Debug, Default, Clone, PartialEq)]
struct VoiceView {
	state: VoiceState,
	activity: VoiceActivity,
	levels: AudioLevels,
}

impl VoiceView {
	/// How many cells a meter spans.
	const METER_CELLS: usize = 5;
	/// The quietest level a meter shows, in decibels below full scale.
	const METER_FLOOR_DB: f32 = 60.;

	/// The voice of the thread `window` is a window of.
	fn of(voice: &VoiceQuery, window: Entity) -> Self {
		Self {
			state: voice.state(window),
			activity: voice.activity(window),
			levels: voice.levels(window),
		}
	}

	/// The bar's document, each label by its field.
	fn document(&self) -> Record {
		let voice = match self.state.on() {
			true => "Voice on",
			false => "Voice off",
		};
		let mute = match self.state.muted() {
			true => "Muted",
			false => "Mic on",
		};
		let activity = self.activity.to_string();
		Record::inline(Value::Map(
			[
				("voice".into(), Value::new(voice)),
				("mute".into(), Value::new(mute)),
				(
					"microphone".into(),
					Value::new(Self::meter("mic", self.levels.microphone)),
				),
				(
					"speaker".into(),
					Value::new(Self::meter("spk", self.levels.speaker)),
				),
				("activity".into(), Value::new(activity)),
			]
			.into_iter()
			.collect(),
		))
	}

	/// A meter of the peak `level`, from `0` to `1`, on a decibel scale,
	/// ie `mic ███░░`.
	fn meter(name: &str, level: f32) -> String {
		let db = 20. * level.max(f32::MIN_POSITIVE).log10();
		let lit = ((db + Self::METER_FLOOR_DB) / Self::METER_FLOOR_DB
			* Self::METER_CELLS as f32)
			.round()
			.clamp(0., Self::METER_CELLS as f32) as usize;
		format!(
			"{name} {}{}",
			"█".repeat(lit),
			"░".repeat(Self::METER_CELLS - lit)
		)
	}
}

/// Write each bar's document from its thread's voice, as it changes, one on
/// the page of somebody the thread is closed to saying nothing of it.
pub(super) fn sync_voice_controls(
	mut controls: Query<(Entity, &ThreadRef, &mut Record), With<VoiceControls>>,
	readers: ThreadReaders,
	voice: VoiceQuery,
) {
	for (bar, thread_ref, mut document) in controls.iter_mut() {
		let window = thread_ref.thread();
		let view = match readers.may_read(bar, window) {
			MayRead::Yes => VoiceView::of(&voice, window),
			_ => VoiceView::default(),
		};
		document.set_if_neq(view.document());
	}
}

/// The bar holding `control`, and the window it is bound to.
fn controls_of<'a>(
	control: Entity,
	parents: &Query<&ChildOf>,
	controls: &'a Query<(&VoiceControls, &ThreadRef)>,
) -> Option<(&'a VoiceControls, Entity)> {
	parents
		.iter_ancestors_inclusive(control)
		.find_map(|entity| controls.get(entity).ok())
		.map(|(controls, thread_ref)| (controls, thread_ref.thread()))
}

/// The voice toggle: turn its thread's voice on, or off.
fn toggle_voice(
	ev: On<PointerUp>,
	parents: Query<&ChildOf>,
	controls: Query<(&VoiceControls, &ThreadRef)>,
	readers: ThreadReaders,
	voice: VoiceQuery,
	mut commands: Commands,
) {
	if let Some((controls, window)) =
		controls_of(ev.event_target(), &parents, &controls)
		&& readers.may_read(ev.event_target(), window) == MayRead::Yes
	{
		commands.trigger(SetVoice {
			entity: window,
			on: !voice.state(window).on(),
			actor: controls.actor.clone(),
		});
	}
}

/// The mute toggle: mute its thread's microphone, or open it.
fn toggle_mute(
	ev: On<PointerUp>,
	parents: Query<&ChildOf>,
	controls: Query<(&VoiceControls, &ThreadRef)>,
	readers: ThreadReaders,
	voice: VoiceQuery,
	mut commands: Commands,
) {
	if let Some((_, window)) =
		controls_of(ev.event_target(), &parents, &controls)
		&& readers.may_read(ev.event_target(), window) == MayRead::Yes
	{
		commands.trigger(SetMuted {
			entity: window,
			muted: !voice.state(window).muted(),
		});
	}
}

/// The bar: a horizontal row of controls, gapped, above the composer.
fn bar_style() -> OnSpawn {
	inline_class![
		(style::properties::DisplayProp, style::Display::Flex),
		(
			style::properties::FlexDirectionProp,
			style::Direction::Horizontal
		),
		(style::properties::ColumnGapProp, style::Length::Rem(1.)),
	]
}

/// A meter: dim, beside the toggles.
fn meter_style() -> OnSpawn {
	inline_class![Declaration::token(
		style::properties::ForegroundColor,
		colors::Outline
	),]
}
