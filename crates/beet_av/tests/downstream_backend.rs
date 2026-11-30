//! A backend installed from outside `beet_av`, as an adapter crate installs
//! its board's microphone, and devices opened through it by name. Its own
//! process, since the installed backend is a process global.
//!
//! A build with a backend feature selects that backend over any installed
//! one, as `Request::send` prefers its transport features, so the proof
//! runs where none is enabled, ie `cargo test -p beet_av`.
beet_core::test_main!();

#[cfg(not(any(feature = "cpal", feature = "media_devices")))]
mod board {
	use beet_av::prelude::*;
	use beet_core::prelude::*;
	use std::sync::Arc;

	/// A board's devices: a microphone whose driver pushes a tone into the
	/// seam's ring as its DMA callback would, and a speaker it renders.
	struct BoardBackend;

	impl AvBackendProvider for BoardBackend {
		fn describe(&self) -> String { "a board's I2S devices".into() }

		fn devices(
			&self,
			kind: DeviceKind,
		) -> LocalBoxedFuture<'static, Result<Vec<DeviceInfo>>> {
			let name = match kind {
				DeviceKind::AudioInput => "board-mic",
				DeviceKind::AudioOutput => "board-speaker",
			};
			Box::pin(async move {
				vec![DeviceInfo {
					name: name.into(),
					description: format!("the board's {name}"),
					kind,
					is_default: true,
				}]
				.xok()
			})
		}

		fn open_audio_input(
			&self,
			name: &str,
		) -> LocalBoxedFuture<'static, Result<AudioInput>> {
			let name = SmolStr::new(name);
			Box::pin(async move {
				if name != "board-mic" && name != DeviceInfo::DEFAULT {
					bevybail!("the board has no microphone `{name}`");
				}
				let ring =
					Arc::new(CaptureRing::new(AudioFormat::new(16_000, 1)));
				// the driver's callback: a tenth of a second of tone
				ring.push(
					Instant::now(),
					signal_ext::tone(500., 16_000, Duration::from_millis(100)),
				);
				ring.close();
				AudioInput::new(name, RingSource::new(ring, None)).xok()
			})
		}

		fn open_audio_output(
			&self,
			name: &str,
		) -> LocalBoxedFuture<'static, Result<AudioOutput>> {
			let name = SmolStr::new(name);
			Box::pin(async move {
				let ring =
					Arc::new(PlaybackRing::new(AudioFormat::new(16_000, 1)));
				AudioOutput::new(name, RingSink::new(ring, None)).xok()
			})
		}
	}

	#[beet_core::test]
	async fn opens_devices_through_an_installed_backend() {
		AvBackend::get().xpect_err();
		AvBackend::install(BoardBackend).unwrap();
		AvBackend::install(BoardBackend).xpect_err();

		let backend = AvBackend::get().unwrap();
		backend.describe().xpect_eq("a board's I2S devices");
		backend.devices(DeviceKind::AudioInput).await.unwrap()[0]
			.name
			.xpect_eq("board-mic");

		let mut input = AudioInput::open("board-mic").await.unwrap();
		let mut samples = Vec::new();
		while let Some(frame) = input.next().await {
			samples.extend(frame.unwrap().samples);
		}
		samples.len().xpect_eq(1600);
		signal_ext::frequency(&samples, 16_000).xpect_close_within(500., 2.);

		AudioOutput::open("board-speaker")
			.await
			.unwrap()
			.format()
			.xpect_eq(AudioFormat::new(16_000, 1));
		AudioInput::open("elsewhere").await.xpect_err();
	}
}
