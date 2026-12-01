//! [`BrowserCamera`], a browser camera read through a video element.
//!
//! The camera's `getUserMedia` stream plays into a video element of its own,
//! never attached to the page, and each frame is drawn onto an offscreen
//! canvas: read back as `Rgba8` for a frame, encoded by the canvas for a
//! still. A page previewing the camera takes its stream
//! ([`VideoInput::media_stream`]) into a video element of its own.
use crate::prelude::*;
use core::any::Any;
use core::pin::Pin;
use core::task::Context;
use core::task::Poll;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::HtmlVideoElement;
use web_sys::MediaStream;
use web_sys::OffscreenCanvas;
use web_sys::OffscreenCanvasRenderingContext2d;

/// A browser camera, the [`VideoSource`] of a [`VideoInput`] on wasm. Its
/// media stream's tracks stop when it drops.
pub struct BrowserCamera {
	stream: MediaStream,
	video: HtmlVideoElement,
	/// started as frames are first asked for
	playing: bool,
	/// paces the stream, one frame a page frame
	frames: Option<AnimationFrame>,
}

/// How often the first frame is looked for.
const FIRST_FRAME_POLL: Duration = Duration::from_millis(20);
/// How long a camera has to show its first frame.
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(10);

impl VideoInput {
	/// The browser camera's media stream, for a page's preview `<video>`;
	/// `None` for any other camera.
	pub fn media_stream(&self) -> Option<MediaStream> {
		self.source()
			.downcast_ref::<BrowserCamera>()
			// `MediaStream::clone` is the JS method minting a new stream of
			// cloned tracks, so the reference is copied by `Clone`
			.map(|camera| Clone::clone(&camera.stream))
	}

	/// A camera reading `stream`'s video, ie a synthetic one, named by its
	/// id.
	///
	/// ## Errors
	///
	/// Errors when the page cannot make a video element.
	pub fn from_media_stream(stream: MediaStream) -> Result<Self> {
		Self::new(stream.id(), BrowserCamera::new(stream)?).xok()
	}
}

impl BrowserCamera {
	/// A camera reading `stream` through a video element of its own.
	pub(super) fn new(stream: MediaStream) -> Result<Self> {
		let video = document_ext::document()
			.create_element("video")
			.map_jserr()?
			.dyn_into::<HtmlVideoElement>()
			.map_err(|_| bevyhow!("`video` made no video element"))?;
		video.set_muted(true);
		video.set_attribute("playsinline", "").map_jserr()?;
		video.set_src_object(Some(&stream));
		Self {
			stream,
			video,
			playing: false,
			frames: None,
		}
		.xok()
	}

	/// Play the stream and wait until a frame has decoded, so its size is
	/// known and a draw is not blank.
	async fn first_frame(&mut self) -> Result {
		if !self.playing {
			JsFuture::from(self.video.play().map_jserr()?)
				.await
				.map_jserr()?;
			self.playing = true;
		}
		let started = Instant::now();
		while !(self.video.ready_state() >= 2 && self.video.video_width() > 0) {
			if started.elapsed() > FIRST_FRAME_TIMEOUT {
				bevybail!(
					"the camera showed no frame within {FIRST_FRAME_TIMEOUT:?}"
				);
			}
			time_ext::sleep(FIRST_FRAME_POLL).await;
		}
		Ok(())
	}

	/// The video's current frame drawn at `width` by `height`.
	fn draw(
		&self,
		width: u32,
		height: u32,
	) -> Result<(OffscreenCanvas, OffscreenCanvasRenderingContext2d)> {
		let canvas = OffscreenCanvas::new(width, height).map_jserr()?;
		let context = canvas
			.get_context("2d")
			.map_jserr()?
			.ok_or_else(|| bevyhow!("no 2d canvas context"))?
			.dyn_into::<OffscreenCanvasRenderingContext2d>()
			.map_err(|_| bevyhow!("not a 2d canvas context"))?;
		context
			.draw_image_with_html_video_element_and_dw_and_dh(
				&self.video,
				0.,
				0.,
				width as f64,
				height as f64,
			)
			.map_jserr()?;
		(canvas, context).xok()
	}

	/// The video's current frame, full size, as `Rgba8`.
	fn read_frame(&self) -> Result<VideoFrame> {
		let (width, height) =
			(self.video.video_width(), self.video.video_height());
		let (_canvas, context) = self.draw(width, height)?;
		let pixels = context
			.get_image_data(0., 0., width as f64, height as f64)
			.map_jserr()?
			.data()
			.0;
		VideoFrame::new(
			VideoFormat {
				width,
				height,
				pixel: PixelFormat::Rgba8,
			},
			pixels,
			Instant::now(),
		)
	}
}

impl VideoSource for BrowserCamera {
	fn format(&self) -> Option<VideoFormat> {
		(self.video.video_width() > 0).then(|| VideoFormat {
			width: self.video.video_width(),
			height: self.video.video_height(),
			pixel: PixelFormat::Rgba8,
		})
	}

	fn poll_frame(
		&mut self,
		cx: &mut Context<'_>,
	) -> Poll<Option<Result<VideoFrame>>> {
		if !self.playing {
			if let Err(err) = self.video.play() {
				return Poll::Ready(Some(Err(bevyhow!("{err:?}"))));
			}
			self.playing = true;
		}
		let frames = self.frames.get_or_insert_with(AnimationFrame::new);
		loop {
			match Pin::new(&mut *frames).poll_next(cx) {
				// a page frame with a decoded video frame to read
				Poll::Ready(Some(_)) if self.video.video_width() > 0 => {
					return Poll::Ready(Some(self.read_frame()));
				}
				// none decoded yet, so wait on the next page frame
				Poll::Ready(Some(_)) => {}
				Poll::Ready(None) => return Poll::Ready(None),
				Poll::Pending => return Poll::Pending,
			}
		}
	}

	fn latest(&mut self) -> LocalBoxedFuture<'_, Result<VideoFrame>> {
		Box::pin(async move {
			self.first_frame().await?;
			self.read_frame()
		})
	}

	/// Encoded by the canvas, scaled to `options` as it is drawn.
	fn still(
		&mut self,
		options: StillOptions,
	) -> LocalBoxedFuture<'_, Result<MediaBytes>> {
		Box::pin(async move {
			self.first_frame().await?;
			let (width, height) = options
				.fit(self.video.video_width(), self.video.video_height());
			let (canvas, _context) = self.draw(width, height)?;
			let encode = web_sys::ImageEncodeOptions::new();
			encode.set_type("image/jpeg");
			encode.set_quality(options.quality.clamp(1, 100) as f64 / 100.);
			let blob = JsFuture::from(
				canvas.convert_to_blob_with_options(&encode).map_jserr()?,
			)
			.await
			.map_jserr()?
			.dyn_into::<web_sys::Blob>()
			.map_err(|_| bevyhow!("the canvas encoded no blob"))?;
			let buffer =
				JsFuture::from(blob.array_buffer()).await.map_jserr()?;
			MediaBytes::new(
				MediaType::Jpeg,
				js_sys::Uint8Array::new(&buffer).to_vec(),
			)
			.xok()
		})
	}

	fn as_any(&self) -> &dyn Any { self }
}

impl Drop for BrowserCamera {
	fn drop(&mut self) {
		self.video.set_src_object(None);
		for track in self.stream.get_tracks().iter() {
			track.unchecked_into::<web_sys::MediaStreamTrack>().stop();
		}
	}
}


#[cfg(test)]
mod test {
	use crate::prelude::*;
	use wasm_bindgen::JsCast;

	/// A canvas painted one color, its capture stream standing in for a
	/// camera.
	fn synthetic_camera(color: &str) -> web_sys::MediaStream {
		let canvas = document_ext::create_canvas();
		canvas.set_width(64);
		canvas.set_height(48);
		let context = canvas
			.get_context("2d")
			.unwrap()
			.unwrap()
			.unchecked_into::<web_sys::CanvasRenderingContext2d>();
		context.set_fill_style_str(color);
		context.fill_rect(0., 0., 64., 48.);
		canvas.capture_stream().unwrap()
	}

	#[beet_core::test(browser)]
	async fn reads_a_synthetic_camera() {
		let mut camera =
			VideoInput::from_media_stream(synthetic_camera("#2040e0")).unwrap();
		let frame = camera.latest().await.unwrap();
		(frame.format.width, frame.format.height).xpect_eq((64, 48));
		let color = frame.mean_color().unwrap();
		color[2].xpect_close_within(224., 8.);
		color[0].xpect_close_within(32., 8.);
		// the canvas encodes the still, scaled as it draws
		let still = camera
			.still(StillOptions::default().with_max_edge(32))
			.await
			.unwrap();
		still.media_type().clone().xpect_eq(MediaType::Jpeg);
		let frame =
			VideoFrame::from_jpeg(still.bytes().to_vec(), Instant::now())
				.unwrap();
		(frame.format.width, frame.format.height).xpect_eq((32, 24));
		camera
			.next()
			.await
			.unwrap()
			.unwrap()
			.format
			.width
			.xpect_eq(64);
	}

	/// Chrome's fake camera, the browser test host's fake device: a still
	/// of its size.
	#[beet_core::test(browser)]
	async fn opens_the_default_camera() {
		let mut camera = VideoInput::open(DeviceInfo::DEFAULT).await.unwrap();
		let track: web_sys::MediaStreamTrack = camera
			.media_stream()
			.unwrap()
			.get_video_tracks()
			.get(0)
			.unchecked_into();
		let still = camera.still(default()).await.unwrap();
		let frame =
			VideoFrame::from_jpeg(still.bytes().to_vec(), Instant::now())
				.unwrap();
		let format = camera.format().unwrap();
		(frame.format.width, frame.format.height)
			.xpect_eq((format.width, format.height));
		drop(camera);
		track
			.ready_state()
			.xpect_eq(web_sys::MediaStreamTrackState::Ended);
	}
}
