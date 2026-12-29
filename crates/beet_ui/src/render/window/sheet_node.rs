//! What a gpu draws a [`CellSheet`] with: one rectangle whose every pixel finds
//! its cell in a texture of them, and that cell's glyph in the face's atlas.
//!
//! It is an item of the phase Bevy's ui pipeline draws, at its place among the
//! page's other nodes, so what is over or under the cells is painted so. It is
//! no `UiMaterial`, which would take an asset for each sheet and make its
//! vertices again every frame.
use super::glyph_atlas::GlyphAtlas;
use super::gpu_paint::node_key;
use super::*;
use beet_core::prelude::*;
use bevy::asset::AssetId;
use bevy::asset::AssetServer;
use bevy::asset::Handle;
use bevy::asset::embedded_asset;
use bevy::asset::load_embedded_asset;
use bevy::ecs::system::SystemParamItem;
use bevy::ecs::system::lifetimeless::Read;
use bevy::image::Image;
use bevy::math::FloatOrd;
use bevy::math::IRect;
use bevy::math::URect;
use bevy::math::UVec2;
use bevy::math::UVec3;
use bevy::math::Vec2;
use bevy::math::Vec4;
use bevy::render::Render;
use bevy::render::RenderApp;
use bevy::render::RenderStartup;
use bevy::render::RenderSystems;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::*;
use bevy::render::render_resource::binding_types::texture_2d;
use bevy::render::render_resource::binding_types::uniform_buffer;
use bevy::render::render_resource::*;
use bevy::render::renderer::RenderDevice;
use bevy::render::renderer::RenderQueue;
use bevy::render::texture::GpuImage;
use bevy::render::view::ExtractedView;
use bevy::shader::Shader;
use bevy::shader::ShaderDefVal;
use bevy::ui_render::SetUiViewBindGroup;
use bevy::ui_render::TransparentUi;
use bevy::ui_render::UiCameraView;
use bevy::ui_render::UiPipeline;
use bevy::ui_render::init_ui_pipeline;

/// A [`CellSheet`] as the gpu holds it, on an entity of its own in the render
/// world, kept for as long as the surface shows one of as many cells.
#[derive(Component)]
pub(super) struct SheetNode {
	place: SheetPlace,
	/// The cells the texture holds, `None` before the first are written.
	sheet: Option<CellSheet>,
	/// A texel a cell, see [`CellTexel`].
	texture: Texture,
	/// The texture the glyphs of its cells are in.
	glyphs: AssetId<Image>,
	uniform: UniformBuffer<SheetUniform>,
	/// What it is drawn with, beside the glyphs' texture that binds.
	bind_group: Option<(TextureId, BindGroup)>,
}

/// Where a sheet is shown.
#[derive(Debug, Clone, Copy)]
pub(super) struct SheetPlace {
	/// The render entity of the surface showing it.
	pub surface: Entity,
	/// Its place in the surface's paint order.
	pub z_order: f32,
	/// The pixels of the surface it is shown within.
	pub bounds: IRect,
}

/// The part of a sheet shown, as `sheet_node.wesl` reads it.
#[derive(Default, Clone, ShaderType)]
struct SheetUniform {
	shown: Vec4,
	origin: Vec2,
	cell: UVec2,
	line_rows: UVec3,
	multiple: u32,
}

/// The pipeline drawing a [`SheetNode`].
#[derive(Resource)]
struct SheetPipeline {
	view_layout: BindGroupLayoutDescriptor,
	sheet_layout: BindGroupLayoutDescriptor,
	shader: Handle<Shader>,
}

impl SheetNode {
	/// Adds what draws a sheet to the render world.
	pub fn install(app: &mut App) {
		embedded_asset!(app, "sheet_node.wesl");
		let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
			return;
		};
		render_app
			.add_render_command::<TransparentUi, DrawSheet>()
			.init_resource::<SpecializedRenderPipelines<SheetPipeline>>()
			.add_systems(
				RenderStartup,
				init_sheet_pipeline.after(init_ui_pipeline),
			)
			.add_systems(
				Render,
				(
					queue_sheets.in_set(RenderSystems::Queue),
					bind_sheets.in_set(RenderSystems::PrepareBindGroups),
				)
					.ambiguous_with_all(),
			);
	}

	/// A node at `place` to [hold](Self::write) a sheet of as many cells as
	/// `sheet`.
	pub fn new(
		device: &RenderDevice,
		sheet: &CellSheet,
		place: SheetPlace,
	) -> Self {
		Self {
			place,
			sheet: None,
			texture: device.create_texture(&PixelTexture::descriptor(
				"cell_sheet",
				sheet.size().max(UVec2::ONE),
				TextureFormat::Rgba32Uint,
			)),
			glyphs: default(),
			uniform: default(),
			bind_group: None,
		}
	}

	/// Whether its texture is as large as `sheet`.
	pub fn can_hold(&self, sheet: &CellSheet) -> bool {
		UVec2::new(self.texture.width(), self.texture.height()) == sheet.size()
	}

	/// The texture the glyphs of its cells are in.
	pub fn glyphs(&self) -> AssetId<Image> { self.glyphs }

	/// The cells to write for it to hold `sheet`, its glyphs in the texture
	/// `glyphs`: a region for each run of rows that changed.
	pub fn changed(
		&self,
		sheet: &CellSheet,
		glyphs: AssetId<Image>,
	) -> Vec<URect> {
		self.sheet
			.as_ref()
			.filter(|_| self.glyphs == glyphs)
			.and_then(|held| sheet.changed_since(held))
			.map(|rows| {
				rows.chunk_by(|above, below| above.max.y == below.min.y)
					.filter_map(|run| {
						run.iter().copied().reduce(|all, row| all.union(row))
					})
					.collect()
			})
			.unwrap_or_else(|| sheet.whole().xvec())
	}

	/// Hold `sheet`, shown at `place`: its cells of each `changed` region
	/// written, `places` those of their glyphs in turn, in the texture `glyphs`.
	pub fn write(
		&mut self,
		device: &RenderDevice,
		queue: &RenderQueue,
		sheet: CellSheet,
		place: SheetPlace,
		changed: Vec<URect>,
		places: Vec<Option<URect>>,
		glyphs: AssetId<Image>,
	) {
		let face = sheet.face();
		let mut places = places.into_iter();
		for region in changed {
			let mut texels = Vec::with_capacity(
				region.size().element_product() as usize
					* size_of::<CellTexel>(),
			);
			for cell in sheet.rows_of(region).flatten() {
				let place = places.next().flatten();
				let place = place.map(|place| place.min / face.cell_size());
				for channel in CellTexel::new(cell, place).0 {
					texels.extend_from_slice(&channel.to_le_bytes());
				}
			}
			PixelTexture::write(
				queue,
				&self.texture,
				region,
				&texels,
				region.width(),
			);
		}
		self.uniform.set(SheetUniform {
			shown: Vec4::from((
				place.bounds.min.as_vec2(),
				place.bounds.max.as_vec2(),
			)),
			origin: sheet.origin().as_vec2(),
			cell: face.cell_size(),
			line_rows: UVec3::from_array(face.line_rows()),
			multiple: sheet.multiple(),
		});
		self.uniform.write_buffer(device, queue);
		self.place = place;
		self.glyphs = glyphs;
		self.sheet = Some(sheet);
	}
}

/// A cell as the shader reads it: its background, its ink and its lines' color,
/// each packed, then what it draws, its glyph's place in the texture of its
/// face by cells across and down, and a bit for the glyph and each line.
struct CellTexel([u32; 4]);

impl CellTexel {
	/// The bits of its last channel that say how far across a glyph is, those
	/// over them how far down.
	const GLYPH_COLUMN_BITS: u32 = 8;
	/// How far down, once shifted.
	const GLYPH_ROW_MASK: u32 = u16::MAX as u32;
	const GLYPH: u32 = 1 << 28;
	/// Over, through and under its glyph, as [`DecorationLine::across`] has
	/// them.
	///
	/// [`DecorationLine::across`]: crate::style::DecorationLine::across
	const LINES: [u32; 3] = [1 << 29, 1 << 30, 1 << 31];

	/// `cell`, the first column of its glyph at `glyph`.
	fn new(cell: &SheetCell, glyph: Option<UVec2>) -> Self {
		const { assert!(GlyphAtlas::COLUMNS <= 1 << CellTexel::GLYPH_COLUMN_BITS) };
		let glyph = glyph.map_or(0, |glyph| {
			Self::GLYPH
				| (glyph.x + cell.column as u32)
				| (glyph.y << Self::GLYPH_COLUMN_BITS)
		});
		let lines = Self::LINES
			.into_iter()
			.zip(cell.lines.across())
			.filter_map(|(bit, is_drawn)| is_drawn.then_some(bit))
			.sum::<u32>();
		let pack = |color: Rgba8| u32::from_le_bytes(color.0);
		Self([
			pack(cell.background),
			pack(cell.ink),
			pack(cell.line_color),
			glyph | lines,
		])
	}

	/// What the shader reads one by, as its `constants`.
	fn shader_defs() -> Vec<ShaderDefVal> {
		let [overline, line_through, underline] = Self::LINES;
		[
			("GLYPH_COLUMN_BITS", Self::GLYPH_COLUMN_BITS),
			("GLYPH_COLUMN_MASK", (1 << Self::GLYPH_COLUMN_BITS) - 1),
			("GLYPH_ROW_MASK", Self::GLYPH_ROW_MASK),
			("GLYPH", Self::GLYPH),
			("OVERLINE", overline),
			("LINE_THROUGH", line_through),
			("UNDERLINE", underline),
		]
		.map(|(name, value)| ShaderDefVal::UInt(name.into(), value))
		.into()
	}
}

/// Startup system: the pipeline, sharing the view Bevy's ui pipeline binds.
fn init_sheet_pipeline(
	mut commands: Commands,
	ui_pipeline: Res<UiPipeline>,
	asset_server: Res<AssetServer>,
) {
	commands.insert_resource(SheetPipeline {
		view_layout: ui_pipeline.view_layout.clone(),
		sheet_layout: BindGroupLayoutDescriptor::new(
			"cell_sheet_layout",
			&BindGroupLayoutEntries::sequential(
				ShaderStages::VERTEX_FRAGMENT,
				(
					uniform_buffer::<SheetUniform>(false),
					texture_2d(TextureSampleType::Uint),
					texture_2d(TextureSampleType::Float { filterable: true }),
				),
			),
		),
		shader: load_embedded_asset!(asset_server.as_ref(), "sheet_node.wesl"),
	});
}

impl SpecializedRenderPipeline for SheetPipeline {
	/// The format of the target drawn to.
	type Key = TextureFormat;

	fn specialize(&self, format: Self::Key) -> RenderPipelineDescriptor {
		RenderPipelineDescriptor {
			label: Some("cell_sheet_pipeline".into()),
			layout: vec![self.view_layout.clone(), self.sheet_layout.clone()],
			vertex: VertexState {
				shader: self.shader.clone(),
				shader_defs: CellTexel::shader_defs(),
				..default()
			},
			fragment: Some(FragmentState {
				shader: self.shader.clone(),
				shader_defs: CellTexel::shader_defs(),
				targets: vec![Some(ColorTargetState {
					format,
					blend: Some(BlendState::ALPHA_BLENDING),
					write_mask: ColorWrites::ALL,
				})],
				..default()
			}),
			primitive: PrimitiveState {
				topology: PrimitiveTopology::TriangleStrip,
				..default()
			},
			..default()
		}
	}
}

/// System: each sheet an item of the phase its surface's nodes are drawn in.
fn queue_sheets(
	sheets: Populated<(Entity, &SheetNode)>,
	surfaces: Query<&UiCameraView>,
	views: Query<&ExtractedView>,
	pipeline: Res<SheetPipeline>,
	pipeline_cache: Res<PipelineCache>,
	mut pipelines: ResMut<SpecializedRenderPipelines<SheetPipeline>>,
	mut phases: ResMut<ViewSortedRenderPhases<TransparentUi>>,
	draw_functions: Res<DrawFunctions<TransparentUi>>,
) {
	let draw_function = draw_functions.read().id::<DrawSheet>();
	for (entity, sheet) in sheets.iter() {
		let Some((view, phase)) = surfaces
			.get(sheet.place.surface)
			.and_then(|surface| views.get(surface.0))
			.ok()
			.and_then(|view| {
				Some((view, phases.get_mut(&view.retained_view_entity)?))
			})
		else {
			continue;
		};
		phase.add_transient(TransparentUi {
			sort_key: FloatOrd(sheet.place.z_order),
			entity: (entity, node_key(entity)),
			pipeline: pipelines.specialize(
				&pipeline_cache,
				&pipeline,
				view.target_format,
			),
			draw_function,
			batch_range: 0..1,
			extra_index: PhaseItemExtraIndex::None,
			indexed: false,
		});
	}
}

/// System: what each sheet is drawn with, made again where the texture of its
/// face was.
fn bind_sheets(
	mut sheets: Populated<&mut SheetNode>,
	images: Res<RenderAssets<GpuImage>>,
	pipeline: Res<SheetPipeline>,
	pipeline_cache: Res<PipelineCache>,
	device: Res<RenderDevice>,
) {
	for mut node in sheets.iter_mut() {
		let (Some(glyphs), Some(uniform)) =
			(images.get(node.glyphs), node.uniform.binding())
		else {
			continue;
		};
		let glyphs_id = glyphs.texture.id();
		if node
			.bind_group
			.as_ref()
			.is_some_and(|(bound, _)| *bound == glyphs_id)
		{
			continue;
		}
		let bind_group = device.create_bind_group(
			"cell_sheet",
			&pipeline_cache.get_bind_group_layout(&pipeline.sheet_layout),
			&BindGroupEntries::sequential((
				uniform,
				&node.texture.create_view(&default()),
				&glyphs.texture_view,
			)),
		);
		node.bind_group = Some((glyphs_id, bind_group));
	}
}

/// Draws a [`SheetNode`].
type DrawSheet = (SetItemPipeline, SetUiViewBindGroup<0>, DrawSheetCells);

/// Binds a sheet's cells and draws the rectangle showing them.
struct DrawSheetCells;

impl RenderCommand<TransparentUi> for DrawSheetCells {
	type Param = ();
	type ViewQuery = ();
	type ItemQuery = Read<SheetNode>;

	fn render<'w>(
		_item: &TransparentUi,
		_view: (),
		node: Option<&'w SheetNode>,
		_param: SystemParamItem<'w, '_, Self::Param>,
		pass: &mut TrackedRenderPass<'w>,
	) -> RenderCommandResult {
		let Some((_, bind_group)) =
			node.and_then(|node| node.bind_group.as_ref())
		else {
			return RenderCommandResult::Skip;
		};
		pass.set_bind_group(1, bind_group, &[]);
		pass.draw(0..4, 0..1);
		RenderCommandResult::Success
	}
}
