//! Light propagation and section, fluid, and entity meshing.
//!
//! Headless: turns a schematic [`Region`] into GPU-ready vertex data per 16x16x16 section for a
//! renderer running Iris/OptiFine shader packs.
//!
//! 1. Compute light once per region with [`LightData::compute`] (or [`LightData::full_bright`])
//!    and keep it current with [`LightData::update`] after edits.
//! 2. Build a [`MeshContext`] and mesh sections with [`mesh_section`], or many in parallel with
//!    [`mesh_region`] / [`mesh_sections`].
//! 3. Upload each [`SectionMesh`] layer; the vertex layout is documented on [`Vertex`].
//!
//! Positions are section-relative; a section's origin is `coord * 16` in region-local blocks.

mod context;
mod fluid;
mod light;
mod mesh;
mod util;
mod vertex;

use rayon::prelude::*;
use schematic::Region;

pub use context::{
    BlockIdMapper, MeshContext, MeshOptions, NoBlockIds, PaletteFacts, VisibilityFn,
};
pub use light::{LightData, VIEW_SIZE, VIEW_VOLUME};
pub use mesh::{Aabb, Layer, LayerMesh, SectionMesh};
pub use vertex::{Attribute, AttributeType, Vertex, vertex_bytes};

/// Meshes the section at section coordinates `coord` (region-local blocks / 16).
///
/// Resolves the palette first; when meshing many sections use [`mesh_section_with`] or
/// [`mesh_region`] instead.
#[must_use]
pub fn mesh_section(region: &Region, coord: [i32; 3], ctx: &MeshContext<'_>) -> SectionMesh {
    let facts = PaletteFacts::new(region, ctx);
    mesh::mesh(region, coord, ctx, &facts)
}

/// Meshes one section with palette facts prepared by [`PaletteFacts::new`]. If the palette has
/// grown since, fresh facts are resolved for this call.
#[must_use]
pub fn mesh_section_with(
    region: &Region,
    coord: [i32; 3],
    ctx: &MeshContext<'_>,
    facts: &PaletteFacts,
) -> SectionMesh {
    if facts.len() < region.palette().len() {
        return mesh_section(region, coord, ctx);
    }
    mesh::mesh(region, coord, ctx, facts)
}

/// Meshes the given sections in parallel on the rayon thread pool, in input order.
#[must_use]
pub fn mesh_sections(
    region: &Region,
    coords: &[[i32; 3]],
    ctx: &MeshContext<'_>,
) -> Vec<SectionMesh> {
    let facts = PaletteFacts::new(region, ctx);
    coords
        .par_iter()
        .map(|&coord| mesh::mesh(region, coord, ctx, &facts))
        .collect()
}

/// Meshes every section that contains blocks, in parallel. Empty results are dropped.
#[must_use]
pub fn mesh_region(region: &Region, ctx: &MeshContext<'_>) -> Vec<SectionMesh> {
    let coords: Vec<[i32; 3]> = region
        .sections()
        .filter(|s| s.non_air > 0)
        .map(|s| s.coord)
        .collect();
    let mut meshes = mesh_sections(region, &coords, ctx);
    meshes.retain(|m| !m.is_empty());
    meshes
}
