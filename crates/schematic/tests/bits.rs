#![cfg(test)]

mod common;

use common::naive_pack;
use proptest::prelude::*;
use schematic::bits::{PackedArray, bits_for_palette, words_needed};

#[test]
fn bits_follow_litematica_rule() {
    let cases = [
        (1, 2),
        (2, 2),
        (4, 2),
        (5, 3),
        (16, 4),
        (17, 5),
        (256, 8),
        (257, 9),
        (4096, 12),
        (4097, 13),
    ];
    for (len, bits) in cases {
        assert_eq!(bits_for_palette(len), bits, "palette of {len}");
    }
}

#[test]
fn entry_spanning_two_longs() {
    // 5-bit entries: entry 12 occupies bits 60..65, i.e. 4 bits of word 0 and 1 bit of word 1.
    let mut values = vec![0_u32; 14];
    values[12] = 0b10111;
    let mut array = PackedArray::new(5, 14).unwrap();
    array.set(12, 0b10111).unwrap();
    assert_eq!(array.to_longs(), naive_pack(5, &values));
    let longs = array.to_longs();
    assert_eq!(
        longs[0],
        i64::from_ne_bytes((0b0111_u64 << 60).to_ne_bytes())
    );
    assert_eq!(longs[1], 1);
    assert_eq!(array.get(12), Some(0b10111));
    assert_eq!(array.get(11), Some(0));
    assert_eq!(array.get(13), Some(0));
    assert_eq!(array.get(14), None);
}

#[test]
fn short_input_is_rejected() {
    assert!(PackedArray::from_longs(5, 12, &[0]).is_some());
    assert!(PackedArray::from_longs(5, 13, &[0]).is_none());
    assert!(PackedArray::from_longs(0, 1, &[0]).is_none());
    assert!(PackedArray::from_longs(33, 1, &[0]).is_none());
    assert_eq!(words_needed(13, 4097), Some(833));
}

fn palette_and_values() -> impl Strategy<Value = (usize, Vec<u32>)> {
    (1_usize..=4097).prop_flat_map(|palette| {
        let max = u32::try_from(palette).unwrap();
        (Just(palette), proptest::collection::vec(0..max, 0..700))
    })
}

proptest! {
    #[test]
    fn pack_unpack_matches_reference((palette, values) in palette_and_values()) {
        let bits = bits_for_palette(palette);
        let len = u64::try_from(values.len()).unwrap();
        let mut array = PackedArray::new(bits, len).unwrap();
        for (i, &v) in values.iter().enumerate() {
            array.set(u64::try_from(i).unwrap(), v).unwrap();
        }
        let longs = array.to_longs();
        prop_assert_eq!(&longs, &naive_pack(bits, &values));

        let reread = PackedArray::from_longs(bits, len, &longs).unwrap();
        for (i, &v) in values.iter().enumerate() {
            prop_assert_eq!(reread.get(u64::try_from(i).unwrap()), Some(v));
        }
    }

    #[test]
    fn overwriting_keeps_neighbours((palette, values) in palette_and_values(), seed in any::<u32>()) {
        prop_assume!(!values.is_empty());
        let bits = bits_for_palette(palette);
        let len = u64::try_from(values.len()).unwrap();
        let mut array = PackedArray::from_longs(bits, len, &naive_pack(bits, &values)).unwrap();
        let target = u64::from(seed).checked_rem(len).unwrap();
        let max = u32::try_from(palette).unwrap();
        let new_value = seed.checked_rem(max).unwrap();
        array.set(target, new_value).unwrap();
        for (i, &v) in values.iter().enumerate() {
            let i = u64::try_from(i).unwrap();
            let expected = if i == target { new_value } else { v };
            prop_assert_eq!(array.get(i), Some(expected));
        }
    }
}
