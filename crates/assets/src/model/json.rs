//! Model JSON parsing and parent-chain resolution.

use std::collections::{BTreeMap, HashSet};

use serde::Deserialize;
use serde_json::Value;

use crate::location::ResourceLocation;

const MAX_PARENT_DEPTH: usize = 64;
const MAX_TEXTURE_REFS: usize = 32;

/// A face direction / axis-aligned direction in block space (Y up, north = −Z).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Direction {
    /// −Y
    Down,
    /// +Y
    Up,
    /// −Z
    North,
    /// +Z
    South,
    /// −X
    West,
    /// +X
    East,
}

impl Direction {
    /// All directions, in bit order of [`Self::bit`].
    pub const ALL: [Self; 6] = [
        Self::Down,
        Self::Up,
        Self::North,
        Self::South,
        Self::West,
        Self::East,
    ];

    /// Parses `down`, `up`, `north`, `south`, `west`, `east` (`bottom` is accepted for `down`).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "down" | "bottom" => Self::Down,
            "up" => Self::Up,
            "north" => Self::North,
            "south" => Self::South,
            "west" => Self::West,
            "east" => Self::East,
            _ => return None,
        })
    }

    /// Unit normal.
    #[must_use]
    pub const fn normal(self) -> [f32; 3] {
        match self {
            Self::Down => [0.0, -1.0, 0.0],
            Self::Up => [0.0, 1.0, 0.0],
            Self::North => [0.0, 0.0, -1.0],
            Self::South => [0.0, 0.0, 1.0],
            Self::West => [-1.0, 0.0, 0.0],
            Self::East => [1.0, 0.0, 0.0],
        }
    }

    /// The closest direction to a vector.
    #[must_use]
    pub fn nearest(v: [f32; 3]) -> Self {
        let dot = |d: Self| {
            let n = d.normal();
            v[0].mul_add(n[0], v[1].mul_add(n[1], v[2] * n[2]))
        };
        Self::ALL.into_iter().fold(
            Self::Up,
            |best, d| if dot(d) > dot(best) { d } else { best },
        )
    }

    /// The bit for this direction in a 6-bit face mask.
    #[must_use]
    pub const fn bit(self) -> u8 {
        match self {
            Self::Down => 1,
            Self::Up => 1 << 1,
            Self::North => 1 << 2,
            Self::South => 1 << 3,
            Self::West => 1 << 4,
            Self::East => 1 << 5,
        }
    }
}

/// Item display transform (`display` section), kept for item rendering.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default)]
pub struct DisplayTransform {
    /// Rotation in degrees around X, Y, Z.
    pub rotation: [f32; 3],
    /// Translation in 1/16 block units.
    pub translation: [f32; 3],
    /// Scale factors.
    pub scale: [f32; 3],
}

impl Default for DisplayTransform {
    fn default() -> Self {
        Self {
            rotation: [0.0; 3],
            translation: [0.0; 3],
            scale: [1.0; 3],
        }
    }
}

/// Special models that are not built from elements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuiltinKind {
    /// `builtin/generated`: item model extruded from layer textures.
    Generated,
    /// `builtin/entity`: rendered by a block entity renderer (chests, signs, …).
    Entity,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelFile {
    parent: Option<String>,
    #[serde(default)]
    textures: BTreeMap<String, Value>,
    elements: Option<Vec<Element>>,
    ambientocclusion: Option<bool>,
    #[serde(default)]
    display: BTreeMap<String, DisplayTransform>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Element {
    pub from: [f32; 3],
    pub to: [f32; 3],
    pub rotation: Option<ElementRotation>,
    #[serde(default = "yes")]
    pub shade: bool,
    #[serde(default)]
    pub faces: BTreeMap<String, Face>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ElementRotation {
    pub origin: [f32; 3],
    pub axis: Option<String>,
    pub angle: Option<f32>,
    /// 25w46a+ multi-axis form: degrees around X, then Y, then Z.
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub z: Option<f32>,
    #[serde(default)]
    pub rescale: bool,
}

impl ElementRotation {
    /// Rotation steps as `(axis index, degrees)`, in application order. The single-axis form
    /// takes precedence when both are present, as in Minecraft.
    pub fn steps(&self) -> Result<Vec<(usize, f32)>, String> {
        if let Some(axis) = &self.axis {
            let index = match axis.as_str() {
                "x" => 0,
                "y" => 1,
                "z" => 2,
                other => return Err(format!("unknown rotation axis {other:?}")),
            };
            return Ok(vec![(index, self.angle.unwrap_or(0.0))]);
        }
        Ok([self.x, self.y, self.z]
            .into_iter()
            .enumerate()
            .filter_map(|(i, a)| a.filter(|a| *a != 0.0).map(|a| (i, a)))
            .collect())
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Face {
    pub uv: Option<[f32; 4]>,
    pub texture: String,
    pub cullface: Option<String>,
    #[serde(default)]
    pub rotation: i32,
    pub tintindex: Option<i32>,
}

const fn yes() -> bool {
    true
}

impl ModelFile {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let value = crate::parse_json(bytes).map_err(|e| e.to_string())?;
        let mut file: Self = serde_json::from_value(value).map_err(|e| e.to_string())?;
        // Face textures always name a texture variable; the `#` is optional (vanilla's
        // heavy_core uses `"texture": "all"`).
        for face in file
            .elements
            .iter_mut()
            .flatten()
            .flat_map(|e| e.faces.values_mut())
        {
            if !face.texture.starts_with('#') {
                face.texture.insert(0, '#');
            }
        }
        Ok(file)
    }
}

/// Whether a texture location is Minecraft's explicit "missing texture" sprite.
pub fn is_missingno(location: &ResourceLocation) -> bool {
    location.namespace == "minecraft" && location.path == "missingno"
}

/// A model with its parent chain flattened.
#[derive(Debug, Clone, Default)]
pub struct ResolvedModel {
    pub elements: Vec<Element>,
    pub textures: BTreeMap<String, String>,
    pub ambient_occlusion: bool,
    pub display: BTreeMap<String, DisplayTransform>,
    pub builtin: Option<BuiltinKind>,
}

impl ResolvedModel {
    /// Resolves `#ref` chains to a texture location.
    pub fn resolve_texture(&self, reference: &str) -> Result<ResourceLocation, String> {
        let mut current = reference;
        for _ in 0..MAX_TEXTURE_REFS {
            match current.strip_prefix('#') {
                Some(var) => {
                    current = self
                        .textures
                        .get(var)
                        .ok_or_else(|| format!("texture variable #{var} is not defined"))?;
                }
                None if current.is_empty() => return Err("empty texture reference".to_owned()),
                None => return Ok(ResourceLocation::parse(current)),
            }
        }
        Err(format!("texture reference {reference} is circular"))
    }
}

/// Flattens the parent chain of `location`. `load` returns a parsed model file or an error message.
pub fn resolve(
    location: &ResourceLocation,
    mut load: impl FnMut(&ResourceLocation) -> Result<ModelFile, String>,
) -> Result<ResolvedModel, String> {
    let mut chain: Vec<ModelFile> = Vec::new();
    let mut seen = HashSet::new();
    let mut current = location.clone();
    let mut builtin = None;
    loop {
        if chain.len() >= MAX_PARENT_DEPTH || !seen.insert(current.clone()) {
            return Err(format!(
                "parent chain of {location} is circular or too deep at {current}"
            ));
        }
        if current.namespace == "minecraft" {
            match current.path.as_str() {
                "builtin/generated" => builtin = Some(BuiltinKind::Generated),
                "builtin/entity" => builtin = Some(BuiltinKind::Entity),
                _ => {}
            }
            if builtin.is_some() {
                break;
            }
        }
        let file = load(&current).map_err(|e| {
            if current == *location {
                e
            } else {
                format!("parent {current}: {e}")
            }
        })?;
        let parent = file.parent.clone();
        chain.push(file);
        match parent {
            Some(p) => current = ResourceLocation::parse(&p),
            None => break,
        }
    }

    let mut resolved = ResolvedModel {
        builtin,
        ..ResolvedModel::default()
    };
    resolved.elements = chain
        .iter()
        .find_map(|m| m.elements.clone())
        .unwrap_or_default();
    resolved.ambient_occlusion = chain
        .iter()
        .find_map(|m| m.ambientocclusion)
        .unwrap_or(true);
    for model in chain.iter().rev() {
        for (key, value) in &model.textures {
            let texture = match value {
                Value::String(s) => Some(s.clone()),
                Value::Object(o) => o.get("sprite").and_then(Value::as_str).map(str::to_owned),
                _ => None,
            };
            if let Some(t) = texture {
                resolved.textures.insert(key.clone(), t);
            }
        }
        resolved
            .display
            .extend(model.display.iter().map(|(k, v)| (k.clone(), *v)));
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn loader(
        files: &[(&str, &str)],
    ) -> impl FnMut(&ResourceLocation) -> Result<ModelFile, String> {
        let map: HashMap<ResourceLocation, String> = files
            .iter()
            .map(|(k, v)| (ResourceLocation::parse(k), (*v).to_owned()))
            .collect();
        move |loc| {
            map.get(loc)
                .ok_or_else(|| "not found".to_owned())
                .and_then(|s| ModelFile::parse(s.as_bytes()))
        }
    }

    #[test]
    fn parent_chain_merges_textures_and_inherits_elements() {
        let mut load = loader(&[
            (
                "block/block",
                r##"{"ambientocclusion": false, "display": {"gui": {"rotation": [30, 225, 0], "scale": [0.6, 0.6, 0.6]}}, "textures": {"particle": "#all"}}"##,
            ),
            (
                "block/cube_all",
                r##"{"parent": "block/block", "textures": {"all": "#base"}, "elements": [{"from": [0,0,0], "to": [16,16,16], "faces": {"up": {"texture": "#all"}}}]}"##,
            ),
            (
                "custom:block/x",
                r##"{"parent": "minecraft:block/cube_all", "textures": {"base": "custom:block/x_tex", "all": "#base"}}"##,
            ),
        ]);
        let m = resolve(&ResourceLocation::parse("custom:block/x"), &mut load).unwrap();
        assert_eq!(m.elements.len(), 1);
        assert!(!m.ambient_occlusion);
        assert_eq!(
            m.resolve_texture("#particle").unwrap(),
            ResourceLocation::parse("custom:block/x_tex")
        );
        assert_eq!(m.display["gui"].scale, [0.6, 0.6, 0.6]);
        assert_eq!(m.display["gui"].translation, [0.0; 3]);
        assert!(m.resolve_texture("#nope").is_err());
    }

    #[test]
    fn detects_builtins_cycles_and_missing_parents() {
        let mut load = loader(&[
            ("item/generated", r#"{"parent": "builtin/generated"}"#),
            (
                "item/stick",
                r#"{"parent": "item/generated", "textures": {"layer0": "item/stick"}}"#,
            ),
            ("block/chest", r#"{"parent": "builtin/entity"}"#),
            ("block/a", r#"{"parent": "block/b"}"#),
            (
                "block/b",
                r##"{"parent": "block/a", "textures": {"x": "#y", "y": "#x"}}"##,
            ),
            ("block/orphan", r#"{"parent": "block/gone"}"#),
        ]);
        assert_eq!(
            resolve(&ResourceLocation::parse("item/stick"), &mut load)
                .unwrap()
                .builtin,
            Some(BuiltinKind::Generated)
        );
        assert_eq!(
            resolve(&ResourceLocation::parse("block/chest"), &mut load)
                .unwrap()
                .builtin,
            Some(BuiltinKind::Entity)
        );
        assert!(
            resolve(&ResourceLocation::parse("block/a"), &mut load)
                .unwrap_err()
                .contains("circular")
        );
        assert!(
            resolve(&ResourceLocation::parse("block/orphan"), &mut load)
                .unwrap_err()
                .contains("block/gone")
        );
        let looped = ResolvedModel {
            textures: [
                ("x".to_owned(), "#y".to_owned()),
                ("y".to_owned(), "#x".to_owned()),
            ]
            .into(),
            ..ResolvedModel::default()
        };
        assert!(
            looped
                .resolve_texture("#x")
                .unwrap_err()
                .contains("circular")
        );
    }
}
