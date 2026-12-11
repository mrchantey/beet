//! [`NativeBackend`]'s cameras, through nokhwa: V4L2 on Linux,
//! AVFoundation on macOS, Media Foundation on Windows.
//!
//! A camera is captured on a thread of its own, since nokhwa's capture
//! blocks for each frame, keeping the newest frame for [`VideoInput::latest`]
//! and offering each to the stream, dropping any the reader has not taken.
//! A camera already encoding jpeg (`MJPG`) is captured as jpeg, so its still
//! is its own; any other format is converted to `Rgb8`.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::exports::async_channel;
use core::any::Any;
use core::pin::Pin;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::Ordering;
use core::task::Context;
use core::task::Poll;
use nokhwa::Camera;
use nokhwa::pixel_format::RgbFormat;
use nokhwa::utils::ApiBackend;
use nokhwa::utils::CameraFormat;
use nokhwa::utils::CameraIndex;
use nokhwa::utils::FrameFormat;
use nokhwa::utils::RequestedFormat;
use nokhwa::utils::RequestedFormatType;
use std::sync::Mutex;

/// A native camera, the [`VideoSource`] of a [`VideoInput`]: the capture
/// thread's shared half. The thread stops once this drops.
pub struct NativeCamera {
	shared: Arc<CameraShared>,
	frames: Pin<Box<async_channel::Receiver<Result<VideoFrame>>>>,
	format: VideoFormat,
}

/// What the capture thread and its [`NativeCamera`] share.
#[derive(Default)]
struct CameraShared {
	latest: Mutex<Option<VideoFrame>>,
	failure: Mutex<Option<String>>,
	stop: AtomicBool,
}

/// The largest frame a camera is opened at, past which a still costs more
/// to move than a consumer gains.
const MAX_AREA: u32 = 1920 * 1080;
/// The slowest frame rate a camera is opened at, where it offers faster.
const MIN_FRAME_RATE: u32 = 15;
/// How often [`VideoInput::latest`] looks for the first frame.
const FIRST_FRAME_POLL: Duration = Duration::from_millis(5);

impl NativeBackend {
	pub(super) fn list_cameras() -> Result<Vec<DeviceInfo>> {
		let cameras = nokhwa::query(ApiBackend::Auto)?;
		let default = cameras
			.iter()
			.map(|info| info.index().clone())
			.min_by_key(Self::index_order);
		cameras
			.into_iter()
			.map(|info| DeviceInfo {
				name: info.index().as_string().into(),
				description: info.human_name(),
				kind: DeviceKind::VideoInput,
				is_default: Some(info.index()) == default.as_ref(),
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// Indices order numerically, any string after them.
	fn index_order(index: &CameraIndex) -> (u32, String) {
		match index {
			CameraIndex::Index(index) => (*index, String::new()),
			CameraIndex::String(name) => (u32::MAX, name.clone()),
		}
	}

	/// The camera named `name`: by its index, or what a person calls it, the
	/// first of that name that captures.
	fn camera_indices(name: &str) -> Result<Vec<CameraIndex>> {
		let cameras = Self::list_cameras()?;
		let found = cameras
			.iter()
			.filter(|info| {
				info.name == name
					|| info.description == name
					|| (name == DeviceInfo::DEFAULT && info.is_default)
			})
			.map(|info| match info.name.parse::<u32>() {
				Ok(index) => CameraIndex::Index(index),
				Err(_) => CameraIndex::String(info.name.to_string()),
			})
			.collect::<Vec<_>>();
		if found.is_empty() {
			bevybail!(
				"no camera named `{name}`, among: {}",
				cameras
					.iter()
					.map(|info| format!(
						"`{}` ({})",
						info.name, info.description
					))
					.collect::<Vec<_>>()
					.join(", ")
			);
		}
		found.xok()
	}

	pub(super) async fn open_camera(name: SmolStr) -> Result<VideoInput> {
		let mut errors = Vec::new();
		for index in Self::camera_indices(&name)? {
			match NativeCamera::spawn(index.clone()).await {
				Ok(camera) => return VideoInput::new(name, camera).xok(),
				Err(err) => {
					errors.push(format!("{}: {err}", index.as_string()))
				}
			}
		}
		bevybail!("camera `{name}` would not capture: {}", errors.join("; "))
	}
}

impl NativeCamera {
	/// Start capturing camera `index` on a thread of its own, once it has
	/// opened.
	async fn spawn(index: CameraIndex) -> Result<Self> {
		let shared = Arc::new(CameraShared::default());
		let (frames_tx, frames) = async_channel::bounded(2);
		let (opened_tx, opened) = async_channel::bounded(1);
		let thread_shared = shared.clone();
		std::thread::Builder::new()
			.name(format!("beet-camera-{}", index.as_string()))
			.spawn(move || {
				Self::capture(index, thread_shared, frames_tx, opened_tx)
			})?;
		let format = opened
			.recv()
			.await
			.map_err(|_| bevyhow!("the capture thread ended unopened"))??;
		Self {
			shared,
			frames: Box::pin(frames),
			format,
		}
		.xok()
	}

	/// The capture thread: open, say how, then capture until stopped.
	fn capture(
		index: CameraIndex,
		shared: Arc<CameraShared>,
		frames: async_channel::Sender<Result<VideoFrame>>,
		opened: async_channel::Sender<Result<VideoFormat>>,
	) {
		let mut camera = match Self::open(index) {
			Ok(camera) => camera,
			Err(err) => {
				let _ = opened.send_blocking(Err(err));
				return;
			}
		};
		let format = camera.camera_format();
		let _ = opened.send_blocking(
			VideoFormat {
				width: format.width(),
				height: format.height(),
				pixel: Self::pixel_of(format.format()),
			}
			.xok(),
		);
		while !shared.stop.load(Ordering::Acquire) {
			let frame = camera
				.frame()
				.map_err(BevyError::from)
				.and_then(Self::convert);
			match frame {
				Ok(frame) => {
					*shared.latest.lock().unwrap() = Some(frame.clone());
					// a reader not keeping up misses frames, never stalls this
					let _ = frames.try_send(Ok(frame));
				}
				Err(err) => {
					*shared.failure.lock().unwrap() = Some(err.to_string());
					let _ = frames.try_send(Err(err));
					break;
				}
			}
		}
		let _ = camera.stop_stream();
	}

	/// Open camera `index` at the format [`Self::pick`] chooses, streaming.
	fn open(index: CameraIndex) -> Result<Camera> {
		let mut camera = Camera::new(
			index,
			RequestedFormat::new::<RgbFormat>(
				RequestedFormatType::AbsoluteHighestFrameRate,
			),
		)?;
		if let Some(format) = Self::pick(&camera.compatible_camera_formats()?) {
			camera.set_camera_requset(RequestedFormat::new::<RgbFormat>(
				RequestedFormatType::Exact(format),
			))?;
		}
		camera.open_stream()?;
		camera.xok()
	}

	/// The largest format within [`MAX_AREA`] at [`MIN_FRAME_RATE`] or
	/// faster, jpeg preferred, so a still is the camera's own.
	fn pick(formats: &[CameraFormat]) -> Option<CameraFormat> {
		formats
			.iter()
			.filter(|format| {
				format.width() * format.height() <= MAX_AREA
					&& Self::decodes(format.format())
			})
			.max_by_key(|format| {
				(
					format.frame_rate() >= MIN_FRAME_RATE,
					format.width() * format.height(),
					format.format() == FrameFormat::MJPEG,
					format.frame_rate(),
				)
			})
			.copied()
	}

	/// Whether a frame format is captured: jpeg kept, the rest converted.
	fn decodes(format: FrameFormat) -> bool {
		matches!(
			format,
			FrameFormat::MJPEG
				| FrameFormat::YUYV
				| FrameFormat::NV12
				| FrameFormat::GRAY
				| FrameFormat::RAWRGB
		)
	}

	fn pixel_of(format: FrameFormat) -> PixelFormat {
		match format {
			FrameFormat::MJPEG => PixelFormat::Jpeg,
			_ => PixelFormat::Rgb8,
		}
	}

	/// A captured buffer as a frame: jpeg kept as it came, anything else
	/// converted to `Rgb8`.
	fn convert(buffer: nokhwa::Buffer) -> Result<VideoFrame> {
		let resolution = buffer.resolution();
		let captured = Instant::now();
		if buffer.source_frame_format() == FrameFormat::MJPEG {
			return VideoFrame::new(
				VideoFormat {
					width: resolution.width(),
					height: resolution.height(),
					pixel: PixelFormat::Jpeg,
				},
				buffer.buffer().to_vec(),
				captured,
			);
		}
		let image = buffer.decode_image::<RgbFormat>()?;
		VideoFrame::new(
			VideoFormat {
				width: image.width(),
				height: image.height(),
				pixel: PixelFormat::Rgb8,
			},
			image.into_raw(),
			captured,
		)
	}
}

impl VideoSource for NativeCamera {
	fn format(&self) -> Option<VideoFormat> { Some(self.format) }

	fn poll_frame(
		&mut self,
		cx: &mut Context<'_>,
	) -> Poll<Option<Result<VideoFrame>>> {
		self.frames.as_mut().poll_next(cx)
	}

	fn latest(&mut self) -> LocalBoxedFuture<'_, Result<VideoFrame>> {
		Box::pin(async move {
			loop {
				if let Some(frame) = self.shared.latest.lock().unwrap().clone()
				{
					return frame.xok();
				}
				if let Some(failure) =
					self.shared.failure.lock().unwrap().clone()
				{
					bevybail!("the camera failed: {failure}");
				}
				time_ext::sleep(FIRST_FRAME_POLL).await;
			}
		})
	}

	fn as_any(&self) -> &dyn Any { self }
}

impl Drop for NativeCamera {
	fn drop(&mut self) { self.shared.stop.store(true, Ordering::Release); }
}
