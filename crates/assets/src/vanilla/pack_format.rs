//! Resource pack format lookup by version id or data version, and `version.json` parsing.
//!
//! Tables generated from the Minecraft Wiki (Module:Protocol version/Versions, which backs the
//! "Pack format" and "Data version" pages: <https://minecraft.wiki/w/Pack_format>), retrieved
//! 2026-12-01. Combat-test and April Fools builds are excluded. For 1.21.9+ formats (`major.minor`)
//! only the major number is stored.

use serde_json::Value;

use crate::source::AssetSource;

/// `(first data version, resource pack format)` — each entry applies until the next one.
const DATA_VERSION_FORMATS: &[(u32, u32)] = &[
    (1519, 4),   // 1.13
    (2218, 5),   // 1.15 Pre-release 1
    (2576, 6),   // 1.16.2 Release Candidate 1
    (2681, 7),   // 20w45a
    (2836, 8),   // 21w39a
    (3080, 9),   // 22w11a
    (3205, 11),  // 22w42a
    (3208, 12),  // 22w45a
    (3330, 13),  // 1.19.4 Pre-release 1
    (3445, 14),  // 23w14a
    (3452, 15),  // 23w17a
    (3567, 16),  // 23w31a
    (3569, 17),  // 23w32a
    (3573, 18),  // 1.20.2 Pre-release 2
    (3684, 19),  // 23w42a
    (3686, 20),  // 23w43a
    (3690, 21),  // 23w45a
    (3693, 22),  // 1.20.3 Pre-Release 1
    (3804, 24),  // 24w03a
    (3809, 25),  // 24w05a
    (3815, 26),  // 24w06a
    (3819, 28),  // 24w09a
    (3823, 29),  // 24w11a
    (3824, 30),  // 24w12a
    (3826, 31),  // 24w13a
    (3832, 32),  // 1.20.5 Pre-Release 4
    (3940, 33),  // 24w18a
    (3946, 34),  // 24w21a
    (4058, 35),  // 24w33a
    (4060, 36),  // 24w34a
    (4063, 37),  // 24w36a
    (4065, 38),  // 24w37a
    (4066, 39),  // 24w38a
    (4072, 40),  // 24w40a
    (4073, 41),  // 1.21.2 Pre-Release 1
    (4075, 42),  // 1.21.2 Pre-Release 3
    (4174, 43),  // 24w44a
    (4177, 44),  // 24w45a
    (4178, 45),  // 24w46a
    (4179, 46),  // 1.21.4 Pre-Release 1
    (4298, 47),  // 25w02a
    (4304, 48),  // 25w03a
    (4308, 49),  // 25w04a
    (4310, 50),  // 25w05a
    (4313, 51),  // 25w06a
    (4315, 52),  // 25w07a
    (4316, 53),  // 25w08a
    (4319, 54),  // 25w10a
    (4320, 55),  // 1.21.5 Pre-Release 1
    (4422, 56),  // 25w15a
    (4423, 57),  // 25w16a
    (4425, 58),  // 25w17a
    (4426, 59),  // 25w18a
    (4427, 60),  // 25w19a
    (4428, 61),  // 25w20a
    (4429, 62),  // 25w21a
    (4430, 63),  // 1.21.6 Pre-Release 1
    (4437, 64),  // 1.21.7 Release Candidate 2
    (4534, 65),  // 25w31a
    (4539, 66),  // 25w34a
    (4542, 67),  // 25w35a
    (4545, 68),  // 25w36a
    (4547, 69),  // 25w37a
    (4653, 70),  // 25w41a
    (4655, 71),  // 25w43a
    (4659, 72),  // 25w44a
    (4660, 73),  // 25w45a
    (4662, 74),  // 25w46a
    (4663, 75),  // 1.21.11 Pre-Release 1
    (4764, 76),  // 26.1 Snapshot 1
    (4765, 77),  // 26.1 Snapshot 2
    (4767, 78),  // 26.1 Snapshot 3
    (4770, 79),  // 26.1 Snapshot 5
    (4774, 80),  // 26.1 Snapshot 6
    (4775, 81),  // 26.1 Snapshot 7
    (4778, 82),  // 26.1 Snapshot 10
    (4779, 83),  // 26.1 Snapshot 11
    (4780, 84),  // 26.1 Pre-Release 1
    (4883, 85),  // 26.2-snapshot-1
    (4886, 86),  // 26.2 Snapshot 3
    (4891, 87),  // 26.2 Snapshot 7
    (4894, 88),  // 26.2 Pre-Release 1
    (4998, 89),  // 26.3 Snapshot 1
    (4999, 90),  // 26.3 Snapshot 2
    (5001, 91),  // 26.3 Snapshot 3
    (5003, 92),  // 26.3 Snapshot 4
    (5004, 93),  // 26.3 Snapshot 5
    (5005, 94),  // 26.3 Snapshot 6
    (5009, 95),  // 26.3 Snapshot 7
    (5010, 96),  // 26.3 Snapshot 8
    (5015, 97),  // 26.3 Snapshot 10
    (5119, 98),  // 26.4 Snapshot 1
    (5120, 99),  // 26.4 Snapshot 2
    (5122, 100), // 26.4 Snapshot 3
    (5126, 101), // 26.4 Snapshot 6
    (5127, 102), // 26.4 Snapshot 7
    (5128, 103), // 26.4 Snapshot 8
    (5129, 104), // 26.4 Snapshot 9
];

/// Release version ids with their data version and resource pack format.
const RELEASES: &[(&str, u32, u32)] = &[
    ("1.13", 1519, 4),
    ("1.13.1", 1628, 4),
    ("1.13.2", 1631, 4),
    ("1.14", 1952, 4),
    ("1.14.1", 1957, 4),
    ("1.14.2", 1963, 4),
    ("1.14.3", 1968, 4),
    ("1.14.4", 1976, 4),
    ("1.15", 2225, 5),
    ("1.15.1", 2227, 5),
    ("1.15.2", 2230, 5),
    ("1.16", 2566, 5),
    ("1.16.1", 2567, 5),
    ("1.16.2", 2578, 6),
    ("1.16.3", 2580, 6),
    ("1.16.4", 2584, 6),
    ("1.16.5", 2586, 6),
    ("1.17", 2724, 7),
    ("1.17.1", 2730, 7),
    ("1.18", 2860, 8),
    ("1.18.1", 2865, 8),
    ("1.18.2", 2975, 8),
    ("1.19", 3105, 9),
    ("1.19.1", 3117, 9),
    ("1.19.2", 3120, 9),
    ("1.19.3", 3218, 12),
    ("1.19.4", 3337, 13),
    ("1.20", 3463, 15),
    ("1.20.1", 3465, 15),
    ("1.20.2", 3578, 18),
    ("1.20.3", 3698, 22),
    ("1.20.4", 3700, 22),
    ("1.20.5", 3837, 32),
    ("1.20.6", 3839, 32),
    ("1.21", 3953, 34),
    ("1.21.1", 3955, 34),
    ("1.21.2", 4080, 42),
    ("1.21.3", 4082, 42),
    ("1.21.4", 4189, 46),
    ("1.21.5", 4325, 55),
    ("1.21.6", 4435, 63),
    ("1.21.7", 4438, 64),
    ("1.21.8", 4440, 64),
    ("1.21.9", 4554, 69),
    ("1.21.10", 4556, 69),
    ("1.21.11", 4671, 75),
    ("26.1", 4786, 84),
    ("26.1.1", 4788, 84),
    ("26.1.2", 4790, 84),
    ("26.2", 4903, 88),
    ("26.3", 5023, 97),
];

/// The resource pack format of a release version id such as `1.21.4` (1.13 and later).
#[must_use]
pub fn pack_format_for_version(id: &str) -> Option<u32> {
    RELEASES
        .iter()
        .find(|(name, _, _)| *name == id)
        .map(|&(_, _, format)| format)
}

/// The resource pack format for a data version (`DataVersion` in schematics, `world_version` in
/// `version.json`). Covers snapshots too; `None` before 1.13.
#[must_use]
pub fn pack_format_for_data_version(data_version: u32) -> Option<u32> {
    DATA_VERSION_FORMATS
        .iter()
        .take_while(|(first, _)| *first <= data_version)
        .last()
        .map(|&(_, format)| format)
}

/// The data version of a release version id.
#[must_use]
pub fn data_version_for_version(id: &str) -> Option<u32> {
    RELEASES
        .iter()
        .find(|(name, _, _)| *name == id)
        .map(|&(_, dv, _)| dv)
}

/// Contents of a client jar's `version.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClientVersionInfo {
    /// Version id, e.g. `1.21.4`.
    pub id: Option<String>,
    /// `world_version` (data version).
    pub data_version: Option<u32>,
    /// `pack_version.resource` (or `resource_major`, or the plain integer of older jars).
    pub pack_version: Option<u32>,
}

impl ClientVersionInfo {
    /// Parses `version.json`; `None` if it is not a JSON object.
    #[must_use]
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let json = crate::parse_json(bytes).ok()?;
        json.as_object()?;
        let number = |v: Option<&Value>| {
            v.and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
        };
        let pack = json.get("pack_version");
        let pack_version = match pack {
            Some(Value::Object(o)) => {
                number(o.get("resource")).or_else(|| number(o.get("resource_major")))
            }
            other => number(other),
        };
        Some(Self {
            id: json.get("id").and_then(Value::as_str).map(str::to_owned),
            data_version: number(json.get("world_version")),
            pack_version,
        })
    }

    /// Reads `version.json` from the root of a client jar.
    #[must_use]
    pub fn read(jar: &dyn AssetSource) -> Option<Self> {
        Self::parse(&jar.read_file("version.json")?)
    }

    /// The resource pack format: `pack_version` when present (authoritative), else derived from
    /// the data version, else from the version id.
    #[must_use]
    pub fn resource_pack_format(&self) -> Option<u32> {
        self.pack_version
            .or_else(|| self.data_version.and_then(pack_format_for_data_version))
            .or_else(|| self.id.as_deref().and_then(pack_format_for_version))
    }
}

/// The resource pack format of a client jar: from its `version.json` when present (1.14+),
/// otherwise from the release table using `version_id` (e.g. the launcher's version folder name).
#[must_use]
pub fn client_pack_format(jar: &dyn AssetSource, version_id: Option<&str>) -> Option<u32> {
    ClientVersionInfo::read(jar)
        .and_then(|info| info.resource_pack_format())
        .or_else(|| version_id.and_then(pack_format_for_version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_agree_and_cover_boundaries() {
        for &(id, dv, format) in RELEASES {
            assert_eq!(pack_format_for_data_version(dv), Some(format), "{id}");
        }
        assert_eq!(pack_format_for_version("1.20.1"), Some(15));
        assert_eq!(pack_format_for_version("1.21.4"), Some(46));
        assert_eq!(pack_format_for_version("1.12.2"), None);
        assert_eq!(pack_format_for_data_version(1518), None);
        assert!(DATA_VERSION_FORMATS.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn version_json_prefers_pack_version() {
        let modern = ClientVersionInfo::parse(br#"{"id": "1.21.4", "world_version": 4189, "pack_version": {"resource": 99, "data": 61}}"#).unwrap();
        assert_eq!(modern.resource_pack_format(), Some(99));
        let new_style = ClientVersionInfo::parse(
            br#"{"id": "1.21.9", "pack_version": {"resource_major": 69, "resource_minor": 0}}"#,
        )
        .unwrap();
        assert_eq!(new_style.resource_pack_format(), Some(69));
        let old = ClientVersionInfo::parse(
            br#"{"id": "1.14.4", "world_version": 1976, "pack_version": 4}"#,
        )
        .unwrap();
        assert_eq!(old.resource_pack_format(), Some(4));
        let derived = ClientVersionInfo::parse(br#"{"id": "x", "world_version": 3465}"#).unwrap();
        assert_eq!(derived.resource_pack_format(), Some(15));
        assert_eq!(ClientVersionInfo::parse(b"[]"), None);
    }
}
