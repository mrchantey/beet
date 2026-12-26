//! The render world's half of a surface a gpu paints: its [`DisplayList`]
//! handed to Bevy's ui pipeline as extracted nodes, with no `bevy_ui` node
//! behind any of them.
//!
//! - A [`Primitive::Rect`] and a [`Primitive::Ring`] are the pipeline's own
//!   rounded box and border.
//! - [`Primitive::Glyphs`] are read from a texture of those the bitmap face has
//!   drawn ([`GlyphAtlas`]).
//! - A [`Primitive::Path`] is covered by the rasterizer into a texture kept for
//!   as long as the surface paints it, and tinted by the pipeline.
//! - A [`Primitive::Image`] is its frame's own texture, written only where the
//!   frame was, or one scaled by the rasterizer where it is shown at another
//!   size.
//!
//! Colors are blended as the rasterizer blends them, in srgb: the surface's
//! camera composites there, into a texture that holds encoded colors, so every
//! color and texture here is handed over encoded.
use super::glyph_atlas::AtlasOp;
use super::glyph_atlas::GlyphAtlas;
use super::*;
use crate::prelude::BitmapFace;
use crate::prelude::BitmapGlyph;
use crate::prelude::PixelFrame;
use crate::render::text_ext;
use beet_core::prelude::*;
use beet_net::prelude::Uuid;
use bevy::asset::AssetId;
use bevy::core_pipeline::upscaling::upscaling;
use bevy::ecs::query::QueryState;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::image::Image;
use bevy::image::ToExtents;
use bevy::math::Affine2;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::Rect;
use bevy::math::URect;
use bevy::math::UVec2;
use bevy::math::Vec2;
use bevy::platform::sync::Arc;
use bevy::render::ExtractSchedule;
use bevy::render::MainWorld;
use bevy::render::Render;
use bevy::render::RenderApp;
use bevy::render::RenderSystems;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::ViewSortedRenderPhases;
use bevy::render::render_resource::*;
use bevy::render::renderer::RenderDevice;
use bevy::render::renderer::RenderQueue;
use bevy::render::renderer::ViewQuery;
use bevy::render::sync_world::MainEntity;
use bevy::render::sync_world::RenderEntity;
use bevy::render::texture::GpuImage;
use bevy::render::view::ViewTarget;
use bevy::sprite::BorderRect;
use bevy::ui::CalculatedClip;
use bevy::ui::ResolvedBorderRadius;
use bevy::ui_render::ExtractedGlyph;
use bevy::ui_render::ExtractedUiItem;
use bevy::ui_render::ExtractedUiNode;
use bevy::ui_render::ExtractedUiNodes;
use bevy::ui_render::ImageNodeBindGroups;
use bevy::ui_render::NodeType;
use bevy::ui_render::TransparentUi;
use bevy::ui_render::shader_flags;
use bevy::ui_render::ui_pass;

/// The schedule the camera of a [`SurfacePresenter`] the gpu paints runs: its
/// nodes drawn, the view shown, and nothing of a scene.
#[derive(Debug, Clone, PartialEq, Eq, Hash, ScheduleLabel)]
pub(crate) struct PaintSurface;

/// A surface the gpu paints, on its render entity.
#[derive(Component)]
pub(crate) struct GpuPaint {
	/// The textures its list draws, in paint order.
	textures: Vec<PaintTexture>,
	frames: Arc<PresentedFrames>,
}

/// A texture one primitive draws.
struct PaintTexture {
	source: TextureSource,
	image: AssetId<Image>,
}

/// What a [`PaintTexture`] holds.
#[derive(PartialEq)]
enum TextureSource {
	/// The coverage of a path over `bounds`, in white.
	Coverage {
		commands: Vec<zeno::Command>,
		transform: [f32; 6],
		style: PathStyle,
		bounds: IRect,
	},
	/// A frame, a pixel each.
	Frame(PixelFrame),
	/// The part within `bounds` of a frame scaled to `rect`.
	Scaled {
		frame: PixelFrame,
		rect: IRect,
		bounds: IRect,
	},
}

/// The glyphs a gpu has a texture of, by their face.
#[derive(Default, Resource)]
struct FaceAtlases(HashMap<BitmapFace, GlyphAtlas>);

/// What [`extract_lists`] reads of the main world.
type PaintedSurfaces = QueryState<(
	Entity,
	RenderEntity,
	&'static mut PixelBuffer,
	&'static SurfacePresenter,
)>;

impl GpuPaint {
	/// Adds the systems painting surfaces to the render world, and the two
	/// resources the ui pipeline reads that `bevy_ui`'s and the sprite
	/// renderer's own plugins keep, empty where neither is there.
	pub(super) fn install(app: &mut App) {
		app.init_resource::<bevy::ui::UiStack>();
		let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
			return;
		};
		render_app
			.add_schedule(Schedule::new(PaintSurface))
			.add_systems(
				PaintSurface,
				(ui_pass, upscaling, GpuPaint::record_shown).chain(),
			)
			.init_resource::<FaceAtlases>()
			.init_resource::<bevy::sprite_render::SpriteAssetEvents>()
			.add_systems(
				ExtractSchedule,
				extract_lists
					.after(SurfacePresenter::activate_extracted)
					.ambiguous_with_all(),
			)
			.add_systems(
				Render,
				await_pipelines
					.after(RenderSystems::Queue)
					.before(RenderSystems::Render)
					.ambiguous_with_all(),
			);
	}

	/// The frames it owes.
	pub(super) fn frames(&self) -> &PresentedFrames { &self.frames }

	/// System: the frame the ui pass drew is shown, where the view had
	/// somewhere to show it.
	pub(super) fn record_shown(view: ViewQuery<(&ViewTarget, &GpuPaint)>) {
		let (target, paint) = view.into_inner();
		if target.out_texture_view_format().is_some() {
			paint.frames.record_shown();
		}
	}
}

/// Extract system: the nodes of each surface a gpu paints, made again where
/// its paint changed.
fn extract_lists(
	mut main_world: ResMut<MainWorld>,
	mut surfaces: Local<Option<PaintedSurfaces>>,
	mut painted: Query<&mut GpuPaint>,
	mut nodes: ResMut<ExtractedUiNodes>,
	mut painter: PaintTextures,
	mut listed: Local<HashSet<MainEntity>>,
	mut commands: Commands,
) {
	let surfaces =
		surfaces.get_or_insert_with(|| PaintedSurfaces::new(&mut main_world));
	let mut live = HashSet::default();
	for (entity, render_entity, mut buffer, presenter) in
		surfaces.iter_mut(&mut main_world)
	{
		if buffer.is_rastered() {
			if let Ok(mut paint) = painted.get_mut(render_entity) {
				painter.remove(core::mem::take(&mut paint.textures));
				commands.entity(render_entity).remove::<GpuPaint>();
			}
			continue;
		}
		let entity = MainEntity::from(entity);
		live.insert(entity);
		if buffer.damage().is_empty() {
			continue;
		}
		buffer.take_damage();
		remove_nodes(&mut nodes, entity, &mut commands);
		let Some(list) = buffer.painted() else {
			continue;
		};
		// the textures drawn before, taken up again by what still draws them
		let mut before = painted
			.get_mut(render_entity)
			.map(|mut paint| core::mem::take(&mut paint.textures))
			.unwrap_or_default();
		let mut textures = Vec::new();
		let surface =
			IRect::from_corners(IVec2::ZERO, buffer.size().as_ivec2());
		let extracted = core::iter::once(paper(surface, buffer.paper()))
			.chain(list.paints().filter_map(|paint| {
				painter.node(paint, &mut before, &mut textures)
			}))
			.enumerate()
			.map(|(index, mut node)| {
				node.z_order = index as f32;
				(commands.spawn_empty().id(), node)
			})
			.collect();
		painter.remove(before);
		nodes.uinodes.insert(entity, (render_entity, extracted));
		commands.entity(render_entity).insert(GpuPaint {
			textures,
			frames: presenter.frames().clone(),
		});
	}
	for gone in listed.difference(&live) {
		remove_nodes(&mut nodes, *gone, &mut commands);
	}
	*listed = live;
}

/// Forget the nodes of the surface `entity`.
fn remove_nodes(
	nodes: &mut ExtractedUiNodes,
	entity: MainEntity,
	commands: &mut Commands,
) {
	if let Some((_, removed)) = nodes.uinodes.remove(&entity) {
		for node in removed.into_keys() {
			commands.entity(node).despawn();
		}
	}
}

/// System: waits for the pipelines a surface's nodes are drawn with, so its
/// first frame is shown whole.
fn await_pipelines(
	mut pipeline_cache: ResMut<PipelineCache>,
	phases: Res<ViewSortedRenderPhases<TransparentUi>>,
	surfaces: Query<(), With<GpuPaint>>,
	mut ready: Local<HashSet<CachedRenderPipelineId>>,
) {
	if surfaces.is_empty() {
		return;
	}
	for phase in phases.values() {
		for item in phase.items.values() {
			if ready.insert(item.pipeline) {
				pipeline_cache.block_on_render_pipeline(item.pipeline);
			}
		}
	}
}

/// The textures of what a surface paints, kept among Bevy's own images, whose
/// ids the ui pipeline draws by.
#[derive(SystemParam)]
struct PaintTextures<'w, 's> {
	images: ResMut<'w, RenderAssets<GpuImage>>,
	bind_groups: ResMut<'w, ImageNodeBindGroups>,
	faces: ResMut<'w, FaceAtlases>,
	scratch: Local<'s, PaintScratch>,
	device: Res<'w, RenderDevice>,
	queue: Res<'w, RenderQueue>,
}

impl PaintTextures<'_, '_> {
	/// The node drawing `paint`, or `None` for a frame of no pixels, its
	/// texture taken from those of `before` or made, and added to `textures`.
	fn node(
		&mut self,
		paint: &Paint,
		before: &mut Vec<PaintTexture>,
		textures: &mut Vec<PaintTexture>,
	) -> Option<ExtractedUiNode> {
		// a texture made over its bounds is clipped already
		let clip = (paint.bounds != paint.primitive.bounds())
			.then(|| clip_to(paint.clip));
		match &paint.primitive {
			Primitive::Rect { rect, radii, color } => box_node(
				*rect,
				*color,
				rounded(*radii, *rect),
				BorderRect::ZERO,
				NodeType::Rect,
			),
			Primitive::Ring {
				outer,
				outer_radii,
				inner,
				color,
				..
			} => box_node(
				*outer,
				*color,
				rounded(*outer_radii, *outer),
				BorderRect {
					min_inset: (inner.min - outer.min).as_vec2(),
					max_inset: (outer.max - inner.max).as_vec2(),
				},
				NodeType::Border(shader_flags::BORDER_ALL),
			),
			Primitive::Glyphs {
				origin,
				text,
				face,
				multiple,
				color,
			} => self.glyph_node(*origin, text, *face, *multiple, *color)?,
			Primitive::Path {
				commands,
				transform,
				style,
				color,
			} => {
				let source = TextureSource::Coverage {
					commands: commands.clone(),
					transform: *transform,
					style: *style,
					bounds: paint.bounds,
				};
				let image = self.texture(source, before, textures);
				return Some(picture_node(image, paint.bounds, *color));
			}
			Primitive::Image { frame, .. }
				if frame.size().cmpeq(UVec2::ZERO).any() =>
			{
				return None;
			}
			Primitive::Image { rect, frame }
				if frame.size() == rect.size().as_uvec2()
					&& frame.size().max_element()
						<= self.device.limits().max_texture_dimension_2d =>
			{
				let source = TextureSource::Frame(frame.clone());
				let image = self.texture(source, before, textures);
				picture_node(image, *rect, Rgba8::WHITE)
			}
			Primitive::Image { rect, frame } => {
				let source = TextureSource::Scaled {
					frame: frame.clone(),
					rect: *rect,
					bounds: paint.bounds,
				};
				let image = self.texture(source, before, textures);
				return Some(picture_node(image, paint.bounds, Rgba8::WHITE));
			}
		}
		.xmap(|node| ExtractedUiNode { clip, ..node })
		.xsome()
	}

	/// The texture of `source`: one of `before`, written where its frame since
	/// was, or a new one, added to `textures`.
	fn texture(
		&mut self,
		source: TextureSource,
		before: &mut Vec<PaintTexture>,
		textures: &mut Vec<PaintTexture>,
	) -> AssetId<Image> {
		let image = match before
			.iter()
			.position(|texture| texture.source.becomes(&source))
		{
			Some(index) => {
				let texture = before.remove(index);
				self.rewrite(&texture, &source);
				texture.image
			}
			None => {
				let (size, pixels) = source.pixels(&mut self.scratch);
				self.insert(size, &pixels)
			}
		};
		textures.push(PaintTexture { source, image });
		image
	}

	/// Write what changed between the frame `texture` holds and the one that is
	/// now `source`.
	fn rewrite(&self, texture: &PaintTexture, source: &TextureSource) {
		if let TextureSource::Frame(before) = &texture.source
			&& let TextureSource::Frame(frame) = source
			&& let Some(damage) = frame.damage_since(before.revision())
		{
			let width = frame.size().x;
			for region in damage {
				let start = (region.min.y * width + region.min.x) as usize
					* PixelFrame::BYTES_PER_PIXEL;
				self.write(
					texture.image,
					region,
					&frame.pixels()[start..],
					width,
				);
			}
		}
	}

	/// A line of `text` from `origin`, or `None` where every character is blank.
	fn glyph_node(
		&mut self,
		origin: IVec2,
		text: &str,
		face: BitmapFace,
		multiple: u32,
		color: Rgba8,
	) -> Option<ExtractedUiNode> {
		let advance = face.glyph_size().x as f32;
		let color = encoded(color);
		let glyphs = text_ext::place_chars(text)
			.filter_map(|(ch, column, columns)| {
				let place = self.place_glyph(face, face.glyph(ch, columns)?);
				let rect = place.as_rect();
				let start = Vec2::new(column as f32 * advance, 0.);
				ExtractedGlyph {
					color,
					translation: start + rect.size() / 2.,
					rect,
				}
				.xsome()
			})
			.collect::<Vec<_>>();
		let image = self.faces.0.get(&face)?.image;
		if glyphs.is_empty() {
			return None;
		}
		ExtractedUiNode {
			z_order: 0.,
			image,
			clip: None,
			item: ExtractedUiItem::Glyphs { glyphs },
			transform: Affine2::from_scale_angle_translation(
				Vec2::splat(multiple.max(1) as f32),
				0.,
				origin.as_vec2(),
			),
		}
		.xsome()
	}

	/// Where `glyph` is in the texture of `face`, added to it if it is not.
	fn place_glyph(&mut self, face: BitmapFace, glyph: BitmapGlyph) -> URect {
		let atlas = self
			.faces
			.0
			.entry(face)
			.or_insert_with(|| GlyphAtlas::new(face));
		let image = atlas.image;
		let (place, op) = atlas.place(glyph);
		match op {
			AtlasOp::Keep => {}
			AtlasOp::Write => self.write_glyph(image, &glyph, place),
			AtlasOp::Grow => {
				let size = atlas.size();
				let glyphs = atlas
					.glyphs()
					.map(|(glyph, place)| (*glyph, place))
					.collect::<Vec<_>>();
				self.create_as(image, size);
				for (glyph, place) in glyphs {
					self.write_glyph(image, &glyph, place);
				}
			}
		}
		place
	}

	/// Write `glyph` at its `place` in the texture `image`, inked in white.
	fn write_glyph(
		&self,
		image: AssetId<Image>,
		glyph: &BitmapGlyph,
		place: URect,
	) {
		let size = place.size();
		let pixels = (0..size.y)
			.flat_map(|y| (0..size.x).map(move |x| (x, y)))
			.flat_map(|(x, y)| match glyph.inks(x, y) {
				true => [255; 4],
				false => [255, 255, 255, 0],
			})
			.collect::<Vec<_>>();
		self.write(image, place, &pixels, size.x);
	}

	/// A `size` texture of `pixels`, straight rgba row by row.
	fn insert(&mut self, size: UVec2, pixels: &[u8]) -> AssetId<Image> {
		let image = AssetId::Uuid {
			uuid: Uuid::new_v4(),
		};
		self.create_as(image, size);
		let whole = URect::from_corners(UVec2::ZERO, size);
		self.write(image, whole, pixels, size.x);
		image
	}

	/// Make the texture `image` afresh, `size` large and of straight rgba, read
	/// a pixel at a time and never between two.
	fn create_as(&mut self, image: AssetId<Image>, size: UVec2) {
		let texture_descriptor = TextureDescriptor {
			label: Some("surface_paint"),
			size: size.to_extents(),
			mip_level_count: 1,
			sample_count: 1,
			dimension: TextureDimension::D2,
			// encoded colors, blended as they are
			format: TextureFormat::Rgba8Unorm,
			usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
			view_formats: &[][..],
		};
		let texture = self.device.create_texture(&texture_descriptor);
		// one made before is bound no more
		self.bind_groups.values.remove(&image);
		self.images.insert(image, GpuImage {
			texture_view: texture.create_view(&default()),
			sampler: self.device.create_sampler(&default()),
			texture,
			texture_descriptor,
			texture_view_descriptor: None,
			had_data: true,
		});
	}

	/// Write the `region` of the texture `image` with `pixels`, the first that
	/// of its corner, a row of them `width` long.
	fn write(
		&self,
		image: AssetId<Image>,
		region: URect,
		pixels: &[u8],
		width: u32,
	) {
		let Some(image) = self.images.get(image) else {
			return;
		};
		self.queue.write_texture(
			TexelCopyTextureInfo {
				origin: Origin3d {
					x: region.min.x,
					y: region.min.y,
					z: 0,
				},
				..image.texture.as_image_copy()
			},
			pixels,
			TexelCopyBufferLayout {
				offset: 0,
				bytes_per_row: Some(width * PixelFrame::BYTES_PER_PIXEL as u32),
				rows_per_image: None,
			},
			region.size().to_extents(),
		);
	}

	/// Drop `textures`, which nothing draws any more.
	fn remove(&mut self, textures: Vec<PaintTexture>) {
		for texture in textures {
			self.images.remove(texture.image);
			self.bind_groups.values.remove(&texture.image);
		}
	}
}

impl TextureSource {
	/// Whether the texture of this holds `next`, but for what a frame's
	/// writes changed since.
	fn becomes(&self, next: &Self) -> bool {
		match (self, next) {
			(Self::Frame(before), Self::Frame(frame)) => {
				before.size() == frame.size()
					&& frame.damage_since(before.revision()).is_some()
			}
			_ => self == next,
		}
	}

	/// The size and the pixels of its texture, straight rgba row by row.
	fn pixels(&self, scratch: &mut PaintScratch) -> (UVec2, Vec<u8>) {
		match self {
			Self::Coverage {
				commands,
				transform,
				style,
				bounds,
			} => (
				bounds.size().as_uvec2(),
				scratch
					.cover_path(*bounds, commands, transform, *style)
					.iter()
					.flat_map(|coverage| [255, 255, 255, *coverage])
					.collect(),
			),
			Self::Frame(frame) => (frame.size(), frame.pixels().to_vec()),
			Self::Scaled {
				frame,
				rect,
				bounds,
			} => (
				bounds.size().as_uvec2(),
				(bounds.min.y..bounds.max.y)
					.flat_map(|y| {
						(bounds.min.x..bounds.max.x).flat_map(move |x| {
							picture_color(frame, *rect, IVec2::new(x, y)).0
						})
					})
					.collect(),
			),
		}
	}
}

/// `color` as the ui pipeline passes it through, its channels still encoded.
fn encoded(color: Rgba8) -> LinearRgba {
	let [red, green, blue, alpha] =
		color.0.map(|channel| channel as f32 / 255.);
	LinearRgba {
		red,
		green,
		blue,
		alpha,
	}
}

/// What lies beneath every box.
fn paper(surface: IRect, color: Rgba8) -> ExtractedUiNode {
	let [red, green, blue, _] = color.0;
	box_node(
		surface,
		Rgba8([red, green, blue, 255]),
		ResolvedBorderRadius::ZERO,
		BorderRect::ZERO,
		NodeType::Rect,
	)
}

/// The corner radii of `rect`, each held within half its shorter side as the
/// rasterizer holds them.
fn rounded(radii: [f32; 4], rect: IRect) -> ResolvedBorderRadius {
	let limit = rect.size().min_element().max(0) as f32 / 2.;
	let [top_left, top_right, bottom_right, bottom_left] =
		radii.map(|radius| Vec2::splat(radius.clamp(0., limit)));
	ResolvedBorderRadius {
		top_left,
		top_right,
		bottom_right,
		bottom_left,
	}
}

/// A clip to `rect` of the surface.
fn clip_to(rect: IRect) -> CalculatedClip {
	let mut clip = CalculatedClip::default();
	clip.push_rect(rect.as_rect(), Affine2::IDENTITY);
	clip
}

/// A box filled, or its `border` alone.
fn box_node(
	rect: IRect,
	color: Rgba8,
	border_radius: ResolvedBorderRadius,
	border: BorderRect,
	node_type: NodeType,
) -> ExtractedUiNode {
	let rect = rect.as_rect();
	ExtractedUiNode {
		z_order: 0.,
		image: AssetId::default(),
		clip: None,
		item: ExtractedUiItem::Node {
			color: encoded(color),
			rect: Rect::from_corners(Vec2::ZERO, rect.size()),
			atlas_scaling: None,
			flip_x: false,
			flip_y: false,
			border_radius,
			border,
			node_type,
		},
		transform: Affine2::from_translation(rect.center()),
	}
}

/// The whole of `image` over `rect`, its size, tinted by `color`.
fn picture_node(
	image: AssetId<Image>,
	rect: IRect,
	color: Rgba8,
) -> ExtractedUiNode {
	ExtractedUiNode {
		image,
		..box_node(
			rect,
			color,
			ResolvedBorderRadius::ZERO,
			BorderRect::ZERO,
			NodeType::Rect,
		)
	}
}
