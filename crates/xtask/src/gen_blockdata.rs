//! `gen-blockdata`: turns `PrismarineJS` minecraft-data JSON into `crates/blockdata/data/`.

#[path = "../../blockdata/src/format.rs"]
mod format;

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use format::{
    BlockRecord, FLAG_LAVA, FLAG_SOLID_BOX, FLAG_TRANSPARENT, FLAG_WATER, FORMAT_VERSION,
    PropertyRecord, TableFile,
};
use serde::Deserialize;

const REPO: &str = "PrismarineJS/minecraft-data";
const DEFAULT_VERSIONS: &str = "1.13.2,1.16.5,1.18.2,1.20.4,1.21.11,latest";
/// `DataVersion` of 1.13 (the flattening); older releases have no block-state tables.
const FIRST_FLATTENED_DATA_VERSION: i32 = 1519;

/// Blocks that always hold water although they have no `waterlogged` property.
const WATER_BLOCKS: &[&str] = &[
    "water",
    "bubble_column",
    "kelp",
    "kelp_plant",
    "seagrass",
    "tall_seagrass",
];

/// Blocks that have a same-named item in some versions but are never placed from one.
const NO_ITEM: &[&str] = &["air", "cave_air", "void_air"];

/// Blocks whose item has a different name. Applied only when the target item exists.
const ITEM_OVERRIDES: &[(&str, &str)] = &[
    ("redstone_wire", "redstone"),
    ("tripwire", "string"),
    ("carrots", "carrot"),
    ("potatoes", "potato"),
    ("beetroots", "beetroot_seeds"),
    ("wheat", "wheat_seeds"),
    ("melon_stem", "melon_seeds"),
    ("attached_melon_stem", "melon_seeds"),
    ("pumpkin_stem", "pumpkin_seeds"),
    ("attached_pumpkin_stem", "pumpkin_seeds"),
    ("cocoa", "cocoa_beans"),
    ("sweet_berry_bush", "sweet_berries"),
    ("cave_vines", "glow_berries"),
    ("cave_vines_plant", "glow_berries"),
    ("kelp_plant", "kelp"),
    ("twisting_vines_plant", "twisting_vines"),
    ("weeping_vines_plant", "weeping_vines"),
    ("bamboo_sapling", "bamboo"),
    ("big_dripleaf_stem", "big_dripleaf"),
    ("tall_seagrass", "seagrass"),
    ("powder_snow", "powder_snow_bucket"),
    ("pitcher_crop", "pitcher_pod"),
    ("torchflower_crop", "torchflower_seeds"),
    ("water_cauldron", "cauldron"),
    ("lava_cauldron", "cauldron"),
    ("powder_snow_cauldron", "cauldron"),
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct McBlock {
    name: String,
    transparent: bool,
    emit_light: u8,
    filter_light: u8,
    default_state: u32,
    min_state_id: u32,
    max_state_id: u32,
    states: Vec<McState>,
    bounding_box: String,
}

#[derive(Deserialize)]
struct McState {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    num_values: u32,
    values: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct McItem {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct McProtocolVersion {
    minecraft_version: String,
    data_version: Option<i32>,
    release_type: Option<String>,
}

impl McProtocolVersion {
    fn is_release(&self) -> bool {
        self.release_type.as_deref().map_or_else(
            || {
                self.minecraft_version
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == '.')
            },
            |kind| kind == "release",
        )
    }
}

struct Options {
    versions: Vec<String>,
    git_ref: String,
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut versions = DEFAULT_VERSIONS.to_owned();
    let mut git_ref = "master".to_owned();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let mut value = || {
            iter.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "--versions" => versions = value()?,
            "--ref" => git_ref = value()?,
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    let versions = versions
        .split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if versions.is_empty() {
        return Err("--versions is empty".to_owned());
    }
    Ok(Options { versions, git_ref })
}

/// Entry point of `cargo run -p xtask -- gen-blockdata`.
pub fn run(args: &[String]) -> Result<(), String> {
    let options = parse_args(args)?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .map_err(|e| format!("workspace root: {e}"))?;
    let commit = resolve_commit(&options.git_ref)?;
    println!("minecraft-data commit {commit}");
    let source = Source {
        cache: root.join("target/xtask-cache/minecraft-data").join(&commit),
        base_url: format!("https://raw.githubusercontent.com/{REPO}/{commit}/data"),
    };

    let data_paths: serde_json::Value = source.json("dataPaths.json")?;
    let protocol: Vec<McProtocolVersion> = source.json("pc/common/protocolVersions.json")?;
    let pc = data_paths
        .get("pc")
        .ok_or("dataPaths.json has no `pc` section")?;
    let data_path = |version: &str, key: &str| -> Option<String> {
        pc.get(version)?.get(key)?.as_str().map(str::to_owned)
    };

    let latest = protocol
        .iter()
        .find(|p| p.is_release() && data_path(&p.minecraft_version, "blocks").is_some())
        .map(|p| p.minecraft_version.clone())
        .ok_or("no release with block data found")?;

    let mut versions = Vec::new();
    for version in &options.versions {
        let version = if version == "latest" {
            latest.clone()
        } else {
            version.clone()
        };
        if !versions.contains(&version) {
            versions.push(version);
        }
    }

    let out_dir = root.join("crates/blockdata/data");
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
    let mut generated = Vec::new();
    for version in &versions {
        let data_version = protocol
            .iter()
            .find(|p| &p.minecraft_version == version)
            .and_then(|p| p.data_version)
            .ok_or_else(|| format!("{version}: no DataVersion in protocolVersions.json"))?;
        let blocks_path = data_path(version, "blocks")
            .ok_or_else(|| format!("{version}: minecraft-data has no blocks.json"))?;
        let items_path = data_path(version, "items")
            .ok_or_else(|| format!("{version}: minecraft-data has no items.json"))?;
        let blocks: Vec<McBlock> = source.json(&format!("{blocks_path}/blocks.json"))?;
        let items: Vec<McItem> = source.json(&format!("{items_path}/items.json"))?;
        let table = build_table(version, data_version, &blocks, &items)
            .map_err(|e| format!("{version}: {e}"))?;
        let bytes = postcard::to_allocvec(&table).map_err(|e| format!("{version}: {e}"))?;
        let file_name = format!("{version}.postcard");
        let path = out_dir.join(&file_name);
        std::fs::write(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        println!(
            "{version} (DataVersion {data_version}): {} blocks, {} bytes -> {}",
            table.blocks.len(),
            bytes.len(),
            path.display()
        );
        generated.push((version.clone(), data_version, file_name));
    }
    generated.sort_by_key(|(_, data_version, _)| *data_version);

    let mut releases: Vec<(String, i32)> = protocol
        .iter()
        .filter(|p| p.is_release())
        .filter_map(|p| Some((p.minecraft_version.clone(), p.data_version?)))
        .filter(|(_, dv)| *dv >= FIRST_FLATTENED_DATA_VERSION)
        .collect();
    releases.sort_by_key(|(_, dv)| *dv);
    releases.dedup_by(|a, b| a.0 == b.0);

    write_index(&out_dir.join("tables.rs"), &generated, &releases)?;
    write_license(
        &out_dir.join("LICENSE-minecraft-data.md"),
        &commit,
        &generated,
    )?;
    Ok(())
}

struct Source {
    cache: PathBuf,
    base_url: String,
}

impl Source {
    fn json<T: serde::de::DeserializeOwned>(&self, relative: &str) -> Result<T, String> {
        let path = self.cache.join(relative);
        if !path.exists() {
            download(&format!("{}/{relative}", self.base_url), &path)?;
        }
        let text = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_slice(&text).map_err(|e| format!("{}: {e}", path.display()))
    }
}

fn curl(args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new("curl")
        .args(["-sSfL", "--retry", "3"])
        .args(args)
        .output()
        .map_err(|e| format!("running curl: {e}"))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(format!(
            "curl {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn download(url: &str, dest: &Path) -> Result<(), String> {
    println!("downloading {url}");
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let partial = dest.with_extension("part");
    let partial_str = partial
        .to_str()
        .ok_or_else(|| format!("non UTF-8 path {}", partial.display()))?;
    curl(&["-o", partial_str, url])?;
    std::fs::rename(&partial, dest).map_err(|e| format!("{}: {e}", dest.display()))
}

fn is_commit_sha(text: &str) -> bool {
    text.len() == 40 && text.chars().all(|c| c.is_ascii_hexdigit())
}

fn resolve_commit(git_ref: &str) -> Result<String, String> {
    if is_commit_sha(git_ref) {
        return Ok(git_ref.to_ascii_lowercase());
    }
    let url = format!("https://api.github.com/repos/{REPO}/commits/{git_ref}");
    let body = curl(&["-H", "Accept: application/vnd.github.sha", &url])?;
    let sha = String::from_utf8_lossy(&body).trim().to_ascii_lowercase();
    if is_commit_sha(&sha) {
        Ok(sha)
    } else {
        Err(format!("could not resolve `{git_ref}` to a commit: {sha}"))
    }
}

fn property_values(state: &McState) -> Result<Vec<String>, String> {
    let values = match (&state.values, state.kind.as_str()) {
        (Some(values), _) if !values.is_empty() => values.clone(),
        // minecraft-data enumerates boolean states true-first.
        (_, "bool") => vec!["true".to_owned(), "false".to_owned()],
        // Some older tables omit int ranges; all of those are 0-based.
        (_, "int") => (0..state.num_values).map(|v| v.to_string()).collect(),
        _ => return Err(format!("property {} has no values", state.name)),
    };
    let expected = usize::try_from(state.num_values).map_err(|e| e.to_string())?;
    if values.len() == expected {
        Ok(values)
    } else {
        Err(format!(
            "property {}: {} values, num_values {}",
            state.name,
            values.len(),
            state.num_values
        ))
    }
}

/// Default value index per property; the last property varies fastest in state ids.
fn default_indices(block: &McBlock, value_counts: &[u32]) -> Result<Vec<u8>, String> {
    let state_count = value_counts
        .iter()
        .try_fold(1_u32, |acc, n| acc.checked_mul(*n))
        .ok_or("state count overflow")?;
    let span = block
        .max_state_id
        .checked_sub(block.min_state_id)
        .and_then(|d| d.checked_add(1))
        .ok_or("bad state id range")?;
    if span != state_count {
        return Err(format!(
            "{}: {span} state ids but {state_count} property combinations",
            block.name
        ));
    }
    let mut offset = block
        .default_state
        .checked_sub(block.min_state_id)
        .ok_or("default state below minStateId")?;
    let mut defaults = vec![0_u8; value_counts.len()];
    for (slot, count) in defaults.iter_mut().zip(value_counts).rev() {
        let index = offset.checked_rem(*count).ok_or("empty property")?;
        *slot = u8::try_from(index).map_err(|e| e.to_string())?;
        offset = offset.checked_div(*count).ok_or("empty property")?;
    }
    Ok(defaults)
}

/// The item that places `block`, if any (e.g. `wall_torch` -> `torch`, `water` -> none).
fn item_for(block: &str, items: &BTreeSet<&str>) -> Option<String> {
    if NO_ITEM.contains(&block) {
        return None;
    }
    let mut candidates = Vec::new();
    // Overrides win over a same-named item: the `wheat` crop is planted from `wheat_seeds`.
    if let Some((_, item)) = ITEM_OVERRIDES.iter().find(|(b, _)| *b == block) {
        candidates.push((*item).to_owned());
    }
    candidates.push(block.to_owned());
    if block.starts_with("potted_") {
        candidates.push("flower_pot".to_owned());
    }
    if block.ends_with("candle_cake") {
        candidates.push("cake".to_owned());
    }
    // wall_torch -> torch, oak_wall_sign -> oak_sign, skeleton_wall_skull -> skeleton_skull.
    if let Some(rest) = block.strip_prefix("wall_") {
        candidates.push(rest.to_owned());
    }
    if block.contains("_wall_") {
        candidates.push(block.replacen("_wall_", "_", 1));
    }
    candidates.into_iter().find(|c| items.contains(c.as_str()))
}

fn build_table(
    version: &str,
    data_version: i32,
    blocks: &[McBlock],
    items: &[McItem],
) -> Result<TableFile, String> {
    let item_names: BTreeSet<&str> = items.iter().map(|i| i.name.as_str()).collect();
    let mut properties: Vec<PropertyRecord> = Vec::new();
    let mut property_index: HashMap<PropertyRecord, u16> = HashMap::new();
    let mut table_items: Vec<String> = Vec::new();
    let mut item_index: HashMap<String, u16> = HashMap::new();
    let mut records = Vec::with_capacity(blocks.len());

    for block in blocks {
        let mut block_properties = Vec::with_capacity(block.states.len());
        let mut value_counts = Vec::with_capacity(block.states.len());
        for state in &block.states {
            let record = PropertyRecord {
                name: state.name.clone(),
                values: property_values(state).map_err(|e| format!("{}: {e}", block.name))?,
            };
            let index = if let Some(index) = property_index.get(&record) {
                *index
            } else {
                let index = u16::try_from(properties.len()).map_err(|e| e.to_string())?;
                properties.push(record.clone());
                property_index.insert(record, index);
                index
            };
            block_properties.push(index);
            value_counts.push(state.num_values);
        }
        let defaults = default_indices(block, &value_counts)?;

        let mut flags = 0;
        if block.transparent {
            flags |= FLAG_TRANSPARENT;
        }
        if block.bounding_box == "block" {
            flags |= FLAG_SOLID_BOX;
        }
        if WATER_BLOCKS.contains(&block.name.as_str()) {
            flags |= FLAG_WATER;
        }
        if block.name == "lava" {
            flags |= FLAG_LAVA;
        }

        let item = match item_for(&block.name, &item_names) {
            Some(name) => Some(if let Some(index) = item_index.get(&name) {
                *index
            } else {
                let index = u16::try_from(table_items.len()).map_err(|e| e.to_string())?;
                table_items.push(name.clone());
                item_index.insert(name, index);
                index
            }),
            None => None,
        };

        records.push(BlockRecord {
            name: block.name.clone(),
            properties: block_properties,
            defaults,
            min_state_id: block.min_state_id,
            emit_light: block.emit_light,
            filter_light: block.filter_light,
            flags,
            item,
        });
    }

    Ok(TableFile {
        format_version: FORMAT_VERSION,
        minecraft_version: version.to_owned(),
        data_version,
        properties,
        items: table_items,
        blocks: records,
    })
}

fn write_index(
    path: &Path,
    generated: &[(String, i32, String)],
    releases: &[(String, i32)],
) -> Result<(), String> {
    let mut out = String::from(
        "// @generated by `cargo run -p xtask -- gen-blockdata`. Do not edit.\n\n\
         /// Embedded tables: (Minecraft version, `DataVersion`, postcard bytes), oldest first.\n\
         pub static TABLES: &[(&str, i32, &[u8])] = &[\n",
    );
    for (version, data_version, file) in generated {
        let _ = writeln!(
            out,
            "    (\"{version}\", {data_version}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/data/{file}\"))),"
        );
    }
    out.push_str(
        "];\n\n/// Minecraft releases since 1.13 and their `DataVersion`, oldest first.\n\
         pub static RELEASES: &[(&str, i32)] = &[\n",
    );
    for (version, data_version) in releases {
        let _ = writeln!(out, "    (\"{version}\", {data_version}),");
    }
    out.push_str("];\n");
    std::fs::write(path, out).map_err(|e| format!("{}: {e}", path.display()))
}

fn write_license(
    path: &Path,
    commit: &str,
    generated: &[(String, i32, String)],
) -> Result<(), String> {
    let mut files = String::new();
    for (version, _, file) in generated {
        let _ = writeln!(files, "- `{file}` (Minecraft {version})");
    }
    let text = format!(
        "# Block data attribution\n\n\
         The `*.postcard` tables in this directory are derived from\n\
         [PrismarineJS minecraft-data](https://github.com/{REPO}) at commit\n\
         `{commit}` (`data/pc/<version>/blocks.json`, `items.json`,\n\
         `dataPaths.json` and `pc/common/protocolVersions.json`), reduced to block names, state\n\
         properties, light values, transparency and block-to-item names.\n\n\
         minecraft-data is published under the MIT licence (stated in its README; the repository\n\
         has no separate LICENSE file). The README also notes that some data was extracted from\n\
         wiki.vg and minecraft.gamepedia.com. No Mojang assets (textures, models, sounds, code) are\n\
         included.\n\n\
         Regenerate with `cargo run -p xtask -- gen-blockdata`.\n\n\
         {files}\n\
         ## MIT License\n\n\
         Copyright (c) PrismarineJS contributors\n\n\
         Permission is hereby granted, free of charge, to any person obtaining a copy of this\n\
         software and associated documentation files (the \"Software\"), to deal in the Software\n\
         without restriction, including without limitation the rights to use, copy, modify, merge,\n\
         publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons\n\
         to whom the Software is furnished to do so, subject to the following conditions:\n\n\
         The above copyright notice and this permission notice shall be included in all copies or\n\
         substantial portions of the Software.\n\n\
         THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED,\n\
         INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR\n\
         PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE\n\
         FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR\n\
         OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER\n\
         DEALINGS IN THE SOFTWARE.\n"
    );
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}
