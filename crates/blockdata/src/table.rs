//! Embedded per-version block tables and lookups.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::format::{
    BlockRecord, FLAG_LAVA, FLAG_SOLID_BOX, FLAG_TRANSPARENT, FLAG_WATER, FORMAT_VERSION,
    PropertyRecord, TableFile,
};

mod generated {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/tables.rs"));
}

/// `DataVersion` of Minecraft 1.13, the first release with flattened block states.
pub const FIRST_FLATTENED_DATA_VERSION: i32 = 1519;

/// Light opacity reported for blocks missing from the table.
const UNKNOWN_OPACITY: u8 = 15;

/// Error decoding an embedded block table.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BlockDataError {
    /// The postcard payload could not be decoded.
    #[error("block table for Minecraft {version} is corrupt: {message}")]
    Decode {
        /// Minecraft version of the table.
        version: &'static str,
        /// Decoder message.
        message: String,
    },
    /// The table was written with a different layout version; regenerate it with xtask.
    #[error("block table for Minecraft {version} has format {found}, expected {expected}")]
    FormatVersion {
        /// Minecraft version of the table.
        version: &'static str,
        /// Layout version found in the data.
        found: u32,
        /// Layout version this crate understands.
        expected: u32,
    },
    /// A block references a property, value or item that does not exist.
    #[error("block table for Minecraft {version} has a dangling index in block `{block}`")]
    Inconsistent {
        /// Minecraft version of the table.
        version: &'static str,
        /// Offending block.
        block: String,
    },
}

/// Fluid contained in a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fluid {
    /// Water (including waterlogged blocks, kelp, seagrass and bubble columns).
    Water,
    /// Lava.
    Lava,
}

/// Block data for one Minecraft version.
#[derive(Debug)]
pub struct BlockTable {
    minecraft_version: String,
    data_version: i32,
    properties: Vec<PropertyRecord>,
    items: Vec<String>,
    blocks: Vec<BlockRecord>,
    by_name: HashMap<String, usize>,
}

type Slot = OnceLock<Result<BlockTable, BlockDataError>>;

fn slots() -> &'static [Slot] {
    static SLOTS: OnceLock<Vec<Slot>> = OnceLock::new();
    SLOTS.get_or_init(|| generated::TABLES.iter().map(|_| OnceLock::new()).collect())
}

fn empty_table() -> &'static BlockTable {
    static EMPTY: OnceLock<BlockTable> = OnceLock::new();
    EMPTY.get_or_init(|| BlockTable {
        minecraft_version: String::new(),
        data_version: 0,
        properties: Vec::new(),
        items: Vec::new(),
        blocks: Vec::new(),
        by_name: HashMap::new(),
    })
}

/// Index into `TABLES` of the table to use for `data_version`.
fn table_index(data_version: i32) -> usize {
    let latest = generated::TABLES.len().saturating_sub(1);
    if data_version < FIRST_FLATTENED_DATA_VERSION {
        return latest;
    }
    generated::TABLES
        .iter()
        .rposition(|(_, dv, _)| *dv <= data_version)
        .unwrap_or(0)
}

fn load(index: usize) -> Result<&'static BlockTable, BlockDataError> {
    let (Some(slot), Some((version, _, bytes))) =
        (slots().get(index), generated::TABLES.get(index))
    else {
        return Ok(empty_table());
    };
    slot.get_or_init(|| BlockTable::decode(version, bytes))
        .as_ref()
        .map_err(Clone::clone)
}

/// Minecraft versions with an embedded table, as `(version, DataVersion)`, oldest first.
pub fn available_versions() -> impl Iterator<Item = (&'static str, i32)> {
    generated::TABLES.iter().map(|(v, dv, _)| (*v, *dv))
}

/// The newest Minecraft release whose `DataVersion` is not above `data_version`, if the number is
/// at least 1.13's. Covers releases known to minecraft-data when the tables were generated.
#[must_use]
pub fn minecraft_version_for_data_version(data_version: i32) -> Option<&'static str> {
    generated::RELEASES
        .iter()
        .rev()
        .find(|(_, dv)| *dv <= data_version)
        .map(|(name, _)| *name)
}

/// `DataVersion` of a Minecraft release (1.13 or newer), e.g. `"1.20.4"` → `3700`.
#[must_use]
pub fn data_version_for_minecraft_version(version: &str) -> Option<i32> {
    generated::RELEASES
        .iter()
        .find(|(name, _)| *name == version)
        .map(|(_, dv)| *dv)
}

/// Strips the `minecraft:` namespace; other namespaces are kept (and so never match).
fn strip_namespace(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

/// Value of property `key` in a state's property list.
pub fn prop<'a, K: AsRef<str>, V: AsRef<str>>(props: &'a [(K, V)], key: &str) -> Option<&'a str> {
    props
        .iter()
        .find(|(k, _)| k.as_ref() == key)
        .map(|(_, v)| v.as_ref())
}

fn prop_u8<K: AsRef<str>, V: AsRef<str>>(props: &[(K, V)], key: &str) -> Option<u8> {
    prop(props, key).and_then(|v| v.parse().ok())
}

fn prop_is_true<K: AsRef<str>, V: AsRef<str>>(props: &[(K, V)], key: &str) -> bool {
    prop(props, key) == Some("true")
}

impl BlockTable {
    fn decode(version: &'static str, bytes: &[u8]) -> Result<Self, BlockDataError> {
        let file: TableFile = postcard::from_bytes(bytes).map_err(|e| BlockDataError::Decode {
            version,
            message: e.to_string(),
        })?;
        if file.format_version != FORMAT_VERSION {
            return Err(BlockDataError::FormatVersion {
                version,
                found: file.format_version,
                expected: FORMAT_VERSION,
            });
        }
        for block in &file.blocks {
            let properties_ok = block.properties.len() == block.defaults.len()
                && block.properties.iter().zip(&block.defaults).all(|(p, d)| {
                    file.properties
                        .get(usize::from(*p))
                        .is_some_and(|p| usize::from(*d) < p.values.len())
                });
            let item_ok = block.item.is_none_or(|i| usize::from(i) < file.items.len());
            if !properties_ok || !item_ok {
                return Err(BlockDataError::Inconsistent {
                    version,
                    block: block.name.clone(),
                });
            }
        }
        let by_name = file
            .blocks
            .iter()
            .enumerate()
            .map(|(i, b)| (b.name.clone(), i))
            .collect();
        Ok(Self {
            minecraft_version: file.minecraft_version,
            data_version: file.data_version,
            properties: file.properties,
            items: file.items,
            blocks: file.blocks,
            by_name,
        })
    }

    /// The table for the newest embedded version not newer than `data_version` (the schematic's
    /// Minecraft `DataVersion`). `DataVersion`s between 1.13 and the oldest table use the oldest
    /// table; pre-1.13 or invalid numbers fall back to the latest table. A corrupt embedded table
    /// yields an empty table (every block unknown); use [`Self::try_for_data_version`] to see the
    /// error.
    #[must_use]
    pub fn for_data_version(data_version: i32) -> &'static Self {
        Self::try_for_data_version(data_version).unwrap_or_else(|_| empty_table())
    }

    /// Like [`Self::for_data_version`] but reports decoding errors.
    ///
    /// # Errors
    /// Returns [`BlockDataError`] if the embedded table cannot be decoded.
    pub fn try_for_data_version(data_version: i32) -> Result<&'static Self, BlockDataError> {
        load(table_index(data_version))
    }

    /// The newest embedded table.
    #[must_use]
    pub fn latest() -> &'static Self {
        Self::for_data_version(i32::MAX)
    }

    /// Minecraft version this table was generated for, e.g. `1.20.4` (empty for the fallback
    /// table).
    #[must_use]
    pub fn minecraft_version(&self) -> &str {
        &self.minecraft_version
    }

    /// `DataVersion` of [`Self::minecraft_version`].
    #[must_use]
    pub const fn data_version(&self) -> i32 {
        self.data_version
    }

    /// Looks up a block by name (`stone` or `minecraft:stone`).
    #[must_use]
    pub fn block(&self, name: &str) -> Option<BlockInfo<'_>> {
        let index = *self.by_name.get(strip_namespace(name))?;
        self.blocks.get(index).map(|record| BlockInfo {
            table: self,
            record,
        })
    }

    /// All blocks in numeric id order.
    pub fn blocks(&self) -> impl Iterator<Item = BlockInfo<'_>> {
        self.blocks.iter().map(|record| BlockInfo {
            table: self,
            record,
        })
    }

    /// Light level (0-15) emitted by a block state. Accounts for state-dependent emitters
    /// (`lit`, candles, sea pickles, light blocks, respawn anchors, glow berries, copper bulbs).
    /// Unknown blocks emit 0.
    #[must_use]
    pub fn light_emission<K: AsRef<str>, V: AsRef<str>>(&self, name: &str, props: &[(K, V)]) -> u8 {
        let name = strip_namespace(name);
        let base = self.block(name).map_or(0, |b| b.record.emit_light);
        let lit = prop(props, "lit").map(|v| v == "true");
        let when_lit = |level: u8| if lit == Some(false) { 0 } else { level };
        let unwaxed = name.strip_prefix("waxed_").unwrap_or(name);
        let level = match unwaxed {
            "light" => prop_u8(props, "level").unwrap_or(base),
            "sea_pickle" => {
                if prop(props, "waterlogged") == Some("false") {
                    0
                } else {
                    prop_u8(props, "pickles")
                        .map_or(base, |n| n.saturating_add(1).saturating_mul(3))
                }
            }
            "respawn_anchor" => match prop_u8(props, "charges") {
                Some(0) => 0,
                Some(n) => n.saturating_mul(4).saturating_sub(1),
                None => base,
            },
            "cave_vines" | "cave_vines_plant" => {
                if prop_is_true(props, "berries") {
                    14
                } else {
                    0
                }
            }
            "exposed_copper_bulb" => when_lit(12),
            "weathered_copper_bulb" => when_lit(8),
            "oxidized_copper_bulb" => when_lit(4),
            "redstone_ore" | "deepslate_redstone_ore" => when_lit(9),
            "redstone_torch" | "redstone_wall_torch" => when_lit(7),
            "furnace" | "blast_furnace" | "smoker" => when_lit(13),
            "copper_bulb" | "redstone_lamp" | "campfire" => when_lit(15),
            "soul_campfire" => when_lit(10),
            n if n.ends_with("candle_cake") => when_lit(3),
            n if n == "candle" || n.ends_with("_candle") => {
                when_lit(prop_u8(props, "candles").map_or(3, |c| c.saturating_mul(3)))
            }
            _ => when_lit(base),
        };
        level.min(15)
    }

    /// How much light a block absorbs (0 = none, 15 = fully opaque). Unknown blocks are opaque.
    #[must_use]
    pub fn light_opacity(&self, name: &str) -> u8 {
        self.block(name)
            .map_or(UNKNOWN_OPACITY, |b| b.record.filter_light)
    }

    /// Whether the block is see-through. Unknown blocks are not.
    #[must_use]
    pub fn is_transparent(&self, name: &str) -> bool {
        self.block(name)
            .is_some_and(|b| b.record.flags & FLAG_TRANSPARENT != 0)
    }

    /// Whether the block has a collision box. Unknown blocks are treated as solid.
    #[must_use]
    pub fn has_collision(&self, name: &str) -> bool {
        self.block(name)
            .is_none_or(|b| b.record.flags & FLAG_SOLID_BOX != 0)
    }

    /// Whether the block is (or always contains) a fluid regardless of state: water, lava,
    /// bubble columns, kelp and seagrass. Waterlogged blocks are reported by
    /// [`Self::is_waterlogged`].
    #[must_use]
    pub fn is_fluid(&self, name: &str) -> bool {
        self.block(name)
            .is_some_and(|b| b.record.flags & (FLAG_WATER | FLAG_LAVA) != 0)
    }

    /// Whether a non-fluid block state holds water: `waterlogged=true`, or blocks that are always
    /// underwater (kelp, seagrass, bubble columns). Plain water is not "waterlogged".
    #[must_use]
    pub fn is_waterlogged<K: AsRef<str>, V: AsRef<str>>(
        &self,
        name: &str,
        props: &[(K, V)],
    ) -> bool {
        let name = strip_namespace(name);
        prop_is_true(props, "waterlogged")
            || (name != "water"
                && self
                    .block(name)
                    .is_some_and(|b| b.record.flags & FLAG_WATER != 0))
    }

    /// Fluid present in a block state, including waterlogging.
    #[must_use]
    pub fn fluid<K: AsRef<str>, V: AsRef<str>>(
        &self,
        name: &str,
        props: &[(K, V)],
    ) -> Option<Fluid> {
        let flags = self.block(name).map_or(0, |b| b.record.flags);
        if flags & FLAG_LAVA != 0 {
            Some(Fluid::Lava)
        } else if flags & FLAG_WATER != 0 || prop_is_true(props, "waterlogged") {
            Some(Fluid::Water)
        } else {
            None
        }
    }

    /// The item that places this block (`wall_torch` → `torch`, `redstone_wire` → `redstone`,
    /// `water` → `None`). Unknown blocks have no item.
    #[must_use]
    pub fn item_for_block(&self, name: &str) -> Option<&str> {
        self.block(name).and_then(|b| b.item())
    }

    /// Items needed to place one block state, for material lists: the placing item and how many.
    /// Double slabs count 2; candles, sea pickles, turtle eggs, snow layers, petals and multiface
    /// faces count per piece; only the lower half of doors/tall plants and the head of beds
    /// count (the other half returns `None`). Blocks without an item return `None`.
    #[must_use]
    pub fn material_count<K: AsRef<str>, V: AsRef<str>>(
        &self,
        name: &str,
        props: &[(K, V)],
    ) -> Option<(&str, u32)> {
        let name = strip_namespace(name);
        let item = self.item_for_block(name)?;
        if prop(props, "half") == Some("upper") || prop(props, "part") == Some("foot") {
            return None;
        }
        let pieces = |key: &str| prop(props, key).and_then(|v| v.parse::<u32>().ok());
        let count = if name.ends_with("_slab") && prop(props, "type") == Some("double") {
            Some(2)
        } else if name == "snow" {
            pieces("layers")
        } else if matches!(name, "glow_lichen" | "sculk_vein" | "resin_clump") {
            let faces = ["north", "east", "south", "west", "up", "down"]
                .iter()
                .filter(|face| prop_is_true(props, face))
                .count();
            u32::try_from(faces).ok().filter(|n| *n > 0)
        } else {
            [
                "candles",
                "pickles",
                "eggs",
                "flower_amount",
                "segment_amount",
            ]
            .iter()
            .find_map(|key| pieces(key))
        };
        Some((item, count.unwrap_or(1)))
    }

    /// Every item needed to place one block state: [`Self::material_count`] plus contents such
    /// as the plant in a flower pot or the candle on a candle cake.
    #[must_use]
    pub fn materials<K: AsRef<str>, V: AsRef<str>>(
        &self,
        name: &str,
        props: &[(K, V)],
    ) -> Vec<(&str, u32)> {
        let name = strip_namespace(name);
        let mut out: Vec<(&str, u32)> = self.material_count(name, props).into_iter().collect();
        let plant = name.strip_prefix("potted_").map(|plant| match plant {
            "azalea_bush" => "azalea",
            "flowering_azalea_bush" => "flowering_azalea",
            other => other,
        });
        let candle = name
            .strip_suffix("candle_cake")
            .map(|color| format!("{color}candle"));
        let extra = plant
            .and_then(|plant| self.item_for_block(plant))
            .or_else(|| candle.and_then(|candle| self.item_for_block(&candle)));
        out.extend(extra.map(|item| (item, 1)));
        out
    }
}

/// One block in a [`BlockTable`].
#[derive(Debug, Clone, Copy)]
pub struct BlockInfo<'a> {
    table: &'a BlockTable,
    record: &'a BlockRecord,
}

/// A block state property and its value domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PropertyInfo<'a> {
    /// Property name, e.g. `facing`.
    pub name: &'a str,
    /// Allowed values, in state-id order.
    pub values: &'a [String],
    /// Value in the block's default state.
    pub default: &'a str,
}

impl<'a> BlockInfo<'a> {
    /// Block name without namespace.
    #[must_use]
    pub fn name(&self) -> &'a str {
        &self.record.name
    }

    /// Properties in state-id order (the last one varies fastest).
    pub fn properties(&self) -> impl Iterator<Item = PropertyInfo<'a>> + 'a {
        let table = self.table;
        self.record
            .properties
            .iter()
            .zip(&self.record.defaults)
            .filter_map(move |(p, d)| {
                let def = table.properties.get(usize::from(*p))?;
                Some(PropertyInfo {
                    name: &def.name,
                    values: &def.values,
                    default: def.values.get(usize::from(*d))?,
                })
            })
    }

    /// A property by name.
    #[must_use]
    pub fn property(&self, name: &str) -> Option<PropertyInfo<'a>> {
        self.properties().find(|p| p.name == name)
    }

    /// The default block state's properties.
    #[must_use]
    pub fn default_state(&self) -> Vec<(String, String)> {
        self.properties()
            .map(|p| (p.name.to_owned(), p.default.to_owned()))
            .collect()
    }

    /// Number of distinct states.
    #[must_use]
    pub fn state_count(&self) -> u32 {
        self.properties().fold(1_u32, |acc, p| {
            acc.saturating_mul(u32::try_from(p.values.len()).unwrap_or(u32::MAX))
        })
    }

    /// Every state of this block, in state-id order.
    #[must_use]
    pub fn all_states(&self) -> Vec<Vec<(String, String)>> {
        let mut states = vec![Vec::new()];
        for p in self.properties() {
            states = states
                .into_iter()
                .flat_map(|state| {
                    p.values.iter().map(move |v| {
                        let mut next = state.clone();
                        next.push((p.name.to_owned(), v.clone()));
                        next
                    })
                })
                .collect();
        }
        states
    }

    /// Global block state id of a state; missing properties take their default value. `None` if
    /// a value is outside the property's domain.
    #[must_use]
    pub fn state_id<K: AsRef<str>, V: AsRef<str>>(&self, props: &[(K, V)]) -> Option<u32> {
        let mut offset = 0_u32;
        for p in self.properties() {
            let len = u32::try_from(p.values.len()).ok()?;
            let value = prop(props, p.name).unwrap_or(p.default);
            let index = p.values.iter().position(|v| v == value)?;
            offset = offset
                .checked_mul(len)?
                .checked_add(u32::try_from(index).ok()?)?;
        }
        self.record.min_state_id.checked_add(offset)
    }

    /// Light emitted per minecraft-data, ignoring state (see [`BlockTable::light_emission`]).
    #[must_use]
    pub const fn base_light_emission(&self) -> u8 {
        self.record.emit_light
    }

    /// The item that places this block.
    #[must_use]
    pub fn item(&self) -> Option<&'a str> {
        let index = usize::from(self.record.item?);
        self.table.items.get(index).map(String::as_str)
    }
}
