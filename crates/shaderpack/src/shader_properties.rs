//! Typed view of `shaders.properties` (after preprocessing).
//!
//! Covers program switches, blending, alpha test, buffer sizes, scaling, flips, custom textures and custom uniforms. Entries that are not
//! understood are kept in [`ShaderProperties::other`].

use std::collections::BTreeMap;

use crate::diagnostics::{Diagnostic, Severity, SourceLocation};
use crate::expr::Expr;
use crate::properties::Property;

/// A blend factor (`glBlendFuncSeparate` argument).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendFactor {
    /// `GL_ZERO`
    Zero,
    /// `GL_ONE`
    One,
    /// `GL_SRC_COLOR`
    SrcColor,
    /// `GL_ONE_MINUS_SRC_COLOR`
    OneMinusSrcColor,
    /// `GL_DST_COLOR`
    DstColor,
    /// `GL_ONE_MINUS_DST_COLOR`
    OneMinusDstColor,
    /// `GL_SRC_ALPHA`
    SrcAlpha,
    /// `GL_ONE_MINUS_SRC_ALPHA`
    OneMinusSrcAlpha,
    /// `GL_DST_ALPHA`
    DstAlpha,
    /// `GL_ONE_MINUS_DST_ALPHA`
    OneMinusDstAlpha,
    /// `GL_SRC_ALPHA_SATURATE`
    SrcAlphaSaturate,
}

impl BlendFactor {
    /// Parses a factor name such as `ONE_MINUS_SRC_ALPHA`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "ZERO" => Self::Zero,
            "ONE" => Self::One,
            "SRC_COLOR" => Self::SrcColor,
            "ONE_MINUS_SRC_COLOR" => Self::OneMinusSrcColor,
            "DST_COLOR" => Self::DstColor,
            "ONE_MINUS_DST_COLOR" => Self::OneMinusDstColor,
            "SRC_ALPHA" => Self::SrcAlpha,
            "ONE_MINUS_SRC_ALPHA" => Self::OneMinusSrcAlpha,
            "DST_ALPHA" => Self::DstAlpha,
            "ONE_MINUS_DST_ALPHA" => Self::OneMinusDstAlpha,
            "SRC_ALPHA_SATURATE" => Self::SrcAlphaSaturate,
            _ => return None,
        })
    }
}

/// Separate colour and alpha blend factors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlendMode {
    /// Source colour factor.
    pub src_color: BlendFactor,
    /// Destination colour factor.
    pub dst_color: BlendFactor,
    /// Source alpha factor.
    pub src_alpha: BlendFactor,
    /// Destination alpha factor.
    pub dst_alpha: BlendFactor,
}

/// A `blend.*` value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendSetting {
    /// `off`: blending disabled.
    Off,
    /// Blending with these factors.
    Mode(BlendMode),
}

impl BlendSetting {
    /// Parses `off` or four factor names.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        if value.trim().eq_ignore_ascii_case("off") {
            return Some(Self::Off);
        }
        let factors: Vec<BlendFactor> = value
            .split_whitespace()
            .map(BlendFactor::parse)
            .collect::<Option<_>>()?;
        match factors.as_slice() {
            [src_color, dst_color, src_alpha, dst_alpha] => Some(Self::Mode(BlendMode {
                src_color: *src_color,
                dst_color: *dst_color,
                src_alpha: *src_alpha,
                dst_alpha: *dst_alpha,
            })),
            _ => None,
        }
    }
}

/// An alpha comparison function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaFunction {
    /// Never passes.
    Never,
    /// `alpha < reference`
    Less,
    /// `alpha == reference`
    Equal,
    /// `alpha <= reference`
    LessOrEqual,
    /// `alpha > reference`
    Greater,
    /// `alpha != reference`
    NotEqual,
    /// `alpha >= reference`
    GreaterOrEqual,
    /// Always passes.
    Always,
}

/// An `alphaTest.*` value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AlphaTest {
    /// `off`
    Off,
    /// Discard fragments whose alpha fails `function` against `reference`.
    Test {
        /// The comparison.
        function: AlphaFunction,
        /// The reference value.
        reference: f32,
    },
}

impl AlphaTest {
    /// Parses `off` or `<FUNCTION> <reference>`.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let words: Vec<&str> = value.split_whitespace().collect();
        if let [word] = words.as_slice()
            && word.eq_ignore_ascii_case("off")
        {
            return Some(Self::Off);
        }
        let [function, reference] = words.as_slice() else {
            return None;
        };
        let function = match *function {
            "NEVER" => AlphaFunction::Never,
            "LESS" => AlphaFunction::Less,
            "EQUAL" => AlphaFunction::Equal,
            "LEQUAL" => AlphaFunction::LessOrEqual,
            "GREATER" => AlphaFunction::Greater,
            "NOTEQUAL" => AlphaFunction::NotEqual,
            "GEQUAL" => AlphaFunction::GreaterOrEqual,
            "ALWAYS" => AlphaFunction::Always,
            _ => return None,
        };
        Some(Self::Test {
            function,
            reference: reference.parse().ok()?,
        })
    }
}

/// A `size.buffer.*` value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BufferSize {
    /// Fixed pixel size (integers in the property).
    Absolute {
        /// Width in pixels.
        width: u32,
        /// Height in pixels.
        height: u32,
    },
    /// Fraction of the screen size (decimals in the property).
    Relative {
        /// Width factor.
        width: f32,
        /// Height factor.
        height: f32,
    },
}

impl BufferSize {
    /// Parses `<width> <height>`.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let words: Vec<&str> = value.split_whitespace().collect();
        let [w, h] = words.as_slice() else {
            return None;
        };
        if let (Ok(width), Ok(height)) = (w.parse(), h.parse()) {
            return Some(Self::Absolute { width, height });
        }
        Some(Self::Relative {
            width: w.parse().ok()?,
            height: h.parse().ok()?,
        })
    }
}

/// A `scale.*` value: the viewport is scaled and offset within the render targets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportScale {
    /// Scale factor.
    pub scale: f32,
    /// Horizontal offset (fraction of the target).
    pub offset_x: f32,
    /// Vertical offset (fraction of the target).
    pub offset_y: f32,
}

/// Where a custom texture comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextureSource {
    /// An image file in the pack, path relative to `shaders/`.
    File(String),
    /// A Minecraft resource location, e.g. `minecraft:textures/atlas/blocks.png`.
    Resource(String),
    /// A raw binary file with explicit layout.
    Raw {
        /// Path relative to `shaders/`.
        path: String,
        /// `TEXTURE_1D`, `TEXTURE_2D`, `TEXTURE_3D` or `TEXTURE_RECTANGLE`.
        target: String,
        /// GL internal format name, e.g. `RGBA8`.
        internal_format: String,
        /// 1 to 3 dimensions.
        size: Vec<u32>,
        /// GL pixel format name, e.g. `RGBA`.
        pixel_format: String,
        /// GL pixel type name, e.g. `UNSIGNED_BYTE`.
        pixel_type: String,
    },
}

impl TextureSource {
    /// Parses a `texture.*` value.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let words: Vec<&str> = value.split_whitespace().collect();
        match words.as_slice() {
            [single] => {
                let resource = single.contains(':') && !single.starts_with('/');
                Some(if resource {
                    Self::Resource((*single).to_owned())
                } else {
                    Self::File(single.trim_start_matches('/').to_owned())
                })
            }
            [path, target, internal_format, rest @ ..] => {
                let dims = match *target {
                    "TEXTURE_1D" => 1,
                    "TEXTURE_2D" | "TEXTURE_RECTANGLE" => 2,
                    "TEXTURE_3D" => 3,
                    _ => return None,
                };
                let (size, formats) = rest.split_at_checked(dims)?;
                let [pixel_format, pixel_type] = formats else {
                    return None;
                };
                Some(Self::Raw {
                    path: path.trim_start_matches('/').to_owned(),
                    target: (*target).to_owned(),
                    internal_format: (*internal_format).to_owned(),
                    size: size.iter().map(|s| s.parse().ok()).collect::<Option<_>>()?,
                    pixel_format: (*pixel_format).to_owned(),
                    pixel_type: (*pixel_type).to_owned(),
                })
            }
            _ => None,
        }
    }
}

/// A `texture.<stage>.<name>` (or `texture.noise`, `customTexture.<name>`) entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomTexture {
    /// `gbuffers`, `deferred`, `composite`, `prepare`, `shadowcomp`, `begin`; empty for
    /// `texture.noise` and `customTexture.*`, which apply everywhere.
    pub stage: String,
    /// Sampler name, e.g. `colortex4`, `noisetex` or a custom sampler name.
    pub name: String,
    /// The texture data.
    pub source: TextureSource,
}

/// The type of a custom uniform or variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UniformType {
    /// `bool`
    Bool,
    /// `int`
    Int,
    /// `float`
    Float,
    /// `vec2`
    Vec2,
    /// `vec3`
    Vec3,
    /// `vec4`
    Vec4,
}

impl UniformType {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "bool" => Self::Bool,
            "int" => Self::Int,
            "float" => Self::Float,
            "vec2" => Self::Vec2,
            "vec3" => Self::Vec3,
            "vec4" => Self::Vec4,
            _ => return None,
        })
    }
}

/// A `uniform.<type>.<name>` or `variable.<type>.<name>` definition.
#[derive(Clone, Debug, PartialEq)]
pub struct CustomUniform {
    /// The name.
    pub name: String,
    /// The type.
    pub ty: UniformType,
    /// The expression, evaluated every frame in declaration order.
    pub expr: Expr,
    /// `true` for `uniform.*` (visible to shaders), `false` for `variable.*` (helpers).
    pub is_uniform: bool,
    /// Where it was defined.
    pub location: SourceLocation,
}

/// The typed content of `shaders.properties`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShaderProperties {
    /// `program.<[dim/]name>.enabled` conditions.
    pub program_enabled: BTreeMap<String, Expr>,
    /// `blend.<program>`
    pub blend: BTreeMap<String, BlendSetting>,
    /// `blend.<program>.<buffer>`
    pub buffer_blend: BTreeMap<String, BTreeMap<String, BlendSetting>>,
    /// `alphaTest.<program>`
    pub alpha_test: BTreeMap<String, AlphaTest>,
    /// `size.buffer.<buffer>`
    pub buffer_sizes: BTreeMap<String, BufferSize>,
    /// `scale.<program>`
    pub scale: BTreeMap<String, ViewportScale>,
    /// `flip.<program>.<buffer>`
    pub flip: BTreeMap<String, BTreeMap<String, bool>>,
    /// Custom textures in declaration order.
    pub textures: Vec<CustomTexture>,
    /// Custom uniforms and variables in declaration order.
    pub custom_uniforms: Vec<CustomUniform>,
    /// `iris.features.required`
    pub required_features: Vec<String>,
    /// `iris.features.optional`
    pub optional_features: Vec<String>,
    /// Every other entry (`shadowTerrain`, `oldLighting`, `sun`, `clouds`, ...), last value wins.
    pub other: BTreeMap<String, String>,
    /// Malformed entries.
    pub diagnostics: Vec<Diagnostic>,
}

/// Whether `name` names a colour or shadow-colour buffer.
#[must_use]
pub fn is_buffer_name(name: &str) -> bool {
    colortex_index(name).is_some()
        || name
            .strip_prefix("shadowcolor")
            .is_some_and(|n| n.parse::<u32>().is_ok())
}

/// `colortex<N>` and the legacy names (`gcolor`, `gdepth`, `gnormal`, `composite`, `gaux1-4`).
#[must_use]
pub fn colortex_index(name: &str) -> Option<u32> {
    const LEGACY: [&str; 8] = [
        "gcolor",
        "gdepth",
        "gnormal",
        "composite",
        "gaux1",
        "gaux2",
        "gaux3",
        "gaux4",
    ];
    if let Some(index) = LEGACY.iter().position(|n| *n == name) {
        return u32::try_from(index).ok();
    }
    name.strip_prefix("colortex")?.parse().ok()
}

impl ShaderProperties {
    /// Interprets preprocessed `shaders.properties` entries from file `path`.
    #[must_use]
    pub fn parse(properties: &[Property], path: &str) -> Self {
        let mut out = Self::default();
        for property in properties {
            out.parse_one(property, path);
        }
        out
    }

    fn parse_one(&mut self, property: &Property, path: &str) {
        let location = SourceLocation::new(path, property.line);
        let key = property.key.as_str();
        let value = property.value.as_str();
        let result = if key.starts_with("texture.")
            || key.starts_with("customTexture.")
            || key.starts_with("uniform.")
            || key.starts_with("variable.")
        {
            self.apply_resource(key, value, &location)
        } else {
            self.apply_setting(key, value)
        };
        if let Err(what) = result {
            self.diagnostics.push(
                Diagnostic::new(
                    Severity::Warning,
                    format!("ignoring invalid {what} `{key}={value}`"),
                )
                .at(location),
            );
        }
    }

    /// Program switches, blending, alpha test, sizes, scaling, flips and plain flags.
    fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), &'static str> {
        if key == "screen"
            || key == "sliders"
            || key.starts_with("screen.")
            || key.starts_with("profile.")
        {
            return Ok(());
        }
        if let Some(program) = key
            .strip_prefix("program.")
            .and_then(|k| k.strip_suffix(".enabled"))
        {
            let expr = Expr::parse(value).map_err(|_| "program condition")?;
            self.program_enabled.insert(program.to_owned(), expr);
        } else if let Some(rest) = key.strip_prefix("blend.") {
            let setting = BlendSetting::parse(value).ok_or("blend mode")?;
            match rest.rsplit_once('.') {
                Some((program, buffer)) if is_buffer_name(buffer) => {
                    self.buffer_blend
                        .entry(program.to_owned())
                        .or_default()
                        .insert(buffer.to_owned(), setting);
                }
                _ => {
                    self.blend.insert(rest.to_owned(), setting);
                }
            }
        } else if let Some(program) = key.strip_prefix("alphaTest.") {
            let test = AlphaTest::parse(value).ok_or("alpha test")?;
            self.alpha_test.insert(program.to_owned(), test);
        } else if let Some(buffer) = key.strip_prefix("size.buffer.") {
            let size = BufferSize::parse(value).ok_or("buffer size")?;
            self.buffer_sizes.insert(buffer.to_owned(), size);
        } else if let Some(program) = key.strip_prefix("scale.") {
            let numbers: Option<Vec<f32>> =
                value.split_whitespace().map(|w| w.parse().ok()).collect();
            let Some([scale, rest @ ..]) = numbers.as_deref() else {
                return Err("viewport scale");
            };
            if rest.len() > 2 {
                return Err("viewport scale");
            }
            self.scale.insert(
                program.to_owned(),
                ViewportScale {
                    scale: *scale,
                    offset_x: rest.first().copied().unwrap_or(0.0),
                    offset_y: rest.get(1).copied().unwrap_or(0.0),
                },
            );
        } else if let Some(rest) = key.strip_prefix("flip.") {
            let flag = match value {
                "true" => true,
                "false" => false,
                _ => return Err("flip"),
            };
            let (program, buffer) = rest.rsplit_once('.').ok_or("flip")?;
            self.flip
                .entry(program.to_owned())
                .or_default()
                .insert(buffer.to_owned(), flag);
        } else if key == "iris.features.required" {
            self.required_features
                .extend(value.split_whitespace().map(str::to_owned));
        } else if key == "iris.features.optional" {
            self.optional_features
                .extend(value.split_whitespace().map(str::to_owned));
        } else {
            self.other.insert(key.to_owned(), value.to_owned());
        }
        Ok(())
    }

    /// Custom textures and custom uniforms.
    fn apply_resource(
        &mut self,
        key: &str,
        value: &str,
        location: &SourceLocation,
    ) -> Result<(), &'static str> {
        if let Some((is_uniform, rest)) = key
            .strip_prefix("uniform.")
            .map(|r| (true, r))
            .or_else(|| key.strip_prefix("variable.").map(|r| (false, r)))
        {
            let (ty, name) = rest.split_once('.').ok_or("custom uniform")?;
            self.custom_uniforms.push(CustomUniform {
                name: name.to_owned(),
                ty: UniformType::parse(ty).ok_or("custom uniform")?,
                expr: Expr::parse(value).map_err(|_| "custom uniform")?,
                is_uniform,
                location: location.clone(),
            });
            return Ok(());
        }
        let custom = key.strip_prefix("customTexture.");
        let rest = custom
            .or_else(|| key.strip_prefix("texture."))
            .unwrap_or(key);
        let (stage, name) = if custom.is_some() || rest == "noise" {
            (String::new(), rest.to_owned())
        } else {
            let (stage, name) = rest.split_once('.').ok_or("texture")?;
            (stage.to_owned(), name.to_owned())
        };
        self.textures.push(CustomTexture {
            stage,
            name,
            source: TextureSource::parse(value).ok_or("texture")?,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::{BinaryOp, Expr};
    use crate::properties::parse_properties;

    #[test]
    fn parses_pipeline_properties() {
        let text = "\
program.world0/shadow.enabled = SHADOWS && !LOW
blend.gbuffers_water = SRC_ALPHA ONE_MINUS_SRC_ALPHA ONE ZERO
blend.gbuffers_water.colortex3 = off
blend.composite = SRC_ALPHA BOGUS ONE ZERO
alphaTest.gbuffers_terrain = GREATER 0.1
alphaTest.gbuffers_water = off
size.buffer.colortex4 = 256 256
size.buffer.colortex5 = 0.5 0.5
scale.composite2 = 0.5 0.25
flip.composite.colortex2 = true
texture.composite.colortex6 = textures/noise.png
texture.gbuffers.gaux2 = minecraft:textures/atlas/blocks.png
texture.deferred.depthtex2 = textures/lut.dat TEXTURE_3D RGBA8 32 32 32 RGBA UNSIGNED_BYTE
texture.noise = /textures/noise.png
uniform.float.pixelSizeX = 1.0 / viewWidth
variable.vec2.offset = vec2(frameCounter % 8, 0)
uniform.float.broken = (1 +
iris.features.required = SSBO CUSTOM_IMAGES
oldLighting = false
screen = A B
";
        let props = ShaderProperties::parse(&parse_properties(text), "shaders.properties");
        assert_eq!(
            props.program_enabled["world0/shadow"]
                .identifiers()
                .into_iter()
                .collect::<Vec<_>>(),
            ["LOW", "SHADOWS"]
        );
        assert!(
            matches!(props.blend["gbuffers_water"], BlendSetting::Mode(m) if m.dst_color == BlendFactor::OneMinusSrcAlpha)
        );
        assert_eq!(
            props.buffer_blend["gbuffers_water"]["colortex3"],
            BlendSetting::Off
        );
        assert!(!props.blend.contains_key("composite"));
        assert_eq!(
            props.alpha_test["gbuffers_terrain"],
            AlphaTest::Test {
                function: AlphaFunction::Greater,
                reference: 0.1
            }
        );
        assert_eq!(props.alpha_test["gbuffers_water"], AlphaTest::Off);
        assert_eq!(
            props.buffer_sizes["colortex4"],
            BufferSize::Absolute {
                width: 256,
                height: 256
            }
        );
        assert_eq!(
            props.buffer_sizes["colortex5"],
            BufferSize::Relative {
                width: 0.5,
                height: 0.5
            }
        );
        assert_eq!(props.scale["composite2"].offset_x, 0.25);
        assert!(props.flip["composite"]["colortex2"]);
        assert_eq!(props.textures.len(), 4);
        assert_eq!(
            props.textures[0].source,
            TextureSource::File("textures/noise.png".to_owned())
        );
        assert!(
            matches!(&props.textures[1].source, TextureSource::Resource(r) if r.starts_with("minecraft:"))
        );
        assert!(
            matches!(&props.textures[2].source, TextureSource::Raw { size, .. } if size == &[32, 32, 32])
        );
        assert_eq!(
            (
                props.textures[3].stage.as_str(),
                props.textures[3].name.as_str()
            ),
            ("", "noise")
        );
        assert_eq!(props.custom_uniforms.len(), 2);
        assert!(matches!(
            &props.custom_uniforms[0].expr,
            Expr::Binary {
                op: BinaryOp::Div,
                ..
            }
        ));
        assert!(!props.custom_uniforms[1].is_uniform);
        assert_eq!(props.required_features, ["SSBO", "CUSTOM_IMAGES"]);
        assert_eq!(props.other["oldLighting"], "false");
        assert!(!props.other.contains_key("screen"));
        assert_eq!(props.diagnostics.len(), 2, "{:?}", props.diagnostics);
    }
}
