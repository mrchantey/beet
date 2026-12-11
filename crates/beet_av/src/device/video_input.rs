//! [`VideoInput`], a camera by name, whatever backend opened it.
use crate::prelude::*;
use beet_core::exports::futures_lite::Stream;
use core::any::Any;
use core::pin::Pin;
use core::task::Context;
use core::task::Poll;

/// A camera: a stream of [`VideoFrame`], opened by device name through the
/// installed [`AvBackend`] ([`Self::open`]), or scripted for a test with no
/// backend at all ([`Self::scripted`]).
///
/// A camera's consumer often wants one picture rather than every frame, so
/// beside the stream it answers the newest frame on demand
/// ([`Self::latest`]) and a jpeg still of it ([`Self::still`]). The stream
/// ends when the device does and errors when it fails. Dropping the handle
/// closes the device.
pub struct VideoInput {
	name: SmolStr,
	source: Box<dyn VideoSource>,
}

/// What a [`VideoInput`] reads from: a backend's live half of one camera.
/// Never `Send`, since a browser's media stream is not.
pub trait VideoSource: 'static {
	/// The format frames arrive in, once the camera has said.
	fn format(&self) -> Option<VideoFormat>;
	/// The next captured frame, `None` once the device ends.
	fn poll_frame(
		&mut self,
		cx: &mut Context<'_>,
	) -> Poll<Option<Result<VideoFrame>>>;
	/// The newest frame captured, waiting only for the first.
	fn latest(&mut self) -> LocalBoxedFuture<'_, Result<VideoFrame>>;
	/// A jpeg still of the newest frame. A source that encodes its own, ie
	/// a browser through its canvas, answers it here; by default the newest
	/// frame is taken as a still ([`VideoFrame::into_still`]).
	fn still(
		&mut self,
		options: StillOptions,
	) -> LocalBoxedFuture<'_, Result<MediaBytes>> {
		Box::pin(async move { self.latest().await?.into_still(options) })
	}
	/// This source, so a backend can reach its own, ie a browser's stream.
	fn as_any(&self) -> &dyn Any;
}

/// A camera playing given frames in order, one each time it is asked,
/// looping: what [`VideoInput::scripted`] reads.
struct ScriptedVideo {
	frames: Vec<VideoFrame>,
	next: usize,
}

impl VideoInput {
	/// Open the camera named `name` through the installed backend,
	/// [`DeviceInfo::DEFAULT`] for its default.
	///
	/// ## Errors
	///
	/// Errors when no backend is installed, or it has no such camera.
	pub async fn open(name: &str) -> Result<Self> {
		AvBackend::try_install_default()?
			.open_video_input(name)
			.await
	}

	/// An input named `name` reading `source`.
	pub fn new(name: impl Into<SmolStr>, source: impl VideoSource) -> Self {
		Self {
			name: name.into(),
			source: Box::new(source),
		}
	}

	/// A scripted camera named `name` playing `frames` in order, one each
	/// time it is asked, its stream, [`Self::latest`] and [`Self::still`]
	/// alike, looping so successive stills see successive frames. A still
	/// is a frame of [`PixelFormat::Jpeg`] ([`VideoFrame::from_jpeg`]).
	///
	/// ## Errors
	///
	/// Errors when `frames` is empty.
	pub fn scripted(
		name: impl Into<SmolStr>,
		frames: Vec<VideoFrame>,
	) -> Result<Self> {
		if frames.is_empty() {
			bevybail!("a scripted camera needs at least one frame to play");
		}
		Self::new(name, ScriptedVideo { frames, next: 0 }).xok()
	}

	/// The device's name.
	pub fn name(&self) -> &str { &self.name }

	/// The format frames arrive in, once the camera has said.
	pub fn format(&self) -> Option<VideoFormat> { self.source.format() }

	/// The newest frame captured, waiting only for the first.
	///
	/// ## Errors
	///
	/// Errors when the camera fails or ends before a first frame.
	pub async fn latest(&mut self) -> Result<VideoFrame> {
		self.source.latest().await
	}

	/// A jpeg still of the newest frame: a camera already encoding jpeg
	/// answers its own, a browser encodes through its canvas, anything else
	/// is encoded by the `jpeg` feature.
	///
	/// ## Errors
	///
	/// Errors when the camera fails, or the frame must be encoded and this
	/// build cannot.
	pub async fn still(&mut self, options: StillOptions) -> Result<MediaBytes> {
		self.source.still(options).await
	}

	/// The source, for a backend reaching its own.
	pub fn source(&self) -> &dyn Any { self.source.as_any() }
}

impl Stream for VideoInput {
	type Item = Result<VideoFrame>;

	fn poll_next(
		mut self: Pin<&mut Self>,
		cx: &mut Context<'_>,
	) -> Poll<Option<Self::Item>> {
		self.source.poll_frame(cx)
	}
}

impl core::fmt::Debug for VideoInput {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("VideoInput")
			.field("name", &self.name)
			.field("format", &self.format())
			.finish()
	}
}

impl ScriptedVideo {
	fn play(&mut self) -> VideoFrame {
		let mut frame = self.frames[self.next % self.frames.len()].clone();
		self.next += 1;
		frame.captured = Instant::now();
		frame
	}
}

impl VideoSource for ScriptedVideo {
	fn format(&self) -> Option<VideoFormat> {
		Some(self.frames[self.next % self.frames.len()].format)
	}

	fn poll_frame(
		&mut self,
		_cx: &mut Context<'_>,
	) -> Poll<Option<Result<VideoFrame>>> {
		Poll::Ready(Some(Ok(self.play())))
	}

	fn latest(&mut self) -> LocalBoxedFuture<'_, Result<VideoFrame>> {
		let frame = self.play();
		Box::pin(async move { frame.xok() })
	}

	fn as_any(&self) -> &dyn Any { self }
}


#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[beet_core::test]
	async fn a_scripted_camera_plays_its_frames_in_turn() {
		let red = VideoFrame::solid(4, 4, [255, 0, 0]);
		let blue = VideoFrame::solid(4, 4, [0, 0, 255]);
		let mut camera =
			VideoInput::scripted("scripted", vec![red.clone(), blue.clone()])
				.unwrap();
		camera
			.latest()
			.await
			.unwrap()
			.data
			.xpect_eq(red.data.clone());
		camera
			.next()
			.await
			.unwrap()
			.unwrap()
			.data
			.xpect_eq(blue.data);
		// looping, so a third ask sees the first again
		camera.latest().await.unwrap().data.xpect_eq(red.data);
		VideoInput::scripted("empty", vec![]).xpect_err();
	}

	#[cfg(feature = "jpeg")]
	#[beet_core::test]
	async fn a_scripted_still_decodes_as_its_frame() {
		let mut camera =
			VideoInput::scripted("scripted", vec![VideoFrame::solid(
				32,
				24,
				[20, 40, 200],
			)])
			.unwrap();
		let still = camera.still(default()).await.unwrap();
		let color =
			VideoFrame::from_jpeg(still.bytes().to_vec(), Instant::now())
				.unwrap()
				.into_rgb8()
				.unwrap()
				.mean_color()
				.unwrap();
		color[2].xpect_close_within(200., 4.);
		color[0].xpect_close_within(20., 4.);
	}
}
