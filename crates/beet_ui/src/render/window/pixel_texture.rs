//! The render world's half of a surface the cpu rasters: its texture, what is
//! uploaded to it and the pass that shows it.
use super::*;
use beet_core::prelude::*;
use bevy::camera::Camera;
use bevy::core_pipeline::blit::BlitPipeline;
use bevy::core_pipeline::blit::BlitPipelineKey;
use bevy::ecs::query::QueryState;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::image::ToExtents;
use bevy::math::IRect;
use bevy::math::URect;
use bevy::math::UVec2;
use bevy::platform::sync::Arc;
use bevy::render::ExtractSchedule;
use bevy::render::MainWorld;
use bevy::render::Render;
use bevy::render::RenderSystems;
use bevy::render::render_resource::*;
use bevy::render::renderer::RenderContext;
use bevy::render::renderer::RenderDevice;
use bevy::render::renderer::RenderQueue;
use bevy::render::renderer::ViewQuery;
use bevy::render::sync_world::RenderEntity;
use bevy::render::view::ViewTarget;

/// The schedule the camera of a rastered [`SurfacePresenter`] runs: its bytes
/// shown, and nothing of a scene.
#[derive(Debug, Clone, PartialEq, Eq, Hash, ScheduleLabel)]
pub(crate) struct ShowSurface;

/// A surface's pixels on the gpu, on its render entity.
#[derive(Component)]
pub(crate) struct PixelTexture {
	texture: Texture,
	size: UVec2,
	frames: Arc<PresentedFrames>,
}

/// The pipeline and bindings showing a [`PixelTexture`] on its target.
#[derive(Component)]
struct SurfacePass {
	pipeline: CachedRenderPipelineId,
	bind_group: BindGroup,
	/// What the two were made for.
	texture: TextureId,
	target_format: TextureFormat,
}

impl PixelTexture {
	/// The texture format of a [`PixelFormat::Bgra8888`] surface, its bytes
	/// srgb as a page's colors are.
	const FORMAT: TextureFormat = TextureFormat::Bgra8UnormSrgb;

	/// Adds the systems uploading and showing surfaces to the render world.
	pub(super) fn install(render_app: &mut SubApp) {
		render_app
			.add_schedule(Schedule::new(ShowSurface))
			.add_systems(ShowSurface, show_surface)
			.add_systems(
				ExtractSchedule,
				upload_surfaces
					.after(SurfacePresenter::activate_before_extract),
			)
			.add_systems(
				Render,
				prepare_surface_passes
					.in_set(RenderSystems::Prepare)
					.ambiguous_with_all(),
			);
	}

	/// An empty texture for a `size` surface.
	fn new(
		device: &RenderDevice,
		size: UVec2,
		frames: Arc<PresentedFrames>,
	) -> Self {
		let texture = device.create_texture(&Self::descriptor(
			"surface",
			size,
			Self::FORMAT,
		));
		Self {
			texture,
			size,
			frames,
		}
	}

	/// A `size` texture a pass reads and [`Self::write`] fills.
	pub(super) fn descriptor(
		label: &'static str,
		size: UVec2,
		format: TextureFormat,
	) -> TextureDescriptor<'static> {
		TextureDescriptor {
			label: Some(label),
			size: size.to_extents(),
			mip_level_count: 1,
			sample_count: 1,
			dimension: TextureDimension::D2,
			format,
			usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
			view_formats: &[],
		}
	}

	/// Write the `region` of `texture` with `pixels`, each as its format holds
	/// one, the first that of its corner and a row of them `width` long.
	pub(super) fn write(
		queue: &RenderQueue,
		texture: &Texture,
		region: URect,
		pixels: &[u8],
		width: u32,
	) {
		let pixel_bytes = texture
			.format()
			.block_copy_size(None)
			.expect("a color format's pixels are all of one size");
		queue.write_texture(
			TexelCopyTextureInfo {
				origin: Origin3d {
					x: region.min.x,
					y: region.min.y,
					z: 0,
				},
				..texture.as_image_copy()
			},
			pixels,
			TexelCopyBufferLayout {
				offset: 0,
				bytes_per_row: Some(width * pixel_bytes),
				rows_per_image: None,
			},
			region.size().to_extents(),
		);
	}

	/// The frames it owes.
	pub(super) fn frames(&self) -> &PresentedFrames { &self.frames }

	/// Copy the `region` of `buffer` into the texture.
	fn upload(&self, queue: &RenderQueue, buffer: &PixelBuffer, region: IRect) {
		let bounds =
			IRect::from_corners(bevy::math::IVec2::ZERO, self.size.as_ivec2());
		let region = region.intersect(bounds);
		if region.is_empty() {
			return;
		}
		let region = region.as_urect();
		let start = buffer.format().index(self.size, region.min);
		Self::write(
			queue,
			&self.texture,
			region,
			&buffer.bytes()[start..],
			self.size.x,
		);
	}
}

/// What [`upload_surfaces`] reads of the main world.
type PresentedSurfaces = QueryState<(
	RenderEntity,
	&'static mut PixelBuffer,
	&'static SurfacePresenter,
	&'static Camera,
)>;

/// Extract system: the rectangles each surface about to be shown changed since
/// it last was are copied into its texture, made anew for a new size.
fn upload_surfaces(
	mut main_world: ResMut<MainWorld>,
	mut surfaces: Local<Option<PresentedSurfaces>>,
	textures: Query<&PixelTexture>,
	device: Res<RenderDevice>,
	queue: Res<RenderQueue>,
	mut commands: Commands,
) -> Result {
	let costs = main_world.get_resource::<SurfaceCosts>().cloned();
	let surfaces =
		surfaces.get_or_insert_with(|| PresentedSurfaces::new(&mut main_world));
	for (render_entity, mut buffer, presenter, camera) in
		surfaces.iter_mut(&mut main_world)
	{
		if !buffer.is_rastered() {
			if textures.contains(render_entity) {
				commands
					.entity(render_entity)
					.remove::<(PixelTexture, SurfacePass)>();
			}
			continue;
		}
		// a page at rest is copied whole where nothing has shown it yet
		let is_changed = !buffer.damage().is_empty()
			|| (!buffer.is_unpainted() && !textures.contains(render_entity));
		if !camera.is_active || !is_changed {
			continue;
		}
		if buffer.format() != PixelFormat::Bgra8888 {
			bevybail!(
				"a presented surface's texture takes `Bgra8888`, not {:?}",
				buffer.format()
			);
		}
		let damage = buffer.take_damage();
		let start = Instant::now();
		let bytes = damage
			.iter()
			.map(|region| (region.width() * region.height() * 4) as usize)
			.sum::<usize>();
		match textures.get(render_entity) {
			Ok(texture) if texture.size == buffer.size() => {
				for region in damage {
					texture.upload(&queue, &buffer, region);
				}
			}
			_ => {
				let texture = PixelTexture::new(
					&device,
					buffer.size(),
					presenter.frames().clone(),
				);
				let whole = IRect::from_corners(
					bevy::math::IVec2::ZERO,
					buffer.size().as_ivec2(),
				);
				texture.upload(&queue, &buffer, whole);
				commands.entity(render_entity).insert(texture);
			}
		}
		if let Some(costs) = &costs {
			costs.add(|costs| {
				costs.upload += start.elapsed();
				costs.bytes += bytes;
			});
		}
	}
	OK
}

/// System: the pass showing each surface, made again for a new texture or a
/// target of another format.
fn prepare_surface_passes(
	mut commands: Commands,
	mut pipeline_cache: ResMut<PipelineCache>,
	mut pipelines: ResMut<SpecializedRenderPipelines<BlitPipeline>>,
	blit: Res<BlitPipeline>,
	device: Res<RenderDevice>,
	surfaces: Query<(Entity, &PixelTexture, &ViewTarget, Option<&SurfacePass>)>,
) {
	for (entity, surface, target, pass) in surfaces.iter() {
		let Some(target_format) = target.out_texture_view_format() else {
			continue;
		};
		if pass.is_some_and(|pass| {
			pass.texture == surface.texture.id()
				&& pass.target_format == target_format
		}) {
			continue;
		}
		let pipeline =
			pipelines.specialize(&pipeline_cache, &blit, BlitPipelineKey {
				target_format,
				blend_state: None,
				samples: 1,
				source_space: None,
			});
		// so the first frame is shown rather than owed
		pipeline_cache.block_on_render_pipeline(pipeline);
		let view = surface.texture.create_view(&default());
		commands.entity(entity).insert(SurfacePass {
			pipeline,
			bind_group: blit.create_bind_group(&device, &view, &pipeline_cache),
			texture: surface.texture.id(),
			target_format,
		});
	}
}

/// System: a surface's texture shown one to one on its target, whose size it
/// is.
fn show_surface(
	view: ViewQuery<(&ViewTarget, &PixelTexture, &SurfacePass)>,
	pipeline_cache: Res<PipelineCache>,
	mut cx: RenderContext,
) {
	let (target, surface, pass) = view.into_inner();
	let Some(pipeline) = pipeline_cache.get_render_pipeline(pass.pipeline)
	else {
		return;
	};
	let Some(attachment) =
		target.out_texture_color_attachment(Some(LinearRgba::BLACK))
	else {
		return;
	};
	let mut render_pass =
		cx.command_encoder()
			.begin_render_pass(&RenderPassDescriptor {
				label: Some("show_surface"),
				color_attachments: &[Some(attachment)],
				..default()
			});
	render_pass.set_pipeline(pipeline);
	render_pass.set_bind_group(0, &pass.bind_group, &[]);
	render_pass.draw(0..3, 0..1);
	surface.frames.record_shown();
}
