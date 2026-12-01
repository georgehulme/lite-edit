//! The host environment a pack is compiled for, and the standard macros Iris/OptiFine define
//! from it (`MC_VERSION`, `MC_GL_VERSION`, `IS_IRIS`, `MC_OS_*`, `MC_RENDER_STAGE_*`, ...).

use crate::preprocess::Defines;

/// The GLSL dialect patched shaders target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GlslTarget {
    /// `#version 410 core` (macOS: OpenGL 4.1 core).
    Core410,
    /// `#version 460 core` (Linux and Windows: OpenGL 4.6 core).
    Core460,
}

impl GlslTarget {
    /// The `#version` number.
    #[must_use]
    pub const fn version(self) -> u32 {
        match self {
            Self::Core410 => 410,
            Self::Core460 => 460,
        }
    }

    /// The target for a context's major/minor GL version (4.6+ → 460, otherwise 410).
    #[must_use]
    pub const fn for_gl_version(major: u32, minor: u32) -> Self {
        if major > 4 || (major == 4 && minor >= 6) {
            Self::Core460
        } else {
            Self::Core410
        }
    }
}

/// The operating system macro (`MC_OS_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    /// `MC_OS_LINUX`
    Linux,
    /// `MC_OS_WINDOWS`
    Windows,
    /// `MC_OS_MAC`
    Mac,
    /// `MC_OS_OTHER`
    Other,
}

impl Os {
    /// The OS this binary was built for.
    #[must_use]
    pub const fn current() -> Self {
        if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Mac
        } else {
            Self::Other
        }
    }
}

/// Render stage constants Iris defines (`MC_RENDER_STAGE_<NAME>`), in value order from 0.
pub const RENDER_STAGES: [&str; 24] = [
    "NONE",
    "SKY",
    "SUNSET",
    "CUSTOM_SKY",
    "SUN",
    "MOON",
    "STARS",
    "VOID",
    "TERRAIN_SOLID",
    "TERRAIN_CUTOUT_MIPPED",
    "TERRAIN_CUTOUT",
    "ENTITIES",
    "BLOCK_ENTITIES",
    "DESTROY",
    "OUTLINE",
    "DEBUG",
    "HAND_SOLID",
    "TERRAIN_TRANSLUCENT",
    "TRIPWIRE",
    "PARTICLES",
    "CLOUDS",
    "RAIN_SNOW",
    "WORLD_BORDER",
    "HAND_TRANSLUCENT",
];

/// Everything the standard macros depend on.
#[derive(Clone, Debug, PartialEq)]
pub struct Environment {
    /// The patch target; also drives `MC_GL_VERSION`/`MC_GLSL_VERSION`.
    pub target: GlslTarget,
    /// Minecraft version in shader-pack encoding: `1.21.4` → `12104`.
    pub mc_version: u32,
    /// Iris version encoded like `MC_VERSION` (`1.8.0` → `10800`).
    pub iris_version: u32,
    /// Operating system.
    pub os: Os,
    /// `GL_VENDOR`, for `MC_GL_VENDOR_*`.
    pub gl_vendor: String,
    /// `GL_RENDERER`, for `MC_GL_RENDERER_*`.
    pub gl_renderer: String,
    /// `MC_RENDER_QUALITY`
    pub render_quality: f32,
    /// `MC_SHADOW_QUALITY`
    pub shadow_quality: f32,
    /// `MC_HAND_DEPTH`
    pub hand_depth: f32,
    /// Extensions reported as available; each gets `<name>` and `MC_<name>` macros.
    pub extensions: Vec<String>,
}

impl Environment {
    /// Defaults for `target`: Minecraft 1.21.4, Iris 1.8.0, the current OS, unknown GPU, and the
    /// extensions that are core in OpenGL 4.1.
    #[must_use]
    pub fn new(target: GlslTarget) -> Self {
        Self {
            target,
            mc_version: 12104,
            iris_version: 10800,
            os: Os::current(),
            gl_vendor: String::new(),
            gl_renderer: String::new(),
            render_quality: 1.0,
            shadow_quality: 1.0,
            hand_depth: 0.125,
            extensions: [
                "GL_ARB_shader_texture_lod",
                "GL_ARB_explicit_attrib_location",
                "GL_ARB_gpu_shader5",
                "GL_ARB_texture_gather",
                "GL_ARB_texture_rectangle",
                "GL_EXT_gpu_shader4",
                "GL_ARB_shading_language_packing",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        }
    }

    /// The macros to predefine while preprocessing GLSL and properties files.
    #[must_use]
    pub fn defines(&self) -> Defines {
        let mut defines = Defines::new();
        let mut set = |name: &str, value: String| {
            defines.insert(name.to_owned(), value);
        };
        let version = self.target.version().to_string();
        set("MC_VERSION", self.mc_version.to_string());
        set("MC_GL_VERSION", version.clone());
        set("MC_GLSL_VERSION", version);
        set("IS_IRIS", String::new());
        set("IRIS_VERSION", self.iris_version.to_string());
        set("MC_RENDER_QUALITY", float(self.render_quality));
        set("MC_SHADOW_QUALITY", float(self.shadow_quality));
        set("MC_HAND_DEPTH", float(self.hand_depth));
        let os = match self.os {
            Os::Linux => "MC_OS_LINUX",
            Os::Windows => "MC_OS_WINDOWS",
            Os::Mac => "MC_OS_MAC",
            Os::Other => "MC_OS_OTHER",
        };
        set(os, String::new());
        set(vendor_macro(&self.gl_vendor), String::new());
        set(renderer_macro(&self.gl_renderer), String::new());
        for (value, stage) in RENDER_STAGES.iter().enumerate() {
            set(&format!("MC_RENDER_STAGE_{stage}"), value.to_string());
        }
        for extension in &self.extensions {
            set(extension, "1".to_owned());
            set(&format!("MC_{extension}"), String::new());
        }
        defines
    }
}

fn float(value: f32) -> String {
    let text = value.to_string();
    if text.contains(['.', 'e', 'E']) {
        text
    } else {
        format!("{text}.0")
    }
}

fn vendor_macro(vendor: &str) -> &'static str {
    let vendor = vendor.to_ascii_lowercase();
    if vendor.starts_with("ati") {
        "MC_GL_VENDOR_ATI"
    } else if vendor.contains("amd") {
        "MC_GL_VENDOR_AMD"
    } else if vendor.contains("intel") {
        "MC_GL_VENDOR_INTEL"
    } else if vendor.contains("nvidia") {
        "MC_GL_VENDOR_NVIDIA"
    } else if vendor.contains("mesa") || vendor.contains("collabora") {
        "MC_GL_VENDOR_MESA"
    } else if vendor.contains("x.org") {
        "MC_GL_VENDOR_XORG"
    } else {
        "MC_GL_VENDOR_OTHER"
    }
}

fn renderer_macro(renderer: &str) -> &'static str {
    let renderer = renderer.to_ascii_lowercase();
    if renderer.contains("radeon") {
        "MC_GL_RENDERER_RADEON"
    } else if renderer.contains("geforce") {
        "MC_GL_RENDERER_GEFORCE"
    } else if renderer.contains("quadro") {
        "MC_GL_RENDERER_QUADRO"
    } else if renderer.contains("intel") {
        "MC_GL_RENDERER_INTEL"
    } else if renderer.contains("gallium")
        || renderer.contains("llvmpipe")
        || renderer.contains("d3d12")
    {
        "MC_GL_RENDERER_GALLIUM"
    } else if renderer.contains("mesa") {
        "MC_GL_RENDERER_MESA"
    } else {
        "MC_GL_RENDERER_OTHER"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_macros() {
        let mut env = Environment::new(GlslTarget::Core410);
        env.os = Os::Mac;
        env.gl_vendor = "NVIDIA Corporation".to_owned();
        env.gl_renderer = "D3D12 (NVIDIA GeForce RTX 3080)".to_owned();
        let defines = env.defines();
        assert_eq!(defines["MC_GL_VERSION"], "410");
        assert_eq!(defines["MC_VERSION"], "12104");
        assert_eq!(defines["MC_RENDER_QUALITY"], "1.0");
        assert_eq!(defines["MC_RENDER_STAGE_TERRAIN_SOLID"], "8");
        assert!(defines.contains_key("IS_IRIS"));
        assert!(defines.contains_key("MC_OS_MAC"));
        assert!(defines.contains_key("MC_GL_VENDOR_NVIDIA"));
        assert!(defines.contains_key("MC_GL_RENDERER_GEFORCE"));
        assert_eq!(defines["GL_ARB_shader_texture_lod"], "1");
        assert_eq!(GlslTarget::for_gl_version(4, 6), GlslTarget::Core460);
        assert_eq!(GlslTarget::for_gl_version(4, 1), GlslTarget::Core410);
    }
}
