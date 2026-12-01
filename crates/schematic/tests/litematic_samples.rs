#![cfg(test)]
//! Checks the Litematica codec against real files placed in `target/litematic-samples/`
//! (never committed). Run with:
//! `cargo test -p schematic --test litematic_samples -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;

use schematic::nbt::{self, Compound, Tag};
use schematic::{Region, Schematic, litematic};

fn samples() -> Vec<PathBuf> {
    let dir = std::env::var_os("LITEMATIC_SAMPLES").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/litematic-samples"),
        PathBuf::from,
    );
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "litematic"))
        .collect();
    files.sort();
    files
}

/// Whether a block entity id plausibly belongs to a block name (`chest` ~ `trapped_chest`,
/// `sign` ~ `oak_wall_sign`, `mob_spawner` ~ `spawner`, ...).
fn related(be_id: &str, block: &str) -> bool {
    if be_id == "?" {
        // Older Litematica versions omit `id`; accept any block that has a block entity.
        const BE_BLOCKS: [&str; 24] = [
            "chest",
            "hopper",
            "comparator",
            "dispenser",
            "dropper",
            "sign",
            "brewing_stand",
            "furnace",
            "smoker",
            "barrel",
            "shulker_box",
            "bed",
            "banner",
            "skull",
            "head",
            "beacon",
            "spawner",
            "jukebox",
            "lectern",
            "campfire",
            "bell",
            "beehive",
            "bee_nest",
            "command_block",
        ];
        return BE_BLOCKS.iter().any(|b| block.contains(b));
    }
    let be = be_id.rsplit(':').next().unwrap_or(be_id).to_lowercase();
    let block = block.rsplit(':').next().unwrap_or(block);
    block.contains(&be)
        || be.contains(block)
        || be.split('_').any(|t| t.len() > 2 && block.contains(t))
        || block.split('_').any(|t| t.len() > 2 && be.contains(t))
}

fn counts_by_state(region: &Region) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    for (id, count) in region.block_counts().into_iter().enumerate() {
        if count > 0 {
            let state = region.palette().get(u32::try_from(id).unwrap()).unwrap();
            let total = out.entry(state.to_string()).or_insert(0_u64);
            *total = total.saturating_add(count);
        }
    }
    out
}

fn sorted_list(tag: &Tag) -> Vec<String> {
    let mut v: Vec<String> = tag.as_list().unwrap().iter().map(nbt::to_snbt).collect();
    v.sort();
    v
}

/// Lists differences between the original and re-written NBT, ignoring what the writer is
/// allowed to change.
fn diff(path: &str, a: &Compound, b: &Compound, out: &mut Vec<String>) {
    const DERIVED: [&str; 3] = ["TimeModified", "BlockStates", "BlockStatePalette"];
    for (k, va) in a {
        let p = format!("{path}.{k}");
        if DERIVED.contains(&k.as_str()) {
            continue;
        }
        match (va, b.get(k)) {
            (_, None) => out.push(format!("{p}: missing after write")),
            (Tag::Compound(ca), Some(Tag::Compound(cb))) => diff(&p, ca, cb, out),
            (Tag::List(_), Some(vb)) if k == "TileEntities" => {
                if sorted_list(va) != sorted_list(vb) {
                    out.push(format!("{p}: differs"));
                }
            }
            (_, Some(vb)) if va != vb => out.push(format!(
                "{p}: {} -> {}",
                truncate(&nbt::to_snbt(va)),
                truncate(&nbt::to_snbt(vb))
            )),
            _ => {}
        }
    }
    for k in b.keys().filter(|k| !a.contains_key(*k)) {
        out.push(format!("{path}.{k}: added by writer"));
    }
}

fn truncate(s: &str) -> String {
    s.chars().take(80).collect()
}

#[test]
#[ignore = "needs real files in target/litematic-samples/"]
fn real_litematic_samples() {
    let files = samples();
    if files.is_empty() {
        println!("no samples found; skipping");
        return;
    }
    for file in files {
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&file).unwrap();
        let (_, raw, _) = nbt::read(&bytes).unwrap();
        let s = litematic::from_nbt(&raw).unwrap_or_else(|e| panic!("{name}: {e}"));
        println!(
            "== {name}: Version {:?} SubVersion {:?} DataVersion {:?}, {} region(s)",
            s.version,
            s.sub_version,
            s.data_version,
            s.regions().len()
        );

        for region in s.regions() {
            check_region(&name, region);
        }

        // (3) Round trip.
        let out = litematic::to_nbt(&s, s.metadata.time_modified).unwrap();
        let back: Schematic = litematic::from_nbt(&out).unwrap();
        assert_eq!(back.regions(), s.regions(), "{name}: regions differ");
        for (a, b) in s.regions().iter().zip(back.regions()) {
            assert_eq!(
                counts_by_state(a),
                counts_by_state(b),
                "{name}: block counts"
            );
        }
        let total: u64 = s.regions().iter().map(Region::non_air_count).sum();
        println!(
            "  TotalBlocks in file {}, counted {total}",
            s.metadata.total_blocks
        );

        // (4) Everything else is preserved.
        let mut diffs = Vec::new();
        diff("", &raw, &out, &mut diffs);
        for d in &diffs {
            println!("  diff {d}");
        }
        let unexpected: Vec<_> = diffs
            .iter()
            .filter(|d| !d.starts_with(".Metadata.TotalBlocks"))
            .collect();
        assert!(unexpected.is_empty(), "{name}: {unexpected:?}");
    }
}

/// Checks (1) block entity and (2) entity coordinate conventions for one region.
fn check_region(name: &str, region: &Region) {
    let origin: Vec<i32> = region
        .litematica_position()
        .iter()
        .zip(region.position())
        .map(|(a, b)| a.saturating_sub(b))
        .collect();
    println!(
        "  region {:?}: Position {:?} Size {:?} -> min {:?} extent {:?}; {} non-air, {} BEs, {} entities",
        region.name(),
        region.litematica_position(),
        region.litematica_size(),
        region.position(),
        region.size(),
        region.non_air_count(),
        region.block_entities().len(),
        region.entities.len()
    );

    // (1) Block entity coordinates: min-corner-relative vs Position-relative.
    let (mut min_ok, mut pos_ok) = (0_usize, 0_usize);
    for (&p, be) in region.block_entities() {
        let id = be.get("id").and_then(Tag::as_str).unwrap_or("?");
        let at_min = region.block(p).filter(|b| !b.is_air());
        let alt = [0, 1, 2].map(|i| p[i].saturating_sub(origin[i]));
        let at_pos = region.block(alt).filter(|b| !b.is_air());
        if at_min.is_some_and(|b| related(id, b.name())) {
            min_ok = min_ok.saturating_add(1_usize);
        } else {
            println!(
                "    BE {id} at {p:?}: block there is {:?}",
                at_min.map(ToString::to_string)
            );
        }
        if at_pos.is_some_and(|b| related(id, b.name())) {
            pos_ok = pos_ok.saturating_add(1_usize);
        }
    }
    if !region.block_entities().is_empty() {
        println!(
            "    BEs matching their block: {min_ok}/{} as min-corner-relative, {pos_ok} as Position-relative",
            region.block_entities().len()
        );
    }
    assert_eq!(min_ok, region.block_entities().len(), "{name}: BE mismatch");

    // (2) Entity positions after conversion to min-corner space should be in the box.
    let size = region.size().map(f64::from);
    let outside = region
        .entities
        .iter()
        .filter_map(|e| e.get("Pos").and_then(Tag::as_list))
        .filter(|pos| {
            pos.iter()
                .zip(size)
                .any(|(c, s)| !(-0.5..=s + 0.5).contains(&c.as_f64().unwrap()))
        })
        .count();
    let outside_unconverted = region
        .entities
        .iter()
        .filter_map(|e| e.get("Pos").and_then(Tag::as_list))
        .filter(|pos| {
            pos.iter().zip(size).zip(&origin).any(|((c, s), &o)| {
                !(-0.5..=s + 0.5).contains(&(c.as_f64().unwrap() - f64::from(o)))
            })
        })
        .count();
    if !region.entities.is_empty() {
        println!(
            "    entities outside the box: {outside}/{} converted, {outside_unconverted} if read as min-corner-relative (origin offset {origin:?})",
            region.entities.len()
        );
    }
    assert_eq!(outside, 0, "{name}: entity outside region");
}
