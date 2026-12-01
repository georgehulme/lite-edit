//! Section meshing: block models with culling, smooth lighting and render layers.

use assets::RenderLayer;
use assets::model::{BakedModel, BakedQuad, Direction};
use schematic::{Region, SECTION_SIZE};

use crate::context::{BlockFacts, MeshContext, PaletteFacts};
use crate::fluid;
use crate::light::{VIEW_SIZE, VIEW_VOLUME};
use crate::util::{
    Pos, add, axis, face_shade, offset, opposite, positive, small_f32, to_i8, to_u8, to_u16,
};
use crate::vertex::Vertex;

/// A render pass. Meshes are split by layer so each can use its own pipeline state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Layer {
    /// Opaque geometry (`gbuffers_terrain_solid`).
    Solid,
    /// Alpha-tested, no mipmaps (`gbuffers_terrain_cutout`).
    Cutout,
    /// Alpha-tested with mipmaps (`gbuffers_terrain_cutout_mip`).
    CutoutMipped,
    /// Alpha-blended (`gbuffers_water`).
    Translucent,
}

impl Layer {
    /// All layers in [`SectionMesh::layers`] order.
    pub const ALL: [Self; 4] = [
        Self::Solid,
        Self::Cutout,
        Self::CutoutMipped,
        Self::Translucent,
    ];

    /// Index into [`SectionMesh::layers`].
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Solid => 0,
            Self::Cutout => 1,
            Self::CutoutMipped => 2,
            Self::Translucent => 3,
        }
    }

    pub(crate) const fn from_render_layer(layer: RenderLayer) -> Self {
        match layer {
            RenderLayer::Opaque => Self::Solid,
            RenderLayer::Cutout => Self::Cutout,
            RenderLayer::CutoutMipped => Self::CutoutMipped,
            RenderLayer::Translucent => Self::Translucent,
        }
    }
}

/// Geometry of one layer of one section.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayerMesh {
    /// Vertices, four per quad.
    pub vertices: Vec<Vertex>,
    /// Triangle indices into `vertices`, six per quad.
    pub indices: Vec<u32>,
}

impl LayerMesh {
    /// Whether the layer has no geometry.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }
}

/// Axis-aligned bounds in section-relative coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    /// Minimum corner.
    pub min: [f32; 3],
    /// Maximum corner.
    pub max: [f32; 3],
}

/// The mesh of one 16x16x16 section.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SectionMesh {
    /// Section coordinates (region-local block coordinates divided by 16). Vertex positions are
    /// relative to `coord * 16`.
    pub coord: Pos,
    /// Geometry per [`Layer`], indexed by [`Layer::index`].
    pub layers: [LayerMesh; 4],
    /// Bounds of all vertices, `None` when the section produced no geometry.
    pub bounds: Option<Aabb>,
}

impl SectionMesh {
    /// The geometry of one layer.
    #[must_use]
    pub const fn layer(&self, layer: Layer) -> &LayerMesh {
        match layer {
            Layer::Solid => &self.layers[0],
            Layer::Cutout => &self.layers[1],
            Layer::CutoutMipped => &self.layers[2],
            Layer::Translucent => &self.layers[3],
        }
    }

    /// Whether no layer has geometry.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.layers.iter().all(LayerMesh::is_empty)
    }

    /// Total vertex count over all layers.
    #[must_use]
    pub fn vertex_count(&self) -> usize {
        self.layers.iter().map(|l| l.vertices.len()).sum()
    }

    const fn layer_mut(&mut self, layer: Layer) -> &mut LayerMesh {
        match layer {
            Layer::Solid => &mut self.layers[0],
            Layer::Cutout => &mut self.layers[1],
            Layer::CutoutMipped => &mut self.layers[2],
            Layer::Translucent => &mut self.layers[3],
        }
    }

    /// Appends a quad; `flip` triangulates along the 1-3 diagonal instead of 0-2.
    pub(crate) fn push_quad(&mut self, layer: Layer, quad: [Vertex; 4], flip: bool) {
        let bounds = self.bounds.get_or_insert(Aabb {
            min: quad[0].position,
            max: quad[0].position,
        });
        for v in &quad {
            for ((lo, hi), c) in bounds.min.iter_mut().zip(&mut bounds.max).zip(v.position) {
                *lo = lo.min(c);
                *hi = hi.max(c);
            }
        }
        let mesh = self.layer_mut(layer);
        let Ok(base) = u32::try_from(mesh.vertices.len()) else {
            return;
        };
        let order: [u32; 6] = if flip {
            [1, 2, 3, 1, 3, 0]
        } else {
            [0, 1, 2, 0, 2, 3]
        };
        mesh.vertices.extend_from_slice(&quad);
        mesh.indices.extend(order.map(|i| base.wrapping_add(i)));
    }
}

/// Blocks and light of a section plus a one-block border, with sliced or hidden blocks replaced
/// by air (and open-sky light).
pub struct Area<'f> {
    ids: Vec<u32>,
    light: Vec<u8>,
    facts: &'f PaletteFacts,
}

impl<'f> Area<'f> {
    fn build(region: &Region, coord: Pos, ctx: &MeshContext<'_>, facts: &'f PaletteFacts) -> Self {
        let mut ids = vec![0_u32; VIEW_VOLUME];
        let mut light = vec![0_u8; VIEW_VOLUME];
        ctx.light.fill_view(coord, &mut light);
        let mut neighbours: [Option<&[u32]>; 27] = [None; 27];
        for (slot, i) in neighbours.iter_mut().zip(0_i32..) {
            let d = [i % 3, (i / 3) % 3, i / 9].map(|c| c.wrapping_sub(1));
            *slot = region.section(add(coord, d)).and_then(|s| s.blocks);
        }
        let base = coord.map(|c| c.wrapping_mul(SECTION_SIZE));
        let options = &ctx.options;
        let mut cells = ids.iter_mut().zip(light.iter_mut());
        for y in -1..=16_i32 {
            for z in -1..=16_i32 {
                for x in -1..=16_i32 {
                    let Some((id, lit)) = cells.next() else {
                        continue;
                    };
                    let world = add(base, [x, y, z]);
                    let hidden = options.max_y.is_some_and(|max| world[1] > max)
                        || options.visibility.is_some_and(|f| !f(world));
                    if hidden {
                        *lit |= 0x0F;
                        continue;
                    }
                    let [sx, sy, sz] = [x, y, z].map(|c| c.wrapping_shr(4).wrapping_add(1));
                    let section = sx
                        .wrapping_add(sy.wrapping_mul(3))
                        .wrapping_add(sz.wrapping_mul(9));
                    let index = (x & 15) | (z & 15).wrapping_shl(4) | (y & 15).wrapping_shl(8);
                    *id = usize::try_from(section)
                        .ok()
                        .and_then(|s| neighbours.get(s).copied().flatten())
                        .zip(usize::try_from(index).ok())
                        .and_then(|(blocks, i)| blocks.get(i).copied())
                        .unwrap_or(0);
                }
            }
        }
        Self { ids, light, facts }
    }

    fn index(p: Pos) -> Option<usize> {
        let [x, y, z] = p.map(|c| {
            usize::try_from(c.wrapping_add(1))
                .ok()
                .filter(|&c| c < VIEW_SIZE)
        });
        Some(
            x?.wrapping_add(z?.wrapping_mul(VIEW_SIZE))
                .wrapping_add(y?.wrapping_mul(VIEW_SIZE * VIEW_SIZE)),
        )
    }

    pub fn id(&self, p: Pos) -> u32 {
        Self::index(p)
            .and_then(|i| self.ids.get(i).copied())
            .unwrap_or(0)
    }

    pub fn facts(&self, p: Pos) -> &'f BlockFacts {
        self.facts.get(self.id(p))
    }

    /// Packed light (`block << 4 | sky`) at a local position.
    pub fn light(&self, p: Pos) -> u8 {
        Self::index(p)
            .and_then(|i| self.light.get(i).copied())
            .unwrap_or(0x0F)
    }

    /// Whether a face of `facts` at `p` towards `dir` is hidden by its neighbour.
    fn culls(&self, p: Pos, dir: Direction, facts: &BlockFacts) -> bool {
        let n = self.facts(add(p, offset(dir)));
        n.full_faces & opposite(dir).bit() != 0
            || (facts.self_cull && n.state.name() == facts.state.name())
    }
}

/// Lightmap coordinate (`block * 16`, `sky * 16`) of packed light.
pub fn lightmap(packed: u8) -> [f32; 2] {
    [f32::from(packed >> 4) * 16.0, f32::from(packed & 15) * 16.0]
}

/// Meshes one section using pre-resolved palette facts.
pub fn mesh(
    region: &Region,
    coord: Pos,
    ctx: &MeshContext<'_>,
    facts: &PaletteFacts,
) -> SectionMesh {
    let mut out = SectionMesh {
        coord,
        ..SectionMesh::default()
    };
    if region.section(coord).is_none_or(|s| s.blocks.is_none()) {
        return out;
    }
    let area = Area::build(region, coord, ctx, facts);
    let base = add(
        region.position(),
        coord.map(|c| c.wrapping_mul(SECTION_SIZE)),
    );
    for y in 0..16 {
        for z in 0..16 {
            for x in 0..16 {
                let p = [x, y, z];
                let id = area.id(p);
                if id == 0 {
                    continue;
                }
                let block = facts.get(id);
                if let Some(fluid) = &block.fluid {
                    fluid::mesh_fluid(&area, p, block, fluid, ctx, &mut out);
                }
                let Some(model) = &block.model else {
                    continue;
                };
                if block.fixed {
                    for part in model.parts() {
                        if let Some((baked, _)) = part.entries().first() {
                            mesh_model(&area, p, block, baked, ctx, &mut out);
                        }
                    }
                } else {
                    for baked in model.select(add(base, p)) {
                        mesh_model(&area, p, block, baked, ctx, &mut out);
                    }
                }
            }
        }
    }
    out
}

fn mesh_model(
    area: &Area<'_>,
    p: Pos,
    block: &BlockFacts,
    model: &BakedModel,
    ctx: &MeshContext<'_>,
    out: &mut SectionMesh,
) {
    let smooth = ctx.options.smooth_lighting && model.ambient_occlusion && block.emission == 0;
    let layer = Layer::from_render_layer(block.layer);
    for quad in &model.quads {
        if quad.cull_face.is_some_and(|dir| area.culls(p, dir, block)) {
            continue;
        }
        let dir = Direction::nearest(quad.normal);
        let cubic = on_boundary(quad, dir);
        let (brightness, light) = if smooth {
            smooth_light(area, p, dir, cubic, &quad.positions)
        } else {
            let sample = if cubic { add(p, offset(dir)) } else { p };
            ([1.0; 4], [lightmap(area.light(sample)); 4])
        };
        let tint = quad
            .tint_index
            .and_then(|i| {
                usize::try_from(i)
                    .ok()
                    .and_then(|slot| block.tints.get(slot))
                    .map_or_else(
                        || {
                            let state = &block.state;
                            ctx.models.tints().tint(state.name(), state.properties(), i)
                        },
                        |t| *t,
                    )
            })
            .map_or([1.0; 3], |t| t.map(|c| f32::from(c) / 255.0));
        let directional = if quad.shade { face_shade(dir) } else { 1.0 };
        let origin = p.map(small_f32);
        let mut corners = [Corner::default(); 4];
        let per_vertex = quad
            .positions
            .iter()
            .zip(&quad.uvs)
            .zip(brightness)
            .zip(light);
        for (corner, (((pos, uv), b), l)) in corners.iter_mut().zip(per_vertex) {
            *corner = Corner {
                position: add_f(origin, *pos),
                uv: *uv,
                brightness: b,
                light: l,
            };
        }
        let shape = QuadShape {
            normal: quad.normal,
            tint: tint.map(|c| c * directional),
            entity: [block.entity, -1],
            emission: block.emission,
            block_origin: origin,
        };
        let vertices = build_quad(&corners, &shape, ctx.options.separate_ao);
        out.push_quad(layer, vertices, flip_diagonal(&corners));
    }
}

fn add_f(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [ax + bx, ay + by, az + bz]
}

/// Whether every corner of `quad` lies on the block face towards `dir`.
fn on_boundary(quad: &BakedQuad, dir: Direction) -> bool {
    let target = if positive(dir) { 1.0 } else { 0.0 };
    let a = axis(dir);
    quad.positions
        .iter()
        .all(|p| p.get(a).is_some_and(|c| (c - target).abs() < 1e-4))
}

/// The two in-plane axes of a face.
const fn tangent_axes(dir: Direction) -> (usize, usize) {
    match axis(dir) {
        0 => (2, 1),
        1 => (0, 2),
        _ => (0, 1),
    }
}

fn unit(axis: usize, sign: i32) -> Pos {
    let mut p = [0; 3];
    if let Some(c) = p.get_mut(axis) {
        *c = sign;
    }
    p
}

/// Vanilla AO brightness of a block: 0.2 for full opaque cubes, 1.0 otherwise.
const fn ao_shade(facts: &BlockFacts) -> f32 {
    if facts.occludes_ao() { 0.2 } else { 1.0 }
}

/// Vanilla `AmbientOcclusionFace.blend`: zero samples take the centre's value, then average.
fn blend(samples: [u8; 3], centre: u8) -> [f32; 2] {
    let pick = |s: u8| if s == 0 { centre } else { s };
    let sum = samples
        .iter()
        .map(|&s| pick(s))
        .chain([centre])
        .fold((0_u16, 0_u16), |(b, s), v| {
            (
                b.saturating_add(u16::from(v >> 4) * 16),
                s.saturating_add(u16::from(v & 15) * 16),
            )
        });
    [f32::from(sum.0 >> 2), f32::from(sum.1 >> 2)]
}

/// Per-vertex AO brightness and lightmap for one face (vanilla smooth lighting).
///
/// Samples the layer in front of the face (or the block's own layer for faces inside the block):
/// for each face corner the two edge neighbours and the diagonal neighbour (ignored when both
/// edge neighbours are opaque), plus the centre. Corner values are bilinearly interpolated to the
/// quad's vertices, which also covers partial faces like vanilla's non-cubic weighting.
fn smooth_light(
    area: &Area<'_>,
    p: Pos,
    dir: Direction,
    cubic: bool,
    positions: &[[f32; 3]; 4],
) -> ([f32; 4], [[f32; 2]; 4]) {
    let front = add(p, offset(dir));
    let c = if cubic { front } else { p };
    let (t1, t2) = tangent_axes(dir);
    let centre_light = if cubic || !area.facts(front).occludes_ao() {
        area.light(front)
    } else {
        area.light(p)
    };
    let centre_shade = ao_shade(area.facts(c));
    let corner = |a: i32, b: i32| {
        let s1 = add(c, unit(t1, a));
        let s2 = add(c, unit(t2, b));
        let (f1, f2) = (area.facts(s1), area.facts(s2));
        let (l1, l2) = (area.light(s1), area.light(s2));
        let (shade_d, light_d) = if f1.occludes_ao() && f2.occludes_ao() {
            (ao_shade(f1), l1)
        } else {
            let d = add(s1, unit(t2, b));
            (ao_shade(area.facts(d)), area.light(d))
        };
        let brightness = (ao_shade(f1) + ao_shade(f2) + shade_d + centre_shade) * 0.25;
        (brightness, blend([l1, l2, light_d], centre_light))
    };
    let corners = [corner(-1, -1), corner(1, -1), corner(-1, 1), corner(1, 1)];
    let mut brightness = [0.0; 4];
    let mut light = [[0.0; 2]; 4];
    for ((pos, b), l) in positions.iter().zip(&mut brightness).zip(&mut light) {
        let u = pos.get(t1).copied().unwrap_or(0.0).clamp(0.0, 1.0);
        let v = pos.get(t2).copied().unwrap_or(0.0).clamp(0.0, 1.0);
        let weights = [(1.0 - u) * (1.0 - v), u * (1.0 - v), (1.0 - u) * v, u * v];
        for (w, (cb, cl)) in weights.iter().zip(&corners) {
            *b = w.mul_add(*cb, *b);
            l[0] = w.mul_add(cl[0], l[0]);
            l[1] = w.mul_add(cl[1], l[1]);
        }
    }
    (brightness, light)
}

/// One corner of a quad before packing.
#[derive(Debug, Clone, Copy, Default)]
pub struct Corner {
    /// Section-relative position.
    pub position: [f32; 3],
    pub uv: [f32; 2],
    /// AO brightness (1 = unoccluded).
    pub brightness: f32,
    /// Lightmap coordinate (`block * 16`, `sky * 16`).
    pub light: [f32; 2],
}

/// Per-quad vertex data shared by all corners.
#[derive(Debug, Clone, Copy)]
pub struct QuadShape {
    pub normal: [f32; 3],
    /// Tint already multiplied by face shade (0..1).
    pub tint: [f32; 3],
    pub entity: [i16; 2],
    pub emission: u8,
    /// Section-relative minimum corner of the block the quad belongs to.
    pub block_origin: [f32; 3],
}

/// Whether to triangulate along the 1-3 diagonal: the shared edge follows the brighter
/// diagonal so anisotropic AO interpolates symmetrically.
pub fn flip_diagonal(corners: &[Corner; 4]) -> bool {
    let [c0, c1, c2, c3] = corners;
    let b02 = c0.brightness + c2.brightness;
    let b13 = c1.brightness + c3.brightness;
    if (b02 - b13).abs() > 1e-4 {
        return b02 < b13;
    }
    let l = |c: &Corner| c.light[0] + c.light[1];
    l(c0) + l(c2) < l(c1) + l(c3)
}

pub fn build_quad(corners: &[Corner; 4], shape: &QuadShape, separate_ao: bool) -> [Vertex; 4] {
    let [nx, ny, nz] = shape.normal.map(|c| to_i8(c * 127.0));
    let tangent = tangent(corners, shape.normal);
    let mid = corners.iter().fold([0.0_f32; 2], |[u, v], c| {
        [c.uv[0].mul_add(0.25, u), c.uv[1].mul_add(0.25, v)]
    });
    let emission = i8::try_from(shape.emission.min(15)).unwrap_or(0);
    let centre = shape.block_origin.map(|o| o + 0.5);
    corners.map(|c| {
        let (rgb, alpha) = if separate_ao {
            (shape.tint, c.brightness)
        } else {
            (shape.tint.map(|t| t * c.brightness), 1.0)
        };
        let [r, g, b] = rgb.map(|v| to_u8(v * 255.0));
        let [mx, my, mz] = sub3(centre, c.position).map(|v| to_i8(v * 64.0));
        Vertex {
            position: c.position,
            color: [r, g, b, to_u8(alpha * 255.0)],
            uv0: c.uv,
            light: c.light.map(to_u16),
            normal: [nx, ny, nz, 0],
            entity: shape.entity,
            mid_tex_coord: mid,
            tangent,
            mid_block: [mx, my, mz, emission],
        }
    })
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [ax - bx, ay - by, az - bz]
}

/// `a * s + b`, component-wise.
const fn scale_add(a: [f32; 3], s: f32, b: [f32; 3]) -> [f32; 3] {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [ax.mul_add(s, bx), ay.mul_add(s, by), az.mul_add(s, bz)]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    ax.mul_add(bx, ay.mul_add(by, az * bz))
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [
        ay.mul_add(bz, -(az * by)),
        az.mul_add(bx, -(ax * bz)),
        ax.mul_add(by, -(ay * bx)),
    ]
}

/// Tangent along +U with handedness, from the first triangle of the quad.
fn tangent(corners: &[Corner; 4], normal: [f32; 3]) -> [i8; 4] {
    let [c0, c1, c2, _] = corners;
    let e1 = sub3(c1.position, c0.position);
    let e2 = sub3(c2.position, c0.position);
    let (du1, dv1) = (c1.uv[0] - c0.uv[0], c1.uv[1] - c0.uv[1]);
    let (du2, dv2) = (c2.uv[0] - c0.uv[0], c2.uv[1] - c0.uv[1]);
    let det = du1.mul_add(dv2, -(du2 * dv1));
    let fallback = fallback_tangent(normal);
    let (t, b) = if det.abs() > 1e-12 {
        let r = 1.0 / det;
        (
            scale_add(e1, dv2 * r, e2.map(|c| c * -dv1 * r)),
            scale_add(e2, du1 * r, e1.map(|c| c * -du2 * r)),
        )
    } else {
        (fallback, cross(normal, fallback))
    };
    let ortho = scale_add(normal, -dot(normal, t), t);
    let len = dot(ortho, ortho).sqrt();
    let t = if len > 1e-12 {
        ortho.map(|x| x / len)
    } else {
        fallback
    };
    let w = if dot(cross(normal, t), b) < 0.0 {
        -1.0
    } else {
        1.0
    };
    let [tx, ty, tz] = t.map(|c| to_i8(c * 127.0));
    [tx, ty, tz, to_i8(w * 127.0)]
}

fn fallback_tangent(normal: [f32; 3]) -> [f32; 3] {
    if normal[0].abs() > 0.9 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    }
}
