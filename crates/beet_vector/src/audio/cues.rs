//! [`Cues`], text timed beside whatever it captions, and [`Cue`], one line
//! of it.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::exports::bevy::ecs::lifecycle::HookContext;
use beet_core::exports::bevy::ecs::world::DeferredWorld;
use beet_net::prelude::*;
use core::fmt::Write;
use core::time::Duration;

/// Text with a start and an end, what captions and subtitles are made of,
/// timed from the call of the action it sits beside (the glossary's Cue).
#[derive(Debug, Default, Clone, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub struct Cue {
	/// When it shows, from the call it captions.
	pub start: Duration,
	/// When it stops showing.
	pub end: Duration,
	/// What it says, one line or several.
	pub text: String,
}

/// The cues beside whatever they caption, each timed from every call of the
/// action on the same entity, so moving a clip moves its words. They work
/// beside any action that runs over time (one parking on its
/// [`Running`], ie [`PlayAudio`], [`Tween`] or `EndInDuration`), so captions
/// exist without sound. Not called a transcript, which is `beet_av`'s word
/// for what a recognizer heard.
///
/// Written inline, or read from the WebVTT file `src` of the package as the
/// document builds, its cues replacing any inline:
///
/// ```bsx
/// <PlayAudio src="assets/splash/narration.wav" {Cues{src: "assets/splash/narration.vtt"}}/>
/// <EndInDuration duration="2s" {Cues{cues: [Cue{start: "0s", end: "2s", text: "a pause"}]}}/>
/// ```
///
/// A baked timeline's cues are each call's, moved to when it began and cut
/// where it ended ([`Self::of_timeline`]), and `<Subtitles/>` (`player`)
/// shows them in the picture.
///
/// ## Errors
///
/// A `src` that cannot be read or parsed is raised through the world's
/// command error handler, naming it.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = Cues::on_insert)]
pub struct Cues {
	/// The cues, in the order they start.
	pub cues: Vec<Cue>,
	/// A WebVTT file of the package to read them from, `None` for inline.
	pub src: Option<FwdPath>,
}

impl Cue {
	/// A cue of `text` from `start` to `end`.
	pub fn new(
		start: Duration,
		end: Duration,
		text: impl Into<String>,
	) -> Self {
		Self {
			start,
			end,
			text: text.into(),
		}
	}

	/// This cue moved later by `offset`.
	pub fn after(mut self, offset: Duration) -> Self {
		self.start += offset;
		self.end += offset;
		self
	}
}

impl Cues {
	/// Inline `cues`, sorted by when each starts.
	pub fn new(cues: impl IntoIterator<Item = Cue>) -> Self {
		let mut cues = cues.into_iter().collect::<Vec<_>>();
		cues.sort_by_key(|cue| cue.start);
		Self { cues, src: None }
	}

	/// Cues read from the WebVTT file `src` as the document builds.
	pub fn src(src: FwdPath) -> Self {
		Self {
			cues: Vec::new(),
			src: Some(src),
		}
	}

	/// Registers cues, their files and their recording in a bake.
	pub(crate) fn register(app: &mut App) {
		app.register_type::<Self>()
			.register_type::<Cue>()
			.register_type::<Vec<Cue>>()
			.add_observer(Self::on_start);
	}

	/// Every cue of a baked timeline: each call's, moved to when the call
	/// began and cut where it ended, so a cue past a run cut short is
	/// dropped, in the order they start.
	pub fn of_timeline(baked: &BakedTimeline) -> Self {
		let mut cues = Vec::new();
		for (began, edit) in baked.timeline().iter() {
			let TimelineEdit::Call { target, duration } = edit else {
				continue;
			};
			let Some(called) = baked.media().cues().get(target) else {
				continue;
			};
			let ended = duration.map(|duration| began + duration);
			cues.extend(
				called
					.iter()
					.map(|cue| cue.clone().after(began))
					.filter(|cue| ended.is_none_or(|ended| cue.start < ended))
					.map(|mut cue| {
						if let Some(ended) = ended {
							cue.end = cue.end.min(ended);
						}
						cue
					}),
			);
		}
		Self::new(cues)
	}

	/// The cue showing at `time`, the latest begun of those showing.
	pub fn showing(&self, time: Duration) -> Option<&Cue> {
		self.cues
			.iter()
			.filter(|cue| cue.start <= time && time < cue.end)
			.last()
	}

	/// Reads WebVTT `text`: its header, then cues of a timing line, ie
	/// `00:01.000 --> 00:02.500`, and the lines of text below it, skipping
	/// each cue's identifier and settings and every `NOTE`, `STYLE` and
	/// `REGION` block.
	///
	/// ## Errors
	///
	/// Errors where it has no `WEBVTT` header, or a timing is malformed.
	pub fn parse_webvtt(text: &str) -> Result<Self> {
		let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
		let mut blocks =
			text.split("\n\n").map(|block| block.trim_matches('\n'));
		let header = blocks.next().unwrap_or_default();
		if !header.starts_with("WEBVTT") {
			bevybail!("not WebVTT: it begins with no `WEBVTT` header");
		}
		let mut cues = Vec::new();
		for block in blocks.filter(|block| !block.trim().is_empty()) {
			let mut lines = block.lines();
			let Some(first) = lines.next() else {
				continue;
			};
			if ["NOTE", "STYLE", "REGION"]
				.iter()
				.any(|kind| first.starts_with(kind))
			{
				continue;
			}
			// an identifier line comes before the timing
			let timing = match first.contains("-->") {
				true => first,
				false => lines.next().unwrap_or_default(),
			};
			let Some((start, rest)) = timing.split_once("-->") else {
				bevybail!("a WebVTT cue with no timing: `{block}`");
			};
			let end = rest.split_whitespace().next().unwrap_or_default();
			cues.push(Cue::new(
				Self::parse_time(start.trim())?,
				Self::parse_time(end)?,
				lines.map(Self::unescape).collect::<Vec<_>>().join("\n"),
			));
		}
		Self::new(cues).xok()
	}

	/// These cues as WebVTT, each timing `hh:mm:ss.mmm`.
	pub fn to_webvtt(&self) -> String {
		let mut out = String::from("WEBVTT\n");
		for cue in &self.cues {
			let _ = write!(
				out,
				"\n{} --> {}\n{}\n",
				Self::format_time(cue.start),
				Self::format_time(cue.end),
				Self::escape(&cue.text)
			);
		}
		out
	}

	/// A WebVTT timestamp, `hh:mm:ss.mmm` or `mm:ss.mmm`.
	fn parse_time(text: &str) -> Result<Duration> {
		let malformed = || bevyhow!("a malformed WebVTT timestamp: `{text}`");
		let (clock, millis) = text.split_once('.').ok_or_else(malformed)?;
		let parts = clock
			.split(':')
			.map(|part| part.parse::<u64>().map_err(|_| malformed()))
			.collect::<Result<Vec<_>>>()?;
		let seconds = match parts.as_slice() {
			[minutes, seconds] => minutes * 60 + seconds,
			[hours, minutes, seconds] => hours * 3600 + minutes * 60 + seconds,
			_ => return Err(malformed()),
		};
		if millis.len() != 3 {
			return Err(malformed());
		}
		let millis = millis.parse::<u64>().map_err(|_| malformed())?;
		Duration::from_millis(seconds * 1000 + millis).xok()
	}

	/// `time` as `hh:mm:ss.mmm`, to the millisecond.
	fn format_time(time: Duration) -> String {
		let millis = time.as_millis();
		format!(
			"{:02}:{:02}:{:02}.{:03}",
			millis / 3_600_000,
			millis / 60_000 % 60,
			millis / 1000 % 60,
			millis % 1000
		)
	}

	/// Text as a WebVTT cue holds it, its markup characters escaped and no
	/// blank line, which would end the cue.
	fn escape(text: &str) -> String {
		text.replace('&', "&amp;")
			.replace('<', "&lt;")
			.replace('>', "&gt;")
			.lines()
			.filter(|line| !line.trim().is_empty())
			.collect::<Vec<_>>()
			.join("\n")
	}

	/// A line of a WebVTT cue as text, its escapes read.
	fn unescape(line: &str) -> String {
		line.replace("&lt;", "<")
			.replace("&gt;", ">")
			.replace("&nbsp;", "\u{a0}")
			.replace("&amp;", "&")
	}

	/// Reads `src` as the document builds, parked so a settle waits for it.
	fn on_insert(mut world: DeferredWorld, cx: HookContext) {
		let Some(src) = world
			.get::<Self>(cx.entity)
			.and_then(|cues| cues.src.clone())
		else {
			return;
		};
		world.commands().entity(cx.entity).queue(
			move |mut entity: EntityWorldMut| {
				if !entity.world().contains_resource::<AsyncWorld>() {
					return;
				}
				let label = format!("<Cues src=\"{src}\">");
				if let Err(err) = TemplatePending::park_task(
					&mut entity,
					PendingKind::Passive,
					label,
					async move |entity, guard| {
						let read = Self::read(&entity, &src).await;
						let id = entity.id();
						entity
							.world()
							.with(move |world: &mut World| {
								match read {
									Ok(read) => {
										if let Some(mut cues) =
											world.get_mut::<Self>(id)
										{
											cues.cues = read.cues;
										}
									}
									Err(err) => {
										world.handle_command_error::<Self>(err)
									}
								}
								guard.resolve(world);
							})
							.await;
					},
				) {
					entity.world_scope(|world| {
						world.handle_command_error::<Self>(err)
					});
				}
			},
		);
	}

	/// The cues of the WebVTT file `src` in the store `entity` resolves, or as
	/// another build of its document read them ([`ReadMedia`]).
	async fn read(entity: &AsyncEntity, src: &FwdPath) -> Result<Self> {
		if let Some(cues) = ReadMedia::cues(entity, src).await? {
			return Self { cues, src: None }.xok();
		}
		let store = entity
			.with_state::<AncestorQuery<&BlobStore>, _>(|entity, stores| {
				stores.get(entity).cloned()
			})
			.await?
			.map_err(|_| {
				bevyhow!("`<Cues src=\"{src}\">` has no store to read it from")
			})?;
		let bytes = store.get(src).await.map_err(|err| {
			bevyhow!("`<Cues src=\"{src}\">` cannot be read: {err}")
		})?;
		let text = core::str::from_utf8(&bytes)
			.map_err(|_| bevyhow!("`<Cues src=\"{src}\">` is not text"))?;
		Self::parse_webvtt(text)
			.map_err(|err| bevyhow!("`<Cues src=\"{src}\">`: {err}"))
	}

	/// As a run beside cues starts in a bake, records its cues.
	fn on_start(
		ev: On<StartRunning<()>>,
		mut commands: Commands,
		cues: Query<&Cues>,
	) {
		let action = ev.event().entity;
		let Ok(cues) = cues.get(action) else {
			return;
		};
		let cues = cues.cues.clone();
		commands.queue(move |world: &mut World| {
			let Ok(clock) = world
				.with_state::<ClockQuery, _>(|clocks| clocks.clock(action))
			else {
				return;
			};
			TimelineMedia::record_cues(world, clock, action, cues);
		});
	}
}


#[cfg(test)]
mod test {
	use crate::prelude::*;
	use core::time::Duration;

	fn millis(millis: u64) -> Duration { Duration::from_millis(millis) }

	#[beet_core::test]
	fn round_trips_webvtt() {
		let cues = Cues::new([
			Cue::new(millis(2650), millis(5400), "Beet, a person-centered OS"),
			Cue::new(millis(0), millis(1200), "one & <two>\nlines"),
		]);
		let text = cues.to_webvtt();
		text.clone().xpect_eq(
			"WEBVTT\n\n00:00:00.000 --> 00:00:01.200\none &amp; &lt;two&gt;\nlines\n\n00:00:02.650 --> 00:00:05.400\nBeet, a person-centered OS\n",
		);
		Cues::parse_webvtt(&text).unwrap().xpect_eq(cues);
	}

	#[beet_core::test]
	fn reads_identifiers_settings_and_notes() {
		Cues::parse_webvtt(
			"\u{feff}WEBVTT - the splash\r\n\r\nNOTE a comment\r\n\r\nintro\r\n01:02.003 --> 01:04.000 align:start\r\nhello\r\n",
		)
		.unwrap()
		.cues
		.xpect_eq(vec![Cue::new(millis(62_003), millis(64_000), "hello")]);
	}

	#[beet_core::test]
	fn refuses_what_is_not_webvtt() {
		Cues::parse_webvtt("00:01.000 --> 00:02.000\nhi")
			.unwrap_err()
			.to_string()
			.xpect_contains("no `WEBVTT` header");
		Cues::parse_webvtt("WEBVTT\n\n1.5 --> 2.0\nhi")
			.unwrap_err()
			.to_string()
			.xpect_contains("malformed WebVTT timestamp: `1.5`");
	}

	#[beet_core::test]
	fn shows_the_latest_begun() {
		let cues = Cues::new([
			Cue::new(millis(0), millis(1000), "first"),
			Cue::new(millis(500), millis(800), "over"),
		]);
		cues.showing(millis(600))
			.unwrap()
			.text
			.as_str()
			.xpect_eq("over");
		cues.showing(millis(900))
			.unwrap()
			.text
			.as_str()
			.xpect_eq("first");
		cues.showing(millis(1000)).xpect_none();
	}
}
