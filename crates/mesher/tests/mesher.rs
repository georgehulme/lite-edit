//! Behaviour tests for light, culling, AO, slicing, fluids and the vertex layout.

#[path = "common/pack.rs"]
mod pack;

#[cfg(test)]
mod tests {
    use super::pack;
    use std::mem::{align_of, offset_of, size_of};
    use std::sync::OnceLock;

    use assets::model::BlockModels;
    use blockdata::BlockTable;
    use mesher::{
        Layer, LayerMesh, LightData, MeshContext, MeshOptions, NoBlockIds, SectionMesh, Vertex,
        mesh_region, mesh_section, vertex_bytes,
    };
    use schematic::{BlockState, Region};

    fn models() -> &'static BlockModels {
        static MODELS: OnceLock<BlockModels> = OnceLock::new();
        MODELS.get_or_init(|| pack::synthetic_models().unwrap())
    }

    fn table() -> &'static BlockTable {
        BlockTable::latest()
    }

    fn region(size: [i32; 3], blocks: &[([i32; 3], &str)]) -> Region {
        let mut region = Region::new("test", [0; 3], size).unwrap();
        for (pos, state) in blocks {
            region
                .set_block(*pos, &BlockState::parse(state).unwrap())
                .unwrap();
        }
        region
    }

    fn mesh_with(region: &Region, light: &LightData, options: MeshOptions<'_>) -> SectionMesh {
        let ctx = MeshContext {
            models: models(),
            table: table(),
            light,
            ids: &NoBlockIds,
            options,
        };
        mesh_section(region, [0; 3], &ctx)
    }

    fn mesh(region: &Region) -> SectionMesh {
        mesh_with(
            region,
            &LightData::full_bright(region),
            MeshOptions::default(),
        )
    }

    fn quads(mesh: &SectionMesh, layer: Layer) -> Vec<[Vertex; 4]> {
        mesh.layer(layer)
            .vertices
            .chunks(4)
            .map(|q| [q[0], q[1], q[2], q[3]])
            .collect()
    }

    const fn normal(q: &[Vertex; 4]) -> [i8; 3] {
        [q[0].normal[0], q[0].normal[1], q[0].normal[2]]
    }

    const UP: [i8; 3] = [0, 127, 0];

    #[test]
    fn internal_faces_between_stones_are_culled() {
        let r = region(
            [2, 1, 1],
            &[
                ([0, 0, 0], "minecraft:stone"),
                ([1, 0, 0], "minecraft:stone"),
            ],
        );
        let m = mesh(&r);
        assert_eq!(quads(&m, Layer::Solid).len(), 10);
        assert_eq!(m.layer(Layer::Solid).indices.len(), 60);
        assert!(m.layers[1..].iter().all(LayerMesh::is_empty));

        // Faces against a block in the next section are culled too.
        let r = region(
            [32, 1, 1],
            &[
                ([15, 0, 0], "minecraft:stone"),
                ([16, 0, 0], "minecraft:stone"),
            ],
        );
        assert_eq!(quads(&mesh(&r), Layer::Solid).len(), 5);
    }

    #[test]
    fn slab_top_is_not_culled_but_stone_under_slab_is() {
        let r = region(
            [1, 2, 1],
            &[
                ([0, 0, 0], "minecraft:stone"),
                ([0, 1, 0], "minecraft:stone_slab[type=bottom]"),
            ],
        );
        let q = quads(&mesh(&r), Layer::Solid);
        // Stone: 5 faces (top hidden by the slab's full bottom); slab: 5 faces (bottom hidden).
        assert_eq!(q.len(), 10);
        let slab_top = q
            .iter()
            .find(|q| normal(q) == UP && q[0].position[1] > 1.0)
            .expect("slab top present");
        assert!(slab_top.iter().all(|v| (v.position[1] - 1.5).abs() < 1e-5));

        // A slab beside stone keeps its top and the stone keeps the face the half slab cannot hide.
        let r = region(
            [2, 1, 1],
            &[
                ([0, 0, 0], "minecraft:stone_slab[type=bottom]"),
                ([1, 0, 0], "minecraft:stone"),
            ],
        );
        let q = quads(&mesh(&r), Layer::Solid);
        assert_eq!(q.len(), 11);
        assert!(
            q.iter()
                .any(|q| normal(q) == UP && (q[0].position[1] - 0.5).abs() < 1e-5)
        );
    }

    #[test]
    fn glass_culls_against_glass_only() {
        let r = region(
            [2, 1, 1],
            &[
                ([0, 0, 0], "minecraft:glass"),
                ([1, 0, 0], "minecraft:glass"),
            ],
        );
        assert_eq!(quads(&mesh(&r), Layer::Cutout).len(), 10);
        let r = region(
            [2, 1, 1],
            &[
                ([0, 0, 0], "minecraft:glass"),
                ([1, 0, 0], "minecraft:stone"),
            ],
        );
        let m = mesh(&r);
        // Glass cannot hide the stone's face, the stone hides the glass face.
        assert_eq!(quads(&m, Layer::Cutout).len(), 5);
        assert_eq!(quads(&m, Layer::Solid).len(), 6);
    }

    #[test]
    fn ambient_occlusion_darkens_inner_corner() {
        let mut blocks: Vec<([i32; 3], &str)> = Vec::new();
        for x in 0..3 {
            for z in 0..3 {
                blocks.push(([x, 0, z], "minecraft:stone"));
            }
        }
        blocks.push(([1, 1, 0], "minecraft:stone"));
        let r = region([3, 2, 3], &blocks);
        let m = mesh(&r);
        let top = quads(&m, Layer::Solid)
            .into_iter()
            .find(|q| {
                normal(q) == UP
                    && q.iter().all(|v| (v.position[1] - 1.0).abs() < 1e-5)
                    && q.iter().all(|v| (1.0..=2.0).contains(&v.position[0]))
                    && q.iter().all(|v| (1.0..=2.0).contains(&v.position[2]))
            })
            .expect("top face of the middle floor block");
        let red = |x: f32, z: f32| {
            top.iter()
                .find(|v| eq(v.position[0], x) && eq(v.position[2], z))
                .unwrap()
                .color[0]
        };
        // Vertices touching the wall at z = 1 are darker than the open ones at z = 2.
        assert!(red(1.0, 1.0) < red(1.0, 2.0));
        assert!(red(2.0, 1.0) < red(2.0, 2.0));
        assert_eq!(red(1.0, 2.0), 255);

        // Flat lighting has no AO.
        let flat = mesh_with(
            &r,
            &LightData::full_bright(&r),
            MeshOptions {
                smooth_lighting: false,
                ..MeshOptions::default()
            },
        );
        assert!(
            quads(&flat, Layer::Solid)
                .iter()
                .filter(|q| normal(q) == UP)
                .all(|q| q.iter().all(|v| v.color[0] == 255))
        );
    }

    #[test]
    fn anisotropic_ao_flips_the_quad_diagonal() {
        let mut blocks: Vec<([i32; 3], &str)> = Vec::new();
        for x in 0..3 {
            for z in 0..3 {
                blocks.push(([x, 0, z], "minecraft:stone"));
            }
        }
        // Only the diagonal neighbour of one corner of the middle top face.
        blocks.push(([0, 1, 0], "minecraft:stone"));
        let r = region([3, 2, 3], &blocks);
        let m = mesh(&r);
        let solid = m.layer(Layer::Solid);
        let (k, top) = quads(&m, Layer::Solid)
            .into_iter()
            .enumerate()
            .find(|(_, q)| {
                normal(q) == UP
                    && q.iter().all(|v| eq(v.position[1], 1.0))
                    && q.iter().all(|v| (1.0..=2.0).contains(&v.position[0]))
                    && q.iter().all(|v| (1.0..=2.0).contains(&v.position[2]))
            })
            .unwrap();
        let dark: Vec<usize> = (0..4).filter(|&i| top[i].color[0] < 255).collect();
        assert_eq!(dark.len(), 1);
        let base = u32::try_from(k * 4).unwrap();
        let dark_index = base + u32::try_from(dark[0]).unwrap();
        let uses = solid.indices[k * 6..k * 6 + 6]
            .iter()
            .filter(|&&i| i == dark_index)
            .count();
        // The dark corner sits in one triangle only, so the shared edge joins the bright ones.
        assert_eq!(uses, 1);
    }
    #[test]
    fn separate_ao_moves_occlusion_to_alpha() {
        let r = region(
            [2, 2, 1],
            &[
                ([0, 0, 0], "minecraft:stone"),
                ([1, 1, 0], "minecraft:stone"),
            ],
        );
        let m = mesh_with(
            &r,
            &LightData::full_bright(&r),
            MeshOptions {
                separate_ao: true,
                ..MeshOptions::default()
            },
        );
        let top = quads(&m, Layer::Solid)
            .into_iter()
            .find(|q| normal(q) == UP && eq(q[0].position[1], 1.0) && q[0].position[0] < 1.5)
            .unwrap();
        assert!(top.iter().all(|v| v.color[0] == 255));
        assert!(top.iter().any(|v| v.color[3] < 255));
    }

    #[test]
    fn torch_lights_neighbours() {
        let r = region([5, 5, 5], &[([2, 2, 2], "minecraft:torch")]);
        let light = LightData::compute(&r, table());
        assert_eq!(light.get([2, 2, 2]).0, 14);
        assert_eq!(light.get([3, 2, 2]).0, 13);
        assert_eq!(light.get([2, 0, 2]).0, 12);
        assert_eq!(light.get([4, 4, 4]).0, 8);
    }

    #[test]
    fn opaque_blocks_stop_block_light() {
        let mut blocks = vec![([0, 0, 0], "minecraft:torch")];
        for y in 0..3 {
            for z in 0..3 {
                blocks.push(([1, y, z], "minecraft:stone"));
            }
        }
        let r = region([3, 3, 3], &blocks);
        let light = LightData::compute(&r, table());
        assert_eq!(light.get([1, 0, 0]).0, 0);
        // The light has to go around (over the wall is outside the region), so nothing gets through.
        assert_eq!(light.get([2, 0, 0]).0, 0);
    }

    fn roofed() -> Region {
        let mut blocks = Vec::new();
        for x in 2..7 {
            for z in 2..7 {
                blocks.push(([x, 4, z], "minecraft:stone"));
            }
        }
        region([9, 6, 9], &blocks)
    }

    #[test]
    fn sky_light_is_lower_under_a_roof() {
        let r = roofed();
        let light = LightData::compute(&r, table());
        assert_eq!(light.get([0, 0, 0]).1, 15);
        assert_eq!(light.get([4, 5, 4]).1, 15);
        assert_eq!(light.get([4, 4, 4]).1, 0);
        // Two blocks in from the open edge of the 5x5 roof.
        assert_eq!(light.get([4, 0, 4]).1, 12);
        assert!(light.get([4, 3, 4]).1 < 15);
        // Glass lets sky light through unchanged.
        let r = region([1, 3, 1], &[([0, 2, 0], "minecraft:glass")]);
        assert_eq!(LightData::compute(&r, table()).get([0, 0, 0]).1, 15);
    }

    #[test]
    fn incremental_update_matches_full_recompute() {
        let mut r = roofed();
        let mut light = LightData::compute(&r, table());
        let torch = BlockState::parse("minecraft:torch").unwrap();
        let air = BlockState::air();
        let stone = BlockState::parse("minecraft:stone").unwrap();
        let edits: [([i32; 3], &BlockState); 5] = [
            ([4, 1, 4], &torch),
            ([4, 4, 4], &air),
            ([2, 4, 2], &air),
            ([0, 5, 0], &stone),
            ([4, 1, 4], &air),
        ];
        for (pos, state) in edits {
            r.set_block(pos, state).unwrap();
            let sections = light.update(&r, table(), &[pos]);
            assert!(sections.contains(&[0, 0, 0]));
            let full = LightData::compute(&r, table());
            for x in 0..9 {
                for y in 0..6 {
                    for z in 0..9 {
                        assert_eq!(light.get([x, y, z]), full.get([x, y, z]), "at {x},{y},{z}");
                    }
                }
            }
        }
        assert_eq!(light.get([4, 0, 4]).1, 15);
        assert_eq!(light.get([4, 2, 4]).0, 0);
    }

    #[test]
    fn faces_use_light_of_the_neighbour_they_face() {
        let r = region(
            [3, 3, 3],
            &[
                ([1, 0, 1], "minecraft:stone"),
                ([1, 2, 1], "minecraft:torch"),
            ],
        );
        let light = LightData::compute(&r, table());
        let m = mesh_with(
            &r,
            &light,
            MeshOptions {
                smooth_lighting: false,
                ..MeshOptions::default()
            },
        );
        let top = quads(&m, Layer::Solid)
            .into_iter()
            .find(|q| normal(q) == UP)
            .unwrap();
        // Torch at y=2 gives level 13 one block below it, where the stone's top face looks.
        assert!(top.iter().all(|v| v.light == [13 * 16, 15 * 16]));
        // The torch renders in the cutout layer without AO.
        assert!(!m.layer(Layer::Cutout).is_empty());
        assert!(
            m.layer(Layer::Cutout)
                .vertices
                .iter()
                .all(|v| v.mid_block[3] == 14)
        );
    }

    #[test]
    fn slicing_reveals_cut_faces() {
        let r = region(
            [1, 3, 1],
            &[
                ([0, 0, 0], "minecraft:stone"),
                ([0, 1, 0], "minecraft:stone"),
                ([0, 2, 0], "minecraft:stone"),
            ],
        );
        assert_eq!(quads(&mesh(&r), Layer::Solid).len(), 14);
        let light = LightData::compute(&r, table());
        let sliced = mesh_with(
            &r,
            &light,
            MeshOptions {
                max_y: Some(1),
                ..MeshOptions::default()
            },
        );
        let q = quads(&sliced, Layer::Solid);
        assert_eq!(q.len(), 10);
        let cut = q
            .iter()
            .find(|q| normal(q) == UP)
            .expect("face exposed by the cut");
        assert!(cut.iter().all(|v| eq(v.position[1], 2.0)));
        // The cut face is lit as if open to the sky, not by the dark inside of the removed block.
        assert!(cut.iter().all(|v| v.light[1] == 240));
        assert_eq!(sliced.bounds.unwrap().max[1], 2.0);
    }

    #[test]
    fn visibility_mask_hides_blocks() {
        let r = region(
            [2, 1, 1],
            &[
                ([0, 0, 0], "minecraft:stone"),
                ([1, 0, 0], "minecraft:stone"),
            ],
        );
        let only_first = |p: [i32; 3]| p[0] == 0;
        let m = mesh_with(
            &r,
            &LightData::full_bright(&r),
            MeshOptions {
                visibility: Some(&only_first),
                ..MeshOptions::default()
            },
        );
        let q = quads(&m, Layer::Solid);
        assert_eq!(q.len(), 6);
        assert!(q.iter().all(|q| q.iter().all(|v| v.position[0] <= 1.0)));
    }

    #[test]
    fn tints_and_block_ids_are_applied() {
        let r = region(
            [1, 1, 1],
            &[([0, 0, 0], "minecraft:grass_block[snowy=false]")],
        );
        let ids = |s: &BlockState| {
            if s.name() == "minecraft:grass_block" {
                42
            } else {
                -1
            }
        };
        let light = LightData::full_bright(&r);
        let ctx = MeshContext {
            models: models(),
            table: table(),
            light: &light,
            ids: &ids,
            options: MeshOptions::default(),
        };
        let m = mesh_section(&r, [0; 3], &ctx);
        let q = quads(&m, Layer::Solid);
        let grass = models().tints().grass();
        let top = q.iter().find(|q| normal(q) == UP).unwrap();
        assert!(top.iter().all(|v| v.color[..3] == grass));
        let side = q.iter().find(|q| normal(q) == [0, 0, -127]).unwrap();
        let shaded = grass.map(|c| (f32::from(c) * 0.8).round());
        assert!(side.iter().all(|v| {
            v.color[..3]
                .iter()
                .zip(shaded)
                .all(|(&c, s)| eq(f32::from(c), s))
        }));
        assert!(q.iter().flatten().all(|v| v.entity == [42, -1]));
    }

    fn fluid_top(m: &SectionMesh, layer: Layer, block: [f32; 2]) -> [Vertex; 4] {
        quads(m, layer)
            .into_iter()
            .find(|q| {
                normal(q) == UP
                    && q.iter().all(|v| {
                        (block[0]..=block[0] + 1.0).contains(&v.position[0])
                            && (block[1]..=block[1] + 1.0).contains(&v.position[2])
                    })
            })
            .expect("fluid top face")
    }

    #[test]
    fn fluid_corner_heights_follow_neighbours() {
        let r = region(
            [4, 2, 3],
            &[
                ([1, 0, 1], "minecraft:water[level=0]"),
                ([2, 0, 1], "minecraft:water[level=4]"),
            ],
        );
        let m = mesh(&r);
        let top = fluid_top(&m, Layer::Translucent, [1.0, 1.0]);
        let height = |x: f32, z: f32| {
            top.iter()
                .find(|v| eq(v.position[0], x) && eq(v.position[2], z))
                .unwrap()
                .position[1]
        };
        let source: f32 = 8.0 / 9.0;
        let flowing = 4.0 / 9.0;
        let open = (source * 10.0) / 12.0;
        let toward_flow = source.mul_add(10.0, flowing) / 13.0;
        assert!((height(1.0, 1.0) - (open - 0.001)).abs() < 1e-4);
        assert!((height(1.0, 2.0) - (open - 0.001)).abs() < 1e-4);
        assert!((height(2.0, 1.0) - (toward_flow - 0.001)).abs() < 1e-4);
        // The source has a lower neighbour, so it flows and samples the flow sprite.
        let atlas = models().atlas();
        let flow = atlas
            .sprite(
                atlas
                    .lookup(&assets::ResourceLocation::parse("block/water_flow"))
                    .unwrap(),
            )
            .uv;
        assert!(
            top.iter().all(|v| (flow[0]..=flow[2]).contains(&v.uv0[0])
                && (flow[1]..=flow[3]).contains(&v.uv0[1]))
        );
        // Water is tinted, rendered as a fluid and has no face between the two water blocks.
        assert!(top.iter().all(|v| v.entity[1] == 1));
        let water = models().tints().tint("minecraft:water", &[], 0).unwrap();
        assert!(top.iter().all(|v| v.color[2] == water[2]));
        assert!(
            quads(&m, Layer::Translucent)
                .iter()
                .all(|q| !q.iter().all(|v| (v.position[0] - 2.0).abs() < 0.01))
        );
    }

    #[test]
    fn fluid_under_fluid_is_full_height_and_lava_is_solid() {
        let r = region(
            [1, 2, 1],
            &[
                ([0, 0, 0], "minecraft:lava[level=0]"),
                ([0, 1, 0], "minecraft:lava[level=0]"),
            ],
        );
        let m = mesh(&r);
        assert!(m.layer(Layer::Translucent).is_empty());
        let q = quads(&m, Layer::Solid);
        // No face between the two lava blocks; the lower block's sides reach the full height.
        assert!(!q.iter().any(|q| normal(q) == UP && q[0].position[1] < 1.5));
        assert!(q.iter().any(|q| q.iter().any(|v| eq(v.position[1], 1.0))));
    }

    #[test]
    fn waterlogged_blocks_render_water_too() {
        let r = region(
            [1, 1, 1],
            &[(
                [0, 0, 0],
                "minecraft:stone_slab[type=bottom,waterlogged=true]",
            )],
        );
        let m = mesh(&r);
        assert!(!m.layer(Layer::Solid).is_empty());
        let top = fluid_top(&m, Layer::Translucent, [0.0, 0.0]);
        // A lone source: every corner averages the source (weight 10) with two empty neighbours.
        let corner = (8.0 / 9.0 * 10.0) / 12.0 - 0.001;
        assert!(top.iter().all(|v| (v.position[1] - corner).abs() < 1e-4));
        // The slab's full bottom hides the water's bottom face.
        assert!(
            !quads(&m, Layer::Translucent)
                .iter()
                .any(|q| normal(q) == [0, -127, 0] && q[0].position[1] < 0.5)
        );
    }

    #[test]
    fn region_meshing_covers_every_section() {
        let r = region(
            [20, 20, 1],
            &[
                ([0, 0, 0], "minecraft:stone"),
                ([17, 17, 0], "minecraft:stone"),
            ],
        );
        let light = LightData::compute(&r, table());
        let ctx = MeshContext {
            models: models(),
            table: table(),
            light: &light,
            ids: &NoBlockIds,
            options: MeshOptions::default(),
        };
        let mut coords: Vec<_> = mesh_region(&r, &ctx).iter().map(|m| m.coord).collect();
        coords.sort_unstable();
        assert_eq!(coords, vec![[0, 0, 0], [1, 1, 0]]);
    }

    #[test]
    fn vertex_layout_is_stable() {
        assert_eq!(size_of::<Vertex>(), 52);
        assert_eq!(align_of::<Vertex>(), 4);
        let offsets = [
            offset_of!(Vertex, position),
            offset_of!(Vertex, color),
            offset_of!(Vertex, uv0),
            offset_of!(Vertex, light),
            offset_of!(Vertex, normal),
            offset_of!(Vertex, entity),
            offset_of!(Vertex, mid_tex_coord),
            offset_of!(Vertex, tangent),
            offset_of!(Vertex, mid_block),
        ];
        let table: Vec<usize> = Vertex::ATTRIBUTES.iter().map(|a| a.offset).collect();
        assert_eq!(table, offsets);
        let v = Vertex {
            light: [0x1234, 0xABCD],
            mid_block: [-1, 2, -3, 4],
            ..Vertex::default()
        };
        let bytes = vertex_bytes(&[v, v]);
        assert_eq!(bytes.len(), 104);
        assert_eq!(
            bytes[24..28],
            [0x1234_u16.to_ne_bytes(), 0xABCD_u16.to_ne_bytes()].concat()[..]
        );
        assert_eq!(bytes[48..52], [255, 2, 253, 4]);
    }

    fn eq(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }
}
