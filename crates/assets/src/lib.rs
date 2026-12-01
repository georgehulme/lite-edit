//! Resource pack stack, vanilla asset provider, model baking, and texture atlases.
//!
//! The crate is headless: it reads Java Edition resource packs (1.13+), resolves blockstates and
//! models, bakes them into block-space quads, and stitches the referenced textures into atlases.
//! Problems with pack contents are reported as [`Diagnostic`]s rather than errors or panics.

pub mod atlas;
mod diagnostic;
mod location;
pub mod model;
pub mod pack;
mod render_layer;
pub mod source;
pub mod tint;
pub mod vanilla;

pub use diagnostic::{Diagnostic, Severity};
pub use location::ResourceLocation;
pub use render_layer::RenderLayer;

/// Parses JSON, tolerating a leading UTF-8 byte order mark.
pub(crate) fn parse_json(bytes: &[u8]) -> Result<serde_json::Value, serde_json::Error> {
    serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes))
}

/// Truncating float → `u32` conversion, saturating at the range ends (NaN → 0).
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "float-to-int `as` saturates, which is the intent"
)]
pub(crate) const fn float_to_u32(v: f64) -> u32 {
    v as u32
}

/// Exact `u32` → `f32` conversion for values up to 2^24 (atlas and texture sizes).
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "callers pass small sizes that are exactly representable"
)]
pub(crate) const fn u32_to_f32(v: u32) -> f32 {
    v as f32
}

#[cfg(test)]
pub(crate) mod test_util {
    /// A scratch directory under the workspace `target/` folder (tests must not use `/tmp`).
    pub fn scratch_dir() -> tempfile::TempDir {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/assets-test-scratch");
        std::fs::create_dir_all(&base).unwrap();
        tempfile::tempdir_in(base).unwrap()
    }
}
