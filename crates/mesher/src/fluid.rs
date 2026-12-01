//! Water and lava surfaces, following vanilla `LiquidBlockRenderer`.

use assets::atlas::Sprite;
use assets::model::Direction;
use blockdata::Fluid;

use crate::context::{BlockFacts, FluidFacts, MeshContext};
use crate::mesh::{Area, Corner, Layer, QuadShape, SectionMesh, build_quad, lightmap};
use crate::util::{Pos, add, face_shade, offset, opposite, small_f32};

/// Vanilla's height of a source block (`8 / 9`).
const SOURCE_HEIGHT: f32 = 8.0 / 9.0;
const UP: Pos = [0, 1, 0];
const DOWN: Pos = [0, -1, 0];

struct FluidArea<'a, 'f> {
    area: &'a Area<'f>,
    kind: Fluid,
}

impl FluidArea<'_, '_> {
    fn same(&self, p: Pos) -> bool {
        self.area
            .facts(p)
            .fluid
            .is_some_and(|f| f.kind == self.kind)
    }

    /// `FluidState.getOwnHeight` of the same fluid, 0 otherwise.
    fn own(&self, p: Pos) -> f32 {
        self.area
            .facts(p)
            .fluid
            .filter(|f| f.kind == self.kind)
            .map_or(0.0, |f| f.height)
    }

    /// `LiquidBlockRenderer.getHeight`: 1 under the same fluid, the own height for the same
    /// fluid, -1 for solid blocks and 0 otherwise.
    fn height(&self, p: Pos) -> f32 {
        if self.same(p) {
            if self.same(add(p, UP)) {
                1.0
            } else {
                self.own(p)
            }
        } else if self.area.facts(p).solid {
            -1.0
        } else {
            0.0
        }
    }

    /// `LiquidBlockRenderer.calculateAverageHeight` for the corner between `p`, two edge
    /// neighbours (heights `h1`, `h2`) and the diagonal neighbour `diagonal`.
    fn corner(&self, h: f32, h1: f32, h2: f32, diagonal: Pos) -> f32 {
        if h1 >= 1.0 || h2 >= 1.0 {
            return 1.0;
        }
        let mut acc = (0.0_f32, 0.0_f32);
        let mut add_weighted = |v: f32| {
            if v >= 0.8 {
                acc.0 = v.mul_add(10.0, acc.0);
                acc.1 += 10.0;
            } else if v >= 0.0 {
                acc.0 += v;
                acc.1 += 1.0;
            }
        };
        if h1 > 0.0 || h2 > 0.0 {
            let hd = self.height(diagonal);
            if hd >= 1.0 {
                return 1.0;
            }
            add_weighted(hd);
        }
        add_weighted(h);
        add_weighted(h2);
        add_weighted(h1);
        if acc.1 > 0.0 { acc.0 / acc.1 } else { 0.0 }
    }

    /// Corner heights `[nw, sw, se, ne]` of the fluid surface at `p`.
    fn corner_heights(&self, p: Pos) -> [f32; 4] {
        let h = self.height(p);
        if h >= 1.0 {
            return [1.0; 4];
        }
        let at = |d: Pos| self.height(add(p, d));
        let (hn, hs, hw, he) = (at([0, 0, -1]), at([0, 0, 1]), at([-1, 0, 0]), at([1, 0, 0]));
        [
            self.corner(h, hn, hw, add(p, [-1, 0, -1])),
            self.corner(h, hs, hw, add(p, [-1, 0, 1])),
            self.corner(h, hs, he, add(p, [1, 0, 1])),
            self.corner(h, hn, he, add(p, [1, 0, -1])),
        ]
    }

    /// `FlowingFluid.getFlow` (without the falling-fluid wall check), unnormalised.
    fn flow(&self, p: Pos) -> (f32, f32) {
        let own = self.own(p);
        let mut flow = (0.0_f32, 0.0_f32);
        for (d, dx, dz) in [
            ([0, 0, -1], 0.0_f32, -1.0_f32),
            ([0, 0, 1], 0.0, 1.0),
            ([-1, 0, 0], -1.0, 0.0),
            ([1, 0, 0], 1.0, 0.0),
        ] {
            let n = add(p, d);
            let nh = self.own(n);
            let delta = if nh > 0.0 {
                own - nh
            } else if !self.area.facts(n).solid && self.own(add(n, DOWN)) > 0.0 {
                own - (self.own(add(n, DOWN)) - SOURCE_HEIGHT)
            } else {
                0.0
            };
            flow.0 = dx.mul_add(delta, flow.0);
            flow.1 = dz.mul_add(delta, flow.1);
        }
        flow
    }

    /// Max of the light at `p` and above it (vanilla `getLightColor` for fluids).
    fn light(&self, p: Pos) -> [f32; 2] {
        let a = self.area.light(p);
        let b = self.area.light(add(p, UP));
        lightmap(((a >> 4).max(b >> 4) << 4) | (a & 15).max(b & 15))
    }
}

/// Writes fluid quads for one block.
struct Emitter<'a> {
    out: &'a mut SectionMesh,
    layer: Layer,
    origin: [f32; 3],
    fluid: &'a FluidFacts,
    emission: u8,
    separate_ao: bool,
}

impl Emitter<'_> {
    /// Emits a quad facing `dir` and, if `back`, its reverse (seen from inside the fluid).
    fn quad(
        &mut self,
        dir: Direction,
        pos: [[f32; 3]; 4],
        uv: [[f32; 2]; 4],
        light: [f32; 2],
        back: bool,
    ) {
        let shape = QuadShape {
            normal: dir.normal(),
            tint: self.fluid.tint.map(|c| c * face_shade(dir)),
            entity: [self.fluid.entity, 1],
            emission: self.emission,
            block_origin: self.origin,
        };
        let mut corners = [Corner::default(); 4];
        for ((corner, p), uv) in corners.iter_mut().zip(pos).zip(uv) {
            let [x, y, z] = p;
            let [ox, oy, oz] = self.origin;
            *corner = Corner {
                position: [ox + x, oy + y, oz + z],
                uv,
                brightness: 1.0,
                light,
            };
        }
        let front = build_quad(&corners, &shape, self.separate_ao);
        self.out.push_quad(self.layer, front, false);
        if back {
            corners.reverse();
            let shape = QuadShape {
                normal: dir.normal().map(|c| -c),
                ..shape
            };
            let reverse = build_quad(&corners, &shape, self.separate_ao);
            self.out.push_quad(self.layer, reverse, false);
        }
    }
}

/// Top-face texture coordinates: the still sprite, or the flow sprite rotated along the flow.
fn top_uvs(flow: (f32, f32), still: &Sprite, flowing: &Sprite) -> [[f32; 2]; 4] {
    let (fx, fz) = flow;
    if fx == 0.0 && fz == 0.0 {
        return [
            still.map_uv(0.0, 0.0),
            still.map_uv(0.0, 16.0),
            still.map_uv(16.0, 16.0),
            still.map_uv(16.0, 0.0),
        ];
    }
    let angle = fz.atan2(fx) - std::f32::consts::FRAC_PI_2;
    let (s, c) = (angle.sin() * 0.25, angle.cos() * 0.25);
    let at = |a: f32, b: f32| flowing.map_uv(a.mul_add(16.0, 8.0), b.mul_add(16.0, 8.0));
    [
        at(-c - s, -c + s),
        at(-c + s, c + s),
        at(c + s, c - s),
        at(c - s, -c - s),
    ]
}

/// Emits the fluid in the block at local position `p`.
pub fn mesh_fluid(
    area: &Area<'_>,
    p: Pos,
    block: &BlockFacts,
    fluid: &FluidFacts,
    ctx: &MeshContext<'_>,
    out: &mut SectionMesh,
) {
    let fa = FluidArea {
        area,
        kind: fluid.kind,
    };
    let atlas = ctx.models.atlas();
    let still = atlas.sprite(fluid.still);
    let flowing = atlas.sprite(fluid.flow);
    let visible = |dir: Direction| {
        let n = add(p, offset(dir));
        !fa.same(n)
            && block.full_faces & dir.bit() == 0
            && area.facts(n).full_faces & opposite(dir).bit() == 0
    };
    let mut emit = Emitter {
        out,
        layer: match fluid.kind {
            Fluid::Water => Layer::Translucent,
            Fluid::Lava => Layer::Solid,
        },
        origin: p.map(small_f32),
        fluid,
        emission: block.emission,
        separate_ao: ctx.options.separate_ao,
    };
    let render_down = visible(Direction::Down);
    let y_low = if render_down { 0.001 } else { 0.0 };
    let mut heights = fa.corner_heights(p);
    let top_min = heights.iter().copied().fold(1.0_f32, f32::min);
    let above = area.facts(add(p, UP));
    let occluded_up = above.full_faces & Direction::Down.bit() != 0 && top_min > 0.0;
    if visible(Direction::Up) && !occluded_up {
        for h in &mut heights {
            *h -= 0.001;
        }
        let [nw, sw, se, ne] = heights;
        let uv = top_uvs(fa.flow(p), still, flowing);
        let pos = [
            [0.0, nw, 0.0],
            [0.0, sw, 1.0],
            [1.0, se, 1.0],
            [1.0, ne, 0.0],
        ];
        emit.quad(Direction::Up, pos, uv, fa.light(p), true);
    }
    if render_down {
        let uv = [
            still.map_uv(0.0, 16.0),
            still.map_uv(0.0, 0.0),
            still.map_uv(16.0, 0.0),
            still.map_uv(16.0, 16.0),
        ];
        let pos = [
            [0.0, y_low, 1.0],
            [0.0, y_low, 0.0],
            [1.0, y_low, 0.0],
            [1.0, y_low, 1.0],
        ];
        emit.quad(Direction::Down, pos, uv, fa.light(add(p, DOWN)), false);
    }
    let [nw, sw, se, ne] = heights;
    let e = 0.001;
    let sides = [
        (Direction::North, nw, ne, [0.0, e], [1.0, e]),
        (Direction::South, se, sw, [1.0, 1.0 - e], [0.0, 1.0 - e]),
        (Direction::West, sw, nw, [e, 1.0], [e, 0.0]),
        (Direction::East, ne, se, [1.0 - e, 0.0], [1.0 - e, 1.0]),
    ];
    for (dir, h0, h1, [x0, z0], [x1, z1]) in sides {
        if !visible(dir) {
            continue;
        }
        let uv = [
            flowing.map_uv(0.0, (1.0 - h0) * 8.0),
            flowing.map_uv(8.0, (1.0 - h1) * 8.0),
            flowing.map_uv(8.0, 8.0),
            flowing.map_uv(0.0, 8.0),
        ];
        let pos = [[x0, h0, z0], [x1, h1, z1], [x1, y_low, z1], [x0, y_low, z0]];
        emit.quad(dir, pos, uv, fa.light(p), true);
    }
}
