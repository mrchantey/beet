use super::*;
use crate::style::DecorationLine;
use crate::style::ScrollbarStyle;
use crate::style::ScrollbarWidth;
use crate::style::Visibility;
use crate::view::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::UVec2;
use bevy::math::Vec2;

/// ECS system: paint every [`PixelBuffer`]'s tree, repainting the regions
/// whose primitives changed since its last frame.
pub(crate) fn paint_pixels(
	mut roots: Populated<(Entity, &mut PixelBuffer)>,
	nodes: PixelNodes,
	mut scratch: Local<PaintScratch>,
	costs: Option<Res<SurfaceCosts>>,
) -> Result {
	for (root, mut buffer) in roots.iter_mut() {
		let start = Instant::now();
		let Some(list) = nodes.display_list(root, buffer.paper(), buffer.ink())
		else {
			continue;
		};
		if let Some(costs) = &costs {
			costs.add(|costs| {
				costs.list += start.elapsed();
				costs.primitives += list.paints().count();
			});
		}
		buffer.paint(list, &mut scratch, costs.as_deref());
	}
	Ok(())
}

/// Run condition: a surface shows nothing yet, whether or not its tree moved,
/// ie one given another paper.
pub(crate) fn pixels_unpainted(buffers: Query<&PixelBuffer>) -> bool {
	buffers.iter().any(PixelBuffer::is_unpainted)
}

/// What a pixel surface reads of its tree to list the primitives it paints.
#[derive(SystemParam)]
pub(crate) struct PixelNodes<'w, 's> {
	charcell: CharcellQuery<'w, 's>,
	tree: CharcellTree<'w, 's>,
	surfaces: SurfaceContexts<'w, 's>,
	drawings: Query<'w, 's, &'static SvgDrawing>,
}

impl PixelNodes<'_, '_> {
	/// Every primitive the surface rooted at `root` paints, in paint order,
	/// on `paper`, `ink` the color of text and borders that set none.
	pub fn display_list(
		&self,
		root: Entity,
		paper: Rgba8,
		ink: Rgba8,
	) -> Option<DisplayList> {
		let surface = self.surfaces.get(root)?;
		let screen = IRect::from_corners(IVec2::ZERO, surface.size.as_ivec2());
		let ordered = self.tree.pre_order(root);
		let contexts = resolve_contexts(
			root,
			&ordered,
			&self.charcell,
			&self.tree,
			surface,
		);
		// an svg's tree is its drawing, painted whole by the `<svg>`
		let drawn = ordered
			.iter()
			.filter(|entity| self.drawings.contains(**entity))
			.flat_map(|entity| self.tree.descendants(*entity))
			.collect::<HashSet<_>>();
		let mut list = DisplayList::default();
		for entity in paint_order(root, &self.charcell, &self.tree) {
			if drawn.contains(&entity) {
				continue;
			}
			let Ok(node) = self.charcell.unresolved_node(entity) else {
				continue;
			};
			let cx = contexts.get(&entity).copied().unwrap_or_default();
			let clip = cx.clip.intersect(screen);
			// what a subject gives keeps to its view's own scrollport
			let place = ContentPlace::new(&node, &self.charcell, surface, cx);
			let content_clip = place.clip.intersect(screen);
			let content = node.view_content().map(|content| {
				view_paints(&node, content, place.origin, surface, (paper, ink))
			});
			let paints =
				self.node_paints(&node, surface, cx, ink)
					.into_iter()
					.map(|primitive| Paint::new(primitive, clip))
					.chain(
						content.into_iter().flatten().map(|primitive| {
							Paint::new(primitive, content_clip)
						}),
					)
					.filter(|paint| !paint.bounds.is_empty())
					.collect();
			list.push(entity, paints);
		}
		Some(list)
	}

	/// The primitives `node` paints: its background, its border, its
	/// outline, then its content, a picture, an svg's drawing, the inline
	/// text it flows or its own text, nothing for a view's (see
	/// [`view_paints`]).
	fn node_paints(
		&self,
		node: &CharcellNodeData,
		surface: SurfaceContext,
		cx: PaintContext,
		ink: Rgba8,
	) -> Vec<Primitive> {
		let visual = node.visual_style();
		let box_model = BoxModel::from_node(node, surface);
		let layout_rect = translate_rect(node.layout_rect(), cx.offset);
		let border_rect = box_model.border_rect(layout_rect);
		let inner_rect = box_model.inner_rect(layout_rect);
		let foreground = visual.foreground.map(Rgba8::from).unwrap_or(ink);
		let radii = node
			.box_style()
			.map(|style| radii(&style.radius, surface, border_rect))
			.unwrap_or_default();
		let mut paints = Vec::new();

		// 1. the background fills the border box, as css's border-box clip
		if let Some(background) = visual.background {
			paints.push(Primitive::Rect {
				rect: border_rect,
				radii,
				color: Rgba8::from(background),
			});
		}

		// 2. the border, a ring where every side matches, else each side
		let sides = box_model.border;
		if sides.any() {
			let style = node.box_style();
			let color = |side: Option<&Option<Color>>| {
				side.and_then(|color| *color)
					.map(Rgba8::from)
					.unwrap_or(foreground)
			};
			let colors = [
				color(style.map(|style| &style.border_top)),
				color(style.map(|style| &style.border_right)),
				color(style.map(|style| &style.border_bottom)),
				color(style.map(|style| &style.border_left)),
			];
			let uniform = sides.all()
				&& sides.top == sides.right
				&& sides.top == sides.bottom
				&& sides.top == sides.left
				&& colors.iter().all(|color| *color == colors[0]);
			if uniform {
				let width = sides.top as f32;
				paints.push(Primitive::Ring {
					outer: border_rect,
					outer_radii: radii,
					inner: inner_rect,
					inner_radii: radii.map(|radius| (radius - width).max(0.)),
					color: colors[0],
				});
			} else {
				let (min, max) = (border_rect.min, border_rect.max);
				let edges = [
					IRect::new(min.x, min.y, max.x, min.y + sides.top as i32),
					IRect::new(max.x - sides.right as i32, min.y, max.x, max.y),
					IRect::new(
						min.x,
						max.y - sides.bottom as i32,
						max.x,
						max.y,
					),
					IRect::new(min.x, min.y, min.x + sides.left as i32, max.y),
				];
				for (rect, color) in edges.into_iter().zip(colors) {
					if !rect.is_empty() {
						paints.push(Primitive::Rect {
							rect,
							radii: [0.; 4],
							color,
						});
					}
				}
			}
		}

		// 3. the outline, a ring outside the border box by its offset, its
		// corners rounded about the same centers
		if let Some(outline) = node.box_style().map(|style| style.outline) {
			let extent = |length| {
				surface
					.resolve_extent(
						length,
						LengthRole::Size,
						LayoutAxis::Horizontal,
						None,
					)
					.unwrap_or_default() as i32
			};
			let width = extent(outline.width);
			if width > 0 {
				let gap = extent(outline.offset);
				let grown = |by: i32| {
					let radii = radii.map(|radius| match radius > 0. {
						true => radius + by as f32,
						false => 0.,
					});
					(border_rect.inflate(by), radii)
				};
				let (inner, inner_radii) = grown(gap);
				let (outer, outer_radii) = grown(gap + width);
				paints.push(Primitive::Ring {
					outer,
					outer_radii,
					inner,
					inner_radii,
					color: outline.color.map(Rgba8::from).unwrap_or(foreground),
				});
			}
		}

		// 4. the content, scrolled by the node's own offset
		let content_rect = translate_rect(
			box_model.content_rect(layout_rect),
			-node.scroll_offset(),
		);
		let mut caret = None;
		if node.view_content().is_some() {
			// painted within its own clip by `view_paints`
		} else if let Some(picture) = node.picture() {
			paints.push(Primitive::Image {
				rect: content_rect,
				frame: picture.clone(),
			});
		} else if let Ok(drawing) = self.drawings.get(node.entity) {
			let placement = drawing.placement(content_rect);
			for shape in &drawing.shapes {
				let shape = match shape {
					SvgItem::Path(path) => path,
					SvgItem::Text(text) => {
						paints
							.extend(svg_text_paint(text, &placement, surface));
						continue;
					}
				};
				let transform = from_transform(
					&to_transform(&shape.transform).then(&placement),
				);
				if let Some((color, fill)) = shape.fill {
					paints.push(Primitive::Path {
						commands: shape.commands.clone(),
						transform,
						style: PathStyle::Fill(fill),
						color,
					});
				}
				if let Some((color, width)) = shape.stroke {
					paints.push(Primitive::Path {
						commands: shape.commands.clone(),
						transform,
						style: PathStyle::Stroke(width),
						color,
					});
				}
			}
		} else if establishes_inline_flow(node, &self.charcell) {
			let (setting, spans) =
				place_inline_spans(node, &self.charcell, content_rect, surface);
			for placed in spans {
				text_paints(
					&mut paints,
					placed.rect.min,
					placed.span.text,
					&placed.span.style,
					setting,
					ink,
				);
			}
		} else if let Some((setting, lines)) =
			place_own_text(node, content_rect, surface)
		{
			caret = lines
				.last()
				.map(|(rect, _)| IVec2::new(rect.max.x, rect.min.y));
			for (rect, line) in lines {
				text_paints(&mut paints, rect.min, line, visual, setting, ink);
			}
		}
		// a focused text control shows where the next character lands
		if node.takes_caret() {
			let cell = TextSetting::of(visual, surface)
				.extent(UVec2::ONE)
				.as_ivec2();
			let min = caret.unwrap_or(content_rect.min);
			let max = min + IVec2::new((cell.x / 5).max(1), cell.y);
			if max.x <= content_rect.max.x {
				paints.push(Primitive::Rect {
					rect: IRect::from_corners(min, max),
					radii: [0.; 4],
					color: foreground,
				});
			}
		}

		// 5. a scroll container's track and thumb, fixed in its gutter
		if node.is_scroll_container()
			&& let Some(geometry) =
				scrollbar_geometry(node, &self.charcell, surface, cx.offset)
		{
			scrollbar_paints(
				&mut paints,
				geometry,
				node.scrollbar_style(),
				surface.metrics.scrollbar,
				foreground,
			);
		}
		paints
	}
}

/// The glyphs of an svg `text` placed on the surface by `placement`, its
/// size the nearest whole multiple of the face, or `None` where it is
/// unfilled or the surface sets no bitmap face.
fn svg_text_paint(
	text: &SvgText,
	placement: &zeno::Transform,
	surface: SurfaceContext,
) -> Option<Primitive> {
	let TextMeasure::Bitmap(face) = surface.text else {
		return None;
	};
	let color = text.fill?;
	let [a, b, c, d, e, f] =
		from_transform(&to_transform(&text.transform).then(placement));
	let anchor = Vec2::new(
		a * text.at.x + c * text.at.y + e,
		b * text.at.x + d * text.at.y + f,
	);
	// the uniform scale the matrix applies, an area's square root
	let scale = ops::sqrt((a * d - b * c).abs());
	let cell = face.cell_size();
	let multiple =
		(ops::round(text.size * scale / cell.y as f32) as u32).max(1);
	let width =
		(text_ext::display_width(&text.text) as u32 * cell.x * multiple) as f32;
	let start = match text.anchor {
		SvgTextAnchor::Start => 0.,
		SvgTextAnchor::Middle => width / 2.,
		SvgTextAnchor::End => width,
	};
	let origin = IVec2::new(
		ops::round(anchor.x - start) as i32,
		ops::round(anchor.y) as i32 - ((face.baseline() + 1) * multiple) as i32,
	);
	Some(Primitive::Glyphs {
		origin,
		text: text.text.clone(),
		face,
		multiple,
		color,
	})
}

/// The primitives of what a view's subject gives, from its top left at
/// `origin`: a frame whole, or a grid's cells as one sheet.
fn view_paints(
	node: &CharcellNodeData,
	content: ViewContent,
	origin: IVec2,
	surface: SurfaceContext,
	(paper, ink): (Rgba8, Rgba8),
) -> Vec<Primitive> {
	let grid = match content {
		ViewContent::Cells(grid) => grid,
		ViewContent::Pixels(frame) => {
			return vec![Primitive::Image {
				rect: content_rect_at(origin, frame.size()),
				frame: frame.clone(),
			}];
		}
	};
	let style = node.visual_style();
	let setting = TextSetting::of(style, surface);
	let TextMeasure::Bitmap(face) = setting.measure else {
		return default();
	};
	// what a cell of no color is drawn over and in, to swap
	let base_ink = style.foreground.map(Rgba8::from).unwrap_or(ink);
	let base_background = style.background.map(Rgba8::from).unwrap_or(paper);
	let size = grid.size();
	let mut cells = vec![SheetCell::BLANK; size.element_product() as usize];
	let mut marked = Vec::new();
	for (index, cell, is_swapped) in grid.shown() {
		// 1. its colors
		let style = &cell.style;
		let mut color = style.foreground.map(Rgba8::from);
		let mut background = style.background.map(Rgba8::from);
		if is_swapped {
			(color, background) = (
				Some(background.unwrap_or(base_background)),
				Some(color.unwrap_or(base_ink)),
			);
		}
		let color = color.unwrap_or(ink);
		cells[index].background = background.unwrap_or_default();
		// what follows the first half of a wide glyph is drawn with it
		if cell.is_wide_continuation()
			|| style.visibility == Visibility::Hidden && !is_swapped
		{
			continue;
		}
		// 2. its lines and its character
		let mut chars = cell.symbol_str().chars();
		let symbol = chars.next().unwrap_or(' ');
		let columns = text_ext::unicode_width(symbol).max(1) as usize;
		// a character with marks over it is drawn over the sheet
		let is_marked = chars.next().is_some();
		if is_marked {
			let place =
				UVec2::new(index as u32 % size.x, index as u32 / size.x);
			marked.push(Primitive::Glyphs {
				origin: origin
					+ (place * setting.extent(UVec2::ONE)).as_ivec2(),
				text: cell.symbol_str().to_string(),
				face,
				multiple: setting.multiple,
				color,
			});
		}
		// a wide one is drawn over the cell after it, which any symbol of its
		// own then takes back
		let row = index / size.x as usize;
		let end = (index + columns).min((row + 1) * size.x as usize);
		for (column, sheet_cell) in cells[index..end].iter_mut().enumerate() {
			*sheet_cell = SheetCell {
				symbol: match is_marked {
					true => ' ',
					false => symbol,
				},
				columns: columns as u8,
				column: column as u8,
				lines: style.decoration_line,
				ink: color,
				line_color: style
					.decoration_color
					.map(Rgba8::from)
					.unwrap_or(color),
				background: sheet_cell.background,
			};
		}
	}
	core::iter::once(Primitive::Cells(CellSheet::new(
		origin,
		size,
		face,
		setting.multiple,
		cells,
	)))
	.chain(marked)
	.collect()
}

/// Paint a scroll container's bars from the geometry the hit test reads: a
/// faint track filling the gutter and a rounded thumb over it, narrower for
/// `scrollbar-width: thin`.
fn scrollbar_paints(
	paints: &mut Vec<Primitive>,
	geometry: ScrollbarGeometry,
	style: ScrollbarStyle,
	bar: UVec2,
	ink: Rgba8,
) {
	let track = style.track.map(Rgba8::from).unwrap_or(ink.fade(0.08));
	let thumb = style.thumb.map(Rgba8::from).unwrap_or(ink.fade(0.4));
	let thin = matches!(style.width, ScrollbarWidth::Thin);
	// the rect spanning `start..start + len` along an axis, `breadth` across
	let span =
		|vertical: bool, line: i32, start: i32, len: u32, breadth: u32| {
			let (along, across) = (len as i32, breadth as i32);
			if vertical {
				IRect::new(line, start, line + across, start + along)
			} else {
				IRect::new(start, line, start + along, line + across)
			}
		};
	let bars = [
		(true, geometry.vertical, bar.x),
		(false, geometry.horizontal, bar.y),
	];
	for (vertical, axis, breadth) in bars {
		let Some(axis) = axis else { continue };
		paints.push(Primitive::Rect {
			rect: span(
				vertical,
				axis.line,
				axis.track_start,
				axis.track_len,
				breadth,
			),
			radii: [0.; 4],
			color: track,
		});
		// a thin thumb keeps to the gutter's middle half
		let (inset, thumb_breadth) = match thin {
			true => (breadth / 4, (breadth / 2).max(1)),
			false => (0, breadth),
		};
		let rect = span(
			vertical,
			axis.line + inset as i32,
			axis.thumb_start,
			axis.thumb_len,
			thumb_breadth,
		);
		paints.push(Primitive::Rect {
			rect,
			radii: [thumb_breadth as f32 / 2.; 4],
			color: thumb,
		});
	}
}

/// Paint `text` from `origin` in `style` at `setting`: its glyphs, and an
/// underline or strikethrough where its decoration sets one.
fn text_paints(
	paints: &mut Vec<Primitive>,
	origin: IVec2,
	text: String,
	style: &crate::style::VisualStyle,
	setting: TextSetting,
	ink: Rgba8,
) {
	let TextMeasure::Bitmap(face) = setting.measure else {
		return;
	};
	// hidden text keeps its space and paints nothing
	if text.trim().is_empty() || style.visibility == Visibility::Hidden {
		return;
	}
	let color = style.foreground.map(Rgba8::from).unwrap_or(ink);
	let multiple = setting.multiple as i32;
	let cell = face.cell_size().as_ivec2() * multiple;
	let width = text_ext::display_width(&text) as i32 * cell.x;
	let decoration = style.decoration_color.map(Rgba8::from).unwrap_or(color);
	let line = |y: i32| Primitive::Rect {
		rect: IRect::new(origin.x, y, origin.x + width, y + multiple),
		radii: [0.; 4],
		color: decoration,
	};
	let baseline = origin.y + (face.baseline() as i32 + 1) * multiple;
	let DecorationLine {
		underline,
		overline,
		line_through,
	} = style.decoration_line;
	if underline {
		paints.push(line(baseline));
	}
	if overline {
		paints.push(line(origin.y));
	}
	if line_through {
		paints.push(line(origin.y + cell.y / 2));
	}
	paints.push(Primitive::Glyphs {
		origin,
		text,
		face,
		multiple: setting.multiple,
		color,
	});
}

/// The corner radii of a box `rect` in pixels, clockwise from the top left,
/// a percentage of the box's shorter side.
fn radii(
	radius: &crate::style::CornerRadii,
	surface: SurfaceContext,
	rect: IRect,
) -> [f32; 4] {
	let side = rect.size().min_element().max(0) as u32;
	[
		radius.top_left,
		radius.top_right,
		radius.bottom_right,
		radius.bottom_left,
	]
	.map(|length| {
		surface
			.resolve_extent(
				length,
				LengthRole::Size,
				LayoutAxis::Horizontal,
				Some(side),
			)
			.unwrap_or_default() as f32
	})
}
