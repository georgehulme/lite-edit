//! Typed accessors over compounds that produce path-qualified [`SchematicError`]s.

use crate::nbt::{Compound, List, Tag};
use crate::{BlockState, SchematicError};

pub fn invalid(path: &str, reason: impl Into<String>) -> SchematicError {
    SchematicError::Invalid {
        path: path.to_owned(),
        reason: reason.into(),
    }
}

pub fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

pub fn require<'a>(c: &'a Compound, path: &str, key: &str) -> Result<&'a Tag, SchematicError> {
    c.get(key)
        .ok_or_else(|| SchematicError::Missing(join(path, key)))
}

pub fn opt_i32(c: &Compound, path: &str, key: &str) -> Result<Option<i32>, SchematicError> {
    c.get(key)
        .map(|t| {
            t.as_i32()
                .ok_or_else(|| invalid(&join(path, key), "expected an integer"))
        })
        .transpose()
}

pub fn get_i32(c: &Compound, path: &str, key: &str) -> Result<i32, SchematicError> {
    opt_i32(c, path, key)?.ok_or_else(|| SchematicError::Missing(join(path, key)))
}

pub fn opt_i64(c: &Compound, path: &str, key: &str) -> Result<Option<i64>, SchematicError> {
    c.get(key)
        .map(|t| {
            t.as_i64()
                .ok_or_else(|| invalid(&join(path, key), "expected an integer"))
        })
        .transpose()
}

pub fn opt_str<'a>(
    c: &'a Compound,
    path: &str,
    key: &str,
) -> Result<Option<&'a str>, SchematicError> {
    c.get(key)
        .map(|t| {
            t.as_str()
                .ok_or_else(|| invalid(&join(path, key), "expected a string"))
        })
        .transpose()
}

pub fn get_compound<'a>(
    c: &'a Compound,
    path: &str,
    key: &str,
) -> Result<&'a Compound, SchematicError> {
    require(c, path, key)?
        .as_compound()
        .ok_or_else(|| invalid(&join(path, key), "expected a compound"))
}

pub fn opt_compound<'a>(
    c: &'a Compound,
    path: &str,
    key: &str,
) -> Result<Option<&'a Compound>, SchematicError> {
    c.get(key)
        .map(|t| {
            t.as_compound()
                .ok_or_else(|| invalid(&join(path, key), "expected a compound"))
        })
        .transpose()
}

pub fn opt_list<'a>(
    c: &'a Compound,
    path: &str,
    key: &str,
) -> Result<Option<&'a List>, SchematicError> {
    c.get(key)
        .map(|t| {
            t.as_list()
                .ok_or_else(|| invalid(&join(path, key), "expected a list"))
        })
        .transpose()
}

/// Reads an `{x, y, z}` int compound.
pub fn xyz_compound(c: &Compound, path: &str, key: &str) -> Result<[i32; 3], SchematicError> {
    let inner = get_compound(c, path, key)?;
    let p = join(path, key);
    Ok([
        get_i32(inner, &p, "x")?,
        get_i32(inner, &p, "y")?,
        get_i32(inner, &p, "z")?,
    ])
}

pub fn make_xyz(v: [i32; 3]) -> Compound {
    let [x, y, z] = v;
    Compound::from([
        ("x".to_owned(), Tag::Int(x)),
        ("y".to_owned(), Tag::Int(y)),
        ("z".to_owned(), Tag::Int(z)),
    ])
}

/// Reads three integers from an int array or a list of integers.
pub fn int3(tag: &Tag, path: &str) -> Result<[i32; 3], SchematicError> {
    let values: Vec<i32> = match tag {
        Tag::IntArray(v) => v.clone(),
        Tag::List(l) => l
            .iter()
            .map(Tag::as_i32)
            .collect::<Option<_>>()
            .ok_or_else(|| invalid(path, "expected integers"))?,
        _ => return Err(invalid(path, "expected three integers")),
    };
    <[i32; 3]>::try_from(values).map_err(|_| invalid(path, "expected exactly three integers"))
}

/// Reads three numbers from a list of doubles/floats.
pub fn double3(tag: &Tag) -> Option<[f64; 3]> {
    let list = tag.as_list()?;
    let v: Vec<f64> = list.iter().map(Tag::as_f64).collect::<Option<_>>()?;
    <[f64; 3]>::try_from(v).ok()
}

/// Integer block-position tags that Litematica stores in the same space as an entity's `Pos`
/// (hanging-entity attachment and sleeping position).
const ENTITY_INT_POSITIONS: [[&str; 3]; 2] = [
    ["TileX", "TileY", "TileZ"],
    ["SleepingX", "SleepingY", "SleepingZ"],
];

/// Shifts an entity's `Pos` (and `TileX/Y/Z`, `SleepingX/Y/Z` when present) by `delta`.
pub fn shift_entity(entity: &mut Compound, delta: [i32; 3]) {
    if delta == [0; 3] {
        return;
    }
    if let Some(pos) = entity.get("Pos").and_then(double3) {
        let [x, y, z] = pos;
        let [dx, dy, dz] = delta.map(f64::from);
        entity.insert(
            "Pos".to_owned(),
            Tag::List(List::of_doubles([x + dx, y + dy, z + dz])),
        );
    }
    for keys in ENTITY_INT_POSITIONS {
        for (key, d) in keys.into_iter().zip(delta) {
            if let Some(Tag::Int(v)) = entity.get_mut(key) {
                *v = v.saturating_add(d);
            }
        }
    }
}

/// Reads a block-entity's `x`/`y`/`z`.
pub fn block_entity_pos(be: &Compound, path: &str) -> Result<[i32; 3], SchematicError> {
    Ok([
        get_i32(be, path, "x")?,
        get_i32(be, path, "y")?,
        get_i32(be, path, "z")?,
    ])
}

/// Sets `x`/`y`/`z`, keeping their position in the key order if already present.
pub fn set_block_entity_pos(be: &mut Compound, pos: [i32; 3]) {
    let [x, y, z] = pos;
    be.insert("x".to_owned(), Tag::Int(x));
    be.insert("y".to_owned(), Tag::Int(y));
    be.insert("z".to_owned(), Tag::Int(z));
}

/// Converts an `i16` that NBT uses as an unsigned short.
pub const fn unsigned_short(v: i16) -> u16 {
    u16::from_ne_bytes(v.to_ne_bytes())
}

/// Converts a `u16` to the `i16` bit pattern NBT stores.
pub const fn signed_short(v: u16) -> i16 {
    i16::from_ne_bytes(v.to_ne_bytes())
}

/// Reads a `{Name, Properties: {key: "value"}}` palette entry.
pub fn state_from_nbt(c: &Compound, path: &str) -> Result<BlockState, SchematicError> {
    let name =
        opt_str(c, path, "Name")?.ok_or_else(|| SchematicError::Missing(join(path, "Name")))?;
    let mut properties = Vec::new();
    if let Some(props) = opt_compound(c, path, "Properties")? {
        let ppath = join(path, "Properties");
        for (k, v) in props {
            let v = v
                .as_str()
                .ok_or_else(|| invalid(&join(&ppath, k), "expected a string"))?;
            properties.push((k.clone(), v.to_owned()));
        }
    }
    Ok(BlockState::new(name, properties))
}

/// Writes a `{Name, Properties}` palette entry (`Properties` omitted when empty).
pub fn state_to_nbt(state: &BlockState) -> Compound {
    let mut c = Compound::new();
    c.insert("Name".to_owned(), Tag::from(state.name()));
    if !state.properties().is_empty() {
        let props: Compound = state
            .properties()
            .iter()
            .map(|(k, v)| (k.clone(), Tag::from(v.as_str())))
            .collect();
        c.insert("Properties".to_owned(), Tag::Compound(props));
    }
    c
}

/// Reads an optional list whose items must all be compounds.
pub fn compound_list(c: &Compound, path: &str, key: &str) -> Result<Vec<Compound>, SchematicError> {
    let Some(list) = opt_list(c, path, key)? else {
        return Ok(Vec::new());
    };
    if !list.is_empty() && list.element_type() != crate::nbt::TagType::Compound {
        return Err(invalid(&join(path, key), "expected a list of compounds"));
    }
    Ok(list.compounds().cloned().collect())
}
