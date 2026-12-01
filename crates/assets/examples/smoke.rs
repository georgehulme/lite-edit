//! Smoke test against a real client jar.
//!
//! `cargo run --release -p assets --example smoke -- [version | path/to/client.jar]`
//!
//! Without a path, downloads the client jar for `version` (default: latest release) into
//! `target/mc-cache` with the crate's own downloader. Never commit the downloaded files.
//! Set `SMOKE_VERBOSE=1` to print every diagnostic.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::Instant;

use assets::atlas::SpriteId;
use assets::model::{BlockModels, BlockStateDef, BlockStateRef};
use assets::pack::{PackKind, PackStack};
use assets::source::ZipSource;
use assets::vanilla::{self, ClientVersionInfo, UreqClient};
use assets::{ResourceLocation, Severity};

fn main() -> Result<(), Box<dyn Error>> {
    let (jar, version_id) = client_jar(std::env::args().nth(1).as_deref())?;

    let started = Instant::now();
    let source = ZipSource::open(&jar)?;
    let info = ClientVersionInfo::read(&source).unwrap_or_default();
    let format = vanilla::client_pack_format(&source, version_id.as_deref())
        .ok_or("cannot determine pack format")?;
    println!(
        "version.json: id={:?} data_version={:?} pack_version={:?} -> pack_format {format}",
        info.id, info.data_version, info.pack_version
    );
    let mut stack = PackStack::new(format);
    stack.push(Box::new(source), PackKind::Vanilla);
    let models = BlockModels::load(stack)?;
    let load_time = started.elapsed();

    let started = Instant::now();
    bake_everything(&models);
    println!("load: {load_time:.2?}, bake all: {:.2?}", started.elapsed());
    let atlas = models.atlas();
    println!(
        "atlas: {}x{}, {} sprites, {} mip levels",
        atlas.width(),
        atlas.height(),
        atlas.sprites().len(),
        atlas.color_levels().len()
    );
    report_diagnostics(&models);
    Ok(())
}

fn client_jar(arg: Option<&str>) -> Result<(PathBuf, Option<String>), Box<dyn Error>> {
    if let Some(path) = arg.filter(|p| {
        Path::new(p)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("jar"))
    }) {
        return Ok((PathBuf::from(path), None));
    }
    let http = UreqClient::new();
    let version = if let Some(v) = arg.filter(|a| !a.is_empty()) {
        v.to_owned()
    } else {
        let versions = vanilla::fetch_version_list(&http)?;
        versions
            .into_iter()
            .find(|v| v.kind == "release")
            .ok_or("no release in manifest")?
            .id
    };
    let cache = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/mc-cache");
    let started = Instant::now();
    let path = vanilla::download_client_jar(&http, &version, &cache)?;
    println!(
        "client jar {version}: {} ({:.1?})",
        path.display(),
        started.elapsed()
    );
    Ok((path, Some(version)))
}

fn bake_everything(models: &BlockModels) {
    let mut names: Vec<&str> = models.blockstate_names().collect();
    names.sort_unstable();
    let (mut states, mut quads, mut placeholders) = (0_usize, 0_usize, 0_usize);
    for name in &names {
        let prop_sets: Vec<Vec<(String, String)>> = match models.blockstate(name) {
            Some(BlockStateDef::Variants(entries)) => {
                entries.iter().map(|(key, _)| key.clone()).collect()
            }
            _ => vec![Vec::new()],
        };
        for props in prop_sets {
            let block = models.block_model(BlockStateRef {
                name,
                properties: &props,
            });
            states = states.saturating_add(1);
            for model in block.select([0, 64, 0]) {
                quads = quads.saturating_add(model.quads.len());
                if model.quads.iter().any(|q| q.sprite == SpriteId::MISSING) {
                    placeholders = placeholders.saturating_add(1);
                }
            }
        }
    }
    let items: Vec<ResourceLocation> = models
        .stack()
        .list_resources("models", ".json")
        .into_iter()
        .filter(|l| l.path.starts_with("item/"))
        .collect();
    let item_quads = items.iter().fold(0_usize, |n, item| {
        n.saturating_add(models.item_model(item).quads.len())
    });
    println!("blockstates: {}", names.len());
    println!(
        "baked states: {states} ({quads} quads, {placeholders} models using the missing sprite)"
    );
    println!("item models: {} ({item_quads} quads)", items.len());
}

fn report_diagnostics(models: &BlockModels) {
    let diagnostics = models.diagnostics();
    let mut by_kind: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for d in &diagnostics {
        let severity = if d.severity == Severity::Error {
            "error"
        } else {
            "warning"
        };
        let kind = d.subject.split_whitespace().next().unwrap_or("?");
        let count = by_kind.entry((severity, kind)).or_default();
        *count = count.saturating_add(1);
    }
    println!("diagnostics: {}", diagnostics.len());
    for ((severity, kind), count) in &by_kind {
        println!("  {severity:7} {kind:12} {count}");
    }
    let limit = if std::env::var_os("SMOKE_VERBOSE").is_some() {
        usize::MAX
    } else {
        40
    };
    for d in diagnostics.iter().take(limit) {
        println!("  - {d}");
    }
}
