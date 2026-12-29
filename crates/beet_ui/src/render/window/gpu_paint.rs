//! The render world's half of a surface a gpu paints: its [`DisplayList`] as
//! items of the phase Bevy's ui pipeline draws, all but its cells handed to
//! that pipeline as extracted nodes, with no `bevy_ui` node behind any of them.
//!
//! - A [`Primitive::Rect`] and a [`Primitive::Ring`] are the pipeline's own
//!   rounded box and border.
//! - [`Primitive::Glyphs`] are read from a texture of those the bitmap face has
//!   drawn ([`GlyphAtlas`]).
//! - A [`Primitive::Path`] is covered by the rasterizer into a texture kept for
//!   as long as the surface paints it, wherever that is, and tinted by the
//!   pipeline.
//! - A [`Primitive::Image`] is a texture of its frame, scaled by the rasterizer
//!   where it is shown at another size, and written only where the frame was.
//! - [`Primitive::Cells`] are a [`SheetNode`] among the others, drawn by a
//!   pipeline of its own.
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
use bevy::color::ColorToPacked;
use bevy::core_pipeline::upscaling::upscaling;
use bevy::ecs::query::QueryState;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::image::Image;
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
use bevy::render::view::ExtractedView;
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
use bevy::ui_render::UiCameraView;
use bevy::ui_render::shader_flags;
use bevy::ui_render::ui_pass;

/// The schedule the camera of a [`SurfacePresenter`] the gpu paints runs: its
/// nodes drawn, the view shown, and nothing of a scene.
#[derive(Debug, Clone, PartialEq, Eq, Hash, ScheduleLabel)]
pub(crate) struct PaintSurface;

/// A surface the gpu paints, on its render entity.
#[derive(Component)]
pub(crate) struct GpuPaint {
	frames: Arc<PresentedFrames>,
}

/// What draws the list last extracted from a surface. It outlives the render
/// entity, which goes with its surface and would leave the textures behind.
struct ExtractedList {
	render_entity: Entity,
	/// The [`ExtractedUiNode`]s drawing all but its cells, in paint order.
	ui_nodes: Vec<Entity>,
	/// The textures of its paths and pictures, in paint order.
	textures: Vec<PaintTexture>,
	/// The [`SheetNode`]s drawing its cells, in paint order.
	sheet_nodes: Vec<Entity>,
	/// The textures its glyphs are read from.
	glyphs: HashSet<AssetId<Image>>,
}

/// A texture one primitive draws.
struct PaintTexture {
	source: TextureSource,
	image: AssetId<Image>,
}

/// What a [`PaintTexture`] holds: the pixels within `bounds` of a primitive,
/// measured from its corner, so one that only moved is drawn from the texture
/// it had.
enum TextureSource {
	/// The coverage of a path, in white.
	Coverage {
		commands: Vec<zeno::Command>,
		transform: [f32; 6],
		style: PathStyle,
		bounds: IRect,
	},
	/// A frame shown `size` large.
	Picture {
		frame: PixelFrame,
		size: IVec2,
		bounds: IRect,
	},
}

/// The glyphs a gpu has a texture of.
#[derive(Resource)]
pub(super) struct FaceAtlases {
	/// The atlas each face's glyphs are added to.
	current: HashMap<BitmapFace, GlyphAtlas>,
	/// The textures of those that filled, each kept while a list reads it.
	filled: Vec<AssetId<Image>>,
	/// The most pixels high one is let grow.
	max_height: u32,
}

impl Default for FaceAtlases {
	fn default() -> Self { Self::new(GlyphAtlas::MAX_HEIGHT) }
}

impl FaceAtlases {
	/// No glyphs, each atlas let grow `max_height` pixels high.
	pub fn new(max_height: u32) -> Self {
		Self {
			current: default(),
			filled: default(),
			max_height,
		}
	}
}

/// An atlas with no room for a glyph.
struct AtlasFull;

/// The surfaces [`extract_lists`] reads of the main world.
type ListedSurfaces = QueryState<(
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
					.after(SurfacePresenter::activate_before_extract)
					.ambiguous_with_all(),
			)
			.add_systems(
				Render,
				await_pipelines
					.after(RenderSystems::Queue)
					.before(RenderSystems::Render)
					.ambiguous_with_all(),
			);
		SheetNode::install(app);
	}

	/// The frames it owes.
	pub(super) fn frames(&self) -> &PresentedFrames { &self.frames }

	/// System: the frame the ui pass drew is shown, where the view had
	/// somewhere to show it. One whose pipeline is not made yet, ie its shader
	/// still loading, was drawn without what it paints, so it stays owed.
	pub(super) fn record_shown(
		view: ViewQuery<(&ViewTarget, &GpuPaint, &UiCameraView)>,
		ui_views: Query<&ExtractedView>,
		phases: Res<ViewSortedRenderPhases<TransparentUi>>,
		pipeline_cache: Res<PipelineCache>,
	) {
		let (target, paint, ui_view) = view.into_inner();
		let is_drawn = ui_views
			.get(ui_view.0)
			.ok()
			.and_then(|view| phases.get(&view.retained_view_entity))
			.is_some_and(|phase| {
				!phase.items.is_empty()
					&& phase.items.values().all(|item| {
						pipeline_cache
							.get_render_pipeline(item.pipeline)
							.is_some()
					})
			});
		if is_drawn && target.out_texture_view_format().is_some() {
			paint.frames.record_shown();
		}
	}
}

/// Extract system: the nodes of each surface a gpu paints, made again where
/// its paint changed, and forgotten with its textures where it is gone or the
/// rasterizer's.
fn extract_lists(
	mut main_world: ResMut<MainWorld>,
	mut surfaces: Local<Option<ListedSurfaces>>,
	mut ui_nodes: ResMut<ExtractedUiNodes>,
	mut builder: NodeBuilder,
	mut sheet_nodes: Query<&mut SheetNode>,
	mut lists: Local<HashMap<MainEntity, ExtractedList>>,
	mut commands: Commands,
) {
	let surfaces =
		surfaces.get_or_insert_with(|| ListedSurfaces::new(&mut main_world));
	let mut gone = core::mem::take(&mut *lists);
	for (entity, render_entity, mut buffer, presenter) in surfaces
		.iter_mut(&mut main_world)
		.filter(|(_, _, buffer, _)| !buffer.is_rastered())
	{
		let entity = MainEntity::from(entity);
		let before = gone.remove(&entity);
		if buffer.damage().is_empty() {
			lists.extend(before.map(|before| (entity, before)));
			continue;
		}
		buffer.take_damage();
		// the textures and sheets drawn before, taken up again by what still
		// draws them
		let (mut textures_before, mut sheets_before) = before
			.map(|before| {
				remove_ui_nodes(&mut ui_nodes, before.ui_nodes, &mut commands);
				(before.textures, before.sheet_nodes)
			})
			.unwrap_or_default();
		let mut list = ExtractedList {
			render_entity,
			ui_nodes: Vec::new(),
			textures: Vec::new(),
			sheet_nodes: Vec::new(),
			glyphs: default(),
		};
		let mut add_ui_node = |z_order: f32, node: ExtractedUiNode| {
			if matches!(node.item, ExtractedUiItem::Glyphs { .. }) {
				list.glyphs.insert(node.image);
			}
			let node_entity = commands.spawn_empty().id();
			let node = ExtractedUiNode { z_order, ..node };
			let extracted = core::iter::once((node_entity, node)).collect();
			ui_nodes
				.uinodes
				.insert(node_key(node_entity), (render_entity, extracted));
			list.ui_nodes.push(node_entity);
		};
		let surface =
			IRect::from_corners(IVec2::ZERO, buffer.size().as_ivec2());
		add_ui_node(0., paper(surface, buffer.paper()));
		let mut sheets = Vec::new();
		for (index, paint) in buffer
			.display_list()
			.into_iter()
			.flat_map(DisplayList::paints)
			.enumerate()
		{
			let z_order = index as f32 + 1.;
			match &paint.primitive {
				Primitive::Cells(sheet) => {
					let place = SheetPlace {
						surface: render_entity,
						z_order,
						bounds: paint.bounds,
					};
					sheets.push((place, builder.fit_sheet(sheet, place)));
				}
				_ => {
					if let Some(node) = builder.node(
						paint,
						buffer.size(),
						&mut textures_before,
						&mut list.textures,
					) {
						add_ui_node(z_order, node);
					}
				}
			}
		}
		for (place, sheet) in sheets {
			let kept = sheets_before.iter().position(|entity| {
				sheet_nodes
					.get(*entity)
					.is_ok_and(|node| node.can_hold(&sheet))
			});
			let node_entity = match kept {
				Some(index) => sheets_before.remove(index),
				None => commands.spawn_empty().id(),
			};
			let glyphs = match sheet_nodes.get_mut(node_entity) {
				Ok(mut node) => {
					builder.write_sheet(&mut node, sheet, place);
					node.glyphs()
				}
				Err(_) => {
					let mut node =
						SheetNode::new(&builder.device, &sheet, place);
					builder.write_sheet(&mut node, sheet, place);
					let glyphs = node.glyphs();
					commands.entity(node_entity).insert(node);
					glyphs
				}
			};
			list.sheet_nodes.push(node_entity);
			list.glyphs.insert(glyphs);
		}
		builder.remove(textures_before);
		for sheet in sheets_before {
			commands.entity(sheet).despawn();
		}
		lists.insert(entity, list);
		commands.entity(render_entity).insert(GpuPaint {
			frames: presenter.frames().clone(),
		});
	}
	for list in gone.into_values() {
		remove_ui_nodes(&mut ui_nodes, list.ui_nodes, &mut commands);
		builder.remove(list.textures);
		for sheet_node in list.sheet_nodes {
			commands.entity(sheet_node).despawn();
		}
		if let Ok(mut render_entity) = commands.get_entity(list.render_entity) {
			render_entity.try_remove::<GpuPaint>();
		}
	}
	builder.remove_filled(|image| {
		lists.values().any(|list| list.glyphs.contains(&image))
	});
}

/// The key `node` is extracted under, where `bevy_ui` keeps a node by its
/// entity in the main world: one no entity there has, its generation past any
/// they reach.
///
/// Each node has its own rather than its surface's, since Bevy queues a node by
/// a hash of this key alone, and those sharing one would all collide. It goes
/// once a released `EntityHasher` mixes in every entity it is given, as the
/// patched `bevy_ecs` does.
pub(super) fn node_key(node: Entity) -> MainEntity {
	const UNREACHED: u32 = 1 << 31;
	let generation = node.generation().after_versions(UNREACHED);
	Entity::from_index_and_generation(node.index(), generation).into()
}

/// Forget the nodes `removed`.
fn remove_ui_nodes(
	ui_nodes: &mut ExtractedUiNodes,
	removed: Vec<Entity>,
	commands: &mut Commands,
) {
	for node in removed {
		ui_nodes.uinodes.remove(&node_key(node));
		commands.entity(node).despawn();
	}
}

/// System: waits for the pipelines a surface's nodes are drawn with, so its
/// first frame is shown whole.
fn await_pipelines(
	mut pipeline_cache: ResMut<PipelineCache>,
	phases: Res<ViewSortedRenderPhases<TransparentUi>>,
	surfaces: Query<(), With<GpuPaint>>,
) {
	if surfaces.is_empty() {
		return;
	}
	for item in phases.values().flat_map(|phase| phase.items.values()) {
		if pipeline_cache.get_render_pipeline(item.pipeline).is_none() {
			pipeline_cache.block_on_render_pipeline(item.pipeline);
		}
	}
}

/// Makes the node each paint is drawn by, and the textures nodes read, which
/// are kept among Bevy's own images since the ui pipeline draws by their ids.
#[derive(SystemParam)]
struct NodeBuilder<'w, 's> {
	images: ResMut<'w, RenderAssets<GpuImage>>,
	bind_groups: ResMut<'w, ImageNodeBindGroups>,
	faces: ResMut<'w, FaceAtlases>,
	scratch: Local<'s, PaintScratch>,
	device: Res<'w, RenderDevice>,
	queue: Res<'w, RenderQueue>,
}

impl NodeBuilder<'_, '_> {
	/// The node drawing `paint` on a `surface` that large, or `None` for a
	/// frame of no pixels or a line of blanks, its texture taken from those of
	/// `before` or made, and added to `textures`.
	fn node(
		&mut self,
		paint: &Paint,
		surface: UVec2,
		before: &mut Vec<PaintTexture>,
		textures: &mut Vec<PaintTexture>,
	) -> Option<ExtractedUiNode> {
		let whole = paint.primitive.bounds();
		// a texture holds all it can of what it draws, clipped as it is drawn,
		// so scrolling only moves it
		let part =
			|limit: UVec2| match whole.size().cmple(limit.as_ivec2()).all() {
				true => whole,
				false => paint.bounds,
			};
		let from_corner = |part: IRect| {
			IRect::from_corners(part.min - whole.min, part.max - whole.min)
		};
		let (node, drawn) = match &paint.primitive {
			Primitive::Rect { rect, radii, color } => (
				box_node(
					*rect,
					*color,
					rounded(*radii, *rect),
					BorderRect::ZERO,
					NodeType::Rect,
				),
				whole,
			),
			Primitive::Ring {
				outer,
				outer_radii,
				inner,
				color,
				..
			} => (
				box_node(
					*outer,
					*color,
					rounded(*outer_radii, *outer),
					BorderRect {
						min_inset: (inner.min - outer.min).as_vec2(),
						max_inset: (outer.max - inner.max).as_vec2(),
					},
					NodeType::Border(shader_flags::BORDER_ALL),
				),
				whole,
			),
			Primitive::Glyphs {
				origin,
				text,
				face,
				multiple,
				color,
			} => (
				self.glyph_node(*origin, text, *face, *multiple, *color)?,
				whole,
			),
			Primitive::Path {
				commands,
				transform: [a, b, c, d, x, y],
				style,
				color,
			} => {
				let part = part(surface);
				let corner = whole.min.as_vec2();
				let source = TextureSource::Coverage {
					commands: commands.clone(),
					transform: [*a, *b, *c, *d, x - corner.x, y - corner.y],
					style: *style,
					bounds: from_corner(part),
				};
				let image = self.texture(source, before, textures);
				(picture_node(image, part, *color), part)
			}
			Primitive::Image { frame, .. }
				if frame.size().cmpeq(UVec2::ZERO).any() =>
			{
				return None;
			}
			Primitive::Image { rect, frame } => {
				// a frame at its own size is uploaded as it is
				let part = part(match frame.size() == rect.size().as_uvec2() {
					true => UVec2::splat(self.max_texture_size()),
					false => surface,
				});
				let source = TextureSource::Picture {
					frame: frame.clone(),
					size: rect.size(),
					bounds: from_corner(part),
				};
				let image = self.texture(source, before, textures);
				(picture_node(image, part, Rgba8::WHITE), part)
			}
			// drawn by a node of its own kind, see `write_sheet`
			Primitive::Cells(_) => return None,
		};
		ExtractedUiNode {
			clip: (paint.bounds != drawn).then(|| clip_to(paint.clip)),
			..node
		}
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
		let kept = before.iter().enumerate().find_map(|(index, texture)| {
			Some((index, texture.source.damage(&source)?))
		});
		let texture = match kept {
			Some((index, damage)) if damage.is_empty() => before.remove(index),
			Some((index, damage)) => {
				let PaintTexture { image, .. } = before.remove(index);
				for region in damage {
					self.write_source(image, &source, region);
				}
				PaintTexture { source, image }
			}
			None => {
				let size = source.bounds().size().as_uvec2();
				let image = self.create(size);
				let whole = URect::from_corners(UVec2::ZERO, size);
				self.write_source(image, &source, whole);
				PaintTexture { source, image }
			}
		};
		let image = texture.image;
		textures.push(texture);
		image
	}

	/// Write the `region` of the texture `image` that `source` fills.
	fn write_source(
		&mut self,
		image: AssetId<Image>,
		source: &TextureSource,
		region: URect,
	) {
		if let TextureSource::Picture {
			frame,
			size,
			bounds,
		} = source && frame.size() == size.as_uvec2()
			&& bounds.size() == *size
		{
			let start = frame.index(region.min);
			self.write(image, region, &frame.pixels()[start..], frame.size().x);
			return;
		}
		let pixels = source.pixels(region, &mut self.scratch);
		self.write(image, region, &pixels, region.width());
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
		let advance = face.cell_size().x as f32;
		let color = LinearRgba::from_u8_array(color.0);
		let symbols = text_ext::place_symbols(text).collect::<Vec<_>>();
		let (image, places) = self.place_symbols(
			face,
			symbols
				.iter()
				.map(|(symbol, _, columns)| (Some(symbol), *columns)),
		);
		let glyphs = symbols
			.iter()
			.zip(places)
			.filter_map(|((_, column, _), place)| {
				let rect = place?.as_rect();
				let start = Vec2::new(*column as f32 * advance, 0.);
				ExtractedGlyph {
					color,
					translation: start + rect.size() / 2.,
					rect,
				}
				.xsome()
			})
			.collect::<Vec<_>>();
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

	/// The largest side of a texture the gpu can make.
	fn max_texture_size(&self) -> u32 {
		self.device.limits().max_texture_dimension_2d
	}

	/// `sheet`, or where it has more cells than a texture can, those of it
	/// shown at `place`.
	fn fit_sheet(&self, sheet: &CellSheet, place: SheetPlace) -> CellSheet {
		let max_size = self.max_texture_size();
		match sheet.size().max_element() <= max_size {
			true => sheet.clone(),
			false => sheet.part(sheet.covering(place.bounds)),
		}
	}

	/// Hold `sheet` in `node`, its cells written where they changed, shown at
	/// `place`.
	fn write_sheet(
		&mut self,
		node: &mut SheetNode,
		sheet: CellSheet,
		place: SheetPlace,
	) {
		let face = sheet.face();
		let current = self.atlas(face).image;
		let mut changed = node.changed(&sheet, current);
		let (mut glyphs, mut places) =
			self.place_symbols(face, sheet_symbols(&sheet, &changed));
		if glyphs != current {
			// the cells that did not change are read from the new texture too
			changed = vec![sheet.whole()];
			(glyphs, places) =
				self.place_symbols(face, sheet_symbols(&sheet, &changed));
		}
		node.write(
			&self.device,
			&self.queue,
			sheet,
			place,
			changed,
			places,
			glyphs,
		);
	}

	/// The texture of `face` holding each of `symbols`, drawn over so many
	/// columns, and where each is, `None` for a blank.
	///
	/// They are in one texture whatever it held: where they do not all fit
	/// beside the others another is begun, and a symbol that one has no room
	/// for either is not drawn.
	fn place_symbols<'a>(
		&mut self,
		face: BitmapFace,
		symbols: impl Clone + Iterator<Item = (Option<&'a SmolStr>, u32)>,
	) -> (AssetId<Image>, Vec<Option<URect>>) {
		let mut place = |(symbol, columns): (Option<&SmolStr>, u32)| {
			symbol
				.map(|symbol| self.place_symbol(face, symbol, columns))
				.transpose()
				.map(Option::flatten)
		};
		let places = symbols.clone().map(&mut place).collect::<Result<_, _>>();
		let places = places.unwrap_or_else(|AtlasFull| {
			let filled = self.faces.current.remove(&face);
			self.faces.filled.extend(filled.map(|atlas| atlas.image));
			symbols
				.map(|(symbol, columns)| {
					self.place_symbol(face, symbol?, columns)
						.unwrap_or_default()
				})
				.collect()
		});
		(self.atlas(face).image, places)
	}

	/// Where `symbol` drawn over `columns` columns is in the texture of `face`,
	/// added to it if it is not, or `None` for a blank.
	fn place_symbol(
		&mut self,
		face: BitmapFace,
		symbol: &SmolStr,
		columns: u32,
	) -> Result<Option<URect>, AtlasFull> {
		let atlas = self.atlas(face);
		let glyph = match atlas.find(symbol, columns) {
			Ok(place) => return Ok(place),
			Err(glyph) => glyph,
		};
		let image = atlas.image;
		let (place, op) = atlas.place(glyph.clone()).ok_or(AtlasFull)?;
		match op {
			AtlasOp::Keep => {}
			AtlasOp::Write => self.write_glyph(image, &glyph, place),
			AtlasOp::Grow => {
				let size = atlas.size();
				let glyphs = atlas
					.glyphs()
					.map(|(glyph, place)| (glyph.clone(), place))
					.collect::<Vec<_>>();
				self.create_as(image, size);
				for (glyph, place) in glyphs {
					self.write_glyph(image, &glyph, place);
				}
			}
		}
		Ok(Some(place))
	}

	/// The atlas the glyphs of `face` are added to, begun if there is none.
	fn atlas(&mut self, face: BitmapFace) -> &mut GlyphAtlas {
		if !self.faces.current.contains_key(&face) {
			let max_height = self.faces.max_height.min(self.max_texture_size());
			let atlas = GlyphAtlas::new(face, max_height);
			self.create_as(atlas.image, atlas.size());
			self.faces.current.insert(face, atlas);
		}
		self.faces.current.get_mut(&face).unwrap()
	}

	/// Drop the textures of filled atlases no list reads any more.
	fn remove_filled(&mut self, is_read: impl Fn(AssetId<Image>) -> bool) {
		let filled = core::mem::take(&mut self.faces.filled);
		let (read, unread) =
			filled.into_iter().partition::<Vec<_>, _>(|id| is_read(*id));
		self.faces.filled = read;
		for image in unread {
			self.remove_image(image);
		}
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

	/// A `size` texture of its own.
	fn create(&mut self, size: UVec2) -> AssetId<Image> {
		let image = AssetId::Uuid {
			uuid: Uuid::new_v4(),
		};
		self.create_as(image, size);
		image
	}

	/// Make the texture `image` afresh, `size` large and of straight rgba, read
	/// a pixel at a time and never between two.
	fn create_as(&mut self, image: AssetId<Image>, size: UVec2) {
		// encoded colors, blended as they are
		let texture_descriptor = PixelTexture::descriptor(
			"surface_paint",
			size,
			TextureFormat::Rgba8Unorm,
		);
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
		if let Some(image) = self.images.get(image) {
			PixelTexture::write(
				&self.queue,
				&image.texture,
				region,
				pixels,
				width,
			);
		}
	}

	/// Drop `textures`, which nothing draws any more.
	fn remove(&mut self, textures: Vec<PaintTexture>) {
		for texture in textures {
			self.remove_image(texture.image);
		}
	}

	/// Drop the texture `image`.
	fn remove_image(&mut self, image: AssetId<Image>) {
		self.images.remove(image);
		self.bind_groups.values.remove(&image);
	}
}

impl TextureSource {
	/// How far apart in pixels two placements of one path are still covered
	/// alike, since one only scrolled is placed from its corner a rounding
	/// error away.
	const SAME_PLACE: f32 = 1. / 256.;

	/// The part of the primitive the texture holds, from its corner.
	fn bounds(&self) -> IRect {
		match self {
			Self::Coverage { bounds, .. } | Self::Picture { bounds, .. } => {
				*bounds
			}
		}
	}

	/// The regions to write where a texture of this becomes one of `next`,
	/// `None` where it is another's.
	fn damage(&self, next: &Self) -> Option<Vec<URect>> {
		match (self, next) {
			(
				Self::Coverage {
					commands,
					transform,
					style,
					bounds,
				},
				Self::Coverage {
					commands: next_commands,
					transform: next_transform,
					style: next_style,
					bounds: next_bounds,
				},
			) => (bounds == next_bounds
				&& style == next_style
				&& transform[..4] == next_transform[..4]
				&& transform[4..].iter().zip(&next_transform[4..]).all(
					|(before, next)| (before - next).abs() < Self::SAME_PLACE,
				) && commands == next_commands)
				.then(Vec::new),
			(
				Self::Picture {
					frame,
					size,
					bounds,
				},
				Self::Picture {
					frame: next_frame,
					size: next_size,
					bounds: next_bounds,
				},
			) if size == next_size && bounds == next_bounds => {
				let shown = IRect::from_corners(IVec2::ZERO, *size);
				next_frame
					.damage_since(frame.revision())?
					.into_iter()
					.map(|written| {
						scale_damage(written, next_frame.size(), shown)
							.intersect(*bounds)
					})
					.filter(|region| !region.is_empty())
					.map(|region| {
						URect::from_corners(
							(region.min - bounds.min).as_uvec2(),
							(region.max - bounds.min).as_uvec2(),
						)
					})
					.collect::<Vec<_>>()
					.xsome()
			}
			_ => None,
		}
	}

	/// The pixels of the `region` of its texture, straight rgba row by row.
	fn pixels(&self, region: URect, scratch: &mut PaintScratch) -> Vec<u8> {
		let corner = self.bounds().min;
		let region = IRect::from_corners(
			region.min.as_ivec2() + corner,
			region.max.as_ivec2() + corner,
		);
		match self {
			Self::Coverage {
				commands,
				transform,
				style,
				..
			} => scratch
				.cover_path(region, commands, transform, *style)
				.iter()
				.flat_map(|coverage| [255, 255, 255, *coverage])
				.collect(),
			Self::Picture { frame, size, .. } => {
				let shown = IRect::from_corners(IVec2::ZERO, *size);
				(region.min.y..region.max.y)
					.flat_map(|y| {
						(region.min.x..region.max.x).flat_map(move |x| {
							picture_color(frame, shown, IVec2::new(x, y)).0
						})
					})
					.collect()
			}
		}
	}
}

/// The symbols of the cells of `regions` of `sheet`, each with the columns it
/// takes.
fn sheet_symbols<'a>(
	sheet: &'a CellSheet,
	regions: &'a [URect],
) -> impl Clone + Iterator<Item = (Option<&'a SmolStr>, u32)> {
	regions
		.iter()
		.flat_map(|region| sheet.rows_of(*region).flatten())
		.map(|cell| (cell.symbol.as_ref(), cell.columns.into()))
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

/// The corner radii of `rect`, held as the rasterizer holds them.
fn rounded(radii: [f32; 4], rect: IRect) -> ResolvedBorderRadius {
	let [top_left, top_right, bottom_right, bottom_left] =
		hold_radii(radii, rect).map(Vec2::splat);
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
			// still encoded, as the pipeline passes it through
			color: LinearRgba::from_u8_array(color.0),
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
