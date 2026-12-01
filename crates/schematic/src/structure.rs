//! Vanilla structure-block `.nbt` codec.
//!
//! Structures list blocks individually (`blocks: [{pos, state, nbt?}]`) against a `palette`
//! (or the first of several `palettes`, used by randomised structures; alternative palettes are
//! not imported). Positions absent from `blocks` are structure void and import as air. Entities
//! are `{pos, blockPos, nbt}`; the model keeps `nbt` with `Pos` set to the relative `pos`.

use crate::nbt::{self, Compound, Compression, List, Tag};
use crate::nbt_util::{
    double3, get_i32, int3, invalid, join, opt_i32, opt_list, require, set_block_entity_pos,
    state_from_nbt, state_to_nbt,
};
use crate::{
    DEFAULT_DATA_VERSION, ExportOptions, Format, Region, Schematic, SchematicError, flatten_regions,
};

const ROOT_KEYS: [&str; 6] = [
    "size",
    "DataVersion",
    "palette",
    "palettes",
    "blocks",
    "entities",
];

/// Reads a (gzip or raw) structure `.nbt` file.
///
/// # Errors
/// NBT errors, or missing or invalid tags.
pub fn read(bytes: &[u8]) -> Result<Schematic, SchematicError> {
    let (_, root, _) = nbt::read(bytes)?;
    from_nbt(&root)
}

/// Writes a gzip structure `.nbt` file.
///
/// # Errors
/// See [`to_nbt`].
pub fn write(schematic: &Schematic, options: &ExportOptions) -> Result<Vec<u8>, SchematicError> {
    let root = to_nbt(schematic, options)?;
    Ok(nbt::write("", &root, Compression::Gzip)?)
}

/// Decodes a structure root compound into a single-region schematic.
///
/// # Errors
/// Missing or invalid tags, or block positions outside `size`.
pub fn from_nbt(root: &Compound) -> Result<Schematic, SchematicError> {
    let size = int3(require(root, "", "size")?, "size")?;
    if size.iter().any(|&s| s < 0) {
        return Err(invalid("size", "negative size"));
    }
    let mut region = Region::new("Main", [0; 3], size)?;

    let (palette, ppath) = match (
        opt_list(root, "", "palette")?,
        opt_list(root, "", "palettes")?,
    ) {
        (Some(p), _) => (Some(p), "palette".to_owned()),
        (None, Some(all)) => match all.items().first() {
            Some(Tag::List(first)) => (Some(first), "palettes[0]".to_owned()),
            Some(_) => return Err(invalid("palettes", "expected a list of lists")),
            None => (None, "palettes".to_owned()),
        },
        (None, None) => (None, "palette".to_owned()),
    };
    let mut ids = Vec::new();
    for (i, entry) in palette.into_iter().flatten().enumerate() {
        let epath = format!("{ppath}[{i}]");
        let c = entry
            .as_compound()
            .ok_or_else(|| invalid(&epath, "expected a compound"))?;
        ids.push(region.intern(&state_from_nbt(c, &epath)?)?);
    }

    for (i, entry) in opt_list(root, "", "blocks")?
        .into_iter()
        .flatten()
        .enumerate()
    {
        let path = format!("blocks[{i}]");
        let c = entry
            .as_compound()
            .ok_or_else(|| invalid(&path, "expected a compound"))?;
        let pos = int3(require(c, &path, "pos")?, &join(&path, "pos"))?;
        let state = get_i32(c, &path, "state")?;
        let id = usize::try_from(state)
            .ok()
            .and_then(|s| ids.get(s).copied())
            .ok_or_else(|| invalid(&join(&path, "state"), "palette index out of range"))?;
        region
            .set_block_id(pos, id)
            .map_err(|_| invalid(&join(&path, "pos"), "outside the structure size"))?;
        if let Some(tag) = c.get("nbt") {
            let mut be = tag
                .as_compound()
                .ok_or_else(|| invalid(&join(&path, "nbt"), "expected a compound"))?
                .clone();
            set_block_entity_pos(&mut be, pos);
            region.insert_block_entity_raw(pos, be);
        }
    }

    for (i, entry) in opt_list(root, "", "entities")?
        .into_iter()
        .flatten()
        .enumerate()
    {
        let path = format!("entities[{i}]");
        let c = entry
            .as_compound()
            .ok_or_else(|| invalid(&path, "expected a compound"))?;
        let pos = double3(require(c, &path, "pos")?)
            .ok_or_else(|| invalid(&join(&path, "pos"), "expected 3 doubles"))?;
        let mut entity = match c.get("nbt") {
            Some(Tag::Compound(n)) => n.clone(),
            Some(_) => return Err(invalid(&join(&path, "nbt"), "expected a compound")),
            None => Compound::new(),
        };
        entity.insert("Pos".to_owned(), Tag::List(List::of_doubles(pos)));
        region.entities.push(entity);
    }

    let mut schematic = Schematic {
        data_version: opt_i32(root, "", "DataVersion")?,
        format: Some(Format::Structure),
        extra: root
            .iter()
            .filter(|(k, _)| !ROOT_KEYS.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        ..Schematic::default()
    };
    schematic.add_region(region)?;
    Ok(schematic)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "no std conversion from f64 to i32; `as` saturates and maps NaN to 0"
)]
const fn floor_to_i32(v: f64) -> i32 {
    v.floor() as i32
}

/// Encodes a schematic as a structure root compound, flattening regions per `options`.
///
/// The structure's origin is the flattened region's minimum corner.
///
/// # Errors
/// [`SchematicError::NoRegions`] or [`SchematicError::RegionOverlap`] (strict flattening).
pub fn to_nbt(schematic: &Schematic, options: &ExportOptions) -> Result<Compound, SchematicError> {
    let region = flatten_regions(schematic, options.flatten)?;
    let (states, map) = region.compact_palette();
    let [sx, _, sz] = region.size();

    let mut blocks = Vec::new();
    let mut pos = [0_i32; 3];
    region.for_each_ordered(|id| {
        let be = region.block_entity(pos);
        if id != 0 || options.include_air || be.is_some() {
            let state = usize::try_from(id)
                .ok()
                .and_then(|i| map.get(i).copied())
                .and_then(|s| i32::try_from(s).ok())
                .unwrap_or_default();
            let mut c = Compound::new();
            c.insert("pos".to_owned(), Tag::List(List::of_ints(pos)));
            c.insert("state".to_owned(), Tag::Int(state));
            if let Some(be) = be {
                let nbt: Compound = be
                    .iter()
                    .filter(|(k, _)| !["x", "y", "z"].contains(&k.as_str()))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                c.insert("nbt".to_owned(), Tag::Compound(nbt));
            }
            blocks.push(c);
        }
        let [x, y, z] = &mut pos;
        *x = x.saturating_add(1);
        if *x >= sx {
            *x = 0;
            *z = z.saturating_add(1);
            if *z >= sz {
                *z = 0;
                *y = y.saturating_add(1);
            }
        }
    });

    let entities = region.entities.iter().map(|e| {
        let pos = e.get("Pos").and_then(double3).unwrap_or([0.0; 3]);
        let mut c = Compound::new();
        c.insert("pos".to_owned(), Tag::List(List::of_doubles(pos)));
        c.insert(
            "blockPos".to_owned(),
            Tag::List(List::of_ints(pos.map(floor_to_i32))),
        );
        c.insert("nbt".to_owned(), Tag::Compound(e.clone()));
        c
    });

    let mut root = Compound::new();
    root.insert("size".to_owned(), Tag::List(List::of_ints(region.size())));
    root.insert(
        "entities".to_owned(),
        Tag::List(List::of_compounds(entities)),
    );
    root.insert("blocks".to_owned(), Tag::List(List::of_compounds(blocks)));
    root.insert(
        "palette".to_owned(),
        Tag::List(List::of_compounds(states.iter().map(state_to_nbt))),
    );
    root.insert(
        "DataVersion".to_owned(),
        Tag::Int(schematic.data_version.unwrap_or(DEFAULT_DATA_VERSION)),
    );
    if schematic.format == Some(Format::Structure) {
        for (k, v) in &schematic.extra {
            root.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok(root)
}
