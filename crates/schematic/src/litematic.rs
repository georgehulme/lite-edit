//! Litematica `.litematic` codec (format versions 1-7).
//!
//! Layout: root `{MinecraftDataVersion, Version, SubVersion, Metadata, Regions}`; each region has
//! `Position`/`Size` (`{x,y,z}`, size may be negative), `BlockStatePalette`, `BlockStates`
//! (a [`PackedArray`] with entries spanning long boundaries, indexed
//! `x + z*sizeX + y*sizeX*sizeZ` over the absolute size), `TileEntities` (region-local
//! `x`/`y`/`z`, relative to the region's minimum corner), `Entities` (`Pos`, `TileX/Y/Z` and
//! `SleepingX/Y/Z` relative to the region's `Position`, converted to the model's minimum-corner
//! space on read and back on write), `PendingBlockTicks` and `PendingFluidTicks` (kept verbatim).

use crate::bits::{PackedArray, bits_for_palette};
use crate::nbt::{self, Compound, Compression, List, Tag, TagType};
use crate::nbt_util::shift_entity;
use crate::nbt_util::{
    block_entity_pos, compound_list, get_compound, get_i32, invalid, join, make_xyz, opt_compound,
    opt_i32, opt_i64, opt_list, opt_str, set_block_entity_pos, state_from_nbt, state_to_nbt,
    xyz_compound,
};
use crate::{Format, Metadata, Region, Schematic, SchematicError, now_millis};

/// Highest Litematica format version understood.
pub const MAX_VERSION: i32 = 7;
/// Version written for schematics that did not come from a `.litematic` file.
pub const DEFAULT_VERSION: i32 = 7;
/// Sub-version written alongside [`DEFAULT_VERSION`].
pub const DEFAULT_SUB_VERSION: i32 = 1;

const ROOT_KEYS: [&str; 5] = [
    "MinecraftDataVersion",
    "Version",
    "SubVersion",
    "Metadata",
    "Regions",
];
const METADATA_KEYS: [&str; 10] = [
    "Name",
    "Author",
    "Description",
    "RegionCount",
    "TotalVolume",
    "TotalBlocks",
    "TimeCreated",
    "TimeModified",
    "EnclosingSize",
    "PreviewImageData",
];
const REGION_KEYS: [&str; 8] = [
    "Position",
    "Size",
    "BlockStatePalette",
    "BlockStates",
    "TileEntities",
    "Entities",
    "PendingBlockTicks",
    "PendingFluidTicks",
];

/// Reads a (gzip or raw) `.litematic` file.
///
/// # Errors
/// NBT errors, missing or invalid tags, or an unsupported version.
pub fn read(bytes: &[u8]) -> Result<Schematic, SchematicError> {
    let (_, root, _) = nbt::read(bytes)?;
    from_nbt(&root)
}

/// Writes a gzip `.litematic` file, recomputing derived metadata and setting `TimeModified` to
/// now.
///
/// # Errors
/// See [`to_nbt`].
pub fn write(schematic: &Schematic) -> Result<Vec<u8>, SchematicError> {
    let root = to_nbt(schematic, now_millis())?;
    Ok(nbt::write("", &root, Compression::Gzip)?)
}

fn unknown(c: &Compound, known: &[&str]) -> Compound {
    c.iter()
        .filter(|(k, _)| !known.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// Decodes a `.litematic` root compound.
///
/// # Errors
/// Missing or invalid tags, or an unsupported version.
pub fn from_nbt(root: &Compound) -> Result<Schematic, SchematicError> {
    let version = get_i32(root, "", "Version")?;
    if !(1..=MAX_VERSION).contains(&version) {
        return Err(SchematicError::UnsupportedVersion {
            format: "Litematica",
            version,
        });
    }
    let mut schematic = Schematic {
        version: Some(version),
        sub_version: opt_i32(root, "", "SubVersion")?,
        data_version: opt_i32(root, "", "MinecraftDataVersion")?,
        format: Some(Format::Litematic),
        extra: unknown(root, &ROOT_KEYS),
        ..Schematic::default()
    };
    if let Some(meta) = opt_compound(root, "", "Metadata")? {
        schematic.metadata = read_metadata(meta)?;
    }
    for (name, tag) in get_compound(root, "", "Regions")? {
        let path = join("Regions", name);
        let rc = tag
            .as_compound()
            .ok_or_else(|| invalid(&path, "expected a compound"))?;
        schematic.add_region(read_region(name, rc, &path)?)?;
    }
    Ok(schematic)
}

fn read_metadata(m: &Compound) -> Result<Metadata, SchematicError> {
    let p = "Metadata";
    let text = |key| opt_str(m, p, key).map(|s| s.unwrap_or_default().to_owned());
    let preview = match m.get("PreviewImageData") {
        None => None,
        Some(Tag::IntArray(v)) => Some(v.clone()),
        Some(_) => {
            return Err(invalid(
                "Metadata.PreviewImageData",
                "expected an int array",
            ));
        }
    };
    Ok(Metadata {
        name: text("Name")?,
        author: text("Author")?,
        description: text("Description")?,
        time_created: opt_i64(m, p, "TimeCreated")?.unwrap_or_default(),
        time_modified: opt_i64(m, p, "TimeModified")?.unwrap_or_default(),
        enclosing_size: if m.contains_key("EnclosingSize") {
            xyz_compound(m, p, "EnclosingSize")?
        } else {
            [0; 3]
        },
        total_blocks: opt_i64(m, p, "TotalBlocks")?.unwrap_or_default(),
        total_volume: opt_i64(m, p, "TotalVolume")?.unwrap_or_default(),
        preview_image: preview,
        extra: unknown(m, &METADATA_KEYS),
    })
}

fn read_region(name: &str, rc: &Compound, path: &str) -> Result<Region, SchematicError> {
    let position = xyz_compound(rc, path, "Position")?;
    let size = xyz_compound(rc, path, "Size")?;
    let mut region = Region::new(name, position, size)?;

    let mut ids = Vec::new();
    if let Some(palette) = opt_list(rc, path, "BlockStatePalette")? {
        let ppath = join(path, "BlockStatePalette");
        for (i, entry) in palette.iter().enumerate() {
            let epath = format!("{ppath}[{i}]");
            let c = entry
                .as_compound()
                .ok_or_else(|| invalid(&epath, "expected a compound"))?;
            ids.push(region.intern(&state_from_nbt(c, &epath)?)?);
        }
    }

    let volume = region.volume();
    if volume > 0 {
        let spath = join(path, "BlockStates");
        if ids.is_empty() {
            return Err(SchematicError::Missing(join(path, "BlockStatePalette")));
        }
        let longs = match rc.get("BlockStates") {
            Some(Tag::LongArray(v)) => v,
            Some(_) => return Err(invalid(&spath, "expected a long array")),
            None => return Err(SchematicError::Missing(spath)),
        };
        let bits = bits_for_palette(ids.len());
        let array = PackedArray::from_longs(bits, volume, longs)
            .ok_or_else(|| invalid(&spath, "too short for the region volume"))?;
        let mut index = 0_u64;
        region.fill_ordered(|| {
            let value = array
                .get(index)
                .ok_or_else(|| invalid(&spath, "index out of range"))?;
            index = index.saturating_add(1);
            usize::try_from(value)
                .ok()
                .and_then(|v| ids.get(v).copied())
                .ok_or_else(|| invalid(&spath, format!("palette index {value} out of range")))
        })?;
    }

    let tpath = join(path, "TileEntities");
    for be in compound_list(rc, path, "TileEntities")? {
        let pos = block_entity_pos(&be, &tpath)?;
        region.insert_block_entity_raw(pos, be);
    }
    let origin = entity_origin(&region);
    region.entities = compound_list(rc, path, "Entities")?;
    for entity in &mut region.entities {
        shift_entity(entity, origin);
    }
    region.pending_block_ticks = opt_list(rc, path, "PendingBlockTicks")?.cloned();
    region.pending_fluid_ticks = opt_list(rc, path, "PendingFluidTicks")?.cloned();
    for (hint, key) in region
        .empty_list_types
        .iter_mut()
        .zip(["TileEntities", "Entities"])
    {
        if let Some(list) = opt_list(rc, path, key)?
            && list.is_empty()
        {
            *hint = list.element_type();
        }
    }
    region.extra = unknown(rc, &REGION_KEYS);
    Ok(region)
}

/// Encodes a schematic as a `.litematic` root compound.
///
/// Derived metadata (region count, totals, enclosing size) is recomputed and `TimeModified` is
/// set to `now_ms`; everything else, including unknown tags from a `.litematic` source, is kept.
///
/// # Errors
/// [`SchematicError::TooLarge`] if a region cannot be packed.
pub fn to_nbt(schematic: &Schematic, now_ms: i64) -> Result<Compound, SchematicError> {
    let from_litematic = schematic.format == Some(Format::Litematic);
    let (version, sub_version) = if from_litematic {
        (
            schematic.version.unwrap_or(DEFAULT_VERSION),
            schematic.sub_version,
        )
    } else {
        (DEFAULT_VERSION, Some(DEFAULT_SUB_VERSION))
    };
    let mut root = Compound::new();
    if let Some(dv) = schematic.data_version {
        root.insert("MinecraftDataVersion".to_owned(), Tag::Int(dv));
    }
    root.insert("Version".to_owned(), Tag::Int(version));
    if let Some(sv) = sub_version {
        root.insert("SubVersion".to_owned(), Tag::Int(sv));
    }
    let meta = schematic.computed_metadata(now_ms);
    let region_count = i32::try_from(schematic.regions().len()).unwrap_or(i32::MAX);
    root.insert(
        "Metadata".to_owned(),
        Tag::Compound(write_metadata(&meta, region_count)),
    );
    let mut regions = Compound::new();
    for region in schematic.regions() {
        regions.insert(
            region.name().to_owned(),
            Tag::Compound(write_region(region)?),
        );
    }
    root.insert("Regions".to_owned(), Tag::Compound(regions));
    if from_litematic {
        for (k, v) in &schematic.extra {
            root.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok(root)
}

fn clamp_i32(v: i64) -> i32 {
    i32::try_from(v).unwrap_or(if v < 0 { i32::MIN } else { i32::MAX })
}

fn write_metadata(m: &Metadata, region_count: i32) -> Compound {
    let mut c = Compound::new();
    c.insert("Name".to_owned(), Tag::from(m.name.as_str()));
    c.insert("Author".to_owned(), Tag::from(m.author.as_str()));
    c.insert("Description".to_owned(), Tag::from(m.description.as_str()));
    c.insert("RegionCount".to_owned(), Tag::Int(region_count));
    c.insert(
        "TotalVolume".to_owned(),
        Tag::Int(clamp_i32(m.total_volume)),
    );
    c.insert(
        "TotalBlocks".to_owned(),
        Tag::Int(clamp_i32(m.total_blocks)),
    );
    c.insert("TimeCreated".to_owned(), Tag::Long(m.time_created));
    c.insert("TimeModified".to_owned(), Tag::Long(m.time_modified));
    c.insert(
        "EnclosingSize".to_owned(),
        Tag::Compound(make_xyz(m.enclosing_size)),
    );
    if let Some(preview) = &m.preview_image {
        c.insert(
            "PreviewImageData".to_owned(),
            Tag::IntArray(preview.clone()),
        );
    }
    for (k, v) in &m.extra {
        c.entry(k.clone()).or_insert_with(|| v.clone());
    }
    c
}

fn write_region(region: &Region) -> Result<Compound, SchematicError> {
    let origin = entity_origin(region);
    let [be_list_type, entity_list_type] = region.empty_list_types;
    let too_large = || SchematicError::TooLarge(region.size().map(i64::from));
    let (states, map) = region.compact_palette();
    let bits = bits_for_palette(states.len());
    let mut array = PackedArray::new(bits, region.volume()).ok_or_else(too_large)?;
    let mut index = 0_u64;
    region.for_each_ordered(|id| {
        let packed = usize::try_from(id)
            .ok()
            .and_then(|i| map.get(i).copied())
            .unwrap_or_default();
        if packed != 0 {
            _ = array.set(index, packed);
        }
        index = index.saturating_add(1);
    });

    let mut c = Compound::new();
    c.insert(
        "Position".to_owned(),
        Tag::Compound(make_xyz(region.litematica_position())),
    );
    c.insert(
        "Size".to_owned(),
        Tag::Compound(make_xyz(region.litematica_size())),
    );
    c.insert(
        "BlockStatePalette".to_owned(),
        Tag::List(List::of_compounds(states.iter().map(state_to_nbt))),
    );
    c.insert("BlockStates".to_owned(), Tag::LongArray(array.to_longs()));
    let block_entities = region.block_entities().iter().map(|(&pos, be)| {
        let mut be = be.clone();
        set_block_entity_pos(&mut be, pos);
        be
    });
    c.insert(
        "TileEntities".to_owned(),
        Tag::List(with_empty_type(
            List::of_compounds(block_entities),
            be_list_type,
        )),
    );
    let entities = region.entities.iter().map(|e| {
        let mut e = e.clone();
        shift_entity(&mut e, origin.map(i32::saturating_neg));
        e
    });
    c.insert(
        "Entities".to_owned(),
        Tag::List(with_empty_type(
            List::of_compounds(entities),
            entity_list_type,
        )),
    );
    if let Some(ticks) = &region.pending_block_ticks {
        c.insert("PendingBlockTicks".to_owned(), Tag::List(ticks.clone()));
    }
    if let Some(ticks) = &region.pending_fluid_ticks {
        c.insert("PendingFluidTicks".to_owned(), Tag::List(ticks.clone()));
    }
    for (k, v) in &region.extra {
        c.entry(k.clone()).or_insert_with(|| v.clone());
    }
    Ok(c)
}

/// Offset from the region's minimum corner to its Litematica `Position`. Litematica stores
/// block entities relative to the minimum corner but entities relative to `Position`.
fn entity_origin(region: &Region) -> [i32; 3] {
    let lp = region.litematica_position();
    let min = region.position();
    [0, 1, 2].map(|i| match (lp.get(i), min.get(i)) {
        (Some(&a), Some(&b)) => a.saturating_sub(b),
        _ => 0,
    })
}

fn with_empty_type(list: List, empty_type: TagType) -> List {
    if list.is_empty() {
        List::empty(empty_type)
    } else {
        list
    }
}
