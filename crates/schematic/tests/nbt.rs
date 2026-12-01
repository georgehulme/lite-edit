#![cfg(test)]

mod common;

use common::compound;
use proptest::prelude::*;
use schematic::nbt::{
    self, Compound, Compression, List, NbtError, Tag, TagType, parse_snbt, to_snbt,
};

fn sample() -> Compound {
    compound(vec![
        ("zeta", Tag::Byte(-3)),
        ("alpha", Tag::Short(-30000)),
        ("int", Tag::Int(i32::MIN)),
        ("long", Tag::Long(i64::MAX)),
        ("float", Tag::Float(-0.0)),
        ("inf", Tag::Double(f64::NEG_INFINITY)),
        ("tiny", Tag::Double(1e-300)),
        ("bytes", Tag::ByteArray(vec![-128, 0, 127])),
        ("text", Tag::from("nul\0 é 🎉 \"quoted\" back\\slash")),
        (
            "list",
            Tag::List(List::from_tags(vec![Tag::from("a"), Tag::from("b")]).unwrap()),
        ),
        (
            "nested",
            Tag::Compound(compound(vec![
                ("", Tag::Int(1)),
                ("key with spaces", Tag::IntArray(vec![1, -2, 3])),
                (
                    "lists",
                    Tag::List(List::from_tags(vec![Tag::List(List::of_ints([1, 2]))]).unwrap()),
                ),
            ])),
        ),
        ("longs", Tag::LongArray(vec![i64::MIN, -1, 0, 1])),
    ])
}

#[test]
fn binary_round_trip_is_byte_exact_and_keeps_key_order() {
    let mut root = sample();
    root.insert(
        "empty_compounds".to_owned(),
        Tag::List(List::empty(TagType::Compound)),
    );
    let raw = nbt::write("root name", &root, Compression::None).unwrap();
    let (name, back, compression) = nbt::read(&raw).unwrap();
    assert_eq!(name, "root name");
    assert_eq!(compression, Compression::None);
    assert_eq!(back, root);
    assert!(back.keys().eq(root.keys()));
    assert_eq!(
        back["empty_compounds"].as_list().unwrap().element_type(),
        TagType::Compound
    );
    assert_eq!(
        nbt::write("root name", &back, Compression::None).unwrap(),
        raw
    );

    let gz = nbt::write("", &root, Compression::Gzip).unwrap();
    let (_, from_gz, compression) = nbt::read(&gz).unwrap();
    assert_eq!(compression, Compression::Gzip);
    assert_eq!(from_gz, root);
}

#[test]
fn strings_use_modified_utf8() {
    let root = compound(vec![("s", Tag::from("\0😀"))]);
    let raw = nbt::write("", &root, Compression::None).unwrap();
    // NUL as C0 80, the emoji as a CESU-8 surrogate pair (2 x 3 bytes).
    let payload = [0xC0, 0x80, 0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80];
    assert!(raw.windows(payload.len()).any(|w| w == payload));
    assert_eq!(nbt::read(&raw).unwrap().1, root);
}

#[test]
fn every_truncation_is_an_error() {
    let raw = nbt::write("", &sample(), Compression::None).unwrap();
    for len in 0..raw.len() {
        assert!(nbt::read(&raw[..len]).is_err(), "prefix {len} parsed");
    }
    let gz = nbt::write("", &sample(), Compression::Gzip).unwrap();
    for len in [3, gz.len().div_ceil(2), gz.len().saturating_sub(9)] {
        assert!(nbt::read(&gz[..len]).is_err());
    }
}

#[test]
fn absurd_lengths_and_depth_are_rejected() {
    // Root compound with a byte array claiming i32::MAX elements.
    let mut huge = vec![10, 0, 0, 7, 0, 1, b'a'];
    huge.extend_from_slice(&i32::MAX.to_be_bytes());
    assert!(matches!(nbt::read(&huge), Err(NbtError::LengthTooLarge(_))));

    // A list of 100k longs in a 20-byte input.
    let mut list = vec![10, 0, 0, 9, 0, 1, b'l', 4];
    list.extend_from_slice(&100_000_i32.to_be_bytes());
    assert!(matches!(nbt::read(&list), Err(NbtError::LengthTooLarge(_))));

    let mut negative = vec![10, 0, 0, 11, 0, 1, b'i'];
    negative.extend_from_slice(&(-1_i32).to_be_bytes());
    assert!(matches!(
        nbt::read(&negative),
        Err(NbtError::NegativeLength(-1))
    ));

    // 10_000 nested lists of lists.
    let mut deep = vec![10, 0, 0, 9, 0, 1, b'd'];
    for _ in 0..10_000 {
        deep.extend_from_slice(&[9, 0, 0, 0, 1]);
    }
    assert!(matches!(nbt::read(&deep), Err(NbtError::TooDeep)));

    assert!(matches!(
        nbt::read(&[8, 0, 0]),
        Err(NbtError::RootNotCompound(8))
    ));
    assert!(matches!(
        nbt::read(&[10, 0, 0, 13, 0, 0]),
        Err(NbtError::InvalidTagType(13))
    ));
}

#[test]
fn snbt_round_trip() {
    let root = Tag::Compound(sample());
    let text = to_snbt(&root);
    assert_eq!(parse_snbt(&text).unwrap(), root);

    let special =
        Tag::List(List::from_tags(vec![Tag::Float(f32::INFINITY), Tag::Float(-0.0)]).unwrap());
    assert_eq!(parse_snbt(&to_snbt(&special)).unwrap(), special);
    let Tag::Double(nan) = parse_snbt(&to_snbt(&Tag::Double(f64::NAN))).unwrap() else {
        panic!("expected a double");
    };
    assert!(nan.is_nan());
}

#[test]
fn snbt_parses_handwritten_text() {
    let tag = parse_snbt(
        r#" { a : 1b, "b c":'it\'s', n: [1, 2,3], arr:[I; 1, -2], bytes:[B;true,2b],
            d: 1.5, f: 2f, e: 1e3d, s: hello, big: 3000000000, l: 5L, empty: [] } "#,
    )
    .unwrap();
    let c = tag.as_compound().unwrap();
    assert_eq!(c["a"], Tag::Byte(1));
    assert_eq!(c["b c"], Tag::from("it's"));
    assert_eq!(c["n"], Tag::List(List::of_ints([1, 2, 3])));
    assert_eq!(c["arr"], Tag::IntArray(vec![1, -2]));
    assert_eq!(c["bytes"], Tag::ByteArray(vec![1, 2]));
    assert_eq!(c["d"], Tag::Double(1.5));
    assert_eq!(c["f"], Tag::Float(2.0));
    assert_eq!(c["e"], Tag::Double(1000.0));
    assert_eq!(c["s"], Tag::from("hello"));
    assert_eq!(c["big"], Tag::from("3000000000"));
    assert_eq!(c["l"], Tag::Long(5));
    assert_eq!(c["empty"], Tag::List(List::empty(TagType::End)));
}

#[test]
fn snbt_errors() {
    for bad in [
        "{ a:1 }x", "[1,2b]", "[B;300]", "{a 1}", "\"open", "{a", "[I;1.5]", "",
    ] {
        assert!(parse_snbt(bad).is_err(), "{bad:?} parsed");
    }
    let deep = "[".repeat(10_000);
    assert!(matches!(parse_snbt(&deep), Err(NbtError::TooDeep)));
}

proptest! {
    #[test]
    fn garbage_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..256)) {
        let _ = nbt::read(&bytes);
        let mut prefixed = vec![10, 0, 0];
        prefixed.extend_from_slice(&bytes);
        let _ = nbt::read(&prefixed);
    }

    #[test]
    fn snbt_garbage_never_panics(text in "[\\[\\]{}:;,'\"a-zBIL0-9.+\\- ]{0,64}") {
        let _ = parse_snbt(&text);
    }
}
