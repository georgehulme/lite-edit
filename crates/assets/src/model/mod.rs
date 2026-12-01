//! Blockstate and model loading, baking to block-space quads, and per-state caching.

mod bake;
mod blockstate;
mod item;
mod json;
mod random;
mod uvlock;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

pub use blockstate::{BlockStateDef, Condition, PropertyTest, Variant};
pub use json::{BuiltinKind, Direction, DisplayTransform};
pub use random::position_seed;

use crate::RenderLayer;
use crate::atlas::{Atlas, AtlasError, SpriteId};
use crate::diagnostic::Diagnostic;
use crate::location::ResourceLocation;
use crate::pack::PackStack;
use crate::tint::Tints;
use bake::VariantTransform;
use json::{ModelFile, ResolvedModel};
use random::{JavaRandom, pick_weighted};

/// Fluid textures the mesher needs although no block model references them; always stitched
/// when present in the pack stack.
pub const FLUID_SPRITES: [&str; 5] = [
    "minecraft:block/water_still",
    "minecraft:block/water_flow",
    "minecraft:block/water_overlay",
    "minecraft:block/lava_still",
    "minecraft:block/lava_flow",
];

/// A block state to look up, independent of any schematic representation.
#[derive(Debug, Clone, Copy)]
pub struct BlockStateRef<'a> {
    /// Block id, e.g. `minecraft:oak_stairs` (namespace optional).
    pub name: &'a str,
    /// Property values, e.g. `[("facing", "east")]`, in any order.
    pub properties: &'a [(String, String)],
}

/// One baked quad in block space.
#[derive(Debug, Clone, PartialEq)]
pub struct BakedQuad {
    /// Corners in block space (0..1), after element and variant rotation.
    pub positions: [[f32; 3]; 4],
    /// Corner texture coordinates in normalized atlas space.
    pub uvs: [[f32; 2]; 4],
    /// Face normal after rotation.
    pub normal: [f32; 3],
    /// Neighbour direction whose full face hides this quad.
    pub cull_face: Option<Direction>,
    /// Tint index for [`Tints::tint`], if tinted.
    pub tint_index: Option<i32>,
    /// Whether directional shading applies.
    pub shade: bool,
    /// Sprite the quad samples.
    pub sprite: SpriteId,
}

/// A baked model for one variant.
#[derive(Debug, Clone, PartialEq)]
pub struct BakedModel {
    /// The model's quads.
    pub quads: Vec<BakedQuad>,
    /// Whether ambient occlusion applies.
    pub ambient_occlusion: bool,
    /// Bitmask ([`Direction::bit`]) of faces fully covered by opaque geometry.
    pub full_faces: u8,
    /// Particle sprite.
    pub particle: SpriteId,
    /// Set for `builtin/generated` (quads are the extruded item layers) and `builtin/entity`
    /// (no quads; drawn by a block entity renderer).
    pub builtin: Option<BuiltinKind>,
    /// Item display transforms by context (`gui`, `ground`, …).
    pub display: BTreeMap<String, DisplayTransform>,
}

/// Weighted alternatives for one variant entry or multipart case.
#[derive(Debug, Clone)]
pub struct WeightedModels {
    entries: Vec<(Arc<BakedModel>, u32)>,
}

impl WeightedModels {
    /// The alternatives and their weights.
    #[must_use]
    pub fn entries(&self) -> &[(Arc<BakedModel>, u32)] {
        &self.entries
    }

    fn pick(&self, random: &mut JavaRandom) -> Option<&BakedModel> {
        let index = if self.entries.len() > 1 {
            pick_weighted(random, self.entries.iter().map(|(_, w)| *w))
        } else {
            0
        };
        self.entries.get(index).map(|(m, _)| m.as_ref())
    }
}

/// The models for a block state: one weighted part for `variants`, several for `multipart`.
#[derive(Debug, Clone)]
pub struct BlockModel {
    parts: Vec<WeightedModels>,
    multipart: bool,
    render_layer: RenderLayer,
    full_faces: u8,
}

impl BlockModel {
    /// Selects the models to draw at `position`, choosing weighted alternatives like Minecraft
    /// (deterministic per position).
    #[must_use]
    pub fn select(&self, position: [i32; 3]) -> Vec<&BakedModel> {
        let mut random = JavaRandom::new(position_seed(position));
        if self.multipart {
            let seed = random.next_long();
            self.parts
                .iter()
                .filter_map(|p| p.pick(&mut JavaRandom::new(seed)))
                .collect()
        } else {
            self.parts
                .iter()
                .filter_map(|p| p.pick(&mut random))
                .collect()
        }
    }

    /// The weighted parts.
    #[must_use]
    pub fn parts(&self) -> &[WeightedModels] {
        &self.parts
    }

    /// Whether nothing is drawn (air, or no multipart case applies).
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// The pass this block renders in (block override, else the most demanding sprite).
    #[must_use]
    pub const fn render_layer(&self) -> RenderLayer {
        self.render_layer
    }

    /// Faces that occlude neighbours regardless of the chosen alternative; always 0 for
    /// non-opaque blocks.
    #[must_use]
    pub const fn full_faces(&self) -> u8 {
        self.full_faces
    }
}

type BakeKey = (ResourceLocation, u16, u16, bool);
type StateKey = (String, Vec<(String, String)>);

#[derive(Default)]
struct DiagnosticLog {
    list: Vec<Diagnostic>,
    seen: HashSet<Diagnostic>,
}

/// Loads every blockstate and model from a [`PackStack`], builds the block atlas and bakes
/// block states on demand (cached; safe to share between threads).
pub struct BlockModels {
    stack: PackStack,
    atlas: Atlas,
    tints: Tints,
    blockstates: HashMap<String, BlockStateDef>,
    models: HashMap<ResourceLocation, Option<Arc<ResolvedModel>>>,
    placeholder: Arc<BakedModel>,
    baked: Mutex<HashMap<BakeKey, Arc<BakedModel>>>,
    states: Mutex<HashMap<StateKey, Arc<BlockModel>>>,
    diagnostics: Mutex<DiagnosticLog>,
}

impl BlockModels {
    /// Reads all blockstates, resolves the models they use, and stitches the referenced textures
    /// plus the [`FLUID_SPRITES`] that exist in the stack.
    ///
    /// # Errors
    /// Fails only if the atlas would exceed the maximum size; content problems become diagnostics.
    pub fn load(stack: PackStack) -> Result<Self, AtlasError> {
        Self::load_with(stack, &[])
    }

    /// Like [`Self::load`], additionally stitching `extra_sprites` (texture ids such as
    /// `minecraft:block/fire_0`) that no model references. Missing extras are diagnosed.
    ///
    /// # Errors
    /// Fails only if the atlas would exceed the maximum size; content problems become diagnostics.
    pub fn load_with(stack: PackStack, extra_sprites: &[&str]) -> Result<Self, AtlasError> {
        let mut diags = stack.diagnostics().to_vec();
        let blockstates = load_blockstates(&stack, &mut diags);

        let mut wanted: BTreeSet<ResourceLocation> = blockstates
            .values()
            .flat_map(BlockStateDef::all_variants)
            .map(|v| v.model.clone())
            .collect();
        wanted.extend(
            stack
                .list_resources("models", ".json")
                .into_iter()
                .filter(|l| l.path.starts_with("item/")),
        );
        let mut files: HashMap<ResourceLocation, Result<ModelFile, String>> = HashMap::new();
        let mut models = HashMap::new();
        let mut textures = BTreeSet::new();
        for location in wanted {
            let resolved = json::resolve(&location, |loc| {
                files
                    .entry(loc.clone())
                    .or_insert_with(|| {
                        stack.read_resource(loc, "models", ".json").map_or_else(
                            || Err("model not found".to_owned()),
                            |b| ModelFile::parse(&b),
                        )
                    })
                    .clone()
            });
            match resolved {
                Ok(model) => {
                    let refs = model
                        .elements
                        .iter()
                        .flat_map(|e| e.faces.values().map(|f| f.texture.as_str()))
                        .chain(
                            model
                                .textures
                                .contains_key("particle")
                                .then_some("#particle"),
                        );
                    textures.extend(
                        refs.filter_map(|r| model.resolve_texture(r).ok())
                            .filter(|t| !json::is_missingno(t)),
                    );
                    if model.builtin == Some(BuiltinKind::Generated) {
                        let layers = (0..64)
                            .map(|i| format!("layer{i}"))
                            .take_while(|k| model.textures.contains_key(k))
                            .filter_map(|k| model.resolve_texture(&format!("#{k}")).ok())
                            .collect::<Vec<_>>();
                        textures.extend(layers);
                    }
                    models.insert(location, Some(Arc::new(model)));
                }
                Err(e) => {
                    diags.push(Diagnostic::error(format!("model {location}"), e));
                    models.insert(location, None);
                }
            }
        }

        textures.extend(
            FLUID_SPRITES
                .iter()
                .map(|t| ResourceLocation::parse(t))
                .filter(|t| stack.read_resource(t, "textures", ".png").is_some()),
        );
        textures.extend(extra_sprites.iter().map(|t| ResourceLocation::parse(t)));
        let atlas = Atlas::build(&stack, textures, &mut diags)?;
        let tints = Tints::from_stack(&stack, &mut diags);
        let placeholder = Arc::new(bake::placeholder(&atlas));
        let mut log = DiagnosticLog::default();
        for d in diags {
            if log.seen.insert(d.clone()) {
                log.list.push(d);
            }
        }
        Ok(Self {
            stack,
            atlas,
            tints,
            blockstates,
            models,
            placeholder,
            baked: Mutex::default(),
            states: Mutex::default(),
            diagnostics: Mutex::new(log),
        })
    }

    /// The pack stack the models were loaded from.
    #[must_use]
    pub const fn stack(&self) -> &PackStack {
        &self.stack
    }

    /// The block texture atlas.
    #[must_use]
    pub const fn atlas(&self) -> &Atlas {
        &self.atlas
    }

    /// Tint colours.
    #[must_use]
    pub const fn tints(&self) -> &Tints {
        &self.tints
    }

    /// All problems found so far (loading and baking), without duplicates.
    #[must_use]
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        self.diagnostics
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .list
            .clone()
    }

    /// Ids of all loaded blockstate definitions (e.g. `minecraft:stone`).
    pub fn blockstate_names(&self) -> impl Iterator<Item = &str> {
        self.blockstates.keys().map(String::as_str)
    }

    /// The parsed blockstate definition for a block id.
    #[must_use]
    pub fn blockstate(&self, name: &str) -> Option<&BlockStateDef> {
        self.blockstates
            .get(&ResourceLocation::parse(name).to_string())
    }

    /// The baked models for a block state. Unknown blocks or unmatched states yield the
    /// placeholder model and a diagnostic.
    pub fn block_model(&self, state: BlockStateRef<'_>) -> Arc<BlockModel> {
        let name = ResourceLocation::parse(state.name).to_string();
        let mut props = state.properties.to_vec();
        props.sort();
        let key = (name, props);
        if let Some(found) = self
            .states
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
        {
            return Arc::clone(found);
        }
        let model = Arc::new(self.build_block_model(&key.0, &key.1));
        Arc::clone(
            self.states
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key)
                .or_insert(model),
        )
    }

    fn build_block_model(&self, name: &str, props: &[(String, String)]) -> BlockModel {
        if matches!(
            name,
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        ) {
            return BlockModel {
                parts: Vec::new(),
                multipart: false,
                render_layer: RenderLayer::Opaque,
                full_faces: 0,
            };
        }
        let (parts, multipart) = self.select_parts(name, props);
        let render_layer = RenderLayer::block_override(name).unwrap_or_else(|| {
            parts
                .iter()
                .flat_map(|p| &p.entries)
                .flat_map(|(m, _)| &m.quads)
                .map(|q| self.atlas.sprite(q.sprite).layer)
                .max()
                .unwrap_or_default()
        });
        let full_faces = if render_layer == RenderLayer::Opaque {
            parts.iter().fold(0, |acc, p| {
                acc | p
                    .entries
                    .iter()
                    .fold(0x3F, |m, (model, _)| m & model.full_faces)
            })
        } else {
            0
        };
        BlockModel {
            parts,
            multipart,
            render_layer,
            full_faces,
        }
    }

    fn select_parts(&self, name: &str, props: &[(String, String)]) -> (Vec<WeightedModels>, bool) {
        let placeholder = || {
            vec![WeightedModels {
                entries: vec![(Arc::clone(&self.placeholder), 1)],
            }]
        };
        let Some(def) = self.blockstates.get(name) else {
            self.report(Diagnostic::error(
                format!("block {name}"),
                "no blockstate definition; using placeholder",
            ));
            return (placeholder(), false);
        };
        let multipart = matches!(def, BlockStateDef::Multipart(_));
        let selected = def.select(props);
        if selected.is_empty() && !multipart {
            self.report(Diagnostic::error(
                format!("block {name}"),
                format!("no variant matches {props:?}; using placeholder"),
            ));
            return (placeholder(), false);
        }
        let parts = selected
            .into_iter()
            .map(|list| WeightedModels {
                entries: list
                    .iter()
                    .map(|v| (self.bake_variant(v), v.weight))
                    .collect(),
            })
            .collect();
        (parts, multipart)
    }

    /// The baked model at a model location, e.g. `minecraft:item/stick` (item models are loaded
    /// from `models/item/`). `builtin/generated` models yield extruded layer geometry; display
    /// transforms are kept. Unknown models yield the placeholder and a diagnostic.
    pub fn item_model(&self, location: &ResourceLocation) -> Arc<BakedModel> {
        if !self.models.contains_key(location) {
            self.report(Diagnostic::error(
                format!("model {location}"),
                "model not loaded; using placeholder",
            ));
        }
        self.bake_variant(&Variant {
            model: location.clone(),
            x: 0,
            y: 0,
            uvlock: false,
            weight: 1,
        })
    }

    fn bake_variant(&self, variant: &Variant) -> Arc<BakedModel> {
        let key = (variant.model.clone(), variant.x, variant.y, variant.uvlock);
        if let Some(found) = self
            .baked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
        {
            return Arc::clone(found);
        }
        let baked = match self.models.get(&variant.model) {
            Some(Some(model)) => {
                let mut problems = Vec::new();
                let baked = bake::bake(
                    model,
                    VariantTransform {
                        x: variant.x,
                        y: variant.y,
                        uvlock: variant.uvlock,
                    },
                    &self.atlas,
                    &mut problems,
                );
                for p in problems {
                    self.report(Diagnostic::warning(format!("model {}", variant.model), p));
                }
                Arc::new(baked)
            }
            // Already diagnosed while loading.
            _ => Arc::clone(&self.placeholder),
        };
        Arc::clone(
            self.baked
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key)
                .or_insert(baked),
        )
    }

    fn report(&self, diagnostic: Diagnostic) {
        let mut log = self
            .diagnostics
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if log.seen.insert(diagnostic.clone()) {
            log.list.push(diagnostic);
        }
    }
}

fn load_blockstates(
    stack: &PackStack,
    diags: &mut Vec<Diagnostic>,
) -> HashMap<String, BlockStateDef> {
    let mut blockstates = HashMap::new();
    for location in stack.list_resources("blockstates", ".json") {
        let Some(bytes) = stack.read_resource(&location, "blockstates", ".json") else {
            continue;
        };
        let parsed = crate::parse_json(&bytes)
            .map_err(|e| e.to_string())
            .and_then(|v| BlockStateDef::parse(&v));
        match parsed {
            Ok((def, warnings)) => {
                diags.extend(
                    warnings
                        .into_iter()
                        .map(|w| Diagnostic::warning(format!("blockstate {location}"), w)),
                );
                blockstates.insert(location.to_string(), def);
            }
            Err(e) => diags.push(Diagnostic::error(format!("blockstate {location}"), e)),
        }
    }
    blockstates
}

// `BlockModels` is built on a background thread and shared with meshing threads via `Arc`.
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<BlockModels>();
};

#[cfg(test)]
mod tests;
