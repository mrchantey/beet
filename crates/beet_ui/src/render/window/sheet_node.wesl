import bevy_render::view::View;

/// A sheet of character cells and the part of it shown.
struct Sheet {
    /// The pixels of the surface shown, as its top left and bottom right.
    shown: vec4<f32>,
    /// The pixel of the surface its first cell starts at.
    origin: vec2<f32>,
    /// The pixels of a cell of the face, before `multiple`.
    cell: vec2<u32>,
    /// The rows of a cell its lines are drawn on: over, through and under.
    line_rows: vec3<u32>,
    /// The whole multiple of the face's size it is set at.
    multiple: u32,
};

// the `constants` are those of `CellTexel`
const LINES: vec3<u32> =
    vec3<u32>(constants::OVERLINE, constants::LINE_THROUGH, constants::UNDERLINE);

@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(0) var<uniform> sheet: Sheet;
/// A texel a cell: its background, its ink, its lines' color and what it draws.
@group(1) @binding(1) var cells: texture_2d<u32>;
@group(1) @binding(2) var glyphs: texture_2d<f32>;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    /// The pixel from the first cell's top left.
    @location(0) point: vec2<f32>,
};

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> VertexOutput {
    let corner = vec2(f32(index & 1u), f32(index >> 1u));
    let position = mix(sheet.shown.xy, sheet.shown.zw, corner);
    var out: VertexOutput;
    out.position = view.clip_from_world * vec4(position, 0.0, 1.0);
    out.point = position - sheet.origin;
    return out;
}

/// `color` over what lies `beneath` it, both of straight alpha.
fn over(color: vec4<f32>, beneath: vec4<f32>) -> vec4<f32> {
    let kept = beneath.a * (1.0 - color.a);
    let alpha = color.a + kept;
    if alpha == 0.0 {
        return vec4(0.0);
    }
    return vec4((color.rgb * color.a + beneath.rgb * kept) / alpha, alpha);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let point = vec2<u32>(in.point) / sheet.multiple;
    let place = point / sheet.cell;
    let pixel = point - place * sheet.cell;
    let texel = textureLoad(cells, place, 0);

    var color = unpack4x8unorm(texel.x);
    if any(((texel.www & LINES) != vec3(0u)) & (sheet.line_rows == pixel.yyy)) {
        color = over(unpack4x8unorm(texel.z), color);
    }
    if (texel.w & constants::GLYPH) != 0u {
        let glyph = vec2<u32>(
            texel.w & constants::GLYPH_COLUMN_MASK,
            (texel.w >> constants::GLYPH_COLUMN_BITS) & constants::GLYPH_ROW_MASK,
        );
        let coverage = textureLoad(glyphs, glyph * sheet.cell + pixel, 0).a;
        let ink = unpack4x8unorm(texel.y);
        color = over(vec4(ink.rgb, ink.a * coverage), color);
    }
    return color;
}
