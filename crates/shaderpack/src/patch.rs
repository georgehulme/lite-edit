//! The core-profile patcher: turns preprocessed compatibility-profile pack GLSL into
//! `#version 410 core` or `#version 460 core`.
//!
//! It works on the token stream of the preprocessed source (see `PATCHING.md` for why), so
//! comments and `#line` directives survive and driver errors still map to pack files. Built-ins
//! that do not exist in the core profile are replaced by declared inputs at fixed locations
//! ([`ATTRIBUTES`]), uniforms ([`uniforms`]) and outputs (`iris_FragData<N>`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::diagnostics::{Diagnostic, Severity};
use crate::environment::GlslTarget;
use crate::lexer::{Token, TokenKind, tokenize};
use crate::pipeline::{ProgramDescription, ShaderStage};
use crate::preprocess::{Preprocessed, SourceMap};
use crate::shader_properties::{AlphaFunction, AlphaTest};

/// A vertex input with a fixed location.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexAttribute {
    /// The GLSL name the renderer binds.
    pub name: &'static str,
    /// The attribute location.
    pub location: u32,
    /// The declared GLSL type (pack-declared attributes may use a different vector size).
    pub glsl_type: &'static str,
}

/// Position in model-view space input coordinates (`gl_Vertex.xyz`).
pub const ATTR_POSITION: u32 = 0;
/// Vertex colour (`gl_Color` in vertex shaders).
pub const ATTR_COLOR: u32 = 1;
/// Texture coordinate (`gl_MultiTexCoord0.xy`).
pub const ATTR_UV0: u32 = 2;
/// Lightmap coordinate in vanilla units, block/sky light × 16 (`gl_MultiTexCoord1.xy`).
pub const ATTR_UV1: u32 = 3;
/// Normal (`gl_Normal`).
pub const ATTR_NORMAL: u32 = 4;
/// `mc_Entity` (x = block id from `block.properties`).
pub const ATTR_MC_ENTITY: u32 = 5;
/// `mc_midTexCoord` (centre of the sprite in the atlas).
pub const ATTR_MC_MID_TEX_COORD: u32 = 6;
/// `at_tangent` (xyz tangent, w handedness).
pub const ATTR_AT_TANGENT: u32 = 7;
/// `at_midBlock` (offset to the block centre × 64, w = emitted light).
pub const ATTR_AT_MID_BLOCK: u32 = 8;

/// Every attribute the patcher assigns a location to.
pub const ATTRIBUTES: [VertexAttribute; 9] = [
    attribute("iris_Position", ATTR_POSITION, "vec3"),
    attribute("iris_Color", ATTR_COLOR, "vec4"),
    attribute("iris_UV0", ATTR_UV0, "vec2"),
    attribute("iris_UV1", ATTR_UV1, "vec2"),
    attribute("iris_Normal", ATTR_NORMAL, "vec3"),
    attribute("mc_Entity", ATTR_MC_ENTITY, "vec4"),
    attribute("mc_midTexCoord", ATTR_MC_MID_TEX_COORD, "vec4"),
    attribute("at_tangent", ATTR_AT_TANGENT, "vec4"),
    attribute("at_midBlock", ATTR_AT_MID_BLOCK, "vec4"),
];

const fn attribute(name: &'static str, location: u32, glsl_type: &'static str) -> VertexAttribute {
    VertexAttribute {
        name,
        location,
        glsl_type,
    }
}

/// Uniforms the patcher introduces in place of compatibility built-ins.
pub mod uniforms {
    /// `mat4`, replaces `gl_ModelViewMatrix`.
    pub const MODEL_VIEW_MATRIX: &str = "iris_ModelViewMatrix";
    /// `mat4`, replaces `gl_ProjectionMatrix`.
    pub const PROJECTION_MATRIX: &str = "iris_ProjectionMatrix";
    /// `mat3`, replaces `gl_NormalMatrix`.
    pub const NORMAL_MATRIX: &str = "iris_NormalMatrix";
    /// `mat4[TEXTURE_MATRIX_COUNT]`, replaces `gl_TextureMatrix`; `[0]` is the texture matrix
    /// (usually identity) and `[1]` the lightmap matrix ([`super::LIGHTMAP_TEXTURE_MATRIX`]).
    pub const TEXTURE_MATRIX: &str = "iris_TextureMatrix";
    /// Struct `{ vec4 color; float density, start, end, scale; }`, replaces `gl_Fog`.
    pub const FOG: &str = "iris_Fog";
}

/// Length of the [`uniforms::TEXTURE_MATRIX`] array.
pub const TEXTURE_MATRIX_COUNT: u32 = 8;

/// The lightmap texture matrix (column-major) that maps [`ATTR_UV1`] (0..240) to lightmap
/// texture coordinates, as Iris and vanilla do: `uv * (1/256) + 1/32`.
pub const LIGHTMAP_TEXTURE_MATRIX: [f32; 16] = [
    0.003_906_25,
    0.0,
    0.0,
    0.0, //
    0.0,
    0.003_906_25,
    0.0,
    0.0, //
    0.0,
    0.0,
    0.003_906_25,
    0.0, //
    0.031_25,
    0.031_25,
    0.031_25,
    1.0,
];

/// The name of fragment output `index` when the pack used `gl_FragData[index]`/`gl_FragColor`.
#[must_use]
pub fn fragment_output_name(index: u32) -> String {
    format!("iris_FragData{index}")
}

/// Extensions that are core (so the `#extension` line is dropped) from a GLSL version.
const CORE_EXTENSIONS: [(&str, u32); 27] = [
    ("GL_ARB_texture_rectangle", 140),
    ("GL_ARB_uniform_buffer_object", 140),
    ("GL_ARB_draw_buffers", 110),
    ("GL_EXT_gpu_shader4", 130),
    ("GL_ARB_shader_texture_lod", 130),
    ("GL_ARB_explicit_attrib_location", 330),
    ("GL_ARB_shader_bit_encoding", 330),
    ("GL_ARB_gpu_shader5", 400),
    ("GL_ARB_texture_gather", 400),
    ("GL_ARB_texture_query_lod", 400),
    ("GL_ARB_gpu_shader_fp64", 400),
    ("GL_ARB_texture_cube_map_array", 400),
    ("GL_ARB_separate_shader_objects", 410),
    ("GL_ARB_shading_language_packing", 420),
    ("GL_ARB_shading_language_420pack", 420),
    ("GL_ARB_shader_image_load_store", 420),
    ("GL_ARB_conservative_depth", 420),
    ("GL_ARB_shader_atomic_counters", 420),
    ("GL_ARB_shader_storage_buffer_object", 430),
    ("GL_ARB_compute_shader", 430),
    ("GL_ARB_explicit_uniform_location", 430),
    ("GL_ARB_texture_query_levels", 430),
    ("GL_ARB_arrays_of_arrays", 430),
    ("GL_ARB_shader_image_size", 430),
    ("GL_ARB_enhanced_layouts", 440),
    ("GL_ARB_shader_draw_parameters", 460),
    ("GL_ARB_gl_spirv", 460),
];

/// Words that became keywords after GLSL 1.20 and are renamed when a pack uses them as names.
const NEW_KEYWORDS: [(&str, u32); 11] = [
    ("sample", 400),
    ("patch", 400),
    ("subroutine", 400),
    ("precise", 400),
    ("coherent", 420),
    ("volatile", 420),
    ("restrict", 420),
    ("readonly", 420),
    ("writeonly", 420),
    ("buffer", 430),
    ("shared", 430),
];

/// Core built-ins (prefixes) that need no rewriting.
const CORE_BUILTINS: [&str; 34] = [
    "gl_Position",
    "gl_PointSize",
    "gl_ClipDistance",
    "gl_CullDistance",
    "gl_VertexID",
    "gl_InstanceID",
    "gl_FragCoord",
    "gl_FrontFacing",
    "gl_PointCoord",
    "gl_FragDepth",
    "gl_SampleID",
    "gl_SamplePosition",
    "gl_SampleMask",
    "gl_PrimitiveID",
    "gl_Layer",
    "gl_ViewportIndex",
    "gl_in",
    "gl_out",
    "gl_PerVertex",
    "gl_InvocationID",
    "gl_PatchVerticesIn",
    "gl_TessLevel",
    "gl_TessCoord",
    "gl_HelperInvocation",
    "gl_NumWorkGroups",
    "gl_WorkGroup",
    "gl_LocalInvocation",
    "gl_GlobalInvocationID",
    "gl_DepthRange",
    "gl_Max",
    "gl_Min",
    "gl_BaseVertex",
    "gl_BaseInstance",
    "gl_DrawID",
];

/// Compatibility varyings shared between the stages of one program.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompatVaryings {
    /// `gl_FrontColor` (vertex) / `gl_Color` (fragment).
    pub front_color: bool,
    /// `gl_TexCoord[]` array length, when used.
    pub tex_coords: Option<u32>,
    /// `gl_FogFragCoord`.
    pub fog_frag_coord: bool,
}

impl CompatVaryings {
    /// Collects the compatibility varyings any of `stages` uses.
    #[must_use]
    pub fn scan<'a>(stages: impl IntoIterator<Item = (ShaderStage, &'a Preprocessed)>) -> Self {
        let mut out = Self::default();
        for (stage, source) in stages {
            let tokens = significant(&tokenize(&source.body));
            for (i, tok) in tokens.iter().enumerate() {
                match tok.text {
                    "gl_FrontColor" => out.front_color = true,
                    "gl_Color" if stage == ShaderStage::Fragment => out.front_color = true,
                    "gl_FogFragCoord" => out.fog_frag_coord = true,
                    "gl_TexCoord" => {
                        let index = literal_index(&tokens, i)
                            .map_or(TEXTURE_MATRIX_COUNT, |n| n.saturating_add(1));
                        out.tex_coords = Some(out.tex_coords.unwrap_or(0).max(index));
                    }
                    _ => {}
                }
            }
        }
        out
    }
}

/// How to patch one stage.
#[derive(Clone, Debug, PartialEq)]
pub struct PatchOptions {
    /// Output dialect.
    pub target: GlslTarget,
    /// The program's draw buffers (sizes the output array when `gl_FragData` uses a
    /// non-constant index).
    pub draw_buffers: Vec<u32>,
    /// Alpha test to bake into the fragment shader.
    pub alpha_test: Option<AlphaTest>,
    /// Compatibility varyings used across the program.
    pub varyings: CompatVaryings,
}

/// A patched stage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchedStage {
    /// The stage.
    pub stage: ShaderStage,
    /// Complete GLSL source for `glShaderSource`.
    pub source: String,
    /// Maps `#line` file ids in driver logs back to pack files.
    pub source_map: SourceMap,
    /// Fragment outputs introduced by the patcher: (location, name).
    pub outputs: Vec<(u32, String)>,
}

/// A patched program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchedProgram {
    /// The program name.
    pub name: String,
    /// Patched stages.
    pub stages: BTreeMap<ShaderStage, PatchedStage>,
    /// Unsupported features, rewrites that could not be done, and other notes.
    pub diagnostics: Vec<Diagnostic>,
}

/// Patches every stage of `program` for `target`, baking in the program's alpha test override.
#[must_use]
pub fn patch_program(program: &ProgramDescription, target: GlslTarget) -> PatchedProgram {
    let varyings = CompatVaryings::scan(program.stages.iter().map(|(s, p)| (*s, p)));
    let options = PatchOptions {
        target,
        draw_buffers: program.draw_buffers.clone(),
        alpha_test: program.alpha_test,
        varyings,
    };
    let mut diagnostics = Vec::new();
    let has_geometry = program.stages.contains_key(&ShaderStage::Geometry)
        || program.stages.contains_key(&ShaderStage::TessEvaluation);
    if has_geometry && varyings != CompatVaryings::default() {
        diagnostics.push(Diagnostic::new(
            Severity::Unsupported,
            format!(
                "{}: compatibility varyings (gl_FrontColor, gl_TexCoord, gl_FogFragCoord) cannot pass through geometry or tessellation shaders",
                program.name
            ),
        ));
    }
    let stages = program
        .stages
        .iter()
        .map(|(stage, source)| {
            let (patched, found) = patch_stage(source, *stage, &options);
            diagnostics.extend(found);
            (*stage, patched)
        })
        .collect();
    PatchedProgram {
        name: program.name.clone(),
        stages,
        diagnostics,
    }
}

/// Code tokens: no whitespace, comments, newlines or preprocessor lines (`#line`, `#pragma`).
fn significant<'a>(tokens: &[Token<'a>]) -> Vec<Token<'a>> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut in_directive = false;
    let mut line_start = true;
    for tok in tokens {
        if tok.kind == TokenKind::Newline {
            in_directive = false;
            line_start = true;
            continue;
        }
        if tok.is_trivia() {
            continue;
        }
        if line_start && tok.is_punct("#") {
            in_directive = true;
        }
        line_start = false;
        if !in_directive {
            out.push(*tok);
        }
    }
    out
}

/// For `name [ N ]` at `tokens[i]`, returns `N`.
fn literal_index(tokens: &[Token], i: usize) -> Option<u32> {
    let open = tokens.get(i.checked_add(1)?)?;
    let number = tokens.get(i.checked_add(2)?)?;
    let close = tokens.get(i.checked_add(3)?)?;
    if !open.is_punct("[") || number.kind != TokenKind::Number || !close.is_punct("]") {
        return None;
    }
    number.text.trim_end_matches(['u', 'U']).parse().ok()
}

/// What the stage uses, found before rewriting.
#[derive(Default)]
struct Usage {
    idents: BTreeSet<String>,
    frag_data: BTreeSet<u32>,
    frag_data_dynamic: bool,
    declares_texture: bool,
    declares_outputs: bool,
}

fn scan_usage(tokens: &[Token]) -> Usage {
    let sig = significant(tokens);
    let mut usage = Usage::default();
    let mut depth = 0u32;
    let mut statement_start = true;
    for (i, tok) in sig.iter().enumerate() {
        let next = sig.get(i.saturating_add(1));
        match tok.kind {
            TokenKind::Ident => {
                usage.idents.insert(tok.text.to_owned());
                match tok.text {
                    "gl_FragData" => match literal_index(&sig, i) {
                        Some(n) => {
                            usage.frag_data.insert(n);
                        }
                        None => usage.frag_data_dynamic = true,
                    },
                    "gl_FragColor" => {
                        usage.frag_data.insert(0);
                    }
                    "texture" if !next.is_some_and(|t| t.is_punct("(")) => {
                        usage.declares_texture = true;
                    }
                    "out" if depth == 0 && statement_start => usage.declares_outputs = true,
                    _ => {}
                }
            }
            TokenKind::Punct if tok.text == "{" => depth = depth.saturating_add(1),
            TokenKind::Punct if tok.text == "}" => depth = depth.saturating_sub(1),
            _ => {}
        }
        // `layout(...) out` and qualifiers before `out` still count as a statement start.
        statement_start = tok.is_punct(";")
            || tok.is_punct("}")
            || tok.is_punct("{")
            || (statement_start && tok.kind == TokenKind::Ident && tok.text != "out")
            || (tok.is_punct(")") && depth == 0);
    }
    usage
}

fn texture_function(name: &str) -> Option<(&'static str, bool)> {
    let base = name
        .strip_suffix("ARB")
        .or_else(|| name.strip_suffix("EXT"))
        .unwrap_or(name);
    let (shadow, rest) = if let Some(rest) = base.strip_prefix("shadow") {
        (true, rest)
    } else {
        (false, base.strip_prefix("texture")?)
    };
    let rest = ["1D", "2DRect", "2D", "3D", "Cube"]
        .iter()
        .find_map(|dim| rest.strip_prefix(dim))?;
    let function = match rest {
        "" => "texture",
        "Lod" => "textureLod",
        "Proj" => "textureProj",
        "ProjLod" => "textureProjLod",
        "Grad" => "textureGrad",
        "ProjGrad" => "textureProjGrad",
        _ => return None,
    };
    if shadow && base.contains("Cube") {
        return None;
    }
    Some((function, shadow))
}

/// Patches one preprocessed stage. Returns the patched stage and diagnostics.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "a single pass over the token stream with one rule per built-in"
)]
pub fn patch_stage(
    source: &Preprocessed,
    stage: ShaderStage,
    options: &PatchOptions,
) -> (PatchedStage, Vec<Diagnostic>) {
    let tokens = tokenize(&source.body);
    let usage = scan_usage(&tokens);
    let mut diagnostics = Vec::new();
    let original_version = source.version.as_ref().map_or(110, |v| v.number);
    let target_version = options.target.version();
    let program_location = source.version.as_ref().map(|v| v.location.clone());
    let mut report = |severity: Severity, message: String| {
        let mut diagnostic = Diagnostic::new(severity, message);
        if let Some(location) = &program_location {
            diagnostic = diagnostic.at(location.clone());
        }
        if !diagnostics.contains(&diagnostic) {
            diagnostics.push(diagnostic);
        }
    };
    if original_version > target_version {
        report(
            Severity::Unsupported,
            format!("shader requires GLSL {original_version}; compiling as {target_version}"),
        );
    }
    if stage == ShaderStage::Compute && options.target == GlslTarget::Core410 {
        report(
            Severity::Unsupported,
            "compute shaders need OpenGL 4.3".to_owned(),
        );
    }
    let fragment = stage == ShaderStage::Fragment;
    let vertex = stage == ShaderStage::Vertex;
    let use_outputs = fragment && !usage.declares_outputs;
    let alpha_test = match options.alpha_test {
        Some(AlphaTest::Test {
            function,
            reference,
        }) if fragment && function != AlphaFunction::Always => {
            if usage.frag_data.contains(&0) || usage.frag_data_dynamic {
                Some((function, reference))
            } else {
                report(
                    Severity::Warning,
                    "alpha test skipped: the shader does not write gl_FragData[0]/gl_FragColor"
                        .to_owned(),
                );
                None
            }
        }
        _ => None,
    };
    let output_array_len = u32::try_from(options.draw_buffers.len())
        .unwrap_or(1)
        .max(
            usage
                .frag_data
                .iter()
                .max()
                .map_or(0, |m| m.saturating_add(1)),
        )
        .max(1);

    let mut needs: BTreeSet<&'static str> = BTreeSet::new();
    let mut out = String::with_capacity(source.body.len().saturating_add(2048));
    let mut paren_depth = 0u32;
    let mut brace_depth = 0u32;
    let mut closers: Vec<u32> = Vec::new();
    let mut statement_has_layout = false;
    let mut index = 0usize;
    let next_significant = |from: usize| -> Option<(usize, &Token)> {
        tokens
            .iter()
            .enumerate()
            .skip(from)
            .find(|(_, t)| !t.is_trivia() && t.kind != TokenKind::Newline)
    };
    while let Some(tok) = tokens.get(index) {
        index = index.saturating_add(1);
        match tok.kind {
            TokenKind::Punct => {
                match tok.text {
                    "(" => paren_depth = paren_depth.saturating_add(1),
                    ")" => {
                        out.push(')');
                        if closers.last() == Some(&paren_depth) {
                            closers.pop();
                            out.push(')');
                        }
                        paren_depth = paren_depth.saturating_sub(1);
                        continue;
                    }
                    "{" => brace_depth = brace_depth.saturating_add(1),
                    "}" => {
                        brace_depth = brace_depth.saturating_sub(1);
                        statement_has_layout = false;
                    }
                    ";" => statement_has_layout = false,
                    _ => {}
                }
                out.push_str(tok.text);
                continue;
            }
            TokenKind::Ident => {}
            _ => {
                out.push_str(tok.text);
                continue;
            }
        }
        let name = tok.text;
        let next = next_significant(index);
        let followed_by_paren = next.is_some_and(|(_, t)| t.is_punct("("));
        if name == "layout" {
            statement_has_layout = true;
        }
        if let Some((_, keyword_version)) = NEW_KEYWORDS.iter().find(|(k, _)| *k == name)
            && original_version < *keyword_version
        {
            let _ = write!(out, "iris_renamed_{name}");
            continue;
        }
        if let Some((function, shadow)) = texture_function(name).filter(|_| followed_by_paren) {
            if shadow {
                let _ = write!(out, "vec4({function}");
                closers.push(paren_depth.saturating_add(1));
            } else {
                out.push_str(function);
            }
            continue;
        }
        let global = brace_depth == 0 && paren_depth == 0;
        let replacement: Option<String> = match name {
            "texture" if usage.declares_texture && !followed_by_paren => {
                Some("gtexture".to_owned())
            }
            "attribute" if vertex => {
                Some(with_location("in", &tokens, index, statement_has_layout))
            }
            "in" if vertex && global => {
                Some(with_location("in", &tokens, index, statement_has_layout))
            }
            "varying" if vertex => Some("out".to_owned()),
            "varying" if fragment => Some("in".to_owned()),
            "varying" => {
                report(
                    Severity::Error,
                    format!("`varying` in a {stage:?} shader cannot be patched"),
                );
                None
            }
            "gl_Vertex" if vertex => {
                needs.insert("iris_Position");
                Some("vec4(iris_Position, 1.0)".to_owned())
            }
            "gl_Normal" if vertex => {
                needs.insert("iris_Normal");
                Some("iris_Normal".to_owned())
            }
            "gl_Color" if vertex => {
                needs.insert("iris_Color");
                Some("iris_Color".to_owned())
            }
            "gl_Color" if fragment => Some("iris_FrontColor".to_owned()),
            "gl_SecondaryColor" => Some("vec4(0.0)".to_owned()),
            "gl_FogCoord" => Some("0.0".to_owned()),
            "gl_MultiTexCoord0" if vertex => {
                needs.insert("iris_UV0");
                Some("vec4(iris_UV0, 0.0, 1.0)".to_owned())
            }
            "gl_MultiTexCoord1" | "gl_MultiTexCoord2" if vertex => {
                needs.insert("iris_UV1");
                Some("vec4(iris_UV1, 0.0, 1.0)".to_owned())
            }
            "gl_MultiTexCoord3" | "gl_MultiTexCoord4" | "gl_MultiTexCoord5"
            | "gl_MultiTexCoord6" | "gl_MultiTexCoord7"
                if vertex =>
            {
                Some("vec4(0.0, 0.0, 0.0, 1.0)".to_owned())
            }
            "gl_FrontColor" if vertex => Some("iris_FrontColor".to_owned()),
            "gl_BackColor"
            | "gl_FrontSecondaryColor"
            | "gl_BackSecondaryColor"
            | "gl_ClipVertex" => {
                needs.insert("iris_Discarded");
                Some("iris_Discarded".to_owned())
            }
            "gl_TexCoord" => Some("iris_TexCoord".to_owned()),
            "gl_FogFragCoord" => Some("iris_FogFragCoord".to_owned()),
            "gl_ModelViewMatrix" => {
                needs.insert(uniforms::MODEL_VIEW_MATRIX);
                Some(uniforms::MODEL_VIEW_MATRIX.to_owned())
            }
            "gl_ProjectionMatrix" => {
                needs.insert(uniforms::PROJECTION_MATRIX);
                Some(uniforms::PROJECTION_MATRIX.to_owned())
            }
            "gl_ModelViewProjectionMatrix" => {
                needs.insert(uniforms::MODEL_VIEW_MATRIX);
                needs.insert(uniforms::PROJECTION_MATRIX);
                Some("(iris_ProjectionMatrix * iris_ModelViewMatrix)".to_owned())
            }
            "gl_ModelViewMatrixInverse" => {
                needs.insert(uniforms::MODEL_VIEW_MATRIX);
                Some("inverse(iris_ModelViewMatrix)".to_owned())
            }
            "gl_ModelViewMatrixTranspose" => {
                needs.insert(uniforms::MODEL_VIEW_MATRIX);
                Some("transpose(iris_ModelViewMatrix)".to_owned())
            }
            "gl_ModelViewMatrixInverseTranspose" => {
                needs.insert(uniforms::MODEL_VIEW_MATRIX);
                Some("transpose(inverse(iris_ModelViewMatrix))".to_owned())
            }
            "gl_ProjectionMatrixInverse" => {
                needs.insert(uniforms::PROJECTION_MATRIX);
                Some("inverse(iris_ProjectionMatrix)".to_owned())
            }
            "gl_ModelViewProjectionMatrixInverse" => {
                needs.insert(uniforms::MODEL_VIEW_MATRIX);
                needs.insert(uniforms::PROJECTION_MATRIX);
                Some("inverse(iris_ProjectionMatrix * iris_ModelViewMatrix)".to_owned())
            }
            "gl_NormalMatrix" => {
                needs.insert(uniforms::NORMAL_MATRIX);
                Some(uniforms::NORMAL_MATRIX.to_owned())
            }
            "gl_TextureMatrix" => {
                needs.insert(uniforms::TEXTURE_MATRIX);
                Some(uniforms::TEXTURE_MATRIX.to_owned())
            }
            "gl_Fog" => {
                needs.insert(uniforms::FOG);
                Some(uniforms::FOG.to_owned())
            }
            "ftransform" if vertex && followed_by_paren => {
                needs.insert("iris_Position");
                needs.insert(uniforms::MODEL_VIEW_MATRIX);
                needs.insert(uniforms::PROJECTION_MATRIX);
                // Skip the empty argument list.
                if let Some((open, _)) = next
                    && let Some((close, close_tok)) = next_significant(open.saturating_add(1))
                    && close_tok.is_punct(")")
                {
                    index = close.saturating_add(1);
                }
                Some(
                    "(iris_ProjectionMatrix * (iris_ModelViewMatrix * vec4(iris_Position, 1.0)))"
                        .to_owned(),
                )
            }
            "gl_FragColor" if use_outputs => Some(fragment_output_name(0)),
            "gl_FragData" if use_outputs => {
                let sig: Vec<(usize, &Token)> = tokens
                    .iter()
                    .enumerate()
                    .skip(index)
                    .filter(|(_, t)| !t.is_trivia() && t.kind != TokenKind::Newline)
                    .take(3)
                    .collect();
                match (sig.first(), sig.get(1), sig.get(2)) {
                    (Some((_, open)), Some((_, number)), Some((close, close_tok)))
                        if !usage.frag_data_dynamic
                            && open.is_punct("[")
                            && number.kind == TokenKind::Number
                            && close_tok.is_punct("]") =>
                    {
                        index = close.saturating_add(1);
                        Some(fragment_output_name(
                            number
                                .text
                                .trim_end_matches(['u', 'U'])
                                .parse()
                                .unwrap_or(0),
                        ))
                    }
                    _ => Some("iris_FragData".to_owned()),
                }
            }
            "main" if alpha_test.is_some() => Some("iris_pack_main".to_owned()),
            other if other.starts_with("gl_") => {
                if !CORE_BUILTINS.iter().any(|b| other.starts_with(b)) {
                    report(
                        Severity::Unsupported,
                        format!("compatibility built-in `{other}` has no core-profile replacement"),
                    );
                }
                None
            }
            "imageLoad"
            | "imageStore"
            | "imageSize"
            | "imageAtomicAdd"
            | "imageAtomicMin"
            | "imageAtomicMax"
            | "imageAtomicExchange"
            | "imageAtomicCompSwap"
                if options.target == GlslTarget::Core410 =>
            {
                report(
                    Severity::Unsupported,
                    "image load/store needs OpenGL 4.2".to_owned(),
                );
                None
            }
            "buffer" | "std430" if options.target == GlslTarget::Core410 => {
                report(
                    Severity::Unsupported,
                    "shader storage buffers need OpenGL 4.3".to_owned(),
                );
                None
            }
            "binding" if options.target == GlslTarget::Core410 && statement_has_layout => {
                report(
                    Severity::Unsupported,
                    "layout(binding = ...) needs OpenGL 4.2".to_owned(),
                );
                None
            }
            _ => None,
        };
        out.push_str(replacement.as_deref().unwrap_or(name));
    }

    let mut header = format!("#version {target_version} core\n");
    for extension in &source.extensions {
        let core_since = CORE_EXTENSIONS
            .iter()
            .find(|(name, _)| *name == extension.name)
            .map(|(_, version)| *version);
        match core_since {
            Some(version) if version <= target_version => {}
            Some(_) if extension.behavior == "require" => {
                report(
                    Severity::Unsupported,
                    format!(
                        "required extension {} is not available on GLSL {target_version}",
                        extension.name
                    ),
                );
            }
            _ => {
                let _ = writeln!(
                    header,
                    "#extension {} : {}",
                    extension.name, extension.behavior
                );
            }
        }
    }
    let mut outputs = Vec::new();
    if vertex {
        for attr in ATTRIBUTES.iter().filter(|a| needs.contains(a.name)) {
            let _ = writeln!(
                header,
                "layout(location = {}) in {} {};",
                attr.location, attr.glsl_type, attr.name
            );
        }
    }
    if needs.contains(uniforms::MODEL_VIEW_MATRIX) {
        let _ = writeln!(header, "uniform mat4 {};", uniforms::MODEL_VIEW_MATRIX);
    }
    if needs.contains(uniforms::PROJECTION_MATRIX) {
        let _ = writeln!(header, "uniform mat4 {};", uniforms::PROJECTION_MATRIX);
    }
    if needs.contains(uniforms::NORMAL_MATRIX) {
        let _ = writeln!(header, "uniform mat3 {};", uniforms::NORMAL_MATRIX);
    }
    if needs.contains(uniforms::TEXTURE_MATRIX) {
        let _ = writeln!(
            header,
            "uniform mat4 {}[{TEXTURE_MATRIX_COUNT}];",
            uniforms::TEXTURE_MATRIX
        );
    }
    if needs.contains(uniforms::FOG) {
        let _ = writeln!(
            header,
            "struct iris_FogParameters {{ vec4 color; float density; float start; float end; float scale; }};\nuniform iris_FogParameters {};",
            uniforms::FOG
        );
    }
    if needs.contains("iris_Discarded") {
        header.push_str("vec4 iris_Discarded;\n");
    }
    let varying = match stage {
        ShaderStage::Vertex => Some("out"),
        ShaderStage::Fragment => Some("in"),
        _ => None,
    };
    if let Some(qualifier) = varying {
        let v = options.varyings;
        if v.front_color {
            let _ = writeln!(header, "{qualifier} vec4 iris_FrontColor;");
        }
        if let Some(count) = v.tex_coords {
            let _ = writeln!(header, "{qualifier} vec4 iris_TexCoord[{count}];");
        }
        if v.fog_frag_coord {
            let _ = writeln!(header, "{qualifier} float iris_FogFragCoord;");
        }
    }
    if use_outputs {
        if usage.frag_data_dynamic {
            let _ = writeln!(
                header,
                "layout(location = 0) out vec4 iris_FragData[{output_array_len}];"
            );
            for location in 0..output_array_len {
                outputs.push((location, format!("iris_FragData[{location}]")));
            }
        } else {
            for location in &usage.frag_data {
                let name = fragment_output_name(*location);
                let _ = writeln!(header, "layout(location = {location}) out vec4 {name};");
                outputs.push((*location, name));
            }
        }
    }
    if let Some((function, reference)) = alpha_test {
        let output = if usage.frag_data_dynamic {
            "iris_FragData[0]".to_owned()
        } else {
            fragment_output_name(0)
        };
        let test = match function {
            AlphaFunction::Never => "true".to_owned(),
            AlphaFunction::Always => "false".to_owned(),
            other => {
                let op = match other {
                    AlphaFunction::Less => "<",
                    AlphaFunction::Equal => "==",
                    AlphaFunction::LessOrEqual => "<=",
                    AlphaFunction::Greater => ">",
                    AlphaFunction::NotEqual => "!=",
                    _ => ">=",
                };
                format!("!({output}.a {op} {reference:?})")
            }
        };
        let _ = write!(
            out,
            "\nvoid main() {{\n    iris_pack_main();\n    if ({test}) discard;\n}}\n"
        );
    }
    let mut source_text = header;
    source_text.push_str(&out);
    (
        PatchedStage {
            stage,
            source: source_text,
            source_map: source.source_map.clone(),
            outputs,
        },
        diagnostics,
    )
}

/// `in` for an attribute declaration, prefixed with its fixed location when the declared name is
/// one of [`ATTRIBUTES`] and the declaration has no `layout` yet.
fn with_location(qualifier: &str, tokens: &[Token], from: usize, has_layout: bool) -> String {
    if has_layout {
        return qualifier.to_owned();
    }
    let declared = tokens
        .iter()
        .skip(from)
        .take_while(|t| !t.is_punct(";") && !t.is_punct("{") && !t.is_punct("("))
        .filter(|t| t.kind == TokenKind::Ident)
        .find_map(|t| ATTRIBUTES.iter().find(|a| a.name == t.text));
    declared.map_or_else(
        || qualifier.to_owned(),
        |attr| format!("layout(location = {}) {qualifier}", attr.location),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preprocess::{Defines, preprocess_glsl};

    fn patch(stage: ShaderStage, src: &str, options: &PatchOptions) -> (String, Vec<Diagnostic>) {
        let provider = |path: &str| (path == "a").then(|| src.to_owned());
        let pre = preprocess_glsl(&provider, "a", &Defines::new()).unwrap();
        let options = PatchOptions {
            varyings: CompatVaryings::scan([(stage, &pre)]),
            ..options.clone()
        };
        let (patched, diagnostics) = patch_stage(&pre, stage, &options);
        (patched.source, diagnostics)
    }

    fn options(target: GlslTarget) -> PatchOptions {
        PatchOptions {
            target,
            draw_buffers: vec![0],
            alpha_test: None,
            varyings: CompatVaryings::default(),
        }
    }

    fn code(source: &str) -> String {
        source
            .lines()
            .filter(|l| !l.starts_with("#line") && !l.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn version_and_qualifiers() {
        let (vs, _) = patch(
            ShaderStage::Vertex,
            "#version 120\nattribute vec4 mc_Entity;\nattribute vec2 custom;\nvarying vec2 uv;\nvoid f(in float x) {}\n",
            &options(GlslTarget::Core410),
        );
        assert_eq!(
            code(&vs),
            "#version 410 core\nlayout(location = 5) in vec4 mc_Entity;\nin vec2 custom;\nout vec2 uv;\nvoid f(in float x) {}"
        );
        let (fs, _) = patch(
            ShaderStage::Fragment,
            "#version 120\nflat varying vec2 uv;\n",
            &options(GlslTarget::Core460),
        );
        assert_eq!(code(&fs), "#version 460 core\nflat in vec2 uv;");
    }

    #[test]
    fn vertex_builtins_become_attributes_and_uniforms() {
        let (vs, _) = patch(
            ShaderStage::Vertex,
            "#version 120\nvoid main() {\n gl_Position = ftransform();\n vec2 uv = (gl_TextureMatrix[0] * gl_MultiTexCoord0).st;\n vec2 lm = gl_MultiTexCoord1.st;\n vec3 n = gl_NormalMatrix * gl_Normal;\n vec4 c = gl_Color;\n vec4 p = gl_ModelViewProjectionMatrix * gl_Vertex;\n gl_FrontColor = c;\n gl_FogFragCoord = 1.0;\n}\n",
            &options(GlslTarget::Core410),
        );
        for expected in [
            "layout(location = 0) in vec3 iris_Position;",
            "layout(location = 1) in vec4 iris_Color;",
            "layout(location = 2) in vec2 iris_UV0;",
            "layout(location = 3) in vec2 iris_UV1;",
            "layout(location = 4) in vec3 iris_Normal;",
            "uniform mat4 iris_ModelViewMatrix;",
            "uniform mat3 iris_NormalMatrix;",
            "uniform mat4 iris_TextureMatrix[8];",
            "out vec4 iris_FrontColor;",
            "out float iris_FogFragCoord;",
            "gl_Position = (iris_ProjectionMatrix * (iris_ModelViewMatrix * vec4(iris_Position, 1.0)));",
            "vec2 uv = (iris_TextureMatrix[0] * vec4(iris_UV0, 0.0, 1.0)).st;",
            "vec2 lm = vec4(iris_UV1, 0.0, 1.0).st;",
            "vec3 n = iris_NormalMatrix * iris_Normal;",
            "vec4 c = iris_Color;",
            "vec4 p = (iris_ProjectionMatrix * iris_ModelViewMatrix) * vec4(iris_Position, 1.0);",
            "iris_FrontColor = c;",
        ] {
            assert!(vs.contains(expected), "missing `{expected}` in:\n{vs}");
        }
    }

    #[test]
    fn texture_functions_and_shadow_wrapping() {
        let (fs, _) = patch(
            ShaderStage::Fragment,
            "#version 120\n#extension GL_ARB_shader_texture_lod : enable\n#extension GL_ARB_shader_image_load_store : enable\nuniform sampler2D texture;\nuniform sampler2DShadow shadow;\nvoid main() {\n vec4 a = texture2D(texture, vec2(0.5)) + texture2DLod(texture, vec2(0.0), 0.0) + texture2DGradARB(texture, vec2(0.0), vec2(0.0), vec2(0.0));\n float s = shadow2D(shadow, vec3(f(1.0), 0.0, 0.0)).r * shadow2DLod(shadow, vec3(0.0), 0.0).x;\n}\n",
            &options(GlslTarget::Core410),
        );
        let fs = code(&fs);
        assert!(
            fs.starts_with(
                "#version 410 core\n#extension GL_ARB_shader_image_load_store : enable\n"
            ),
            "{fs}"
        );
        assert!(fs.contains("uniform sampler2D gtexture;"));
        assert!(fs.contains("vec4 a = texture(gtexture, vec2(0.5)) + textureLod(gtexture, vec2(0.0), 0.0) + textureGrad(gtexture, vec2(0.0), vec2(0.0), vec2(0.0));"), "{fs}");
        assert!(fs.contains("float s = vec4(texture(shadow, vec3(f(1.0), 0.0, 0.0))).r * vec4(textureLod(shadow, vec3(0.0), 0.0)).x;"), "{fs}");
    }

    #[test]
    fn fragment_outputs_from_frag_data_and_frag_color() {
        let (fs, _) = patch(
            ShaderStage::Fragment,
            "#version 120\nvarying vec4 color;\nvoid main() {\n gl_FragData[0] = color;\n gl_FragData[2] = gl_Color * gl_FogFragCoord;\n}\n",
            &options(GlslTarget::Core460),
        );
        assert!(fs.contains("layout(location = 0) out vec4 iris_FragData0;\nlayout(location = 2) out vec4 iris_FragData2;"), "{fs}");
        assert!(
            fs.contains("in vec4 iris_FrontColor;\nin float iris_FogFragCoord;"),
            "{fs}"
        );
        assert!(
            fs.contains("iris_FragData2 = iris_FrontColor * iris_FogFragCoord;"),
            "{fs}"
        );

        let (fs, _) = patch(
            ShaderStage::Fragment,
            "#version 120\nvoid main() { gl_FragColor = vec4(1.0); }\n",
            &options(GlslTarget::Core460),
        );
        assert!(fs.contains("layout(location = 0) out vec4 iris_FragData0;"));
        assert!(fs.contains("iris_FragData0 = vec4(1.0);"));

        let dynamic = PatchOptions {
            draw_buffers: vec![0, 1, 2],
            ..options(GlslTarget::Core460)
        };
        let (fs, _) = patch(
            ShaderStage::Fragment,
            "#version 120\nvoid main() { for (int i = 0; i < 3; i++) gl_FragData[i] = vec4(0.0); }\n",
            &dynamic,
        );
        assert!(fs.contains("layout(location = 0) out vec4 iris_FragData[3];"));
        assert!(fs.contains("iris_FragData[i] = vec4(0.0);"));
    }

    #[test]
    fn pack_declared_outputs_are_left_alone() {
        let (fs, _) = patch(
            ShaderStage::Fragment,
            "#version 330 compatibility\nlayout(location = 0) out vec4 color;\nvoid main() { color = texture2D(tex, uv); }\n",
            &options(GlslTarget::Core460),
        );
        assert_eq!(
            code(&fs),
            "#version 460 core\nlayout(location = 0) out vec4 color;\nvoid main() { color = texture(tex, uv); }"
        );
    }

    #[test]
    fn alpha_test_is_baked_in() {
        let with_test = PatchOptions {
            alpha_test: Some(AlphaTest::Test {
                function: AlphaFunction::Greater,
                reference: 0.1,
            }),
            ..options(GlslTarget::Core410)
        };
        let (fs, _) = patch(
            ShaderStage::Fragment,
            "#version 120\nvoid main() { gl_FragData[0] = vec4(1.0); }\n",
            &with_test,
        );
        assert!(
            fs.contains("void iris_pack_main() { iris_FragData0 = vec4(1.0); }"),
            "{fs}"
        );
        assert!(fs.contains("void main() {\n    iris_pack_main();\n    if (!(iris_FragData0.a > 0.1)) discard;\n}"), "{fs}");
    }

    #[test]
    fn renames_new_keywords_and_reports_unsupported_features() {
        let (fs, diagnostics) = patch(
            ShaderStage::Fragment,
            "#version 120\nvoid main() { float sample = 1.0; vec4 l = gl_LightSource[0].diffuse; }\n",
            &options(GlslTarget::Core410),
        );
        assert!(fs.contains("float iris_renamed_sample = 1.0;"));
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message.contains("gl_LightSource"))
        );

        let (_, diagnostics) = patch(
            ShaderStage::Fragment,
            "#version 430 compatibility\n#extension GL_ARB_compute_shader : require\nlayout(std430, binding = 0) buffer Data { float x[]; };\nlayout(rgba8) uniform image2D img;\nvoid main() { imageStore(img, ivec2(0), vec4(x[0])); }\n",
            &options(GlslTarget::Core410),
        );
        let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
        assert!(
            messages.iter().any(|m| m.contains("requires GLSL 430")),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("storage buffers")),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("image load/store")),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("binding")),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("GL_ARB_compute_shader")),
            "{messages:?}"
        );
    }

    #[test]
    fn line_directives_survive_patching() {
        let (fs, _) = patch(
            ShaderStage::Fragment,
            "#version 120\n\nvoid main() {\n gl_FragColor = vec4(1.0);\n}\n",
            &options(GlslTarget::Core460),
        );
        let after_header = fs.split_once("#line 1 0\n").unwrap().1;
        assert_eq!(
            after_header.lines().nth(3),
            Some(" iris_FragData0 = vec4(1.0);")
        );
    }
}
