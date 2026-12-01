#![cfg(test)]

mod common;

use common::{chest, compound, naive_pack, pig, sample_region, state};
use schematic::nbt::{self, Compound, Compression, List, Tag};
use schematic::{
    BlockState, Format, Region, SECTION_VOLUME, Schematic, SchematicError, litematic, read_any,
};

fn xyz(x: i32, y: i32, z: i32) -> Tag {
    Tag::Compound(compound(vec![
        ("x", Tag::Int(x)),
        ("y", Tag::Int(y)),
        ("z", Tag::Int(z)),
    ]))
}

fn palette_entry(name: &str, props: &[(&str, &str)]) -> Compound {
    let mut c = compound(vec![("Name", Tag::from(name))]);
    if !props.is_empty() {
        c.insert(
            "Properties".to_owned(),
            Tag::Compound(
                props
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), Tag::from(*v)))
                    .collect(),
            ),
        );
    }
    c
}

fn tick() -> Compound {
    compound(vec![
        ("Block", Tag::from("minecraft:water")),
        ("Priority", Tag::Int(0)),
        ("x", Tag::Int(1)),
        ("y", Tag::Int(0)),
        ("z", Tag::Int(0)),
    ])
}

fn hand_built() -> Compound {
    let values = [1, 0, 2, 0, 0, 0, 0, 0, 0, 0, 1, 1];
    let region = compound(vec![
        ("Position", xyz(0, 0, 0)),
        ("Size", xyz(3, 2, 2)),
        (
            "BlockStatePalette",
            Tag::List(List::of_compounds([
                palette_entry("minecraft:air", &[]),
                palette_entry("minecraft:stone", &[]),
                palette_entry(
                    "minecraft:oak_stairs",
                    &[("half", "top"), ("facing", "east")],
                ),
            ])),
        ),
        ("BlockStates", Tag::LongArray(naive_pack(2, &values))),
        (
            "TileEntities",
            Tag::List(List::of_compounds([chest([2, 0, 0])])),
        ),
        (
            "Entities",
            Tag::List(List::of_compounds([pig([1.5, 0.0, 0.5])])),
        ),
        ("PendingBlockTicks", Tag::List(List::of_compounds([tick()]))),
        ("PendingFluidTicks", Tag::List(List::of_compounds([]))),
        ("CustomRegionTag", Tag::from("keep me")),
    ]);
    compound(vec![
        ("MinecraftDataVersion", Tag::Int(3700)),
        ("Version", Tag::Int(6)),
        ("SubVersion", Tag::Int(1)),
        (
            "Metadata",
            Tag::Compound(compound(vec![
                ("Name", Tag::from("Hand built")),
                ("Author", Tag::from("tester")),
                ("Description", Tag::from("")),
                ("RegionCount", Tag::Int(1)),
                ("TimeCreated", Tag::Long(1000)),
                ("TimeModified", Tag::Long(2000)),
                ("TotalBlocks", Tag::Int(4)),
                ("TotalVolume", Tag::Int(12)),
                ("EnclosingSize", xyz(3, 2, 2)),
                ("PreviewImageData", Tag::IntArray(vec![-1, 0, 255])),
                ("Software", Tag::from("hand")),
            ])),
        ),
        (
            "Regions",
            Tag::Compound(compound(vec![("Main", Tag::Compound(region))])),
        ),
        ("RootExtra", Tag::Byte(1)),
    ])
}

#[test]
fn reads_hand_built_litematic() {
    let bytes = nbt::write("", &hand_built(), Compression::Gzip).unwrap();
    let s = read_any(&bytes).unwrap();
    assert_eq!(s.format, Some(Format::Litematic));
    assert_eq!(
        (s.version, s.sub_version, s.data_version),
        (Some(6), Some(1), Some(3700))
    );
    assert_eq!(s.metadata.name, "Hand built");
    assert_eq!(s.metadata.time_created, 1000);
    assert_eq!(s.metadata.preview_image, Some(vec![-1, 0, 255]));
    assert_eq!(s.metadata.extra["Software"], Tag::from("hand"));
    assert_eq!(s.extra["RootExtra"], Tag::Byte(1));

    let r = s.region("Main").unwrap();
    assert_eq!(r.size(), [3, 2, 2]);
    let stone = BlockState::simple("minecraft:stone");
    let stairs = state(
        "minecraft:oak_stairs",
        &[("facing", "east"), ("half", "top")],
    );
    assert_eq!(r.block([0, 0, 0]), Some(&stone));
    assert_eq!(r.block([2, 0, 0]), Some(&stairs));
    assert!(r.block([1, 0, 0]).unwrap().is_air());
    assert_eq!(r.block([1, 1, 1]), Some(&stone));
    assert_eq!(r.block([2, 1, 1]), Some(&stone));
    assert!(r.block([0, 1, 1]).unwrap().is_air());
    assert_eq!(r.block([3, 0, 0]), None);
    assert_eq!(r.non_air_count(), 4);
    assert_eq!(r.block_entity([2, 0, 0]), Some(&chest([2, 0, 0])));
    assert_eq!(r.entities, vec![pig([1.5, 0.0, 0.5])]);
    assert_eq!(r.pending_block_ticks.as_ref().unwrap().len(), 1);
    assert_eq!(r.extra["CustomRegionTag"], Tag::from("keep me"));
}

#[test]
fn rewrite_keeps_everything_and_recomputes_metadata() {
    let s = litematic::from_nbt(&hand_built()).unwrap();
    let out = litematic::to_nbt(&s, 9999).unwrap();
    let meta = out["Metadata"].as_compound().unwrap();
    assert_eq!(meta["TimeModified"], Tag::Long(9999));
    assert_eq!(meta["TimeCreated"], Tag::Long(1000));
    assert_eq!(meta["TotalBlocks"], Tag::Int(4));
    assert_eq!(meta["Software"], Tag::from("hand"));
    assert_eq!(out["RootExtra"], Tag::Byte(1));
    assert_eq!(out["SubVersion"], Tag::Int(1));
    let region = out["Regions"].as_compound().unwrap()["Main"]
        .as_compound()
        .unwrap();
    assert_eq!(region["CustomRegionTag"], Tag::from("keep me"));
    assert_eq!(
        region["PendingBlockTicks"],
        Tag::List(List::of_compounds([tick()]))
    );

    let again = litematic::from_nbt(&out).unwrap();
    assert_eq!(again.regions(), s.regions());
}

#[test]
fn negative_size_region_round_trips() {
    let region = compound(vec![
        ("Position", xyz(5, 2, 0)),
        ("Size", xyz(-3, 1, -2)),
        (
            "BlockStatePalette",
            Tag::List(List::of_compounds([
                palette_entry("minecraft:air", &[]),
                palette_entry("minecraft:stone", &[]),
            ])),
        ),
        (
            "BlockStates",
            Tag::LongArray(naive_pack(2, &[1, 0, 0, 0, 0, 1])),
        ),
        (
            "TileEntities",
            Tag::List(List::of_compounds([chest([2, 0, 1])])),
        ),
        (
            "Entities",
            Tag::List(List::of_compounds([item_frame(
                [-1.5, 0.0, -0.5],
                [-2, 0, -1],
            )])),
        ),
    ]);
    let root = compound(vec![
        ("Version", Tag::Int(5)),
        (
            "Regions",
            Tag::Compound(compound(vec![("neg", Tag::Compound(region))])),
        ),
    ]);
    let s = litematic::from_nbt(&root).unwrap();
    let r = &s.regions()[0];
    assert_eq!(r.position(), [3, 2, -1]);
    assert_eq!(r.size(), [3, 1, 2]);
    assert_eq!(r.litematica_position(), [5, 2, 0]);
    assert_eq!(r.litematica_size(), [-3, 1, -2]);
    // Storage is indexed from the minimum corner over the absolute size.
    assert_eq!(r.block([0, 0, 0]).unwrap().name(), "minecraft:stone");
    assert_eq!(r.block([2, 0, 1]).unwrap().name(), "minecraft:stone");
    assert_eq!(r.non_air_count(), 2);
    // Block entities are relative to the minimum corner, entities to `Position`.
    assert_eq!(r.block_entity([2, 0, 1]), Some(&chest([2, 0, 1])));
    assert_eq!(r.entities, vec![item_frame([0.5, 0.0, 0.5], [0, 0, 0])]);

    let out = litematic::to_nbt(&s, 0).unwrap();
    let out_region = out["Regions"].as_compound().unwrap()["neg"]
        .as_compound()
        .unwrap();
    assert_eq!(out_region["Position"], xyz(5, 2, 0));
    assert_eq!(out_region["Size"], xyz(-3, 1, -2));
    assert_eq!(
        out_region["Entities"],
        Tag::List(List::of_compounds([item_frame(
            [-1.5, 0.0, -0.5],
            [-2, 0, -1]
        )]))
    );
    assert_eq!(litematic::from_nbt(&out).unwrap().regions(), s.regions());
}

#[test]
fn write_read_round_trip() {
    let mut s = Schematic::new("Round trip");
    "me".clone_into(&mut s.metadata.author);
    s.metadata.preview_image = Some(vec![1, 2, 3]);
    s.metadata.extra.insert("Custom".to_owned(), Tag::Int(5));
    s.data_version = Some(3953);
    // 300 states -> 9 bits per entry, so entries straddle long boundaries.
    let mut big = sample_region("big", [0, 0, 0], [37, 18, 20], 300);
    big.pending_block_ticks = Some(List::of_compounds([tick()]));
    s.add_region(big).unwrap();
    s.add_region(sample_region("small", [-4, 3, 50], [-5, 2, 3], 3))
        .unwrap();
    s.add_region(Region::new("empty", [1, 1, 1], [0, 4, 4]).unwrap())
        .unwrap();
    assert!(s.regions()[0].palette().len() > 257);

    let bytes = litematic::write(&s).unwrap();
    let back = litematic::read(&bytes).unwrap();

    assert_eq!(back.regions(), s.regions());
    let now = back.metadata.time_modified;
    let mut expected = s.clone();
    expected.recompute_metadata(now);
    expected.format = Some(Format::Litematic);
    expected.version = Some(litematic::DEFAULT_VERSION);
    expected.sub_version = Some(litematic::DEFAULT_SUB_VERSION);
    assert_eq!(back, expected);
    assert_eq!(back.metadata.enclosing_size, [45, 18, 53]);
}

#[test]
fn malformed_litematics_are_errors() {
    let bytes = nbt::write("", &hand_built(), Compression::Gzip).unwrap();
    for len in [0, 10, bytes.len().saturating_sub(4)] {
        assert!(litematic::read(&bytes[..len]).is_err());
    }

    let mutate = |f: &dyn Fn(&mut Compound)| {
        let mut root = hand_built();
        let Some(Tag::Compound(regions)) = root.get_mut("Regions") else {
            panic!()
        };
        let Some(Tag::Compound(region)) = regions.get_mut("Main") else {
            panic!()
        };
        f(region);
        litematic::from_nbt(&root)
    };
    assert!(
        mutate(&|r| {
            r.insert("BlockStates".to_owned(), Tag::LongArray(vec![]));
        })
        .is_err()
    );
    assert!(
        mutate(&|r| {
            r.insert(
                "BlockStates".to_owned(),
                Tag::LongArray(naive_pack(2, &[3; 12])),
            );
        })
        .is_err()
    );
    assert!(
        mutate(&|r| {
            r.insert("Size".to_owned(), Tag::Int(3));
        })
        .is_err()
    );
    assert!(
        mutate(&|r| {
            r.insert("Size".to_owned(), xyz(i32::MIN, 1, 1));
        })
        .is_err()
    );
    assert!(
        mutate(&|r| {
            r.shift_remove("BlockStatePalette");
        })
        .is_err()
    );
    assert!(
        mutate(&|r| {
            r.insert(
                "TileEntities".to_owned(),
                Tag::List(List::of_compounds([Compound::new()])),
            );
        })
        .is_err()
    );
    // Volume ~1.6e10 blocks backed by a tiny array must fail without allocating.
    assert!(
        mutate(&|r| {
            r.insert("Size".to_owned(), xyz(2500, 2500, 2500));
        })
        .is_err()
    );

    let mut root = hand_built();
    root.insert("Version".to_owned(), Tag::Int(99));
    assert!(matches!(
        litematic::from_nbt(&root),
        Err(SchematicError::UnsupportedVersion { version: 99, .. })
    ));
}

#[test]
fn region_edits_track_section_generations() {
    let mut r = Region::new("r", [0, 0, 0], [40, 20, 20]).unwrap();
    let stone = BlockState::simple("minecraft:stone");
    r.set_block([1, 1, 1], &stone).unwrap();
    r.set_block([33, 17, 2], &stone).unwrap();
    let gens: Vec<_> = r.sections().map(|s| (s.coord, s.generation)).collect();
    assert_eq!(gens, vec![([0, 0, 0], 1), ([2, 1, 0], 2)]);

    // Writing the same block is not a change.
    r.set_block([1, 1, 1], &stone).unwrap();
    assert_eq!(r.generation(), 2);

    r.set_block([1, 1, 1], &BlockState::air()).unwrap();
    let first = r.section([0, 0, 0]).unwrap();
    assert_eq!(
        (first.generation, first.non_air, first.blocks),
        (3, 0, None)
    );
    assert_eq!(r.section([2, 1, 0]).unwrap().generation, 2);
    assert_eq!(
        r.section([2, 1, 0]).unwrap().blocks.unwrap().len(),
        SECTION_VOLUME
    );

    assert_eq!(
        r.non_air_blocks().collect::<Vec<_>>(),
        vec![([33, 17, 2], 1)]
    );
    assert_eq!(r.block_counts(), vec![15_999, 1]);
    assert!(matches!(
        r.set_block([40, 0, 0], &stone),
        Err(SchematicError::OutOfBounds(_))
    ));
    assert!(r.set_block_id([0, 0, 0], 7).is_err());

    let mut s = Schematic::new("s");
    s.add_region(r.clone()).unwrap();
    assert!(matches!(
        s.add_region(r),
        Err(SchematicError::DuplicateRegion(_))
    ));
}

fn item_frame(pos: [f64; 3], tile: [i32; 3]) -> Compound {
    compound(vec![
        ("id", Tag::from("minecraft:item_frame")),
        ("Pos", Tag::List(List::of_doubles(pos))),
        ("TileX", Tag::Int(tile[0])),
        ("TileY", Tag::Int(tile[1])),
        ("TileZ", Tag::Int(tile[2])),
    ])
}

#[test]
fn block_entity_edits() {
    let mut r = Region::new("r", [0, 0, 0], [32, 16, 16]).unwrap();
    let chest_state = state("minecraft:chest", &[("facing", "north")]);
    r.set_block([20, 1, 1], &chest_state).unwrap();
    r.set_block_entity([20, 1, 1], chest([0, 0, 0])).unwrap();
    // x/y/z are rewritten to the key.
    assert_eq!(r.block_entity([20, 1, 1]), Some(&chest([20, 1, 1])));
    assert_eq!(r.section([1, 0, 0]).unwrap().generation, 2);

    // Same block, different properties: the block entity stays.
    r.set_block(
        [20, 1, 1],
        &state("minecraft:chest", &[("facing", "south")]),
    )
    .unwrap();
    assert!(r.block_entity([20, 1, 1]).is_some());
    // Different block: it is removed.
    r.set_block([20, 1, 1], &BlockState::simple("minecraft:stone"))
        .unwrap();
    assert!(r.block_entity([20, 1, 1]).is_none());

    // Block entity changes bump the generation even in an all-air section.
    r.set_block_entity([2, 2, 2], chest([0, 0, 0])).unwrap();
    let first = r.section([0, 0, 0]).unwrap();
    assert_eq!((first.generation, first.blocks), (r.generation(), None));
    let before = r.generation();
    assert!(r.remove_block_entity([2, 2, 2]).is_some());
    assert!(r.section([0, 0, 0]).unwrap().generation > before);
    assert!(r.remove_block_entity([2, 2, 2]).is_none());
    assert!(r.set_block_entity([32, 0, 0], Compound::new()).is_err());
}
