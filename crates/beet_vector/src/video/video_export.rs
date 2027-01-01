//! [`VideoExport`], a picture's timeline encoded as an mp4.
use crate::prelude::*;
use beet_av::prelude::*;
use beet_core::exports::futures_lite::AsyncReadExt;
use beet_core::exports::futures_lite::AsyncWriteExt;
use beet_core::exports::futures_lite::future;
use core::time::Duration;

/// The picture in a tree, its outermost `<svg>`, exported as an mp4 of the
/// timeline its site was baked into ([`BakedTimeline`]): a frame every
/// `1 / fps` from the start to the end of the timeline, each drawn by the
/// sampler and the raster ([`TimelineRenderer`]) fit within the video and
/// centered on its scheme's background, piped to `ffmpeg` ([`Ffmpeg`]) and
/// encoded as H.264, muxed with the timeline's mix down as AAC
/// ([`AudioMixer::of_timeline`]) and its cues as a subtitle track
/// ([`Cues::of_timeline`]). A picture baked into no timeline is one frame.
///
/// Each frame is drawn in a world access of its own, so a world serving
/// others is held for one frame at a time, never the whole encode. The file
/// carries no creation time or metadata of its own, so two exports of one
/// document by one `ffmpeg` are the same bytes.
///
/// ```no_run
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// # async fn export(world: &AsyncWorld, site: Entity) -> Result {
/// let mp4 = VideoExport::default()
/// 	.with_width(1280)
/// 	.with_height(720)
/// 	.with_fps(30)
/// 	.export(world, site)
/// 	.await?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct VideoExport {
	/// The video's width and height in pixels.
	size: UVec2,
	/// Frames a second.
	fps: u32,
	/// The scheme its tones are resolved in, the tree's own where `None`.
	scheme: Option<ColorScheme>,
	/// The tool it is encoded by.
	ffmpeg: Ffmpeg,
}

impl Default for VideoExport {
	/// [`Self::WIDTH`] by [`Self::HEIGHT`] at [`Self::FPS`], in the tree's
	/// own scheme.
	fn default() -> Self {
		Self {
			size: UVec2::new(Self::WIDTH, Self::HEIGHT),
			fps: Self::FPS,
			scheme: None,
			ffmpeg: default(),
		}
	}
}

impl VideoExport {
	/// The width a video is unless set.
	pub const WIDTH: u32 = 1920;
	/// The height a video is unless set.
	pub const HEIGHT: u32 = 1080;
	/// The frames a second a video plays at unless set.
	pub const FPS: u32 = 60;


	/// This video `width` pixels wide.
	pub fn with_width(mut self, width: u32) -> Self {
		self.size.x = width;
		self
	}

	/// This video `height` pixels tall.
	pub fn with_height(mut self, height: u32) -> Self {
		self.size.y = height;
		self
	}

	/// This video playing `fps` frames a second.
	pub fn with_fps(mut self, fps: u32) -> Self {
		self.fps = fps;
		self
	}

	/// This video's tones resolved in `scheme`.
	pub fn with_scheme(mut self, scheme: ColorScheme) -> Self {
		self.scheme = Some(scheme);
		self
	}

	/// This video encoded by `ffmpeg`.
	pub fn with_ffmpeg(mut self, ffmpeg: Ffmpeg) -> Self {
		self.ffmpeg = ffmpeg;
		self
	}

	/// The frames a video `duration` long holds, one at its start and one
	/// every `1 / fps` up to its end.
	pub fn frame_count(&self, duration: Duration) -> u64 {
		(duration.as_secs_f64() * self.fps as f64 + 1e-9).floor() as u64 + 1
	}

	/// The instant frame `index` shows.
	fn frame_time(&self, index: u64) -> Duration {
		Duration::from_nanos(index * 1_000_000_000 / self.fps as u64)
	}

	/// The mp4 of the picture in the tree at `root`, every frame drawn in
	/// `world` and the picture left at the last.
	///
	/// # Errors
	/// Errors where the size is odd or zero, the rate zero, `ffmpeg` or an
	/// encoder it needs is missing ([`Ffmpeg::require`]), the tree holds no
	/// `<svg>`, a frame cannot be drawn, or `ffmpeg` fails, with what it
	/// reported.
	pub async fn export(
		&self,
		world: &AsyncWorld,
		root: Entity,
	) -> Result<MediaBytes> {
		self.validate()?;
		self.ffmpeg.require().await?;
		let export = self.clone();
		let parts =
			world.with(move |world: &mut World| export.parts(world, root));
		let ExportParts {
			renderer,
			background,
			duration,
			sound,
			cues,
		} = parts.await?;

		// the sound and its words are read from files, the frames piped
		let dir = TempDir::new()?;
		let channels = sound.as_ref().map(|mix| mix.format.channels);
		let sound = match sound {
			Some(mix) => {
				let path = dir.join("sound.wav");
				let wav = AudioClip::Pcm(mix).into_wav()?;
				fs_ext::write_async(&path, wav.bytes()).await?;
				Some(path)
			}
			None => None,
		};
		let cues = match cues {
			Some(cues) => {
				let path = dir.join("cues.vtt");
				fs_ext::write_async(&path, cues).await?;
				Some(path)
			}
			None => None,
		};
		let output = dir.join("video.mp4");
		let mut child = self
			.ffmpeg
			.command()
			.with_args(self.args(
				sound.as_ref(),
				channels.unwrap_or(1),
				cues.as_ref(),
				&output,
			))
			.spawn_piped()?;
		let mut stdin = child
			.take_stdin()
			.ok_or_else(|| bevyhow!("`ffmpeg`'s input was not piped"))?;
		let mut stderr = child
			.take_stderr()
			.ok_or_else(|| bevyhow!("`ffmpeg`'s errors were not piped"))?;

		let count = self.frame_count(duration);
		info!(
			"exporting {count} frames at {}x{}, {} a second",
			self.size.x, self.size.y, self.fps
		);
		// frames written as `ffmpeg` reports, so neither pipe fills, the
		// input owned so it closes at the last frame
		let frames = async move {
			for index in 0..count {
				let time = self.frame_time(index);
				let renderer = renderer.clone();
				let frame = world
					.with(move |world: &mut World| -> Result<Vec<u8>> {
						renderer
							.frame(world, time)?
							.over(background)
							.to_rgba()
							.xok()
					})
					.await?;
				stdin.write_all(&frame).await?;
			}
			// `ffmpeg` encodes to the end of its input
			stdin.close().await?;
			drop(stdin);
			Ok::<_, BevyError>(())
		};
		let reported = async {
			let mut reported = String::new();
			stderr.read_to_string(&mut reported).await.ok();
			reported
		};
		let (written, reported) = future::zip(frames, reported).await;
		let status = child.status().await?;
		if !status.success() {
			bevybail!(
				"`ffmpeg` failed exporting a video ({status}): {reported}"
			);
		}
		written?;
		MediaBytes::new(MediaType::Mp4, fs_ext::read_async(&output).await?)
			.xok()
	}

	/// Refuses a size H.264's 4:2:0 color cannot hold, or no frames.
	fn validate(&self) -> Result {
		if self.size.x == 0
			|| self.size.y == 0
			|| self.size.x % 2 != 0
			|| self.size.y % 2 != 0
		{
			bevybail!(
				"a video's width and height are even and not zero, as its \
				 color is stored a quarter size, not {}x{}",
				self.size.x,
				self.size.y
			);
		}
		if self.fps == 0 {
			bevybail!("a video plays at least one frame a second");
		}
		Ok(())
	}

	/// What the export draws, hears and reads, from the tree at `root`.
	fn parts(self, world: &mut World, root: Entity) -> Result<ExportParts> {
		let Some(mut picture) = TimelinePicture::in_tree(world, root)? else {
			bevybail!("the tree holds no `<svg>` to export as a video");
		};
		if let Some(scheme) = self.scheme {
			picture = picture.with_scheme(scheme);
		}
		let duration = picture.duration();
		let baked = picture
			.baked()
			.and_then(|baked| world.get::<BakedTimeline>(baked.site).cloned());
		let renderer = TimelineRenderer::of(picture)
			.with_fit(RasterFit::Within(self.size));
		let background = renderer.background(world);
		let (sound, cues) = match baked {
			Some(baked) if duration > Duration::ZERO => {
				let mix =
					AudioMixer::of_timeline(&baked, &SampleTypes::of(world))?
						.mix_down();
				let cues = Cues::of_timeline(&baked);
				(
					mix.xsome(),
					(!cues.cues.is_empty()).then(|| cues.to_webvtt()),
				)
			}
			_ => (None, None),
		};
		ExportParts {
			renderer,
			background,
			duration,
			sound,
			cues,
		}
		.xok()
	}

	/// The arguments `ffmpeg` is run with: raw frames on its input, the
	/// sound of `channels` and cues from their files, the mp4 written to
	/// `output`.
	fn args(
		&self,
		sound: Option<&AbsPath>,
		channels: u16,
		cues: Option<&AbsPath>,
		output: &AbsPath,
	) -> Vec<String> {
		let mut args = vec![
			"-hide_banner".into(),
			"-loglevel".into(),
			"error".into(),
			"-y".into(),
			// the frames, straight rgba row by row
			"-f".into(),
			"rawvideo".into(),
			"-pix_fmt".into(),
			"rgba".into(),
			"-video_size".into(),
			format!("{}x{}", self.size.x, self.size.y),
			"-framerate".into(),
			self.fps.to_string(),
			"-i".into(),
			"pipe:0".into(),
		];
		let mut maps = vec!["0:v".to_string()];
		for (index, path) in [sound, cues].into_iter().flatten().enumerate() {
			args.extend(["-i".into(), path.to_string()]);
			maps.push(format!("{}", index + 1));
		}
		for map in maps {
			args.extend(["-map".into(), map]);
		}
		// 96 kbps a channel: `ffmpeg` 9.1's own aac encoder never finishes
		// mono that opens on silence at 192 kbps
		let bitrate = format!("{}k", 96 * channels.max(1) as u32);
		args.extend(
			[
				// sRGB converted to the matrix and range players assume
				"-vf",
				"scale=out_color_matrix=bt709:out_range=tv,format=yuv420p",
				"-c:v",
				"libx264",
				"-preset",
				"medium",
				"-tune",
				"animation",
				"-crf",
				"18",
				"-colorspace",
				"bt709",
				"-color_primaries",
				"bt709",
				"-color_trc",
				"bt709",
				"-color_range",
				"tv",
				"-c:a",
				"aac",
				"-b:a",
				&bitrate,
				"-c:s",
				"mov_text",
				// no creation time or metadata of its own
				"-map_metadata",
				"-1",
				"-fflags",
				"+bitexact",
				"-flags:v",
				"+bitexact",
				"-flags:a",
				"+bitexact",
				"-movflags",
				"+faststart",
			]
			.map(String::from),
		);
		args.push(output.to_string());
		args
	}
}

/// What a [`VideoExport`] reads from its tree before encoding.
struct ExportParts {
	/// Draws each frame.
	renderer: TimelineRenderer,
	/// What a frame is drawn over, since a video has no transparency.
	background: Color,
	/// How long the timeline runs.
	duration: Duration,
	/// The mix down, `None` with no timeline.
	sound: Option<AudioFrame>,
	/// The cues as WebVTT, `None` with none.
	cues: Option<String>,
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::tween::test::*;
	use beet_av::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use core::time::Duration;

	/// A dot growing over half a second, a tone as long, captioned.
	const BLOOM: &str = r##"<ShapeView size=[2, 2]>
	<CircleShape radius=0.2 bx:ref="dot" {Fill{paint: "#006C4F"}}/>
</ShapeView>
<Tween field="CircleShape.radius" to=0.8 duration="500ms"
	ease=EaseFunction::Linear {(RunOnReady, ActionOf($entity:dot))}/>
<PlayAudio src="tone.wav" {(RunOnReady, Cues{src:"words.vtt"})}/>"##;

	/// A 440 Hz tone at half scale, 48 kHz mono, half a second long, after
	/// `lead` of silence.
	fn tone(lead: Duration) -> Vec<u8> {
		let mut samples = vec![0.; AudioFormat::VOICE.frames_in(lead)];
		samples.extend(signal_ext::tone(
			440.,
			48_000,
			Duration::from_millis(500),
		));
		AudioClip::Pcm(AudioFrame::new(
			AudioFormat::VOICE,
			samples,
			Instant::now(),
		))
		.into_wav()
		.unwrap()
		.bytes()
		.to_vec()
	}

	/// [`BLOOM`] loaded and baked, and the site it was built at.
	async fn bloom() -> (World, Entity) { bloom_after(Duration::ZERO).await }

	/// [`BLOOM`] with its tone after `lead` of silence.
	async fn bloom_after(lead: Duration) -> (World, Entity) {
		let mut world = world();
		let store = BlobStore::temp();
		store
			.insert(&fwd_path!("tone.wav"), tone(lead))
			.await
			.unwrap();
		store
			.insert(
				&fwd_path!("words.vtt"),
				"WEBVTT\n\n00:00.100 --> 00:00.400\nin bloom\n",
			)
			.await
			.unwrap();
		let site = load(&mut world, store, BLOOM).await;
		// baked as a render bakes it, the world left at its end
		world
			.run_async_local_then(async move |world| {
				TimelineBaker::default().bake_at(&world, site).await
			})
			.await
			.unwrap();
		(world, site)
	}

	/// [`BLOOM`] exported as `export` asks, the world and site kept.
	async fn export(
		export: VideoExport,
	) -> (World, Entity, Result<MediaBytes>) {
		let (mut world, site) = bloom().await;
		let mp4 = world
			.run_async_local_then(async move |world| {
				export.export(&world, site).await
			})
			.await;
		(world, site, mp4)
	}

	/// A small export of [`BLOOM`], ten frames a second.
	fn small() -> VideoExport {
		VideoExport::default()
			.with_width(64)
			.with_height(48)
			.with_fps(10)
	}

	/// `args` run through `program`, `ffmpeg` or `ffprobe`, with `{}` the
	/// path of `mp4`, answering stdout.
	async fn probe(program: &str, mp4: &MediaBytes, args: &[&str]) -> Vec<u8> {
		let dir = TempDir::new().unwrap();
		let path = dir.join("video.mp4");
		fs_ext::write(&path, mp4.bytes()).unwrap();
		ChildProcess::new(program)
			.with_args(["-v", "error"])
			.with_args(args.iter().map(|arg| arg.replace("{}", path.as_str())))
			.run_async()
			.await
			.unwrap()
			.stdout
	}

	/// [`probe`] read as text.
	async fn probe_text(
		program: &str,
		mp4: &MediaBytes,
		args: &[&str],
	) -> String {
		String::from_utf8(probe(program, mp4, args).await).unwrap()
	}

	/// The video is H.264 at its size and rate, a frame every tenth of a
	/// second through the timeline, its sound the tone as AAC as long, and
	/// its words a subtitle track.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "needs ffmpeg: just test-video"]
	async fn encodes_a_picture_with_its_sound_and_words() {
		let (.., mp4) = export(small()).await;
		let mp4 = mp4.unwrap();
		mp4.media_type().xpect_eq(MediaType::Mp4);
		let stream = async |select: &str, entries: &str| {
			probe_text("ffprobe", &mp4, &[
				"-count_frames",
				"-select_streams",
				select,
				"-show_entries",
				entries,
				"-of",
				"csv=p=0",
				"{}",
			])
			.await
		};
		// 0s to 500ms inclusive
		stream(
			"v",
			"stream=codec_name,width,height,pix_fmt,r_frame_rate,nb_read_frames",
		)
		.await
		.xpect_eq("h264,64,48,yuv420p,10/1,6\n");
		stream("a", "stream=codec_name,sample_rate")
			.await
			.xpect_eq("aac,48000\n");
		stream("s", "stream=codec_name")
			.await
			.xpect_eq("mov_text\n");
		probe_text("ffmpeg", &mp4, &[
			"-i", "{}", "-map", "0:s", "-f", "webvtt", "-",
		])
		.await
		.xpect_contains("00:00.100 --> 00:00.400\nin bloom");

		let sound = probe("ffmpeg", &mp4, &[
			"-i", "{}", "-map", "0:a", "-f", "f32le", "-ac", "1", "-",
		])
		.await
		.chunks_exact(4)
		.map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
		.collect::<Vec<_>>();
		// AAC's frames of 1024 samples round the end
		(sound.len() as f32 / 48_000.).xpect_close_within(0.5, 0.03);
		// within the tone: noise in the last frame's padding crosses zero too
		signal_ext::frequency(&sound[2_400..21_600], 48_000)
			.xpect_close_within(440., 2.);
		signal_ext::rms(&sound).xpect_close_within(0.5 / 2f32.sqrt(), 0.03);
	}

	/// Mono that opens on silence encodes, which `ffmpeg` 9.1's aac encoder
	/// never finishes at 192 kbps.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "needs ffmpeg: just test-video"]
	async fn encodes_mono_opening_on_silence() {
		let (mut world, site) = bloom_after(Duration::from_secs(1)).await;
		let mp4 = world
			.run_async_local_then(async move |world| {
				small().export(&world, site).await
			})
			.await
			.unwrap();
		probe_text("ffprobe", &mp4, &[
			"-select_streams",
			"a",
			"-show_entries",
			"stream=codec_name,channels",
			"-of",
			"csv=p=0",
			"{}",
		])
		.await
		.xpect_eq("aac,1\n");
	}

	/// Two exports of one document are the same file.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "needs ffmpeg: just test-video"]
	async fn exports_the_same_file_twice() {
		let first = export(small()).await.2.unwrap();
		let second = export(small()).await.2.unwrap();
		(first.bytes() == second.bytes()).xpect_true();
	}

	/// Each frame is the picture at its instant, fit within the video and
	/// drawn over the scheme's background, as near as H.264 keeps it.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "needs ffmpeg: just test-video"]
	async fn each_frame_is_the_picture_then() {
		let (mut world, site, mp4) = export(small()).await;
		let mp4 = mp4.unwrap();
		let frames = probe("ffmpeg", &mp4, &[
			"-i", "{}", "-map", "0:v", "-f", "rawvideo", "-pix_fmt", "rgba",
			"-",
		])
		.await;
		let size = 64 * 48 * 4;
		frames.len().xpect_eq(size * 6);
		let picture =
			TimelinePicture::in_tree(&mut world, site).unwrap().unwrap();
		let renderer = TimelineRenderer::of(picture)
			.with_fit(RasterFit::Within(UVec2::new(64, 48)));
		let background = renderer.background(&mut world);
		for (index, frame) in frames.chunks_exact(size).enumerate() {
			let expected = renderer
				.frame(&mut world, Duration::from_millis(index as u64 * 100))
				.unwrap()
				.over(background);
			// lossy color at a quarter size
			Raster::from_rgba(UVec2::new(64, 48), frame)
				.unwrap()
				.agreement(&expected)
				.unwrap()
				.agrees_as_encoded()
				.xpect_true();
		}
		// the dot's center, and the background beside a square picture
		let pixel = |frame: usize, x: usize, y: usize| {
			let start = frame * size + (y * 64 + x) * 4;
			frames[start..start + 3].to_vec()
		};
		for (found, expected) in pixel(5, 32, 24).iter().zip([0x00, 0x6C, 0x4F])
		{
			found.abs_diff(expected).xpect_less_than(4);
		}
		let background = Srgba::from(background).to_u8_array();
		for (found, expected) in pixel(0, 2, 24).iter().zip(background) {
			found.abs_diff(expected).xpect_less_than(4);
		}
	}

	/// With no `ffmpeg` the export is refused naming it.
	#[beet_core::test]
	async fn refuses_without_ffmpeg() {
		export(small().with_ffmpeg(Ffmpeg::new("beet-missing-ffmpeg")))
			.await
			.2
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"runs `beet-missing-ffmpeg`, which is not installed",
			);
	}

	/// An odd size is refused, since H.264 stores color a quarter size.
	#[beet_core::test]
	async fn refuses_an_odd_size() {
		export(small().with_width(65))
			.await
			.2
			.unwrap_err()
			.to_string()
			.xpect_contains("even");
	}
}
