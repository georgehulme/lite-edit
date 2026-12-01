//! Meshing inputs: the context, options, block-id mapping and per-palette block facts.

use std::fmt;
use std::sync::Arc;

use assets::atlas::SpriteId;
use assets::model::{BlockModel, BlockModels, BlockStateRef};
use assets::{RenderLayer, ResourceLocation};
use blockdata::{BlockTable, Fluid};
use schematic::{BlockState, Region};

use crate::light::LightData;

/// Supplies shader-pack block ids (`mc_Entity.x`) from the pack's `block.properties`.
pub trait BlockIdMapper: Send + Sync {
    /// The id for `state`, or -1 if the pack does not map it. Values outside `i16` are clamped.
    fn block_id(&self, state: &BlockState) -> i32;
}

/// A mapper that maps nothing (every block gets -1).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoBlockIds;

impl BlockIdMapper for NoBlockIds {
    fn block_id(&self, _state: &BlockState) -> i32 {
        -1
    }
}

impl<F: Fn(&BlockState) -> i32 + Send + Sync> BlockIdMapper for F {
    fn block_id(&self, state: &BlockState) -> i32 {
        self(state)
    }
}

/// A predicate on region-local positions; blocks for which it returns `false` are hidden.
pub type VisibilityFn<'a> = &'a (dyn Fn([i32; 3]) -> bool + Send + Sync);

/// Meshing switches.
#[derive(Clone, Copy)]
pub struct MeshOptions<'a> {
    /// Vanilla smooth lighting and ambient occlusion (otherwise flat per-face light).
    pub smooth_lighting: bool,
    /// Put AO in the colour's alpha instead of multiplying it into RGB (Iris `separateAo`).
    pub separate_ao: bool,
    /// Slice: blocks with region-local `y > max_y` are not drawn and count as air, so the faces
    /// they covered are emitted.
    pub max_y: Option<i32>,
    /// Hides blocks (layer isolation, x-ray); hidden blocks count as air like sliced ones.
    pub visibility: Option<VisibilityFn<'a>>,
}

impl Default for MeshOptions<'_> {
    fn default() -> Self {
        Self {
            smooth_lighting: true,
            separate_ao: false,
            max_y: None,
            visibility: None,
        }
    }
}

impl fmt::Debug for MeshOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeshOptions")
            .field("smooth_lighting", &self.smooth_lighting)
            .field("separate_ao", &self.separate_ao)
            .field("max_y", &self.max_y)
            .field("visibility", &self.visibility.map(|_| "fn"))
            .finish()
    }
}

/// Everything the meshers need besides the region. `Send + Sync`: share one context between
/// worker threads.
#[derive(Clone, Copy)]
pub struct MeshContext<'a> {
    /// Baked block models, atlas and tints.
    pub models: &'a BlockModels,
    /// Block data for the schematic's Minecraft version (fluids, emission, collision).
    pub table: &'a BlockTable,
    /// Light computed for the region being meshed.
    pub light: &'a LightData,
    /// Shader-pack block ids.
    pub ids: &'a dyn BlockIdMapper,
    /// Switches.
    pub options: MeshOptions<'a>,
}

impl fmt::Debug for MeshContext<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeshContext")
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

/// The fluid in a block and its vanilla `FluidState` properties.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluidFacts {
    pub kind: Fluid,
    /// `FluidState.getOwnHeight`: `amount / 9`.
    pub height: f32,
    /// `mc_Entity.x` of the fluid's block state.
    pub entity: i16,
    /// Still and flowing sprites (`block/water_still`, `block/water_flow`, ...).
    pub still: SpriteId,
    pub flow: SpriteId,
    /// Tint (0..1): the water colour for water, white for lava.
    pub tint: [f32; 3],
}

impl FluidFacts {
    fn new(kind: Fluid, short_name: &str, state: &BlockState, ctx: &MeshContext<'_>) -> Self {
        let (block, still, flow) = match kind {
            Fluid::Water => ("minecraft:water", "block/water_still", "block/water_flow"),
            Fluid::Lava => ("minecraft:lava", "block/lava_still", "block/lava_flow"),
        };
        let level = if matches!(short_name, "water" | "lava") {
            state.property("level").and_then(|l| l.parse::<u8>().ok())
        } else {
            None
        }
        .unwrap_or(0);
        let amount = if level == 0 || level >= 8 {
            8_u8
        } else {
            8_u8.saturating_sub(level)
        };
        let fluid_state = BlockState::new(block, vec![("level".to_owned(), level.to_string())]);
        let atlas = ctx.models.atlas();
        let still = atlas
            .lookup(&ResourceLocation::parse(still))
            .unwrap_or(SpriteId::MISSING);
        let flow = atlas
            .lookup(&ResourceLocation::parse(flow))
            .unwrap_or(still);
        let tint = match kind {
            Fluid::Water => ctx.models.tints().tint(block, &[], 0),
            Fluid::Lava => None,
        };
        Self {
            kind,
            height: f32::from(amount) / 9.0,
            entity: clamp_id(ctx.ids.block_id(&fluid_state)),
            still,
            flow,
            tint: tint.map_or([1.0; 3], |t| t.map(|c| f32::from(c) / 255.0)),
        }
    }
}

/// What the meshers need to know about one palette entry.
#[derive(Debug, Clone)]
pub struct BlockFacts {
    pub state: BlockState,
    /// The models to draw, or `None` (air, plain fluids, empty multipart).
    pub model: Option<Arc<BlockModel>>,
    /// Whether every part has a single alternative (no per-position random pick needed).
    pub fixed: bool,
    pub layer: RenderLayer,
    /// [`BlockModel::full_faces`].
    pub full_faces: u8,
    /// Culls its faces against the same block (glass, ice, ...).
    pub self_cull: bool,
    /// Has a collision box (vanilla `isSolid` for fluid heights and flow).
    pub solid: bool,
    pub emission: u8,
    pub entity: i16,
    pub fluid: Option<FluidFacts>,
    /// Tints for tint indices 0..4 (other indices are resolved on demand).
    pub tints: [Option<[u8; 3]>; 4],
}

impl BlockFacts {
    /// Full opaque cube: occludes ambient light (vanilla shade brightness 0.2).
    pub const fn occludes_ao(&self) -> bool {
        self.full_faces == 0x3F
    }

    fn air() -> Self {
        Self {
            state: BlockState::air(),
            model: None,
            fixed: true,
            layer: RenderLayer::Opaque,
            full_faces: 0,
            self_cull: false,
            solid: false,
            emission: 0,
            entity: -1,
            fluid: None,
            tints: [None; 4],
        }
    }

    fn new(state: &BlockState, ctx: &MeshContext<'_>) -> Self {
        let name = state.name();
        let short = name.strip_prefix("minecraft:").unwrap_or(name);
        if matches!(short, "air" | "cave_air" | "void_air") {
            return Self::air();
        }
        let props = state.properties();
        let table = ctx.table;
        let fluid = table
            .fluid(name, props)
            .map(|kind| FluidFacts::new(kind, short, state, ctx));
        let model = if matches!(short, "water" | "lava" | "bubble_column") {
            None
        } else {
            Some(ctx.models.block_model(BlockStateRef {
                name,
                properties: props,
            }))
            .filter(|m| !m.is_empty())
        };
        let tints_src = ctx.models.tints();
        Self {
            state: state.clone(),
            fixed: model
                .as_ref()
                .is_none_or(|m| m.parts().iter().all(|p| p.entries().len() == 1)),
            layer: model
                .as_ref()
                .map_or(RenderLayer::Opaque, |m| m.render_layer()),
            full_faces: model.as_ref().map_or(0, |m| m.full_faces()),
            model,
            self_cull: is_self_culling(short),
            solid: table.has_collision(name),
            emission: table.light_emission(name, props),
            entity: clamp_id(ctx.ids.block_id(state)),
            fluid,
            tints: [0, 1, 2, 3].map(|i| tints_src.tint(name, props, i)),
        }
    }
}

fn clamp_id(id: i32) -> i16 {
    i16::try_from(id.clamp(i32::from(i16::MIN), i32::from(i16::MAX))).unwrap_or(-1)
}

/// Blocks whose faces against the same block are skipped (vanilla `HalfTransparentBlock`).
fn is_self_culling(name: &str) -> bool {
    matches!(
        name,
        "glass" | "tinted_glass" | "ice" | "frosted_ice" | "slime_block" | "honey_block"
    ) || name.ends_with("_stained_glass")
}

/// Per-palette-id block facts for one region, shared by all sections of a meshing pass.
///
/// Build it once per pass with [`PaletteFacts::new`] (rebuild after the palette grows) and pass
/// it to [`crate::mesh_section_with`]; [`crate::mesh_section`] builds a fresh one each call.
#[derive(Debug, Clone)]
pub struct PaletteFacts {
    facts: Vec<BlockFacts>,
    air: BlockFacts,
}

impl PaletteFacts {
    /// Resolves models, fluids, light emission and block ids for every palette entry.
    #[must_use]
    pub fn new(region: &Region, ctx: &MeshContext<'_>) -> Self {
        Self {
            facts: region
                .palette()
                .states()
                .iter()
                .map(|s| BlockFacts::new(s, ctx))
                .collect(),
            air: BlockFacts::air(),
        }
    }

    /// Number of palette entries covered.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.facts.len()
    }

    /// Whether no entries are covered.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.facts.is_empty()
    }

    pub(crate) fn get(&self, id: u32) -> &BlockFacts {
        usize::try_from(id)
            .ok()
            .and_then(|i| self.facts.get(i))
            .unwrap_or(&self.air)
    }
}
