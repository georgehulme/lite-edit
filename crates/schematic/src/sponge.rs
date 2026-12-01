//! Sponge schematic `.schem` codec (versions 1, 2 and 3).
//!
//! Sponge files hold a single box, imported as one region named `Main` whose position is the
//! file's `Offset`. Block data is a byte array of unsigned LEB128 varints indexed
//! `x + z*Width + y*Width*Length`. Block entity `Pos` and entity `Pos` are converted to the
//! model's region-local `x`/`y`/`z` and `Pos`, and `Id` to `id`; version 3's nested `Data`
//! compounds are merged into the model compound and split out again on export.
//!
//! Export flattens multi-region schematics with [`flatten_regions`] according to
//! [`ExportOptions::flatten`]. Version 1 has no entities, so they are dropped when writing v1;
//! pending ticks are never written.

use crate::nbt::{self, Compound, Compression, List, Tag};
use crate::nbt_util::{
    block_entity_pos, double3, int3, invalid, join, opt_compound, opt_i32, opt_i64, opt_list,
    opt_str, set_block_entity_pos, signed_short, unsigned_short,
};
use crate::{
    BlockState, DEFAULT_DATA_VERSION, ExportOptions, Format, Metadata, Region, Schematic,
    SchematicError, flatten_regions,
};

/// Sponge schematic format version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpongeVersion {
    /// Version 1 (`TileEntities`, no entities or data version).
    V1,
    /// Version 2 (`BlockEntities`, `Entities`, `DataVersion`).
    V2,
    /// Version 3 (everything nested under a `Schematic` compound, block data under `Blocks`).
    V3,
}

impl SpongeVersion {
    const fn number(self) -> i32 {
        match self {
            Self::V1 => 1,
            Self::V2 => 2,
            Self::V3 => 3,
        }
    }
}

const BODY_KEYS: [&str; 15] = [
    "Version",
    "DataVersion",
    "Metadata",
    "Width",
    "Height",
    "Length",
    "Offset",
    "PaletteMax",
    "Palette",
    "BlockData",
    "BlockEntities",
    "TileEntities",
    "Entities",
    "Blocks",
    "Data",
];

/// Detects whether `root` is a Sponge schematic, and which version.
#[must_use]
pub fn detect_version(root: &Compound) -> Option<SpongeVersion> {
    let (body, nested) = match root.get("Schematic") {
        Some(Tag::Compound(inner)) => (inner, true),
        _ => (root, false),
    };
    let version = body.get("Version").and_then(Tag::as_i32);
    let has_dims = body.contains_key("Width") && body.contains_key("Length");
    if !has_dims {
        return None;
    }
    match version {
        Some(3) => Some(SpongeVersion::V3),
        _ if nested => Some(SpongeVersion::V3),
        Some(1) => Some(SpongeVersion::V1),
        Some(2) => Some(SpongeVersion::V2),
        _ if body.contains_key("BlockData") => Some(SpongeVersion::V2),
        _ => None,
    }
}

/// Reads a (gzip or raw) Sponge `.schem` file.
///
/// # Errors
/// NBT errors, missing or invalid tags, or an unsupported version.
pub fn read(bytes: &[u8]) -> Result<Schematic, SchematicError> {
    let (_, root, _) = nbt::read(bytes)?;
    from_nbt(&root)
}

/// Writes a gzip Sponge `.schem` file of the given version.
///
/// # Errors
/// See [`to_nbt`].
pub fn write(
    schematic: &Schematic,
    version: SpongeVersion,
    options: &ExportOptions,
) -> Result<Vec<u8>, SchematicError> {
    let root = to_nbt(schematic, version, options)?;
    Ok(nbt::write("", &root, Compression::Gzip)?)
}

fn dimension(body: &Compound, path: &str, key: &str) -> Result<i32, SchematicError> {
    let raw = match body.get(key) {
        Some(Tag::Short(v)) => i64::from(unsigned_short(*v)),
        Some(other) => other
            .as_i64()
            .ok_or_else(|| invalid(&join(path, key), "expected a short"))?,
        None => return Err(SchematicError::Missing(join(path, key))),
    };
    if !(0..=65535).contains(&raw) {
        return Err(invalid(&join(path, key), "out of range"));
    }
    i32::try_from(raw).map_err(|_| invalid(&join(path, key), "out of range"))
}

/// Decodes a Sponge root compound.
///
/// # Errors
/// Missing or invalid tags, or an unsupported version.
pub fn from_nbt(root: &Compound) -> Result<Schematic, SchematicError> {
    let version = detect_version(root).ok_or_else(|| {
        root.get("Version")
            .and_then(Tag::as_i32)
            .map_or(SchematicError::UnknownFormat, |version| {
                SchematicError::UnsupportedVersion {
                    format: "Sponge",
                    version,
                }
            })
    })?;
    let (body, path) = match root.get("Schematic") {
        Some(Tag::Compound(inner)) => (inner, "Schematic"),
        _ => (root, ""),
    };
    if let Some(v) = opt_i32(body, path, "Version")?
        && v != version.number()
    {
        return Err(SchematicError::UnsupportedVersion {
            format: "Sponge",
            version: v,
        });
    }
    let size = [
        dimension(body, path, "Width")?,
        dimension(body, path, "Height")?,
        dimension(body, path, "Length")?,
    ];
    let offset = match body.get("Offset") {
        Some(tag) => int3(tag, &join(path, "Offset"))?,
        None => [0; 3],
    };
    let mut region = Region::new("Main", offset, size)?;

    let bpath = if version == SpongeVersion::V3 {
        join(path, "Blocks")
    } else {
        path.to_owned()
    };
    let blocks = if version == SpongeVersion::V3 {
        opt_compound(body, path, "Blocks")?
    } else {
        Some(body)
    };
    let data_key = if version == SpongeVersion::V3 {
        "Data"
    } else {
        "BlockData"
    };
    if region.volume() > 0 {
        let blocks = blocks.ok_or_else(|| SchematicError::Missing(bpath.clone()))?;
        read_blocks(&mut region, blocks, &bpath, data_key)?;
    }

    let be_key = match version {
        SpongeVersion::V1 => "TileEntities",
        _ => "BlockEntities",
    };
    if let Some(blocks) = blocks
        && let Some(list) = opt_list(blocks, &bpath, be_key)?
    {
        let lpath = join(&bpath, be_key);
        for item in list {
            let c = item
                .as_compound()
                .ok_or_else(|| invalid(&lpath, "expected compounds"))?;
            let be = import_object(c, &lpath, version, true)?;
            let pos = block_entity_pos(&be, &lpath)?;
            region.insert_block_entity_raw(pos, be);
        }
    }
    if let Some(list) = opt_list(body, path, "Entities")? {
        let lpath = join(path, "Entities");
        for item in list {
            let c = item
                .as_compound()
                .ok_or_else(|| invalid(&lpath, "expected compounds"))?;
            region
                .entities
                .push(import_object(c, &lpath, version, false)?);
        }
    }

    let mut schematic = Schematic {
        version: Some(version.number()),
        data_version: opt_i32(body, path, "DataVersion")?,
        format: Some(Format::Sponge(version)),
        extra: body
            .iter()
            .filter(|(k, _)| !BODY_KEYS.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        ..Schematic::default()
    };
    if let Some(meta) = opt_compound(body, path, "Metadata")? {
        schematic.metadata = read_metadata(meta, &join(path, "Metadata"))?;
    }
    schematic.add_region(region)?;
    Ok(schematic)
}

fn read_metadata(m: &Compound, path: &str) -> Result<Metadata, SchematicError> {
    Ok(Metadata {
        name: opt_str(m, path, "Name")?.unwrap_or_default().to_owned(),
        author: opt_str(m, path, "Author")?.unwrap_or_default().to_owned(),
        time_created: opt_i64(m, path, "Date")?.unwrap_or_default(),
        extra: m
            .iter()
            .filter(|(k, _)| !["Name", "Author", "Date"].contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        ..Metadata::default()
    })
}

fn read_blocks(
    region: &mut Region,
    blocks: &Compound,
    path: &str,
    data_key: &str,
) -> Result<(), SchematicError> {
    let palette = opt_compound(blocks, path, "Palette")?
        .ok_or_else(|| SchematicError::Missing(join(path, "Palette")))?;
    let ppath = join(path, "Palette");
    let mut ids = std::collections::HashMap::with_capacity(palette.len());
    for (text, index) in palette {
        let epath = join(&ppath, text);
        let state =
            BlockState::parse(text).ok_or_else(|| invalid(&epath, "malformed block state"))?;
        let index = index
            .as_i32()
            .and_then(|i| u32::try_from(i).ok())
            .ok_or_else(|| invalid(&epath, "expected a non-negative int"))?;
        ids.insert(index, region.intern(&state)?);
    }
    let dpath = join(path, data_key);
    let data = match blocks.get(data_key) {
        Some(Tag::ByteArray(v)) => v,
        Some(_) => return Err(invalid(&dpath, "expected a byte array")),
        None => return Err(SchematicError::Missing(dpath)),
    };
    if u64::try_from(data.len()).unwrap_or(u64::MAX) < region.volume() {
        return Err(invalid(&dpath, "shorter than the volume"));
    }
    let mut bytes = data.iter().map(|&b| u8::from_ne_bytes(b.to_ne_bytes()));
    region.fill_ordered(|| {
        let value = read_varint(&mut bytes).ok_or_else(|| invalid(&dpath, "truncated varint"))?;
        ids.get(&value)
            .copied()
            .ok_or_else(|| invalid(&dpath, format!("palette index {value} not in palette")))
    })
}

fn read_varint(bytes: &mut impl Iterator<Item = u8>) -> Option<u32> {
    let mut value = 0_u32;
    for shift in [0_u32, 7, 14, 21, 28] {
        let b = bytes.next()?;
        value |= u32::from(b & 0x7F).checked_shl(shift)?;
        if b & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

fn write_varint(out: &mut Vec<i8>, mut value: u32) {
    loop {
        let low = u8::try_from(value & 0x7F).unwrap_or_default();
        value = value.wrapping_shr(7);
        let byte = if value == 0 { low } else { low | 0x80 };
        out.push(i8::from_ne_bytes([byte]));
        if value == 0 {
            return;
        }
    }
}

/// Converts a Sponge block entity (`block == true`) or entity to the model representation.
fn import_object(
    c: &Compound,
    path: &str,
    version: SpongeVersion,
    block: bool,
) -> Result<Compound, SchematicError> {
    let pos_tag = c
        .get("Pos")
        .ok_or_else(|| SchematicError::Missing(join(path, "Pos")))?;
    let mut out = Compound::new();
    if let Some(id) = opt_str(c, path, "Id")? {
        out.insert("id".to_owned(), Tag::from(id));
    }
    if !block {
        let pos =
            double3(pos_tag).ok_or_else(|| invalid(&join(path, "Pos"), "expected 3 doubles"))?;
        out.insert("Pos".to_owned(), Tag::List(List::of_doubles(pos)));
    }
    let rest = if version == SpongeVersion::V3 {
        opt_compound(c, path, "Data")?
    } else {
        Some(c)
    };
    let skip: &[&str] = if block {
        &["Pos", "Id", "id", "x", "y", "z"]
    } else {
        &["Pos", "Id", "id"]
    };
    for (k, v) in rest.into_iter().flatten() {
        if !skip.contains(&k.as_str()) {
            out.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    if block {
        set_block_entity_pos(&mut out, int3(pos_tag, &join(path, "Pos"))?);
    }
    Ok(out)
}

/// Converts a model block entity (`block == true`) or entity to the Sponge representation.
fn export_object(model: &Compound, pos: Tag, version: SpongeVersion, block: bool) -> Compound {
    let mut out = Compound::new();
    out.insert("Pos".to_owned(), pos);
    if let Some(id) = model.get("id") {
        out.insert("Id".to_owned(), id.clone());
    }
    let skip: &[&str] = if block {
        &["id", "x", "y", "z"]
    } else {
        &["id", "Pos"]
    };
    let rest: Compound = model
        .iter()
        .filter(|(k, _)| !skip.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if version == SpongeVersion::V3 {
        out.insert("Data".to_owned(), Tag::Compound(rest));
    } else {
        for (k, v) in rest {
            out.entry(k).or_insert(v);
        }
    }
    out
}

/// Encodes a schematic as a Sponge root compound.
///
/// # Errors
/// [`SchematicError::NoRegions`], [`SchematicError::RegionOverlap`] (strict flattening), or
/// [`SchematicError::TooLarge`] if a dimension exceeds 65535.
pub fn to_nbt(
    schematic: &Schematic,
    version: SpongeVersion,
    options: &ExportOptions,
) -> Result<Compound, SchematicError> {
    let region = flatten_regions(schematic, options.flatten)?;
    let size = region.size();
    let dims = size.map(|s| u16::try_from(s).ok().map(signed_short));
    let [Some(width), Some(height), Some(length)] = dims else {
        return Err(SchematicError::TooLarge(size.map(i64::from)));
    };
    let (states, map) = region.compact_palette();
    let mut data = Vec::new();
    region.for_each_ordered(|id| {
        let packed = usize::try_from(id)
            .ok()
            .and_then(|i| map.get(i).copied())
            .unwrap_or_default();
        write_varint(&mut data, packed);
    });
    let mut palette = Compound::new();
    for (i, state) in states.iter().enumerate() {
        palette.insert(
            state.to_string(),
            Tag::Int(i32::try_from(i).unwrap_or(i32::MAX)),
        );
    }
    let palette_max = i32::try_from(states.len()).unwrap_or(i32::MAX);

    let block_entities = List::of_compounds(
        region
            .block_entities()
            .iter()
            .map(|(&pos, be)| export_object(be, Tag::IntArray(pos.to_vec()), version, true)),
    );
    let entities = List::of_compounds(region.entities.iter().map(|e| {
        let pos = e
            .get("Pos")
            .cloned()
            .unwrap_or_else(|| Tag::List(List::of_doubles([0.0; 3])));
        export_object(e, pos, version, false)
    }));

    let same_format = matches!(schematic.format, Some(Format::Sponge(_)));
    let meta = write_metadata(&schematic.metadata, same_format);

    let mut body = Compound::new();
    body.insert("Version".to_owned(), Tag::Int(version.number()));
    if version != SpongeVersion::V1 {
        body.insert(
            "DataVersion".to_owned(),
            Tag::Int(schematic.data_version.unwrap_or(DEFAULT_DATA_VERSION)),
        );
    }
    body.insert("Metadata".to_owned(), Tag::Compound(meta));
    body.insert("Width".to_owned(), Tag::Short(width));
    body.insert("Height".to_owned(), Tag::Short(height));
    body.insert("Length".to_owned(), Tag::Short(length));
    body.insert(
        "Offset".to_owned(),
        Tag::IntArray(region.position().to_vec()),
    );
    match version {
        SpongeVersion::V1 | SpongeVersion::V2 => {
            body.insert("PaletteMax".to_owned(), Tag::Int(palette_max));
            body.insert("Palette".to_owned(), Tag::Compound(palette));
            body.insert("BlockData".to_owned(), Tag::ByteArray(data));
            let key = if version == SpongeVersion::V1 {
                "TileEntities"
            } else {
                "BlockEntities"
            };
            body.insert(key.to_owned(), Tag::List(block_entities));
            if version == SpongeVersion::V2 {
                body.insert("Entities".to_owned(), Tag::List(entities));
            }
        }
        SpongeVersion::V3 => {
            let mut blocks = Compound::new();
            blocks.insert("Palette".to_owned(), Tag::Compound(palette));
            blocks.insert("Data".to_owned(), Tag::ByteArray(data));
            blocks.insert("BlockEntities".to_owned(), Tag::List(block_entities));
            body.insert("Blocks".to_owned(), Tag::Compound(blocks));
            body.insert("Entities".to_owned(), Tag::List(entities));
        }
    }
    if same_format {
        for (k, v) in &schematic.extra {
            body.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    if version == SpongeVersion::V3 {
        Ok(Compound::from([(
            "Schematic".to_owned(),
            Tag::Compound(body),
        )]))
    } else {
        Ok(body)
    }
}

fn write_metadata(metadata: &Metadata, same_format: bool) -> Compound {
    let mut meta = Compound::new();
    meta.insert("Name".to_owned(), Tag::from(metadata.name.as_str()));
    meta.insert("Author".to_owned(), Tag::from(metadata.author.as_str()));
    meta.insert("Date".to_owned(), Tag::Long(metadata.time_created));
    if same_format {
        for (k, v) in &metadata.extra {
            meta.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    meta
}
