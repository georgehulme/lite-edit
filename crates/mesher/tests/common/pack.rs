//! A tiny synthetic resource pack built in code (no Mojang assets), shared by the tests and the
//! `mesh_bench` example.

use std::error::Error;

use assets::model::BlockModels;
use assets::pack::{PackKind, PackStack};
use assets::source::MemorySource;

/// Encodes a 16x16 PNG; `transparent` pixels on the diagonal get alpha 0 (cutout sprites).
fn png(rgba: [u8; 4], transparent: bool) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut img = image::RgbaImage::from_pixel(16, 16, image::Rgba(rgba));
    if transparent {
        for i in 0..16 {
            img.put_pixel(i, i, image::Rgba([0, 0, 0, 0]));
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}

const CUBE: &str = r##"{"elements": [{"from": [0,0,0], "to": [16,16,16], "faces": {
    "down": {"texture": "#down", "cullface": "down"}, "up": {"texture": "#up", "cullface": "up"},
    "north": {"texture": "#north", "cullface": "north"}, "south": {"texture": "#south", "cullface": "south"},
    "west": {"texture": "#west", "cullface": "west"}, "east": {"texture": "#east", "cullface": "east"}}}]}"##;

const TINTED_CUBE: &str = r##"{"elements": [{"from": [0,0,0], "to": [16,16,16], "faces": {
    "down": {"texture": "#all", "cullface": "down", "tintindex": 0}, "up": {"texture": "#all", "cullface": "up", "tintindex": 0},
    "north": {"texture": "#all", "cullface": "north", "tintindex": 0}, "south": {"texture": "#all", "cullface": "south", "tintindex": 0},
    "west": {"texture": "#all", "cullface": "west", "tintindex": 0}, "east": {"texture": "#all", "cullface": "east", "tintindex": 0}}}]}"##;

const SLAB: &str = r##"{"textures": {"t": "block/stone"}, "elements": [{"from": [0,0,0], "to": [16,8,16], "faces": {
    "down": {"texture": "#t", "cullface": "down"}, "up": {"texture": "#t"},
    "north": {"texture": "#t", "cullface": "north"}, "south": {"texture": "#t", "cullface": "south"},
    "west": {"texture": "#t", "cullface": "west"}, "east": {"texture": "#t", "cullface": "east"}}}]}"##;

const CROSS: &str = r##"{"ambientocclusion": false, "textures": {"t": "block/torch"}, "elements": [
    {"from": [0.8,0,8], "to": [15.2,16,8], "shade": false, "rotation": {"origin": [8,8,8], "axis": "y", "angle": 45},
     "faces": {"north": {"texture": "#t"}, "south": {"texture": "#t"}}},
    {"from": [8,0,0.8], "to": [8,16,15.2], "shade": false, "rotation": {"origin": [8,8,8], "axis": "y", "angle": 45},
     "faces": {"west": {"texture": "#t"}, "east": {"texture": "#t"}}}]}"##;

/// Model that only exists so the fluid flow sprites end up in the atlas.
const FLUID_REFS: &str = r##"{"textures": {"w": "block/water_flow", "l": "block/lava_flow"}, "elements": [{"from": [0,0,0], "to": [16,16,16], "faces": {
    "down": {"texture": "#w"}, "up": {"texture": "#l"}}}]}"##;

/// Builds block models for stone, dirt, glass, stone slabs, torches, grass blocks, oak leaves,
/// water and lava.
///
/// # Errors
/// If PNG encoding or atlas stitching fails.
pub fn synthetic_models() -> Result<BlockModels, Box<dyn Error>> {
    let m = |name: &str| format!("assets/minecraft/models/block/{name}.json");
    let b = |name: &str| format!("assets/minecraft/blockstates/{name}.json");
    let t = |name: &str| format!("assets/minecraft/textures/block/{name}.png");
    let all = |tex: &str| {
        format!(
            r#"{{"parent": "block/cube", "textures": {{"particle": "block/{tex}", "down": "block/{tex}", "up": "block/{tex}", "north": "block/{tex}", "south": "block/{tex}", "west": "block/{tex}", "east": "block/{tex}"}}}}"#
        )
    };
    let single = |model: &str| format!(r#"{{"variants": {{"": {{"model": "block/{model}"}}}}}}"#);
    let source = MemorySource::new("synthetic")
        .with(&m("cube"), CUBE)
        .with(&m("stone"), all("stone"))
        .with(&m("dirt"), all("dirt"))
        .with(&m("glass"), all("glass"))
        .with(
            &m("grass_block"),
            r#"{"parent": "block/tinted", "textures": {"all": "block/grass_block_top"}}"#,
        )
        .with(&m("tinted"), TINTED_CUBE)
        .with(
            &m("oak_leaves"),
            r#"{"parent": "block/tinted", "textures": {"all": "block/oak_leaves"}}"#,
        )
        .with(&m("slab"), SLAB)
        .with(&m("torch"), CROSS)
        .with(
            &m("water"),
            r#"{"textures": {"particle": "block/water_still"}}"#,
        )
        .with(&m("lava"), r#"{"textures": {"particle": "block/lava_still"}}"#)
        .with(&m("fluid_refs"), FLUID_REFS)
        .with(&b("stone"), single("stone"))
        .with(&b("dirt"), single("dirt"))
        .with(&b("glass"), single("glass"))
        .with(
            &b("grass_block"),
            r#"{"variants": {"snowy=false": {"model": "block/grass_block"}}}"#,
        )
        .with(&b("oak_leaves"), single("oak_leaves"))
        .with(&b("torch"), single("torch"))
        .with(&b("water"), single("water"))
        .with(&b("lava"), single("lava"))
        .with(&b("fluid_refs"), single("fluid_refs"))
        .with(
            &b("stone_slab"),
            r#"{"variants": {"type=bottom": {"model": "block/slab"}, "type=top": {"model": "block/slab", "x": 180}, "type=double": {"model": "block/stone"}}}"#,
        )
        .with(&t("stone"), png([110, 110, 110, 255], false)?)
        .with(&t("dirt"), png([120, 80, 40, 255], false)?)
        .with(&t("glass"), png([220, 240, 255, 255], true)?)
        .with(&t("grass_block_top"), png([200, 200, 200, 255], false)?)
        .with(&t("oak_leaves"), png([90, 90, 90, 255], true)?)
        .with(&t("torch"), png([255, 200, 80, 255], true)?)
        .with(&t("water_still"), png([180, 180, 180, 160], false)?)
        .with(&t("water_flow"), png([170, 170, 170, 160], false)?)
        .with(&t("lava_still"), png([250, 120, 20, 255], false)?)
        .with(&t("lava_flow"), png([240, 110, 20, 255], false)?);
    let mut stack = PackStack::new(46);
    stack.push(Box::new(source), PackKind::Vanilla);
    Ok(BlockModels::load(stack)?)
}
