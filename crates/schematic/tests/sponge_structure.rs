#![cfg(test)]

mod common;

use common::{chest, compound, pig, sample_region, state};
use schematic::nbt::{self, Compression, List, Tag};
use schematic::sponge::{self, SpongeVersion};
use schematic::{
    BlockState, ExportOptions, FlattenMode, Format, Region, Schematic, SchematicError,
    flatten_regions, read_any, structure,
};

fn single_region_schematic(position: [i32; 3]) -> Schematic {
    let mut s = Schematic::new("Export me");
    "tester".clone_into(&mut s.metadata.author);
    s.data_version = Some(3700);
    // 200 states: palette indices above 127 need two-byte varints.
    s.add_region(sample_region("Main", position, [19, 7, 11], 200))
        .unwrap();
    s
}

#[test]
fn sponge_round_trips_all_versions() {
    for version in [SpongeVersion::V1, SpongeVersion::V2, SpongeVersion::V3] {
        let mut s = single_region_schematic([3, -2, 7]);
        if version == SpongeVersion::V1 {
            s.regions_mut()[0].entities.clear();
        }
        let bytes = sponge::write(&s, version, &ExportOptions::default()).unwrap();
        let back = read_any(&bytes).unwrap();
        assert_eq!(back.format, Some(Format::Sponge(version)));
        assert_eq!(back.regions(), s.regions(), "{version:?}");
        assert_eq!(back.metadata.name, "Export me");
        assert_eq!(back.metadata.author, "tester");
        if version != SpongeVersion::V1 {
            assert_eq!(back.data_version, Some(3700));
        }
    }
}

#[test]
fn sponge_v3_nests_data_and_keeps_unknown_tags() {
    let s = single_region_schematic([0, 0, 0]);
    let root = sponge::to_nbt(&s, SpongeVersion::V3, &ExportOptions::default()).unwrap();
    let body = root["Schematic"].as_compound().unwrap();
    let blocks = body["Blocks"].as_compound().unwrap();
    let be = blocks["BlockEntities"]
        .as_list()
        .unwrap()
        .compounds()
        .next()
        .unwrap();
    assert_eq!(be["Pos"], Tag::IntArray(vec![0, 0, 0]));
    assert_eq!(be["Id"], Tag::from("minecraft:chest"));
    assert!(be["Data"].as_compound().unwrap().contains_key("Items"));

    let mut root = root;
    let Some(Tag::Compound(body)) = root.get_mut("Schematic") else {
        panic!()
    };
    body.insert(
        "Biomes".to_owned(),
        Tag::Compound(compound(vec![("Data", Tag::ByteArray(vec![0]))])),
    );
    let read = sponge::from_nbt(&root).unwrap();
    assert!(read.extra.contains_key("Biomes"));
    let again = sponge::to_nbt(&read, SpongeVersion::V3, &ExportOptions::default()).unwrap();
    assert!(
        again["Schematic"]
            .as_compound()
            .unwrap()
            .contains_key("Biomes")
    );
}

#[test]
fn sponge_v2_hand_built() {
    let root = compound(vec![
        ("Version", Tag::Int(2)),
        ("DataVersion", Tag::Int(2586)),
        ("Width", Tag::Short(2)),
        ("Height", Tag::Short(1)),
        ("Length", Tag::Short(1)),
        (
            "Palette",
            Tag::Compound(compound(vec![
                ("minecraft:oak_log[axis=y]", Tag::Int(0)),
                ("minecraft:air", Tag::Int(1)),
            ])),
        ),
        ("PaletteMax", Tag::Int(2)),
        ("BlockData", Tag::ByteArray(vec![1, 0])),
    ]);
    let s = sponge::from_nbt(&root).unwrap();
    let r = &s.regions()[0];
    assert!(r.block([0, 0, 0]).unwrap().is_air());
    assert_eq!(
        r.block([1, 0, 0]),
        Some(&state("minecraft:oak_log", &[("axis", "y")]))
    );

    let mut short = root.clone();
    short.insert("BlockData".to_owned(), Tag::ByteArray(vec![1]));
    assert!(sponge::from_nbt(&short).is_err());
    let mut bad_index = root.clone();
    bad_index.insert("BlockData".to_owned(), Tag::ByteArray(vec![1, 5]));
    assert!(sponge::from_nbt(&bad_index).is_err());
    let mut bad_varint = root;
    bad_varint.insert("BlockData".to_owned(), Tag::ByteArray(vec![-1, -1]));
    assert!(sponge::from_nbt(&bad_varint).is_err());
}

#[test]
fn structure_round_trip() {
    let s = single_region_schematic([0, 0, 0]);
    for include_air in [true, false] {
        let options = ExportOptions {
            include_air,
            ..ExportOptions::default()
        };
        let bytes = structure::write(&s, &options).unwrap();
        let back = read_any(&bytes).unwrap();
        assert_eq!(back.format, Some(Format::Structure));
        assert_eq!(back.regions(), s.regions());
        assert_eq!(back.data_version, Some(3700));
    }
}

#[test]
fn structure_hand_built_with_palettes() {
    let block = |state: i32, pos: [i32; 3]| {
        compound(vec![
            ("pos", Tag::List(List::of_ints(pos))),
            ("state", Tag::Int(state)),
        ])
    };
    let palette = |name: &str| {
        Tag::List(List::of_compounds([compound(vec![(
            "Name",
            Tag::from(name),
        )])]))
    };
    let root = compound(vec![
        ("size", Tag::List(List::of_ints([2, 2, 2]))),
        (
            "palettes",
            Tag::List(
                List::from_tags(vec![palette("minecraft:stone"), palette("minecraft:dirt")])
                    .unwrap(),
            ),
        ),
        (
            "blocks",
            Tag::List(List::of_compounds([block(0, [1, 1, 1])])),
        ),
        (
            "entities",
            Tag::List(List::of_compounds([compound(vec![
                ("pos", Tag::List(List::of_doubles([0.5, 0.0, 0.5]))),
                ("blockPos", Tag::List(List::of_ints([0, 0, 0]))),
                (
                    "nbt",
                    Tag::Compound(compound(vec![("id", Tag::from("minecraft:pig"))])),
                ),
            ])])),
        ),
        ("DataVersion", Tag::Int(3700)),
    ]);
    let s = structure::from_nbt(&root).unwrap();
    let r = &s.regions()[0];
    assert_eq!(
        r.block([1, 1, 1]),
        Some(&BlockState::simple("minecraft:stone"))
    );
    assert_eq!(r.non_air_count(), 1);
    assert_eq!(
        r.entities[0]["Pos"],
        Tag::List(List::of_doubles([0.5, 0.0, 0.5]))
    );

    let mut outside = root;
    outside.insert(
        "blocks".to_owned(),
        Tag::List(List::of_compounds([block(0, [2, 0, 0])])),
    );
    assert!(structure::from_nbt(&outside).is_err());
}

#[test]
fn flattening_regions() {
    let stone = BlockState::simple("minecraft:stone");
    let dirt = BlockState::simple("minecraft:dirt");
    let mut a = Region::new("a", [0, 0, 0], [2, 1, 1]).unwrap();
    a.set_block([1, 0, 0], &stone).unwrap();
    a.entities.push(pig([0.5, 0.0, 0.5]));
    let mut b = Region::new("b", [1, 0, -2], [1, 1, 3]).unwrap();
    b.set_block([0, 0, 0], &dirt).unwrap();
    b.set_block_entity([0, 0, 0], chest([0, 0, 0])).unwrap();

    let mut s = Schematic::new("multi");
    s.add_region(a).unwrap();
    s.add_region(b).unwrap();
    let merged = flatten_regions(&s, FlattenMode::Strict).unwrap();
    assert_eq!(merged.position(), [0, 0, -2]);
    assert_eq!(merged.size(), [2, 1, 3]);
    assert_eq!(merged.block([1, 0, 2]), Some(&stone));
    assert_eq!(merged.block([1, 0, 0]), Some(&dirt));
    assert_eq!(merged.block_entity([1, 0, 0]), Some(&chest([1, 0, 0])));
    assert_eq!(merged.entities[0], pig([0.5, 0.0, 2.5]));

    // Overlap with a different block.
    s.region_mut("b")
        .unwrap()
        .set_block([0, 0, 2], &dirt)
        .unwrap();
    assert!(matches!(
        flatten_regions(&s, FlattenMode::Strict),
        Err(SchematicError::RegionOverlap([1, 0, 2]))
    ));
    assert!(matches!(
        sponge::write(&s, SpongeVersion::V2, &ExportOptions::default()),
        Err(SchematicError::RegionOverlap(_))
    ));
    let merged = flatten_regions(&s, FlattenMode::Overwrite).unwrap();
    assert_eq!(merged.block([1, 0, 2]), Some(&dirt));

    assert!(matches!(
        flatten_regions(&Schematic::new("none"), FlattenMode::Strict),
        Err(SchematicError::NoRegions)
    ));
}

#[test]
fn unknown_and_oversized_inputs() {
    let raw = nbt::write("", &compound(vec![("foo", Tag::Int(1))]), Compression::None).unwrap();
    assert!(matches!(read_any(&raw), Err(SchematicError::UnknownFormat)));

    let mut s = Schematic::new("wide");
    s.add_region(Region::new("Main", [0, 0, 0], [70_000, 1, 1]).unwrap())
        .unwrap();
    assert!(matches!(
        sponge::write(&s, SpongeVersion::V2, &ExportOptions::default()),
        Err(SchematicError::TooLarge(_))
    ));
}
