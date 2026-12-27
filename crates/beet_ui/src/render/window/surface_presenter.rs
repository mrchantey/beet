use super::*;
use beet_core::prelude::*;
use bevy::camera::Camera;
use bevy::camera::Camera2d;
use bevy::camera::CompositingSpace;
use bevy::camera::OrthographicProjection;
use bevy::camera::Projection;
use bevy::camera::RenderTarget;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;
use bevy::platform::sync::Arc;
use bevy::render::MainWorld;
use bevy::render::camera::CameraRenderGraph;
use bevy::render::camera::ExtractedCamera;
use bevy::render::sync_world::RenderEntity;
use bevy::render::view::Msaa;
use bevy::render::view::screenshot::Screenshot;
use bevy::window::RawHandleWrapper;
use bevy::window::Window;
use bevy::window::WindowFocused;
use bevy::window::WindowOccluded;
use bevy::window::WindowRef;
use bevy::window::WindowResized;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::AtomicU64;
use core::sync::atomic::Ordering;

/// On a [`PixelBuffer`] surface: its frames are shown, on the [`Window`] it is
/// on or else on the image its [`RenderTarget`] names. The buffer is one a
/// texture takes unchanged, [`PixelFormat::Bgra8888`].
///
/// The camera it requires draws nothing of a scene, only this surface, and is
/// active for exactly the updates that owe it a frame.
#[derive(Default, Component)]
#[require(
	SurfacePainter,
	Camera2d,
	Camera = Camera { is_active: false, ..default() },
	CompositingSpace = CompositingSpace::Srgb,
	CameraRenderGraph = CameraRenderGraph::new(ShowSurface),
	Projection = Projection::Orthographic(OrthographicProjection::default_2d()),
	Msaa = Msaa::Off
)]
#[component(on_add = SurfacePresenter::target_own_window)]
pub struct SurfacePresenter {
	/// Whether the window is hidden behind another, where showing a frame
	/// waits on a compositor that asks for none.
	is_occluded: bool,
	frames: Arc<PresentedFrames>,
}

impl SurfacePresenter {
	/// How many frames were shown, unmoved while nothing changes.
	pub fn frame_count(&self) -> u64 {
		self.frames.count.load(Ordering::Relaxed)
	}

	/// Whether a frame is owed and none has been shown since, which lasts only
	/// while the swapchain has no texture to give or the window cannot be seen.
	pub fn is_frame_owed(&self) -> bool { self.frames.is_owed() }

	/// Shows at least its first `count` frames one after another, the page at
	/// rest or not, for a swapchain that shows one frame only as it is asked
	/// for others.
	pub fn with_first_frames(count: u64) -> Self {
		Self {
			frames: Arc::new(PresentedFrames {
				first: count,
				..default()
			}),
			..default()
		}
	}

	/// Stop showing `surface`, its window taken from it and its next frame
	/// painted into its [`PixelBuffer`], ready to be shown there or by a new
	/// presenter. The window's swapchain is gone after the next update.
	pub fn remove_from(surface: &mut EntityWorldMut) {
		surface
			.remove::<(RawHandleWrapper, Window)>()
			.remove_with_requires::<Self>()
			// bevy despawns the render world's half as its marker goes, among
			// what the presenter requires, and leaves this naming it, where a
			// marker added again panics
			.remove::<RenderEntity>();
		if let Some(mut buffer) = surface.get_mut::<PixelBuffer>() {
			buffer.set_rastered(true);
		}
	}

	/// What the render world shares.
	pub(super) fn frames(&self) -> &Arc<PresentedFrames> { &self.frames }

	/// Hook: a surface on a window is shown there.
	fn target_own_window(mut world: DeferredWorld, cx: HookContext) {
		if world.get::<Window>(cx.entity).is_some()
			&& let Some(mut target) = world.get_mut::<RenderTarget>(cx.entity)
		{
			*target = RenderTarget::Window(WindowRef::Entity(cx.entity));
		}
	}

	/// Extract system: decides which surfaces are drawn as the frame is handed
	/// over, once every task of the update has run and no frame before it is
	/// still being shown.
	pub(super) fn activate_before_extract(
		mut main_world: ResMut<MainWorld>,
	) -> Result {
		main_world.run_system_cached(Self::activate)?;
		OK
	}

	/// System: a surface whose paint left damage is owed a frame, and one
	/// owed a frame has its camera active for this update. A screenshot
	/// captures what is drawn while it is taken, so it owes every surface one.
	///
	/// A window uncovered or focused is owed one too, a screen with no
	/// compositor keeping nothing of what was covered. So is one resized: a
	/// size asked for in code is laid out and painted at once, where a window
	/// may take it, and its camera with it, only updates later.
	fn activate(
		captures: Query<(), Added<Screenshot>>,
		mut focuses: MessageReader<WindowFocused>,
		mut occlusions: MessageReader<WindowOccluded>,
		mut resizes: MessageReader<WindowResized>,
		mut surfaces: Query<(&PixelBuffer, &mut Self, &mut Camera)>,
	) {
		for change in occlusions.read() {
			if let Ok((_, mut presenter, _)) = surfaces.get_mut(change.window) {
				presenter.is_occluded = change.occluded;
				presenter.frames.owe();
			}
		}
		for change in focuses.read().filter(|change| change.focused) {
			if let Ok((_, presenter, _)) = surfaces.get_mut(change.window) {
				presenter.frames.owe();
			}
		}
		for change in resizes.read() {
			if let Ok((_, presenter, _)) = surfaces.get_mut(change.window) {
				presenter.frames.owe();
			}
		}
		for (buffer, presenter, mut camera) in surfaces.iter_mut() {
			// one new to a page at rest has shown none of it
			let is_unshown = presenter.is_added() && !buffer.is_unpainted();
			if is_unshown || !buffer.damage().is_empty() || !captures.is_empty()
			{
				presenter.frames.owe();
			}
			let is_active = presenter.frames.is_owed()
				&& !presenter.is_occluded
				&& buffer.size().min_element() > 0;
			if camera.is_active != is_active {
				camera.is_active = is_active;
			}
		}
	}
}

/// A surface's frames, shared by the main world that paints them and the
/// render world that shows them, a frame owed until one is shown: a swapchain
/// may have no texture to give.
#[derive(Default)]
pub(crate) struct PresentedFrames {
	is_owed: AtomicBool,
	count: AtomicU64,
	/// How many are each owed as the one before is shown.
	first: u64,
}

impl PresentedFrames {
	fn owe(&self) { self.is_owed.store(true, Ordering::Relaxed); }

	pub(super) fn is_owed(&self) -> bool {
		self.is_owed.load(Ordering::Relaxed)
	}

	/// Count the frame owed as shown, another owed while they are the first.
	pub(super) fn record_shown(&self) {
		let count = self.count.fetch_add(1, Ordering::Relaxed) + 1;
		self.is_owed.store(count < self.first, Ordering::Relaxed);
	}

	/// System: a surface still owed the frame its camera was active for, ie a
	/// window whose swapchain had no texture to give, brings the runner back
	/// to try again, whoever painted it.
	pub(super) fn wake_where_owed(
		rastered: Query<&PixelTexture, With<ExtractedCamera>>,
		painted: Query<&GpuPaint, With<ExtractedCamera>>,
		waker: Option<Res<FrameWaker>>,
	) {
		let mut frames = rastered
			.iter()
			.map(PixelTexture::frames)
			.chain(painted.iter().map(GpuPaint::frames));
		if let Some(waker) = waker
			&& frames.any(Self::is_owed)
		{
			waker.wake();
		}
	}
}
