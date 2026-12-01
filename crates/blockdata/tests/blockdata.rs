use blockdata::{
    BlockTable, Fluid, Mirror, Rotation, available_versions, data_version_for_minecraft_version,
    minecraft_version_for_data_version, mirror, rotate,
};

type State = Vec<(String, String)>;

fn state(pairs: &[(&str, &str)]) -> State {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn get<'a>(props: &'a State, key: &str) -> &'a str {
    props
        .iter()
        .find(|(k, _)| k == key)
        .map_or("<missing>", |(_, v)| v.as_str())
}

fn all_tables() -> Vec<&'static BlockTable> {
    available_versions()
        .filter_map(|(_, dv)| BlockTable::try_for_data_version(dv).ok())
        .collect()
}

const NO_PROPS: &[(&str, &str)] = &[];

#[test]
fn every_embedded_table_decodes() {
    let tables = all_tables();
    assert_eq!(tables.len(), available_versions().count());
    assert!(tables.len() >= 5);
    for table in tables {
        assert!(
            table.block("stone").is_some(),
            "{}",
            table.minecraft_version()
        );
    }
}

#[test]
fn data_version_selects_nearest_older_table() {
    assert_eq!(
        BlockTable::for_data_version(1631).minecraft_version(),
        "1.13.2"
    );
    // 1.13 (1519) predates the oldest table, so the oldest table is used.
    assert_eq!(
        BlockTable::for_data_version(1519).minecraft_version(),
        "1.13.2"
    );
    // 1.17.1 (2730) -> 1.16.5; 1.19.4 (3337) -> 1.18.2; 1.20.4 exactly.
    assert_eq!(
        BlockTable::for_data_version(2730).minecraft_version(),
        "1.16.5"
    );
    assert_eq!(
        BlockTable::for_data_version(3337).minecraft_version(),
        "1.18.2"
    );
    assert_eq!(
        BlockTable::for_data_version(3700).minecraft_version(),
        "1.20.4"
    );
    let latest = BlockTable::latest().minecraft_version();
    assert_eq!(
        BlockTable::for_data_version(i32::MAX).minecraft_version(),
        latest
    );
    // Pre-flattening and nonsense numbers fall back to the latest table.
    assert_eq!(
        BlockTable::for_data_version(1343).minecraft_version(),
        latest
    );
    assert_eq!(BlockTable::for_data_version(-5).minecraft_version(), latest);
}

#[test]
fn release_mapping() {
    assert_eq!(data_version_for_minecraft_version("1.20.4"), Some(3700));
    assert_eq!(minecraft_version_for_data_version(3700), Some("1.20.4"));
    assert_eq!(minecraft_version_for_data_version(3701), Some("1.20.4"));
    assert_eq!(minecraft_version_for_data_version(1000), None);
}

#[test]
fn block_lookup() {
    let table = BlockTable::for_data_version(3700);
    let stone = table.block("minecraft:stone").unwrap();
    assert_eq!(stone.properties().count(), 0);
    assert_eq!(table.light_opacity("stone"), 15);
    assert!(!table.is_transparent("stone"));
    assert_eq!(table.item_for_block("stone"), Some("stone"));

    let stairs = table.block("oak_stairs").unwrap();
    assert_eq!(
        stairs.default_state(),
        state(&[
            ("facing", "north"),
            ("half", "bottom"),
            ("shape", "straight"),
            ("waterlogged", "false")
        ])
    );
    let facing = stairs.property("facing").unwrap();
    assert_eq!(facing.values, ["north", "south", "west", "east"]);
    assert_eq!(stairs.state_count(), 80);
    let default_id = stairs.state_id(NO_PROPS).unwrap();
    assert_eq!(stairs.state_id(&stairs.default_state()), Some(default_id));
    assert_eq!(stairs.state_id(&[("facing", "sideways")]), None);
}

#[test]
fn light_and_fluids() {
    let table = BlockTable::latest();
    assert_eq!(table.light_emission("glowstone", NO_PROPS), 15);
    assert_eq!(table.light_emission("stone", NO_PROPS), 0);
    assert_eq!(
        table.light_emission("redstone_lamp", &[("lit", "true")]),
        15
    );
    assert_eq!(
        table.light_emission("redstone_lamp", &[("lit", "false")]),
        0
    );
    assert_eq!(
        table.light_emission("furnace", &[("facing", "north"), ("lit", "true")]),
        13
    );
    assert_eq!(
        table.light_emission("light", &[("level", "7"), ("waterlogged", "false")]),
        7
    );
    let candles = [("candles", "4"), ("lit", "true"), ("waterlogged", "false")];
    assert_eq!(table.light_emission("candle", &candles), 12);
    let pickles = [("pickles", "4"), ("waterlogged", "true")];
    assert_eq!(table.light_emission("sea_pickle", &pickles), 15);
    let dry_pickles = [("pickles", "4"), ("waterlogged", "false")];
    assert_eq!(table.light_emission("sea_pickle", &dry_pickles), 0);

    assert!(table.is_fluid("water"));
    assert!(table.is_fluid("lava"));
    assert!(!table.is_fluid("stone"));
    assert_eq!(table.fluid("water", &[("level", "0")]), Some(Fluid::Water));
    assert_eq!(table.fluid("lava", &[("level", "0")]), Some(Fluid::Lava));
    assert!(!table.is_waterlogged("water", &[("level", "0")]));
    assert!(table.is_waterlogged("kelp", &[("age", "3")]));

    let wet_stairs = state(&[
        ("facing", "east"),
        ("half", "bottom"),
        ("shape", "straight"),
        ("waterlogged", "true"),
    ]);
    assert!(table.is_waterlogged("oak_stairs", &wet_stairs));
    assert_eq!(table.fluid("oak_stairs", &wet_stairs), Some(Fluid::Water));
    let dry_stairs = state(&[("waterlogged", "false")]);
    assert!(!table.is_waterlogged("oak_stairs", &dry_stairs));
    assert_eq!(table.fluid("oak_stairs", &dry_stairs), None);
}

#[test]
fn unknown_blocks_have_safe_defaults() {
    let table = BlockTable::latest();
    for name in ["mod:thing", "not_a_block", ""] {
        assert!(table.block(name).is_none());
        assert_eq!(table.light_emission(name, NO_PROPS), 0);
        assert_eq!(table.light_opacity(name), 15);
        assert!(!table.is_transparent(name));
        assert!(!table.is_fluid(name));
        assert_eq!(table.item_for_block(name), None);
        assert_eq!(table.material_count(name, NO_PROPS), None);
    }
}

#[test]
fn block_to_item_mapping() {
    for table in all_tables() {
        let v = table.minecraft_version();
        let item = |block: &str| table.item_for_block(block);
        assert_eq!(item("wall_torch"), Some("torch"), "{v}");
        assert_eq!(item("redstone_wire"), Some("redstone"), "{v}");
        assert_eq!(item("redstone_wall_torch"), Some("redstone_torch"), "{v}");
        assert_eq!(item("skeleton_wall_skull"), Some("skeleton_skull"), "{v}");
        assert_eq!(item("carrots"), Some("carrot"), "{v}");
        assert_eq!(item("wheat"), Some("wheat_seeds"), "{v}");
        assert_eq!(item("water"), None, "{v}");
        assert_eq!(item("air"), None, "{v}");
        assert_eq!(item("piston_head"), None, "{v}");
    }
    let latest = BlockTable::latest();
    assert_eq!(latest.item_for_block("oak_wall_sign"), Some("oak_sign"));
    assert_eq!(
        latest.item_for_block("white_wall_banner"),
        Some("white_banner")
    );
    assert_eq!(latest.item_for_block("water_cauldron"), Some("cauldron"));
}

#[test]
fn material_counts() {
    let t = BlockTable::latest();
    let count = |name: &str, props: &[(&str, &str)]| t.material_count(name, props);
    assert_eq!(
        count("oak_slab", &[("type", "double")]),
        Some(("oak_slab", 2))
    );
    assert_eq!(count("oak_slab", &[("type", "top")]), Some(("oak_slab", 1)));
    assert_eq!(
        count("oak_door", &[("half", "lower")]),
        Some(("oak_door", 1))
    );
    assert_eq!(count("oak_door", &[("half", "upper")]), None);
    assert_eq!(count("red_bed", &[("part", "head")]), Some(("red_bed", 1)));
    assert_eq!(count("red_bed", &[("part", "foot")]), None);
    assert_eq!(count("sunflower", &[("half", "upper")]), None);
    assert_eq!(count("candle", &[("candles", "3")]), Some(("candle", 3)));
    assert_eq!(count("snow", &[("layers", "5")]), Some(("snow", 5)));
    assert_eq!(count("water", &[("level", "0")]), None);
    assert_eq!(
        t.materials("potted_red_tulip", NO_PROPS),
        [("flower_pot", 1), ("red_tulip", 1)]
    );
    assert_eq!(
        t.materials("red_candle_cake", &[("lit", "false")]),
        [("cake", 1), ("red_candle", 1)]
    );
}

#[test]
fn rotate_specific_cases() {
    let shape = |name: &str, value: &str, rotation| {
        let r = rotate(name, &state(&[("shape", value)]), rotation);
        get(&r.properties, "shape").to_owned()
    };
    let stairs = state(&[
        ("facing", "east"),
        ("half", "bottom"),
        ("shape", "inner_left"),
        ("waterlogged", "false"),
    ]);
    let r = rotate("oak_stairs", &stairs, Rotation::Cw90);
    assert!(!r.unknown);
    assert_eq!(get(&r.properties, "facing"), "south");
    assert_eq!(get(&r.properties, "shape"), "inner_left");

    assert_eq!(shape("rail", "north_east", Rotation::Cw90), "south_east");
    assert_eq!(shape("rail", "north_east", Rotation::Ccw90), "north_west");
    assert_eq!(shape("rail", "east_west", Rotation::Ccw90), "north_south");
    assert_eq!(
        shape("powered_rail", "ascending_north", Rotation::Cw90),
        "ascending_east"
    );

    let fence = state(&[
        ("east", "true"),
        ("north", "true"),
        ("south", "false"),
        ("waterlogged", "false"),
        ("west", "false"),
    ]);
    let r = rotate("oak_fence", &fence, Rotation::Cw90);
    let expected = state(&[
        ("east", "true"),
        ("north", "false"),
        ("south", "true"),
        ("waterlogged", "false"),
        ("west", "false"),
    ]);
    assert_eq!(r.properties, expected);

    let wire = state(&[
        ("east", "side"),
        ("north", "up"),
        ("power", "3"),
        ("south", "none"),
        ("west", "none"),
    ]);
    let r = rotate("redstone_wire", &wire, Rotation::Cw180);
    assert_eq!(get(&r.properties, "south"), "up");
    assert_eq!(get(&r.properties, "west"), "side");

    let sign = state(&[("rotation", "15"), ("waterlogged", "false")]);
    let r = rotate("oak_sign", &sign, Rotation::Cw90);
    assert_eq!(get(&r.properties, "rotation"), "3");
    let r = rotate("oak_log", &state(&[("axis", "x")]), Rotation::Cw90);
    assert_eq!(get(&r.properties, "axis"), "z");
    let hopper = state(&[("enabled", "true"), ("facing", "down")]);
    assert_eq!(rotate("hopper", &hopper, Rotation::Cw90).properties, hopper);
    let orientation = |value: &str| {
        let r = rotate("jigsaw", &state(&[("orientation", value)]), Rotation::Cw90);
        get(&r.properties, "orientation").to_owned()
    };
    assert_eq!(orientation("north_up"), "east_up");
    assert_eq!(orientation("down_west"), "down_north");
}

#[test]
fn mirror_specific_cases() {
    let rail = state(&[("shape", "north_east")]);
    let m = mirror("rail", &rail, Mirror::LeftRight);
    assert_eq!(get(&m.properties, "shape"), "south_east");
    let m = mirror("rail", &rail, Mirror::FrontBack);
    assert_eq!(get(&m.properties, "shape"), "north_west");

    let stairs = state(&[
        ("facing", "north"),
        ("half", "top"),
        ("shape", "inner_left"),
        ("waterlogged", "false"),
    ]);
    let m = mirror("oak_stairs", &stairs, Mirror::LeftRight);
    assert_eq!(get(&m.properties, "facing"), "south");
    assert_eq!(get(&m.properties, "shape"), "inner_right");
    let stairs = state(&[("facing", "north"), ("shape", "outer_right")]);
    let m = mirror("oak_stairs", &stairs, Mirror::FrontBack);
    assert_eq!(get(&m.properties, "facing"), "north");
    assert_eq!(get(&m.properties, "shape"), "outer_left");

    let door = state(&[
        ("facing", "east"),
        ("half", "lower"),
        ("hinge", "left"),
        ("open", "false"),
        ("powered", "false"),
    ]);
    let m = mirror("oak_door", &door, Mirror::FrontBack);
    assert_eq!(get(&m.properties, "facing"), "west");
    assert_eq!(get(&m.properties, "hinge"), "right");
    let r = rotate("oak_door", &door, Rotation::Cw90);
    assert_eq!(get(&r.properties, "hinge"), "left");

    let chest = state(&[
        ("facing", "north"),
        ("type", "left"),
        ("waterlogged", "false"),
    ]);
    let m = mirror("chest", &chest, Mirror::LeftRight);
    assert_eq!(get(&m.properties, "type"), "right");

    let sign_rotation = |value: &str, m| {
        let r = mirror("oak_sign", &state(&[("rotation", value)]), m);
        get(&r.properties, "rotation").to_owned()
    };
    assert_eq!(sign_rotation("0", Mirror::LeftRight), "8");
    assert_eq!(sign_rotation("0", Mirror::FrontBack), "0");
    assert_eq!(sign_rotation("4", Mirror::FrontBack), "12");

    let lichen = state(&[
        ("down", "true"),
        ("east", "true"),
        ("north", "false"),
        ("south", "false"),
        ("up", "false"),
        ("waterlogged", "false"),
        ("west", "false"),
    ]);
    let m = mirror("glow_lichen", &lichen, Mirror::FrontBack);
    assert_eq!(get(&m.properties, "west"), "true");
    assert_eq!(get(&m.properties, "east"), "false");
    assert_eq!(get(&m.properties, "down"), "true");
}

#[test]
fn unknown_properties_are_kept_and_reported() {
    let props = state(&[("facing", "north"), ("mystery", "42")]);
    let r = rotate("mod:widget", &props, Rotation::Cw90);
    assert!(r.unknown);
    assert_eq!(
        r.properties,
        state(&[("facing", "east"), ("mystery", "42")])
    );
    let bad = state(&[("facing", "sideways")]);
    let r = mirror("oak_stairs", &bad, Mirror::LeftRight);
    assert!(r.unknown);
    assert_eq!(r.properties, bad);
    let partial = state(&[("north", "true")]);
    assert!(rotate("x", &partial, Rotation::Cw90).unknown);
}

/// Every state of every block in every embedded table: all properties are understood, results are
/// valid states, four quarter turns and double mirrors are identities, and rotations compose.
#[test]
fn transforms_are_consistent_over_all_states() {
    for table in all_tables() {
        let v = table.minecraft_version();
        for block in table.blocks() {
            let name = block.name();
            for s in block.all_states() {
                let cw = rotate(name, &s, Rotation::Cw90);
                assert!(!cw.unknown, "{v} {name} {s:?}");
                assert!(block.state_id(&cw.properties).is_some(), "{name} {cw:?}");
                let mut turned = s.clone();
                for _ in 0..4 {
                    turned = rotate(name, &turned, Rotation::Cw90).properties;
                }
                assert_eq!(turned, s, "{name}");
                let half = rotate(name, &cw.properties, Rotation::Cw90).properties;
                assert_eq!(half, rotate(name, &s, Rotation::Cw180).properties, "{name}");
                let back = rotate(name, &cw.properties, Rotation::Ccw90).properties;
                assert_eq!(back, s, "{name}");
                for m in [Mirror::LeftRight, Mirror::FrontBack] {
                    let once = mirror(name, &s, m);
                    assert!(!once.unknown, "{v} {name} {s:?}");
                    assert!(
                        block.state_id(&once.properties).is_some(),
                        "{name} {once:?}"
                    );
                    assert_eq!(mirror(name, &once.properties, m).properties, s, "{name}");
                }
            }
        }
    }
}
