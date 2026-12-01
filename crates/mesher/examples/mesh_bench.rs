//! Release-mode meshing micro benchmark on a synthetic 128x64x128 region.
//!
//! `cargo run --release -p mesher --example mesh_bench`

#[path = "../tests/common/pack.rs"]
mod pack;

use std::error::Error;
use std::time::Instant;

use blockdata::BlockTable;
use mesher::{LightData, MeshContext, MeshOptions, NoBlockIds, mesh_region};
use schematic::{BlockState, Region};

const SIZE: [i32; 3] = [128, 64, 128];

/// Cheap deterministic hash for terrain variation.
const fn hash(x: i32, z: i32) -> u32 {
    let h =
        x.cast_unsigned().wrapping_mul(0x9E37_79B9) ^ z.cast_unsigned().wrapping_mul(0x85EB_CA6B);
    h ^ (h >> 15)
}

/// Rolling hills of dirt and stone with grass, water pools, glass pillars, slabs, leaves and
/// torches.
fn build_region() -> Result<Region, Box<dyn Error>> {
    let mut region = Region::new("bench", [0; 3], SIZE)?;
    let state = |s: &str| BlockState::parse(s).ok_or_else(|| format!("bad state {s}"));
    let stone = state("minecraft:stone")?;
    let dirt = state("minecraft:dirt")?;
    let grass_block = state("minecraft:grass_block[snowy=false]")?;
    let water = state("minecraft:water[level=0]")?;
    let glass = state("minecraft:glass")?;
    let slab = state("minecraft:stone_slab[type=bottom]")?;
    let leaves = state("minecraft:oak_leaves")?;
    let torch = state("minecraft:torch")?;
    for x in 0..SIZE[0] {
        for z in 0..SIZE[2] {
            let wave = (x.wrapping_div(9).wrapping_add(z.wrapping_div(7))) % 12;
            let height = 20_i32
                .wrapping_add(wave)
                .wrapping_add((hash(x, z) % 3).cast_signed());
            for y in 0..height {
                let block = if y.wrapping_add(4) < height {
                    &stone
                } else {
                    &dirt
                };
                region.set_block([x, y, z], block)?;
            }
            let roll = hash(z, x) % 100;
            let top = [x, height, z];
            if height < 24 {
                region.set_block(top, &water)?;
            } else if roll < 2 {
                for y in height..height.wrapping_add(6).min(SIZE[1]) {
                    region.set_block([x, y, z], &glass)?;
                }
            } else if roll < 5 {
                region.set_block(top, &slab)?;
            } else if roll < 9 {
                region.set_block(top, &leaves)?;
                region.set_block([x, height.wrapping_add(1), z], &leaves)?;
            } else if roll < 10 {
                region.set_block(top, &torch)?;
            } else {
                region.set_block([x, height.wrapping_sub(1), z], &grass_block)?;
            }
        }
    }
    Ok(region)
}

fn main() -> Result<(), Box<dyn Error>> {
    let models = pack::synthetic_models()?;
    let table = BlockTable::latest();
    let region = build_region()?;
    let sections = region.sections().filter(|s| s.non_air > 0).count();
    println!(
        "region {}x{}x{}: {} non-air blocks in {sections} sections",
        SIZE[0],
        SIZE[1],
        SIZE[2],
        region.non_air_count()
    );

    let start = Instant::now();
    let light = LightData::compute(&region, table);
    println!("light: {:.1} ms", start.elapsed().as_secs_f64() * 1e3);

    let start = Instant::now();
    let changed = [[64, 30, 64]];
    let relit = light.clone().update(&region, table, &changed).len();
    println!(
        "light update (1 block, {relit} sections touched): {:.2} ms",
        start.elapsed().as_secs_f64() * 1e3
    );

    let ctx = MeshContext {
        models: &models,
        table,
        light: &light,
        ids: &NoBlockIds,
        options: MeshOptions::default(),
    };
    // Warm the model cache, then time.
    let _ = mesh_region(&region, &ctx);
    let runs = 5_u32;
    let start = Instant::now();
    let mut vertices = 0_usize;
    let mut mesh_count = 0_usize;
    for _ in 0..runs {
        let meshes = mesh_region(&region, &ctx);
        mesh_count = meshes.len();
        vertices = meshes.iter().map(mesher::SectionMesh::vertex_count).sum();
    }
    let secs = start.elapsed().as_secs_f64() / f64::from(runs);
    let threads = rayon::current_num_threads();
    let per_sec = f64::from(u32::try_from(sections)?) / secs;
    println!(
        "mesh_region ({threads} threads): {:.1} ms/run, {per_sec:.0} sections/s, {mesh_count} meshes, {vertices} vertices ({:.1} MiB)",
        secs * 1e3,
        f64::from(u32::try_from(
            vertices.saturating_mul(mesher::Vertex::SIZE)
        )?) / 1_048_576.0
    );

    let start = Instant::now();
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build()?;
    let single = pool.install(|| mesh_region(&region, &ctx));
    let secs = start.elapsed().as_secs_f64();
    println!(
        "mesh_region (1 thread): {:.1} ms, {:.0} sections/s ({} meshes)",
        secs * 1e3,
        f64::from(u32::try_from(sections)?) / secs,
        single.len()
    );
    Ok(())
}
