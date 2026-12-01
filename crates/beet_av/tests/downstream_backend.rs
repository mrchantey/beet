//! A backend installed from outside `beet_av`, as an adapter crate installs
//! its board's microphone, and devices opened through it by name. Its own
//! process, since the installed backend is a process global, and run with
//! every feature too, since an installed backend wins over any feature's.
beet_core::test_main!();

#[cfg(feature = "ring")]
mod board {
	use beet_av::prelude::*;
	use beet_core::prelude::*;
	use std::sync::Arc;

	/// A board's devices: a microphone whose driver pushes a tone into the
	/// seam's ring as its DMA callback would, a speaker it renders, and a
	/// camera answering the frame its sensor last read out.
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
				DeviceKind::VideoInput => "board-camera",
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

		fn open_video_input(
			&self,
			name: &str,
		) -> LocalBoxedFuture<'static, Result<VideoInput>> {
			let name = SmolStr::new(name);
			Box::pin(async move {
				// the sensor's readout: a green field
				VideoInput::scripted(name, vec![VideoFrame::solid(8, 6, [
					0, 255, 0,
				])])
			})
		}
	}

	#[beet_core::test]
	async fn opens_devices_through_an_installed_backend() {
		AvBackend::install(BoardBackend).unwrap();
		AvBackend::install(BoardBackend).xpect_err();

		// installed, so no feature's default is
		let backend = AvBackend::try_install_default().unwrap();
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

		let frame = VideoInput::open("board-camera")
			.await
			.unwrap()
			.latest()
			.await
			.unwrap();
		(frame.format.width, frame.format.height).xpect_eq((8, 6));
		frame.mean_color().unwrap().xpect_eq([0., 255., 0.]);
	}
}
