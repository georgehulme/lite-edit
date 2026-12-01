//! The programs Iris knows, their pipeline groups and their fallback chains.

/// Which pass a program belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProgramGroup {
    /// `setup*` (compute only), run once when the pipeline is created.
    Setup,
    /// `begin*` full-screen passes at the start of a frame.
    Begin,
    /// `shadow*` geometry passes.
    Shadow,
    /// `shadowcomp*` full-screen passes over the shadow buffers.
    ShadowComposite,
    /// `prepare*` full-screen passes before terrain.
    Prepare,
    /// `gbuffers_*` geometry passes.
    Gbuffers,
    /// `deferred*` full-screen passes after opaque geometry.
    Deferred,
    /// `composite*` full-screen passes after translucent geometry.
    Composite,
    /// `final`, which writes to the screen.
    Final,
}

impl ProgramGroup {
    /// Whether programs in this group draw world geometry (as opposed to full-screen quads).
    #[must_use]
    pub const fn is_geometry(self) -> bool {
        matches!(self, Self::Shadow | Self::Gbuffers)
    }

    /// The stage name used by `texture.<stage>.<name>` in `shaders.properties`.
    #[must_use]
    pub const fn texture_stage(self) -> &'static str {
        match self {
            Self::Setup => "setup",
            Self::Begin => "begin",
            Self::Shadow => "shadow",
            Self::ShadowComposite => "shadowcomp",
            Self::Prepare => "prepare",
            Self::Gbuffers => "gbuffers",
            Self::Deferred => "deferred",
            Self::Composite | Self::Final => "composite",
        }
    }
}

/// A single (non-array) program and the program it falls back to when missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgramInfo {
    /// File base name, e.g. `gbuffers_terrain`.
    pub name: &'static str,
    /// The pass.
    pub group: ProgramGroup,
    /// The program used instead when this one is missing or disabled.
    pub fallback: Option<&'static str>,
}

const fn program(
    name: &'static str,
    group: ProgramGroup,
    fallback: Option<&'static str>,
) -> ProgramInfo {
    ProgramInfo {
        name,
        group,
        fallback,
    }
}

use ProgramGroup::{Gbuffers, Shadow};

/// Shadow and gbuffers programs, in Iris's order, with fallbacks. Distant Horizons programs
/// (`dh_*`) are not listed: they need the DH mod's vertex format and are never loaded.
pub const PROGRAMS: [ProgramInfo; 35] = [
    program("shadow", Shadow, None),
    program("shadow_solid", Shadow, Some("shadow")),
    program("shadow_cutout", Shadow, Some("shadow")),
    program("shadow_water", Shadow, Some("shadow")),
    program("shadow_entities", Shadow, Some("shadow")),
    program("shadow_lightning", Shadow, Some("shadow_entities")),
    program("shadow_block", Shadow, Some("shadow")),
    program("gbuffers_basic", Gbuffers, None),
    program("gbuffers_line", Gbuffers, Some("gbuffers_basic")),
    program("gbuffers_textured", Gbuffers, Some("gbuffers_basic")),
    program("gbuffers_textured_lit", Gbuffers, Some("gbuffers_textured")),
    program("gbuffers_skybasic", Gbuffers, Some("gbuffers_basic")),
    program("gbuffers_skytextured", Gbuffers, Some("gbuffers_textured")),
    program("gbuffers_clouds", Gbuffers, Some("gbuffers_textured")),
    program("gbuffers_terrain", Gbuffers, Some("gbuffers_textured_lit")),
    program("gbuffers_terrain_solid", Gbuffers, Some("gbuffers_terrain")),
    program(
        "gbuffers_terrain_cutout",
        Gbuffers,
        Some("gbuffers_terrain"),
    ),
    program(
        "gbuffers_terrain_cutout_mip",
        Gbuffers,
        Some("gbuffers_terrain_cutout"),
    ),
    program("gbuffers_damagedblock", Gbuffers, Some("gbuffers_terrain")),
    program("gbuffers_block", Gbuffers, Some("gbuffers_terrain")),
    program(
        "gbuffers_block_translucent",
        Gbuffers,
        Some("gbuffers_block"),
    ),
    program("gbuffers_beaconbeam", Gbuffers, Some("gbuffers_textured")),
    program("gbuffers_item", Gbuffers, Some("gbuffers_textured_lit")),
    program("gbuffers_entities", Gbuffers, Some("gbuffers_textured_lit")),
    program(
        "gbuffers_entities_translucent",
        Gbuffers,
        Some("gbuffers_entities"),
    ),
    program("gbuffers_lightning", Gbuffers, Some("gbuffers_entities")),
    program(
        "gbuffers_particles",
        Gbuffers,
        Some("gbuffers_textured_lit"),
    ),
    program(
        "gbuffers_particles_translucent",
        Gbuffers,
        Some("gbuffers_particles"),
    ),
    program(
        "gbuffers_entities_glowing",
        Gbuffers,
        Some("gbuffers_entities"),
    ),
    program("gbuffers_armor_glint", Gbuffers, Some("gbuffers_textured")),
    program("gbuffers_spidereyes", Gbuffers, Some("gbuffers_textured")),
    program("gbuffers_hand", Gbuffers, Some("gbuffers_textured_lit")),
    program("gbuffers_weather", Gbuffers, Some("gbuffers_textured_lit")),
    program("gbuffers_water", Gbuffers, Some("gbuffers_terrain")),
    program("gbuffers_hand_water", Gbuffers, Some("gbuffers_hand")),
];

/// Program arrays (`composite`, `composite1` ... `composite99`) and their groups, in pipeline
/// order.
pub const PROGRAM_ARRAYS: [(&str, ProgramGroup); 6] = [
    ("setup", ProgramGroup::Setup),
    ("begin", ProgramGroup::Begin),
    ("shadowcomp", ProgramGroup::ShadowComposite),
    ("prepare", ProgramGroup::Prepare),
    ("deferred", ProgramGroup::Deferred),
    ("composite", ProgramGroup::Composite),
];

/// Entries per program array (`<base>`, `<base>1` ... `<base>99`).
pub const PROGRAM_ARRAY_LEN: u32 = 100;

/// Looks up a single (non-array) program.
#[must_use]
pub fn program_info(name: &str) -> Option<&'static ProgramInfo> {
    PROGRAMS.iter().find(|p| p.name == name)
}

/// `name` followed by its fallbacks, e.g. `gbuffers_terrain`, `gbuffers_textured_lit`,
/// `gbuffers_textured`, `gbuffers_basic`. Array and unknown programs have no fallbacks.
#[must_use]
pub fn fallback_chain(name: &str) -> Vec<&str> {
    let mut chain = vec![name];
    let mut current = program_info(name);
    while let Some(next) = current.and_then(|p| p.fallback) {
        if chain.contains(&next) {
            break;
        }
        chain.push(next);
        current = program_info(next);
    }
    chain
}

/// The group of any program name, including array members like `composite12` and `final`.
#[must_use]
pub fn program_group(name: &str) -> Option<ProgramGroup> {
    if name == "final" {
        return Some(ProgramGroup::Final);
    }
    if let Some(info) = program_info(name) {
        return Some(info.group);
    }
    PROGRAM_ARRAYS.iter().find_map(|(base, group)| {
        let index = name.strip_prefix(base)?;
        let valid = index.is_empty()
            || (!index.starts_with('0')
                && index.parse::<u32>().is_ok_and(|i| i < PROGRAM_ARRAY_LEN));
        valid.then_some(*group)
    })
}

/// Every program name in pipeline order: setup, begin, shadow, shadowcomp, prepare, gbuffers,
/// deferred, composite, final.
#[must_use]
pub fn all_programs() -> Vec<(String, ProgramGroup)> {
    let array = |base: &'static str, group: ProgramGroup| {
        (0..PROGRAM_ARRAY_LEN).map(move |i| {
            let name = if i == 0 {
                base.to_owned()
            } else {
                format!("{base}{i}")
            };
            (name, group)
        })
    };
    let singles = |group: ProgramGroup| {
        PROGRAMS
            .iter()
            .filter(move |p| p.group == group)
            .map(|p| (p.name.to_owned(), p.group))
    };
    let mut out = Vec::new();
    for (base, group) in PROGRAM_ARRAYS {
        if group == ProgramGroup::ShadowComposite {
            out.extend(singles(ProgramGroup::Shadow));
        }
        if group == ProgramGroup::Deferred {
            out.extend(singles(ProgramGroup::Gbuffers));
        }
        out.extend(array(base, group));
    }
    out.push(("final".to_owned(), ProgramGroup::Final));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_chains_follow_iris() {
        assert_eq!(
            fallback_chain("gbuffers_terrain_cutout_mip"),
            [
                "gbuffers_terrain_cutout_mip",
                "gbuffers_terrain_cutout",
                "gbuffers_terrain",
                "gbuffers_textured_lit",
                "gbuffers_textured",
                "gbuffers_basic"
            ]
        );
        assert_eq!(
            fallback_chain("gbuffers_hand_water"),
            [
                "gbuffers_hand_water",
                "gbuffers_hand",
                "gbuffers_textured_lit",
                "gbuffers_textured",
                "gbuffers_basic"
            ]
        );
        assert_eq!(fallback_chain("composite3"), ["composite3"]);
    }

    #[test]
    fn groups_and_order() {
        assert_eq!(program_group("composite99"), Some(ProgramGroup::Composite));
        assert_eq!(program_group("composite100"), None);
        assert_eq!(program_group("composite01"), None);
        assert_eq!(
            program_group("shadowcomp"),
            Some(ProgramGroup::ShadowComposite)
        );
        let all = all_programs();
        let position = |name: &str| all.iter().position(|(n, _)| n == name).unwrap();
        assert!(position("begin") < position("shadow"));
        assert!(position("shadow") < position("shadowcomp"));
        assert!(position("prepare99") < position("gbuffers_basic"));
        assert!(position("gbuffers_hand_water") < position("deferred"));
        assert_eq!(all.last().unwrap().0, "final");
    }
}
