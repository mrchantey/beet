//! [`BakedPlayer`], a [`StaticPlayer`] played from its baked timeline where
//! its page has a runtime.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_action::prelude::*;
use beet_av::prelude::*;
use beet_ui::prelude::*;
use core::time::Duration;

/// A [`StaticPlayer`] played in a runtime, on the `<figure>` of one shown on
/// a live surface ([`SurfaceRef`]): its document built in place of the
/// derived svg and baked once, then shown each update at the player's time by
/// sampling the baked timeline, never by the live player its tweens would
/// otherwise play on ([`TimelinePlayer`]), its sound the same timeline's mix
/// down, played on the [`HeldSpeaker`] declared at or above it, and its
/// captions the cues showing then. The `<audio>` and script only a page with
/// no runtime plays are removed ([`StaticForm`]).
///
/// It opens at the time the static form was at, its slider's as the mount
/// adopted it, showing its [`PlayerPoster`] where that was never moved, until
/// it is played or sought. A [`PlayerSpeaker`] is declared as a [`Speaker`]
/// on the `<figure>` as it adopts, so only a runtime playing it opens one.
///
/// Its time is its own [`RunClock`]'s, which a [`BakedPlayer::pause`] stops
/// by its speed, from the instant [`BakedPlayer::seek`] last set, so seeking
/// is sampling the timeline elsewhere, never running it again. Its play
/// button and seek slider answer as the static form's do, the slider in
/// seconds, and it pauses at its end.
#[derive(Clone, Component)]
#[require(RunClock = RunClock::paused())]
pub struct BakedPlayer {
	/// Where the document was built and baked.
	site: Entity,
	/// The baked timeline's values at any instant.
	sampler: Arc<TimelineSampler>,
	/// How long the timeline runs.
	duration: Duration,
	/// What its calls captioned.
	cues: Arc<Vec<Cue>>,
	/// What its calls played, mixed down.
	mix: Arc<AudioFrame>,
	/// The clock's time at the last seek.
	seeked_at: Duration,
	/// The time the last seek showed.
	seeked_to: Duration,
	/// The time last shown.
	shown: Option<Duration>,
	/// The time shown until it is played or sought, its poster's.
	poster: Option<Duration>,
	/// The seconds the slider was last moved to by the player.
	slid: Option<f64>,
	/// The speaker its sound plays on, once one is found.
	output: Option<PlayerOutput>,
}

/// The speaker a [`BakedPlayer`] plays on and what it has given it.
#[derive(Clone)]
struct PlayerOutput {
	speaker: HeldSpeaker,
	/// The mix down in the speaker's format.
	mix: Arc<AudioFrame>,
	/// The frame of the mix given up to, `None` while it plays nothing.
	written: Option<usize>,
}

/// Marks a [`StaticPlayer`] whose runtime form is being built.
#[derive(Debug, Default, Clone, Copy, Component)]
struct Adopting;

impl BakedPlayer {
	/// How far ahead of the time heard its sound is given, so a late update
	/// never leaves the speaker empty.
	const CUSHION: Duration = Duration::from_millis(50);

	/// Registers the runtime form: building it for each player shown on a
	/// surface, its controls, and showing each at its time.
	pub(crate) fn register(app: &mut App) {
		app.register_type::<PlayerDocument>()
			.register_type::<PlayerToggle>()
			.register_type::<PlayerSeek>()
			.register_type::<StaticForm>()
			.add_observer(Self::on_toggle)
			.add_systems(
				Update,
				(Self::adopt, Self::follow_slider, Self::show)
					.chain()
					.after(RunClockSet),
			);
	}

	/// The time shown: the last seek's, and as far on as the clock has run
	/// since, within the timeline.
	pub fn time(&self, clock: &RunClock) -> Duration {
		(self.seeked_to + clock.now().saturating_sub(self.seeked_at))
			.min(self.duration)
	}

	/// How long the timeline runs.
	pub fn duration(&self) -> Duration { self.duration }

	/// Plays `player` from its time, from its start where it has ended.
	///
	/// # Errors
	/// Errors where `player` is no [`BakedPlayer`].
	pub fn play(world: &mut World, player: Entity) -> Result {
		let (time, duration) = Self::time_of(world, player)?;
		if time >= duration {
			Self::seek(world, player, Duration::ZERO)?;
		}
		world.get_mut::<Self>(player).unwrap().poster = None;
		world.get_mut::<RunClock>(player).unwrap().speed = 1.;
		Ok(())
	}

	/// Pauses `player` at its time, its clock stopped and its speaker
	/// emptied.
	///
	/// # Errors
	/// Errors where `player` is no [`BakedPlayer`].
	pub fn pause(world: &mut World, player: Entity) -> Result {
		Self::time_of(world, player)?;
		world.get_mut::<RunClock>(player).unwrap().speed = 0.;
		Ok(())
	}

	/// Shows `player` at `time`, playing on from there if it plays.
	///
	/// # Errors
	/// Errors where `player` is no [`BakedPlayer`].
	pub fn seek(world: &mut World, player: Entity, time: Duration) -> Result {
		let now = world
			.get::<RunClock>(player)
			.ok_or_else(|| bevyhow!("{player} is no baked player"))?
			.now();
		let mut live = world
			.get_mut::<Self>(player)
			.ok_or_else(|| bevyhow!("{player} is no baked player"))?;
		// the clock never runs back, so the seek is kept beside it
		live.seeked_at = now;
		live.seeked_to = time.min(live.duration);
		live.shown = None;
		live.poster = None;
		if let Some(output) = &mut live.output {
			output.written = None;
			output.speaker.clear()?;
		}
		Ok(())
	}

	/// Whether `player` is playing.
	pub fn is_playing(world: &World, player: Entity) -> bool {
		world.get::<Self>(player).is_some()
			&& world
				.get::<RunClock>(player)
				.is_some_and(|clock| clock.speed > 0.)
	}

	/// `player`'s time and duration.
	fn time_of(world: &World, player: Entity) -> Result<(Duration, Duration)> {
		let live = world
			.get::<Self>(player)
			.ok_or_else(|| bevyhow!("{player} is no baked player"))?;
		let clock = world.get::<RunClock>(player).unwrap();
		(live.time(clock), live.duration).xok()
	}

	/// Starts building the runtime form of each [`StaticPlayer`] shown on a
	/// surface.
	fn adopt(
		players: Populated<
			(Entity, &PlayerDocument),
			(Without<Self>, Without<Adopting>),
		>,
		tree: RenderTreeQuery,
		surfaces: Query<(), With<SurfaceRef>>,
		mut commands: Commands,
	) {
		for (player, document) in players.iter().filter(|(player, _)| {
			tree.iter_ancestors_inclusive(*player)
				.any(|ancestor| surfaces.contains(ancestor))
		}) {
			let src = document.0.clone();
			commands
				.entity(player)
				.insert(Adopting)
				.queue(move |entity: EntityWorldMut| Self::build(entity, src));
		}
	}

	/// Replaces the static form of the player `entity` with its document
	/// `src`, built where the derived svg was, then bakes it and plays it
	/// live.
	fn build(mut entity: EntityWorldMut, src: DocPath) {
		let player = entity.id();
		entity.world_scope(|world| {
			let removed = world.with_state::<(
				Query<&Children>,
				ElementQuery,
				Query<(), With<StaticForm>>,
			), _>(|(children, elements, statics)| {
				children
					.get(player)
					.into_iter()
					.flatten()
					.copied()
					.filter(|child| {
						statics.contains(*child)
							|| elements
								.get(*child)
								.is_ok_and(|element| element.tag() == "svg")
					})
					.collect::<Vec<_>>()
			});
			for child in removed {
				world.entity_mut(child).despawn();
			}
			// inert, so only the bake runs its verbs
			let site = world.spawn(Inert).id();
			world.entity_mut(player).insert_children(0, &[site]);
			// last, since it binds to its package as it lands
			world.entity_mut(site).insert(Instance::new(src.clone()));
			world.entity_mut(player).run_async_local(
				async move |entity: AsyncEntity| -> Result {
					let world = entity.world();
					TemplatePending::settle_before(&world, Self::DEADLINE)
						.await?;
					TimelineBaker::default()
						.bake_at(&world, site)
						.await
						.map_err(|err| {
							bevyhow!("`<StaticPlayer src=\"{src}\">`: {err}")
						})?;
					world
						.with(move |world: &mut World| {
							Self::adopted(world, player, site)
						})
						.await
				},
			);
		});
	}

	/// How long a player's document has to load.
	const DEADLINE: Duration = Duration::from_secs(30);

	/// Holds the timeline baked at `site` on `player`, shown at the static
	/// form's time, else its poster, and declares its speaker.
	fn adopted(world: &mut World, player: Entity, site: Entity) -> Result {
		let baked = world
			.get::<BakedTimeline>(site)
			.cloned()
			.ok_or_else(|| bevyhow!("{site} was baked into no timeline"))?;
		let duration = baked.timeline().duration();
		// where the static form was, a slider never moved holding zero
		let picked = Self::controls::<PlayerSeek>(world, player)
			.into_iter()
			.find_map(|slider| {
				world
					.get::<Value>(slider)
					.and_then(|value| value.as_f64().ok())
			})
			.filter(|seconds| *seconds > 0.)
			.map(|seconds| Duration::from_secs_f64(seconds).min(duration));
		let poster = match (picked, world.get::<PlayerPoster>(player)) {
			(None, Some(PlayerPoster::End) | None) => Some(duration),
			_ => None,
		};
		let live = Self {
			site,
			sampler: Arc::new(baked.sampler(world)?),
			duration,
			cues: Arc::new(Cues::of_timeline(&baked).cues),
			mix: Arc::new(
				AudioMixer::of_timeline(&baked, &SampleTypes::of(world))?
					.mix_down(),
			),
			// a clock of its own is required with it, at zero
			seeked_at: world
				.get::<RunClock>(player)
				.map(RunClock::now)
				.unwrap_or_default(),
			seeked_to: picked.unwrap_or_default(),
			shown: None,
			poster,
			slid: None,
			output: None,
		};
		let seconds = live.duration.as_secs_f64();
		world.entity_mut(player).remove::<Adopting>().insert(live);
		if let Some(PlayerSpeaker(device)) =
			world.get::<PlayerSpeaker>(player).cloned()
		{
			world.entity_mut(player).insert(Speaker::new(device));
		}
		for slider in Self::controls::<PlayerSeek>(world, player) {
			ElementWorldMut::new(world.entity_mut(slider))
				.set_attribute("max", seconds);
		}
		Ok(())
	}

	/// Toggles the player a pressed [`PlayerToggle`] is in.
	fn on_toggle(
		ev: On<PointerUp>,
		toggles: Query<(), With<PlayerToggle>>,
		mut commands: Commands,
	) {
		let toggle = ev.event().target;
		if !toggles.contains(toggle) {
			return;
		}
		commands.queue(move |world: &mut World| -> Result {
			let Some(player) = world
				.with_state::<AncestorQuery<Entity, With<Self>>, _>(
					|players| players.get(toggle).ok(),
				)
			else {
				return Ok(());
			};
			match Self::is_playing(world, player) {
				true => Self::pause(world, player),
				false => Self::play(world, player),
			}
		});
	}

	/// Seeks each player whose slider was moved by someone other than the
	/// player.
	fn follow_slider(world: &mut World) {
		let players = world
			.query_filtered::<Entity, With<Self>>()
			.iter(world)
			.collect::<Vec<_>>();
		for player in players {
			for slider in Self::controls::<PlayerSeek>(world, player) {
				let Some(seconds) = world
					.get::<Value>(slider)
					.and_then(|value| value.as_f64().ok())
				else {
					continue;
				};
				let slid = world.get::<Self>(player).unwrap().slid;
				if slid.is_some_and(|slid| (slid - seconds).abs() > 1e-6) {
					if let Err(err) = Self::seek(
						world,
						player,
						Duration::from_secs_f64(seconds.max(0.)),
					) {
						world.handle_command_error::<Self>(err);
					}
				}
			}
		}
	}

	/// Shows each player at its time: the timeline sampled there, its
	/// sound given to its speaker, its captions, button and slider, pausing
	/// it at its end.
	fn show(world: &mut World) {
		let players = world
			.query_filtered::<Entity, With<Self>>()
			.iter(world)
			.collect::<Vec<_>>();
		for player in players {
			if let Err(err) = Self::show_one(world, player) {
				world.handle_command_error::<Self>(err);
			}
		}
	}

	/// Shows `player` at its time.
	fn show_one(world: &mut World, player: Entity) -> Result {
		let clock = world.get::<RunClock>(player).unwrap().clone();
		let mut live = world.get::<Self>(player).unwrap().clone();
		let time = live.time(&clock);
		let playing = clock.speed > 0.;
		if playing && time >= live.duration {
			world.get_mut::<RunClock>(player).unwrap().speed = 0.;
		}
		let pictured = live.poster.unwrap_or(time);
		if live.shown != Some(pictured) {
			live.sampler.apply(world, live.site, pictured)?;
			live.shown = Some(pictured);
		}
		live.give_sound(world, player, time, playing)?;
		// the captions, button and slider
		let words = live
			.cues
			.iter()
			.filter(|cue| cue.start <= time && time < cue.end)
			.map(|cue| cue.text.as_str())
			.collect::<Vec<_>>()
			.join("\n");
		for caption in Self::children_tagged(world, player, "figcaption") {
			Self::set_text(world, caption, &words);
		}
		let label = if playing { "Pause" } else { "Play" };
		for toggle in Self::controls::<PlayerToggle>(world, player) {
			Self::set_text(world, toggle, label);
		}
		let seconds = time.as_secs_f64();
		if live.slid != Some(seconds) {
			for slider in Self::controls::<PlayerSeek>(world, player) {
				world.entity_mut(slider).insert(Value::Float(seconds));
			}
			live.slid = Some(seconds);
		}
		world.entity_mut(player).insert(live);
		Ok(())
	}

	/// Gives the speaker above `player` its sound up to `time` and a
	/// cushion past it while it plays, and empties it while it does not.
	fn give_sound(
		&mut self,
		world: &mut World,
		player: Entity,
		time: Duration,
		playing: bool,
	) -> Result {
		if self.output.is_none() {
			let speaker = world.with_state::<AncestorQuery<&HeldSpeaker>, _>(
				|speakers| speakers.get(player).ok().cloned(),
			);
			if let Some(speaker) = speaker {
				let mix = AudioClip::Pcm((*self.mix).clone())
					.into_format(speaker.format())?;
				self.output = Some(PlayerOutput {
					speaker,
					mix: Arc::new(mix),
					written: None,
				});
			}
		}
		let Some(output) = &mut self.output else {
			return Ok(());
		};
		if !playing {
			if output.written.take().is_some() {
				output.speaker.clear()?;
			}
			return Ok(());
		}
		let format = output.mix.format;
		let channels = format.channels as usize;
		let frames = output.mix.samples.len() / channels;
		let first = match output.written {
			Some(written) => written,
			None => {
				let cushion = format.frames_in(Self::CUSHION);
				output.speaker.play(AudioFrame::new(
					format,
					vec![0.; cushion * channels],
					Instant::now(),
				))?;
				format.frames_in(time)
			}
		};
		let last = format.frames_in(time).min(frames);
		if last > first {
			output.speaker.play(AudioFrame::new(
				format,
				output.mix.samples[first * channels..last * channels].to_vec(),
				Instant::now(),
			))?;
		}
		output.written = Some(last.max(first));
		Ok(())
	}

	/// The `<figure>`'s descendants marked `T`.
	fn controls<T: Component>(
		world: &mut World,
		player: Entity,
	) -> Vec<Entity> {
		world.with_state::<(Query<&Children>, Query<(), With<T>>), _>(
			|(children, marked)| {
				children
					.iter_descendants(player)
					.filter(|entity| marked.contains(*entity))
					.collect()
			},
		)
	}

	/// The `<figure>`'s children of `tag`.
	fn children_tagged(
		world: &mut World,
		player: Entity,
		tag: &str,
	) -> Vec<Entity> {
		world.with_state::<(Query<&Children>, ElementQuery), _>(
			|(children, elements)| {
				children
					.get(player)
					.into_iter()
					.flatten()
					.copied()
					.filter(|child| {
						elements
							.get(*child)
							.is_ok_and(|element| element.tag() == tag)
					})
					.collect()
			},
		)
	}

	/// Sets the text of `element`, its first text child's, adding one where
	/// it has none.
	fn set_text(world: &mut World, element: Entity, text: &str) {
		let child = world.get::<Children>(element).and_then(|children| {
			children.iter().find(|child| {
				matches!(world.get::<Value>(*child), Some(Value::Str(_)))
			})
		});
		let value = Value::Str(text.into());
		match child {
			Some(child) if world.get::<Value>(child) == Some(&value) => {}
			Some(child) => {
				world.entity_mut(child).insert(value);
			}
			None => {
				world.spawn((ChildOf(element), value));
			}
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::tween::test::*;
	use beet_action::prelude::*;
	use beet_av::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;

	/// A dot growing from half to whole over a second, playing a second of
	/// sound at half scale captioned over its second half.
	const GARDEN: &str = r##"<ShapeView size=[2, 2]>
	<CircleShape radius=0.5 bx:ref="dot"/>
</ShapeView>
<Tween field="CircleShape.radius" to=1.0 duration="1s"
	ease=EaseFunction::Linear {(RunOnReady, ActionOf($entity:dot))}/>
<PlayAudio src="hum.wav" {(RunOnReady, Cues{src:"words.vtt"})}/>"##;

	/// The rate of the speaker and the clip, so none is resampled.
	const FORMAT: AudioFormat = AudioFormat::new(1000, 1);

	/// A [`StaticPlayer`] of [`GARDEN`] posted at its start, shown on a
	/// surface beside a scripted speaker, once its runtime form is built: the
	/// world, the player, and what the speaker heard.
	async fn player() -> (World, Entity, ScriptedOutput) {
		player_of(
			r#"<StaticPlayer src="garden.bsx" folder="assets/garden" poster=PlayerPoster::Start/>"#,
			None,
		)
		.await
	}

	/// The player `markup` declares, of [`GARDEN`], shown on a surface beside
	/// a scripted speaker, its slider at `slid` seconds as a mount adopting
	/// a static form moved there leaves it, once its runtime form is built.
	async fn player_of(
		markup: &str,
		slid: Option<f64>,
	) -> (World, Entity, ScriptedOutput) {
		let mut world = world();
		let store = BlobStore::temp();
		let hum = AudioFrame::new(FORMAT, vec![0.5; 1000], Instant::now());
		for (path, bytes) in [
			(fwd_path!("garden.bsx"), GARDEN.as_bytes().to_vec()),
			(
				fwd_path!("hum.wav"),
				AudioClip::Pcm(hum).into_wav().unwrap().bytes().to_vec(),
			),
			(
				fwd_path!("words.vtt"),
				b"WEBVTT\n\n00:00.500 --> 00:01.000\nin bloom\n".to_vec(),
			),
			(
				fwd_path!("assets/garden/garden.svg"),
				br#"<svg viewBox="0 0 2 2"/>"#.to_vec(),
			),
		] {
			store.insert(&path, bytes).await.unwrap();
		}
		let linked = linked(&mut world, &store).await;
		let (output, speaker) = AudioOutput::scripted(FORMAT);
		let body = BsxParser::body(&world, markup).unwrap();
		let surface = world
			.spawn((
				SurfaceRef::self_referential(),
				store,
				linked,
				output.hold(),
			))
			.id();
		let figure = world
			.spawn_template(body)
			.unwrap()
			.insert(ChildOf(surface))
			.id();
		TemplatePending::settle_owned(&mut world).await;
		if let Some(seconds) = slid {
			let slider = world
				.query_filtered::<Entity, With<PlayerSeek>>()
				.single(&world)
				.unwrap();
			world.entity_mut(slider).insert(Value::Float(seconds));
		}
		for _ in 0..20 {
			step(&mut world, 1).await;
			if world.get::<BakedPlayer>(figure).is_some() {
				break;
			}
		}
		world.get::<BakedPlayer>(figure).xpect_some();
		(world, figure, speaker)
	}

	/// The dot's radius.
	fn radius(world: &mut World) -> f32 {
		world.query::<&CircleShape>().single(world).unwrap().radius
	}

	/// The text of the player's `tag` child.
	fn text_of(world: &mut World, player: Entity, tag: &str) -> String {
		world
			.with_state::<(Query<&Children>, ElementQuery, ElementTextQuery), _>(
				|(children, elements, text)| {
					children
						.iter_descendants(player)
						.find(|child| {
							elements
								.get(*child)
								.is_ok_and(|element| element.tag() == tag)
						})
						.map(|child| text.text_content(child))
						.unwrap_or_default()
				},
			)
	}

	/// On a surface the player builds its document in place of the derived
	/// svg, drops what only a page with no runtime plays, and shows the
	/// timeline's start.
	#[beet_core::test]
	async fn builds_its_document_live() {
		let (mut world, player, _) = player().await;
		radius(&mut world).xpect_eq(0.5);
		world
			.query_filtered::<(), With<StaticForm>>()
			.iter(&world)
			.count()
			.xpect_eq(0);
		world
			.get::<BakedPlayer>(player)
			.unwrap()
			.duration()
			.xpect_eq(millis(1000));
	}

	/// Its poster, its end by default, shows until it is played, which plays
	/// from its start.
	#[beet_core::test]
	async fn shows_its_poster_until_played() {
		let (mut world, player, _) = player_of(
			r#"<StaticPlayer src="garden.bsx" folder="assets/garden"/>"#,
			None,
		)
		.await;
		step(&mut world, 1).await;
		radius(&mut world).xpect_eq(1.);
		BakedPlayer::play(&mut world, player).unwrap();
		step(&mut world, 1).await;
		radius(&mut world).xpect_less_than(0.6);
	}

	/// Built over a static form moved to 750ms, it opens there.
	#[beet_core::test]
	async fn opens_where_the_static_form_was() {
		let (mut world, _, _) = player_of(
			r#"<StaticPlayer src="garden.bsx" folder="assets/garden"/>"#,
			Some(0.75),
		)
		.await;
		step(&mut world, 1).await;
		radius(&mut world).xpect_close_within(0.875, 1e-3);
	}

	/// Pressing play runs its clock, the picture, captions and sound
	/// following it, and pressing again pauses it there.
	#[beet_core::test]
	async fn plays_and_pauses_on_a_press() {
		let (mut world, player, mut speaker) = player().await;
		let toggle = world
			.query_filtered::<Entity, With<PlayerToggle>>()
			.single(&world)
			.unwrap();
		let press = |world: &mut World| {
			world.entity_mut(toggle).trigger(|target| PointerUp {
				target,
				pointer: Entity::PLACEHOLDER,
			});
			world.flush();
		};
		press(&mut world);
		BakedPlayer::is_playing(&world, player).xpect_true();
		// 40 updates of 16ms, the speaker heard as a device hears it
		let mut heard = Vec::new();
		for _ in 0..40 {
			step(&mut world, 1).await;
			heard.extend(speaker.render(16).samples);
		}
		let time = {
			let clock = world.get::<RunClock>(player).unwrap();
			world.get::<BakedPlayer>(player).unwrap().time(clock)
		};
		time.xpect_eq(millis(640));
		radius(&mut world).xpect_close_within(0.82, 0.01);
		text_of(&mut world, player, "figcaption").xpect_eq("in bloom");
		text_of(&mut world, player, "button").xpect_eq("Pause");
		// the hum at half scale, behind a cushion of silence, mixed down at
		// 48 kHz and back so ringing by thousandths as it starts
		let first = heard.iter().position(|sample| *sample != 0.).unwrap();
		(first >= 50).xpect_true();
		heard[first..]
			.iter()
			.all(|sample| (sample - 0.5).abs() < 0.01)
			.xpect_true();
		(heard.len() - first > 500).xpect_true();
		press(&mut world);
		step(&mut world, 10).await;
		radius(&mut world).xpect_close_within(0.82, 0.01);
		text_of(&mut world, player, "button").xpect_eq("Play");
	}

	/// A seek shows the timeline at the time sought, paused or playing on,
	/// and the slider moved by a person seeks.
	#[beet_core::test]
	async fn seeks_by_sampling() {
		let (mut world, player, _) = player().await;
		BakedPlayer::seek(&mut world, player, millis(750)).unwrap();
		step(&mut world, 1).await;
		radius(&mut world).xpect_close_within(0.875, 1e-3);
		text_of(&mut world, player, "figcaption").xpect_eq("in bloom");
		let slider = world
			.query_filtered::<Entity, With<PlayerSeek>>()
			.single(&world)
			.unwrap();
		world.entity_mut(slider).insert(Value::Float(0.25));
		step(&mut world, 1).await;
		radius(&mut world).xpect_close_within(0.625, 1e-3);
		text_of(&mut world, player, "figcaption").xpect_eq("");
		// played to its end, it pauses there
		BakedPlayer::play(&mut world, player).unwrap();
		step(&mut world, 60).await;
		BakedPlayer::is_playing(&world, player).xpect_false();
		radius(&mut world).xpect_eq(1.);
	}
}
