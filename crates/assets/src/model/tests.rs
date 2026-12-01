use super::*;
use crate::pack::PackKind;
use crate::source::MemorySource;

fn png(rgba: [u8; 4]) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(16, 16, image::Rgba(rgba));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

const CUBE: &str = r##"{"parent": "block/block", "elements": [{"from": [0,0,0], "to": [16,16,16], "faces": {
    "down": {"texture": "#down", "cullface": "down"}, "up": {"texture": "#up", "cullface": "up", "tintindex": 0},
    "north": {"texture": "#north", "cullface": "north"}, "south": {"texture": "#south", "cullface": "south"},
    "west": {"texture": "#west", "cullface": "west"}, "east": {"texture": "#east", "cullface": "east"}}}]}"##;

fn pack() -> MemorySource {
    let m = |name: &str| format!("assets/minecraft/models/block/{name}.json");
    let b = |name: &str| format!("assets/minecraft/blockstates/{name}.json");
    let t = |name: &str| format!("assets/minecraft/textures/block/{name}.png");
    MemorySource::new("vanilla")
        .with(&m("block"), r#"{"display": {"gui": {"rotation": [30, 225, 0]}}}"#)
        .with(&m("cube"), CUBE)
        .with(&m("cube_all"), r##"{"parent": "block/cube", "textures": {"particle": "#all", "down": "#all", "up": "#all", "north": "#all", "south": "#all", "west": "#all", "east": "#all"}}"##)
        .with(&m("stone"), r#"{"parent": "block/cube_all", "textures": {"all": "block/stone"}}"#)
        .with(&m("dirt"), r#"{"parent": "block/cube_all", "textures": {"all": "block/dirt"}}"#)
        .with(&m("glass"), r#"{"parent": "block/cube_all", "textures": {"all": "block/glass"}}"#)
        .with(&m("holey"), r#"{"parent": "block/cube_all", "textures": {"all": "block/holey"}}"#)
        .with(&m("broken_tex"), r#"{"parent": "block/cube_all", "textures": {"all": "block/does_not_exist"}}"#)
        .with(
            &m("slab"),
            r##"{"textures": {"t": "block/stone"}, "elements": [{"from": [0,0,0], "to": [16,8,16], "faces": {
                "down": {"texture": "#t", "cullface": "down"}, "up": {"texture": "#t"},
                "north": {"texture": "#t", "cullface": "north"}, "south": {"texture": "#t", "cullface": "south"},
                "west": {"texture": "#t", "cullface": "west"}, "east": {"texture": "#t", "cullface": "east"}}}]}"##,
        )
        .with(
            &m("half_west"),
            r##"{"textures": {"t": "block/stone"}, "elements": [{"from": [0,0,0], "to": [8,16,16], "faces": {
                "up": {"texture": "#t"}, "west": {"texture": "#t", "cullface": "west"}}}]}"##,
        )
        .with(
            &m("cross"),
            r##"{"ambientocclusion": false, "textures": {"t": "block/stone"}, "elements": [{"from": [0,0,8], "to": [16,16,8], "shade": false,
                "rotation": {"origin": [8,8,8], "axis": "y", "angle": 45}, "faces": {"north": {"texture": "#t", "uv": [0,0,16,16], "rotation": 90}}}]}"##,
        )
        .with(
            &m("modern"),
            r#"{"textures": {"all": "block/stone", "particle": "minecraft:missingno"}, "elements": [{"from": [0,0,0], "to": [16,16,16],
                "rotation": {"x": 90, "origin": [8,8,8]}, "faces": {"north": {"texture": "all"}}}]}"#,
        )
        .with(&b("modern"), r#"{"variants": {"": {"model": "block/modern"}}}"#)
        .with(&b("stone"), r#"{"variants": {"": {"model": "block/stone"}}}"#)
        .with(&b("glass"), r#"{"variants": {"": {"model": "block/glass"}}}"#)
        .with(&b("holey"), r#"{"variants": {"": {"model": "block/holey"}}}"#)
        .with(&b("broken"), r#"{"variants": {"": {"model": "block/broken_tex"}}}"#)
        .with(&b("ghost"), r#"{"variants": {"": {"model": "block/no_such_model"}}}"#)
        .with(&b("cross"), r#"{"variants": {"": {"model": "block/cross"}}}"#)
        .with(&b("stone_slab"), r#"{"variants": {"type=bottom": {"model": "block/slab"}, "type=top": {"model": "block/slab", "x": 180}}}"#)
        .with(
            &b("half"),
            r#"{"variants": {"facing=west": {"model": "block/half_west"}, "facing=north": {"model": "block/half_west", "y": 90}, "facing=north_lock": {"model": "block/half_west", "y": 90, "uvlock": true}}}"#,
        )
        .with(&b("mixed"), r#"{"variants": {"": [{"model": "block/stone", "weight": 3}, {"model": "block/dirt"}]}}"#)
        .with(
            &b("fence"),
            r#"{"multipart": [{"apply": {"model": "block/slab"}}, {"when": {"OR": [{"north": "true"}, {"south": "true"}]}, "apply": [{"model": "block/stone"}, {"model": "block/dirt"}]}]}"#,
        )
        .with("assets/minecraft/models/item/generated.json", r#"{"parent": "builtin/generated", "display": {"ground": {"scale": [0.5, 0.5, 0.5]}}}"#)
        .with("assets/minecraft/models/item/gem.json", r#"{"parent": "item/generated", "textures": {"layer0": "item/gem", "layer1": "item/gem_overlay"}}"#)
        .with("assets/minecraft/textures/item/gem.png", {
            let mut img = image::RgbaImage::new(16, 16);
            for (x, y) in [(7, 7), (8, 7), (7, 8), (8, 8)] {
                img.put_pixel(x, y, image::Rgba([200, 0, 0, 255]));
            }
            let mut out = std::io::Cursor::new(Vec::new());
            img.write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        })
        .with("assets/minecraft/textures/item/gem_overlay.png", png([9, 9, 9, 255]))
        .with(&t("stone"), png([100, 100, 100, 255]))
        .with(&t("dirt"), png([120, 80, 40, 255]))
        .with(&t("glass"), png([255, 255, 255, 255]))
        .with(&t("holey"), {
            let mut img = image::RgbaImage::from_pixel(16, 16, image::Rgba([0, 0, 0, 255]));
            img.put_pixel(3, 3, image::Rgba([0, 0, 0, 0]));
            let mut out = std::io::Cursor::new(Vec::new());
            img.write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        })
}

fn models() -> BlockModels {
    let mut stack = PackStack::new(46);
    stack.push(Box::new(pack()), PackKind::Vanilla);
    BlockModels::load(stack).unwrap()
}

fn state<'a>(name: &'a str, properties: &'a [(String, String)]) -> BlockStateRef<'a> {
    BlockStateRef { name, properties }
}

fn props(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn only_model(models: &BlockModels, name: &str, p: &[(String, String)]) -> BakedModel {
    let block = models.block_model(state(name, p));
    let selected = block.select([0, 0, 0]);
    assert_eq!(selected.len(), 1);
    selected[0].clone()
}

fn approx(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
}

fn quad_facing(model: &BakedModel, dir: Direction) -> &BakedQuad {
    model
        .quads
        .iter()
        .find(|q| approx(q.normal, dir.normal()))
        .unwrap()
}

#[test]
fn parent_chain_and_texture_refs_resolve_to_sprites() {
    let models = models();
    let stone = only_model(&models, "minecraft:stone", &[]);
    let sprite = models
        .atlas()
        .lookup(&ResourceLocation::parse("block/stone"))
        .unwrap();
    assert_eq!(stone.quads.len(), 6);
    assert!(stone.quads.iter().all(|q| q.sprite == sprite));
    assert_eq!(stone.particle, sprite);
    assert!(stone.display.contains_key("gui"));
    assert_eq!(quad_facing(&stone, Direction::Up).tint_index, Some(0));
    assert_eq!(quad_facing(&stone, Direction::Down).tint_index, None);
    // UVs land inside the sprite's atlas rectangle, default UVs cover the whole sprite.
    let s = models.atlas().sprite(sprite);
    let up = quad_facing(&stone, Direction::Up);
    assert_eq!(up.uvs[0], [s.uv[0], s.uv[1]]);
    assert_eq!(up.uvs[2], [s.uv[2], s.uv[3]]);
    assert!(
        models.diagnostics().is_empty()
            || models
                .diagnostics()
                .iter()
                .all(|d| !d.subject.contains("stone"))
    );
}

#[test]
fn full_faces_detect_stone_and_bottom_slab() {
    let models = models();
    let all = Direction::ALL.iter().fold(0, |m, d| m | d.bit());
    assert_eq!(models.block_model(state("stone", &[])).full_faces(), all);
    let bottom = models.block_model(state("stone_slab", &props(&[("type", "bottom")])));
    assert_eq!(bottom.full_faces(), Direction::Down.bit());
    let top = models.block_model(state("stone_slab", &props(&[("type", "top")])));
    assert_eq!(
        top.full_faces(),
        Direction::Up.bit(),
        "x=180 flips the slab"
    );
    assert_eq!(
        models.block_model(state("glass", &[])).full_faces(),
        0,
        "non-opaque blocks never occlude"
    );
}

#[test]
fn element_rotation_is_applied_around_origin() {
    let models = models();
    let cross = only_model(&models, "cross", &[]);
    assert!(!cross.ambient_occlusion);
    let quad = &cross.quads[0];
    assert!(!quad.shade);
    // North face corner (16,16,8) rotated 45° about Y around (8,8,8).
    let d = 8.0 * std::f32::consts::FRAC_1_SQRT_2;
    assert!(
        approx(quad.positions[0], [(8.0 + d) / 16.0, 1.0, (8.0 - d) / 16.0]),
        "{:?}",
        quad.positions[0]
    );
    let n = std::f32::consts::FRAC_1_SQRT_2;
    assert!(approx(quad.normal, [-n, 0.0, -n]), "{:?}", quad.normal);
    // Face rotation 90 shifts the UV corners by one vertex.
    let s = models.atlas().sprite(quad.sprite);
    assert_eq!(quad.uvs[0], [s.uv[0], s.uv[3]]);
    assert_eq!(cross.full_faces, 0);
}

#[test]
fn variant_rotation_moves_geometry_and_cullfaces() {
    let models = models();
    let rotated = only_model(&models, "half", &props(&[("facing", "north")]));
    let side = rotated
        .quads
        .iter()
        .find(|q| q.cull_face.is_some())
        .unwrap();
    assert_eq!(
        side.cull_face,
        Some(Direction::North),
        "west rotated by y=90 faces north"
    );
    assert!(approx(side.normal, Direction::North.normal()));
    assert!(side.positions.iter().all(|p| p[2].abs() < 1e-5));
}

#[test]
fn uvlock_keeps_top_texture_world_aligned_on_y90() {
    let models = models();
    let s = models
        .atlas()
        .sprite(
            models
                .atlas()
                .lookup(&ResourceLocation::parse("block/stone"))
                .unwrap(),
        )
        .clone();
    let span = |q: &BakedQuad| {
        let us: Vec<f32> = q.uvs.iter().map(|uv| uv[0]).collect();
        let vs: Vec<f32> = q.uvs.iter().map(|uv| uv[1]).collect();
        let range = |v: &[f32]| {
            v.iter().copied().fold(f32::MIN, f32::max) - v.iter().copied().fold(f32::MAX, f32::min)
        };
        (
            range(&us) / (s.uv[2] - s.uv[0]),
            range(&vs) / (s.uv[3] - s.uv[1]),
        )
    };
    // Geometry is the north half (x 0..16, z 0..8) in both cases.
    let plain = only_model(&models, "half", &props(&[("facing", "north")]));
    let locked = only_model(&models, "half", &props(&[("facing", "north_lock")]));
    let (pu, pv) = span(quad_facing(&plain, Direction::Up));
    let (lu, lv) = span(quad_facing(&locked, Direction::Up));
    assert!(
        (pu - 0.5).abs() < 1e-4 && (pv - 1.0).abs() < 1e-4,
        "texture rotates with the model: {pu} {pv}"
    );
    assert!(
        (lu - 1.0).abs() < 1e-4 && (lv - 0.5).abs() < 1e-4,
        "uvlock maps x→u, z→v: {lu} {lv}"
    );
    let up = quad_facing(&locked, Direction::Up);
    for (p, uv) in up.positions.iter().zip(&up.uvs) {
        assert!((uv[0] - s.map_uv(p[0] * 16.0, p[2] * 16.0)[0]).abs() < 1e-5);
        assert!((uv[1] - s.map_uv(p[0] * 16.0, p[2] * 16.0)[1]).abs() < 1e-5);
    }
}

#[test]
fn weighted_selection_is_deterministic_per_position() {
    let models = models();
    let block = models.block_model(state("mixed", &[]));
    let stone = models
        .atlas()
        .lookup(&ResourceLocation::parse("block/stone"))
        .unwrap();
    let mut stone_count = 0;
    for x in -50..50 {
        let pos = [x, 64, x * 7];
        let first = block.select(pos)[0].quads[0].sprite;
        assert_eq!(first, block.select(pos)[0].quads[0].sprite);
        if first == stone {
            stone_count += 1;
        }
    }
    assert!(
        (55..95).contains(&stone_count),
        "weight 3:1 should favour stone, got {stone_count}/100"
    );
}

#[test]
fn multipart_selects_matching_cases() {
    let models = models();
    assert_eq!(
        models
            .block_model(state(
                "fence",
                &props(&[("north", "false"), ("south", "false")])
            ))
            .select([1, 2, 3])
            .len(),
        1
    );
    let both = models.block_model(state(
        "fence",
        &props(&[("north", "false"), ("south", "true")]),
    ));
    assert_eq!(both.select([1, 2, 3]).len(), 2);
    assert_eq!(both.select([1, 2, 3]), both.select([1, 2, 3]));
}

#[test]
fn missing_content_uses_placeholder_and_reports() {
    let models = models();
    for name in ["ghost", "unknown_block"] {
        let m = only_model(&models, name, &[]);
        assert!(m.quads.iter().all(|q| q.sprite == SpriteId::MISSING));
        assert_eq!(m.quads.len(), 6);
    }
    let broken = only_model(&models, "broken", &[]);
    assert!(broken.quads.iter().all(|q| q.sprite == SpriteId::MISSING));
    let unmatched = only_model(&models, "stone_slab", &props(&[("type", "double")]));
    assert_eq!(unmatched.quads[0].sprite, SpriteId::MISSING);
    let diags = models.diagnostics();
    for needle in [
        "no_such_model",
        "unknown_block",
        "does_not_exist",
        "no variant matches",
    ] {
        assert!(
            diags
                .iter()
                .any(|d| d.subject.contains(needle) || d.message.contains(needle)),
            "{needle}: {diags:#?}"
        );
    }
    assert!(models.block_model(state("air", &[])).is_empty());
}

#[test]
fn render_layers_and_state_cache() {
    let models = models();
    assert_eq!(
        models.block_model(state("glass", &[])).render_layer(),
        RenderLayer::Cutout
    );
    assert_eq!(
        models.block_model(state("holey", &[])).render_layer(),
        RenderLayer::Cutout
    );
    assert_eq!(
        models.block_model(state("stone", &[])).render_layer(),
        RenderLayer::Opaque
    );
    let a = models.block_model(state(
        "fence",
        &props(&[("north", "true"), ("south", "false")]),
    ));
    let b = models.block_model(state(
        "minecraft:fence",
        &props(&[("south", "false"), ("north", "true")]),
    ));
    assert!(Arc::ptr_eq(&a, &b));
}

#[test]
fn generated_items_are_extruded_per_layer() {
    let models = models();
    let gem = models.item_model(&ResourceLocation::parse("item/gem"));
    assert_eq!(gem.builtin, Some(BuiltinKind::Generated));
    assert_eq!(gem.display["ground"].scale, [0.5; 3]);
    let layer = |i| {
        gem.quads
            .iter()
            .filter(move |q| q.tint_index == Some(i))
            .collect::<Vec<_>>()
    };
    // Front + back + one merged edge run per side of the 2×2 opaque block.
    assert_eq!(layer(0).len(), 6);
    assert_eq!(
        layer(1).len(),
        6,
        "fully opaque overlay only has its outer border"
    );
    let top = layer(0)
        .into_iter()
        .find(|q| approx(q.normal, Direction::Up.normal()))
        .unwrap();
    for p in top.positions {
        assert!(
            (p[1] - 9.0 / 16.0).abs() < 1e-5
                && (7.0 / 16.0 - 1e-5..=9.0 / 16.0 + 1e-5).contains(&p[0])
        );
        assert!((7.5 / 16.0 - 1e-5..=8.5 / 16.0 + 1e-5).contains(&p[2]));
    }
    let front = gem
        .quads
        .iter()
        .find(|q| approx(q.normal, Direction::South.normal()))
        .unwrap();
    assert!(
        front
            .positions
            .iter()
            .all(|p| (p[2] - 8.5 / 16.0).abs() < 1e-5)
    );
    let missing = models.item_model(&ResourceLocation::parse("item/nothing"));
    assert!(missing.quads.iter().all(|q| q.sprite == SpriteId::MISSING));
}

#[test]
fn modern_model_syntax_is_supported() {
    // 25w46a+ multi-axis rotation, `#`-less face texture names, explicit missingno particle.
    let models = models();
    let modern = only_model(&models, "modern", &[]);
    assert!(
        approx(modern.quads[0].normal, Direction::Up.normal()),
        "{:?}",
        modern.quads[0].normal
    );
    assert_eq!(
        modern.quads[0].sprite,
        models
            .atlas()
            .lookup(&ResourceLocation::parse("block/stone"))
            .unwrap()
    );
    assert_eq!(modern.particle, SpriteId::MISSING);
    assert!(
        models
            .diagnostics()
            .iter()
            .all(|d| !d.subject.contains("modern")),
        "{:#?}",
        models.diagnostics()
    );
}

#[test]
fn fluid_and_extra_sprites_are_stitched() {
    let src = pack()
        .with(
            "assets/minecraft/textures/block/water_still.png",
            png([0, 0, 255, 200]),
        )
        .with(
            "assets/minecraft/textures/block/lava_flow.png",
            png([255, 80, 0, 255]),
        )
        .with(
            "assets/minecraft/textures/block/fire_0.png",
            png([255, 200, 0, 255]),
        );
    let mut stack = PackStack::new(46);
    stack.push(Box::new(src), PackKind::Vanilla);
    let models = BlockModels::load_with(stack, &["block/fire_0", "block/not_there"]).unwrap();
    let atlas = models.atlas();
    for present in ["block/water_still", "block/lava_flow", "block/fire_0"] {
        assert!(
            atlas.lookup(&ResourceLocation::parse(present)).is_some(),
            "{present}"
        );
    }
    assert!(
        atlas
            .lookup(&ResourceLocation::parse("block/water_flow"))
            .is_none()
    );
    let diags = models.diagnostics();
    assert!(diags.iter().any(|d| d.subject.contains("not_there")));
    assert!(
        !diags.iter().any(|d| d.subject.contains("water_flow")),
        "absent fluid sprites are not errors"
    );
}
