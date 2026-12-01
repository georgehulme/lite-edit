#![cfg(test)]
#![allow(dead_code, reason = "shared between test binaries")]

use schematic::nbt::{Compound, List, Tag};
use schematic::{BlockState, Region};

pub fn compound(entries: Vec<(&str, Tag)>) -> Compound {
    entries
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect()
}

pub fn state(name: &str, props: &[(&str, &str)]) -> BlockState {
    BlockState::new(
        name,
        props
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    )
}

/// Reference bit packer: writes each entry bit-by-bit into a little-endian bit stream.
pub fn naive_pack(bits: u32, values: &[u32]) -> Vec<i64> {
    let bits = u64::from(bits);
    let total = u64::try_from(values.len())
        .unwrap()
        .checked_mul(bits)
        .unwrap();
    let mut words = vec![0_u64; usize::try_from(total.div_ceil(64)).unwrap()];
    let mut bit = 0_u64;
    for &v in values {
        for b in 0..bits {
            if (u64::from(v) >> b) & 1 == 1 {
                words[usize::try_from(bit >> 6).unwrap()] |= 1 << (bit & 63);
            }
            bit = bit.checked_add(1).unwrap();
        }
    }
    words
        .into_iter()
        .map(|w| i64::from_ne_bytes(w.to_ne_bytes()))
        .collect()
}

pub fn chest(pos: [i32; 3]) -> Compound {
    compound(vec![
        ("id", Tag::from("minecraft:chest")),
        (
            "Items",
            Tag::List(List::of_compounds([compound(vec![
                ("Slot", Tag::Byte(0)),
                ("id", Tag::from("minecraft:diamond")),
                ("count", Tag::Int(3)),
            ])])),
        ),
        ("x", Tag::Int(pos[0])),
        ("y", Tag::Int(pos[1])),
        ("z", Tag::Int(pos[2])),
    ])
}

pub fn pig(pos: [f64; 3]) -> Compound {
    compound(vec![
        ("id", Tag::from("minecraft:pig")),
        ("Pos", Tag::List(List::of_doubles(pos))),
        ("Health", Tag::Float(10.0)),
    ])
}

/// A region filled with a varied pattern of `distinct` states (plus air), a chest and a pig.
pub fn sample_region(name: &str, position: [i32; 3], size: [i32; 3], distinct: u32) -> Region {
    let mut region = Region::new(name, position, size).unwrap();
    let [sx, sy, sz] = region.size();
    let mut n = 0_u32;
    for y in 0..sy {
        for z in 0..sz {
            for x in 0..sx {
                n = n.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let pick = (n >> 8).checked_rem(distinct.wrapping_add(1)).unwrap();
                if pick != 0 {
                    let s = state(
                        &format!("test:block_{}", pick.wrapping_rem(50)),
                        &[
                            ("variant", &pick.wrapping_div(50).to_string()),
                            ("lit", "true"),
                        ],
                    );
                    region.set_block([x, y, z], &s).unwrap();
                }
            }
        }
    }
    region
        .set_block([0, 0, 0], &state("minecraft:chest", &[("facing", "north")]))
        .unwrap();
    region
        .set_block_entity([0, 0, 0], chest([0, 0, 0]))
        .unwrap();
    region.entities.push(pig([0.5, 1.0, 0.5]));
    region
}
