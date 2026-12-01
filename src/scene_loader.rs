//! Turns an open schematic into GPU-ready data: finds vanilla assets, loads block models and the
//! atlas, then lights and meshes every region. Everything here runs off the UI thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use assets::model::BlockModels;
use assets::vanilla::{self, DiscoveryEnv, InstalledVersion};
use blockdata::BlockTable;
use mesher::{LightData, MeshContext, MeshOptions, NoBlockIds};
use renderer::{AtlasLevel, SectionUpload};
use schematic::Schematic;

/// Where the vanilla client jar comes from.
#[derive(Debug, PartialEq, Eq)]
pub enum JarChoice {
    /// A jar from a launcher install or the download cache.
    Found(PathBuf),
    /// Nothing local; this version can be downloaded from Mojang with the user's consent.
    Missing { version: String },
}

/// Finds the best local client jar for a schematic saved by `version` (data version
/// `data_version`): the oldest jar at least as new, so every block exists and keeps its name;
/// otherwise the newest jar available.
pub fn find_jar(version: &str, data_version: i32) -> JarChoice {
    let mut candidates: Vec<(PathBuf, String)> = DiscoveryEnv::from_system()
        .map_or_default(|env| vanilla::discover_installs(&env))
        .into_iter()
        .map(|InstalledVersion { version, path, .. }| (path, version))
        .collect();
    if let Some(cache) = vanilla::default_cache_dir() {
        candidates.extend(cached_versions(&cache));
    }
    choose(&candidates, data_version).map_or_else(
        || JarChoice::Missing {
            version: version.to_owned(),
        },
        JarChoice::Found,
    )
}

/// Every jar in the download cache (written only after its checksum matched) (`<cache>/versions/<version>/client.jar`).
fn cached_versions(cache: &Path) -> Vec<(PathBuf, String)> {
    let Ok(entries) = std::fs::read_dir(cache.join("versions")) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
        .filter_map(|version| {
            vanilla::cached_client_jar(cache, &version).map(|path| (path, version))
        })
        .collect()
}

fn choose(candidates: &[(PathBuf, String)], data_version: i32) -> Option<PathBuf> {
    let known: Vec<(&PathBuf, i64)> = candidates
        .iter()
        .filter_map(|(path, version)| {
            vanilla::data_version_for_version(version).map(|dv| (path, i64::from(dv)))
        })
        .collect();
    let target = i64::from(data_version);
    let newer_or_equal = known
        .iter()
        .filter(|(_, dv)| *dv >= target)
        .min_by_key(|(_, dv)| *dv);
    let newest = known.iter().max_by_key(|(_, dv)| *dv);
    newer_or_equal
        .or(newest)
        .map(|(path, _)| (*path).clone())
        .or_else(|| candidates.first().map(|(path, _)| path.clone()))
}

/// Downloads the client jar for `version` into the per-user cache, verifying its checksum.
pub fn download_jar(version: &str) -> Result<PathBuf, String> {
    let cache = vanilla::default_cache_dir().ok_or("no cache folder on this system")?;
    vanilla::download_client_jar(&vanilla::UreqClient::new(), version, &cache)
        .map_err(|error| error.to_string())
}

/// Loads every block model and stitches the atlas from a client jar.
pub fn load_models(jar: &Path) -> Result<Arc<BlockModels>, String> {
    let (stack, _format) = vanilla::open_client(jar).map_err(|error| error.to_string())?;
    BlockModels::load(stack)
        .map(Arc::new)
        .map_err(|error| error.to_string())
}

/// The atlas mip levels in the form the renderer uploads.
pub fn atlas_levels(models: &BlockModels) -> Vec<AtlasLevel> {
    models
        .atlas()
        .color_levels()
        .iter()
        .map(|image| AtlasLevel {
            width: image.width(),
            height: image.height(),
            rgba: image.as_raw().clone(),
        })
        .collect()
}

/// Lights and meshes every region. Section keys use the region's index in the schematic.
pub fn mesh(schematic: &Schematic, table: &BlockTable, models: &BlockModels) -> Vec<SectionUpload> {
    let mut uploads = Vec::new();
    for (index, region) in (0_u32..).zip(schematic.regions()) {
        let light = LightData::compute(region, table);
        let context = MeshContext {
            models,
            table,
            light: &light,
            ids: &NoBlockIds,
            options: MeshOptions::default(),
        };
        for mesh in mesher::mesh_region(region, &context) {
            uploads.push(SectionUpload {
                key: (index, mesh.coord),
                region_origin: region.position(),
                mesh,
            });
        }
    }
    uploads
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jar(version: &str) -> (PathBuf, String) {
        (PathBuf::from(format!("{version}.jar")), version.to_owned())
    }

    #[test]
    fn prefers_the_oldest_jar_at_least_as_new_as_the_schematic() {
        let jars = [jar("1.21.4"), jar("1.18.2"), jar("1.20.1")];
        let target = vanilla::data_version_for_version("1.18.2")
            .and_then(|dv| i32::try_from(dv).ok())
            .unwrap();
        assert_eq!(choose(&jars, target), Some(PathBuf::from("1.18.2.jar")));
    }

    #[test]
    fn falls_back_to_the_newest_jar_when_all_are_older() {
        let jars = [jar("1.16.5"), jar("1.18.2")];
        assert_eq!(choose(&jars, i32::MAX), Some(PathBuf::from("1.18.2.jar")));
        assert_eq!(choose(&[], 0), None);
    }
}
