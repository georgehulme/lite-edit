//! The GPU vertex format produced by the meshers.

/// One terrain vertex, laid out like Iris' `TERRAIN` vertex format (52 bytes, 4-byte aligned) so
/// shader-pack attributes can be bound directly.
///
/// | Attribute (GLSL name)            | Field           | Offset | Type     | Normalised | Meaning |
/// |----------------------------------|-----------------|-------:|----------|------------|---------|
/// | `vaPosition` / `gl_Vertex`       | `position`      | 0      | f32 x3   | no  | Section-relative block coordinates (0..16; models may overhang slightly). Add the section origin (`coord * 16`, region-local) like vanilla's `ChunkOffset`. |
/// | `vaColor` / `gl_Color`           | `color`         | 12     | u8 x4    | yes | RGB = tint x face shade x AO (vanilla). With [`crate::MeshOptions::separate_ao`] RGB = tint x shade and A = AO (Iris "separateAo"); otherwise A = 255. |
/// | `vaUV0` / `gl_MultiTexCoord0`    | `uv0`           | 16     | f32 x2   | no  | Block atlas texture coordinate. |
/// | `vaUV2` / `gl_MultiTexCoord1`    | `light`         | 24     | u16 x2   | no  | Lightmap coordinate exactly as vanilla packs it: `(block * 16, sky * 16)`, smooth-lit values interpolate in `0..=240`. Sample the lightmap at `(light + 8) / 256` (vanilla's lightmap texture matrix). |
/// | `vaNormal` / `gl_Normal`         | `normal`        | 28     | i8 x4    | yes | Face normal; `w` is 0. |
/// | `mc_Entity`                      | `entity`        | 32     | i16 x2   | no  | `x` = shader-pack block id from [`crate::BlockIdMapper`] (-1 if unmapped), `y` = render type: -1 for blocks, 1 for fluids (Iris convention). |
/// | `mc_midTexCoord`                 | `mid_tex_coord` | 36     | f32 x2   | no  | Average of the quad's four `uv0` values (what Iris writes). |
/// | `at_tangent`                     | `tangent`       | 44     | i8 x4    | yes | Tangent along +U in `xyz`, handedness (+-1) in `w`. |
/// | `at_midBlock`                    | `mid_block`     | 48     | i8 x4    | no  | `(block centre - vertex) * 64` in `xyz`, the block's light emission (0-15) in `w`, like Iris. |
///
/// Indices are `u32`, two triangles per quad, counter-clockwise when viewed from the front.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vertex {
    /// Section-relative position.
    pub position: [f32; 3],
    /// RGBA colour (tint, shade, AO).
    pub color: [u8; 4],
    /// Atlas texture coordinate.
    pub uv0: [f32; 2],
    /// Lightmap coordinate (`block * 16`, `sky * 16`).
    pub light: [u16; 2],
    /// Packed normal.
    pub normal: [i8; 4],
    /// `mc_Entity`: block id and render type.
    pub entity: [i16; 2],
    /// `mc_midTexCoord`.
    pub mid_tex_coord: [f32; 2],
    /// `at_tangent`.
    pub tangent: [i8; 4],
    /// `at_midBlock`.
    pub mid_block: [i8; 4],
}

/// Scalar type of a vertex attribute component.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttributeType {
    /// 32-bit float.
    F32,
    /// Unsigned byte.
    U8,
    /// Signed byte.
    I8,
    /// Unsigned 16-bit integer.
    U16,
    /// Signed 16-bit integer.
    I16,
}

/// Description of one attribute of [`Vertex`], for building a GL vertex layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attribute {
    /// Shader-pack attribute name (Iris core-profile name where one exists).
    pub name: &'static str,
    /// Byte offset within [`Vertex`].
    pub offset: usize,
    /// Number of components.
    pub components: u8,
    /// Component type.
    pub ty: AttributeType,
    /// Whether integer components are normalised to `0..1` / `-1..1` when read as floats.
    pub normalized: bool,
}

impl Vertex {
    /// Size of one vertex in bytes (the stride).
    pub const SIZE: usize = size_of::<Self>();

    /// The attribute table, in field order.
    pub const ATTRIBUTES: [Attribute; 9] = [
        attr("vaPosition", 0, 3, AttributeType::F32, false),
        attr("vaColor", 12, 4, AttributeType::U8, true),
        attr("vaUV0", 16, 2, AttributeType::F32, false),
        attr("vaUV2", 24, 2, AttributeType::U16, false),
        attr("vaNormal", 28, 3, AttributeType::I8, true),
        attr("mc_Entity", 32, 2, AttributeType::I16, false),
        attr("mc_midTexCoord", 36, 2, AttributeType::F32, false),
        attr("at_tangent", 44, 4, AttributeType::I8, true),
        attr("at_midBlock", 48, 4, AttributeType::I8, false),
    ];
}

const fn attr(
    name: &'static str,
    offset: usize,
    components: u8,
    ty: AttributeType,
    normalized: bool,
) -> Attribute {
    Attribute {
        name,
        offset,
        components,
        ty,
        normalized,
    }
}

/// Reinterprets vertices as bytes for upload.
#[must_use]
pub fn vertex_bytes(vertices: &[Vertex]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vertices.len().saturating_mul(Vertex::SIZE));
    for v in vertices {
        for c in v.position {
            out.extend_from_slice(&c.to_ne_bytes());
        }
        out.extend_from_slice(&v.color);
        for c in v.uv0 {
            out.extend_from_slice(&c.to_ne_bytes());
        }
        for c in v.light {
            out.extend_from_slice(&c.to_ne_bytes());
        }
        out.extend(v.normal.map(i8::cast_unsigned));
        for c in v.entity {
            out.extend_from_slice(&c.to_ne_bytes());
        }
        for c in v.mid_tex_coord {
            out.extend_from_slice(&c.to_ne_bytes());
        }
        out.extend(v.tangent.map(i8::cast_unsigned));
        out.extend(v.mid_block.map(i8::cast_unsigned));
    }
    out
}
