//! Loading a pack and building the [`PipelineDescription`] for one dimension.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use crate::diagnostics::{Diagnostic, Severity};
use crate::directives::{ConstDirective, find_const_directives, find_draw_buffers};
use crate::environment::{Environment, GlslTarget};
use crate::idmap::IdMap;
use crate::lang::Lang;
use crate::lexer::{TokenKind, tokenize};
use crate::options::{OptionSet, OptionsModel, ResolvedOptions};
use crate::preprocess::{
    Defines, PreprocessError, Preprocessed, SourceProvider, preprocess_glsl, preprocess_properties,
};
use crate::programs::{ProgramGroup, all_programs, fallback_chain};
use crate::properties::{Property, parse_properties};
use crate::shader_properties::{
    AlphaTest, BlendFactor, BlendMode, BlendSetting, BufferSize, ShaderProperties, ViewportScale,
    colortex_index,
};
use crate::source::{PackError, PackFiles};

/// A shader stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShaderStage {
    /// `.vsh`
    Vertex,
    /// `.tcs`
    TessControl,
    /// `.tes`
    TessEvaluation,
    /// `.gsh`
    Geometry,
    /// `.fsh`
    Fragment,
    /// `.csh`
    Compute,
}

impl ShaderStage {
    /// The file extension.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Vertex => "vsh",
            Self::TessControl => "tcs",
            Self::TessEvaluation => "tes",
            Self::Geometry => "gsh",
            Self::Fragment => "fsh",
            Self::Compute => "csh",
        }
    }
}

/// The graphics stages of a program, in pipeline order.
pub const GRAPHICS_STAGES: [ShaderStage; 5] = [
    ShaderStage::Vertex,
    ShaderStage::TessControl,
    ShaderStage::TessEvaluation,
    ShaderStage::Geometry,
    ShaderStage::Fragment,
];

/// One resolved graphics program.
#[derive(Clone, Debug, PartialEq)]
pub struct ProgramDescription {
    /// The program this entry implements, e.g. `gbuffers_terrain`.
    pub name: String,
    /// Its pass.
    pub group: ProgramGroup,
    /// The files used after fallback, without extension, e.g. `world0/gbuffers_textured_lit`.
    pub source_path: String,
    /// Preprocessed stages that exist (always vertex and fragment).
    pub stages: BTreeMap<ShaderStage, Preprocessed>,
    /// Output `i` of the fragment shader goes to `colortex<draw_buffers[i]>`.
    pub draw_buffers: Vec<u32>,
    /// Whether `draw_buffers` came from a directive (otherwise it is Iris's default `[0]`).
    pub draw_buffers_explicit: bool,
    /// Blend override for the whole program (`blend.<program>` or the Iris default).
    pub blend: Option<BlendSetting>,
    /// Per-buffer blend overrides by colortex index.
    pub buffer_blend: BTreeMap<u32, BlendSetting>,
    /// `alphaTest.<program>` override.
    pub alpha_test: Option<AlphaTest>,
    /// `scale.<program>`.
    pub viewport_scale: Option<ViewportScale>,
    /// `flip.<program>.<buffer>` by colortex index.
    pub flips: BTreeMap<u32, bool>,
    /// Buffers whose mipmaps are regenerated after this program (`colortexNMipmapEnabled`).
    pub mipmapped_buffers: BTreeSet<u32>,
}

/// One compute shader (`<program>.csh` or `<program>_a.csh` ... `_z.csh`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComputeDescription {
    /// The program it runs with, e.g. `composite` or `setup1`.
    pub program: String,
    /// File path relative to `shaders/`.
    pub path: String,
    /// The preprocessed source.
    pub source: Preprocessed,
}

/// A program that exists but failed to preprocess.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramError {
    /// The program name.
    pub program: String,
    /// The failure.
    pub error: PreprocessError,
}

/// Settings of one colour render target.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderTarget {
    /// GL internal format name (`colortexNFormat`), `RGBA8` by default.
    pub format: String,
    /// Whether it is cleared every frame (`colortexNClear`, default true).
    pub clear: bool,
    /// `colortexNClearColor`, when given.
    pub clear_color: Option<[f32; 4]>,
    /// `size.buffer.colortexN`, when given (otherwise screen-sized).
    pub size: Option<BufferSize>,
}

impl Default for RenderTarget {
    fn default() -> Self {
        Self {
            format: "RGBA8".to_owned(),
            clear: true,
            clear_color: None,
            size: None,
        }
    }
}

/// Shadow pass settings.
#[derive(Clone, Debug, PartialEq)]
pub struct ShadowSettings {
    /// Whether the pack has a shadow program for this dimension.
    pub enabled: bool,
    /// `shadowMapResolution` (default 1024).
    pub resolution: u32,
    /// `shadowDistance` in blocks (default 160).
    pub distance: f32,
    /// `shadowDistanceRenderMul` (default -1: use `distance` only for the projection).
    pub distance_render_mul: f32,
    /// `shadowIntervalSize` (default 2).
    pub interval_size: f32,
    /// `entityShadowDistanceMul` (default 1).
    pub entity_distance_mul: f32,
    /// `shadowHardwareFiltering[0|1]` for shadowtex0 and shadowtex1.
    pub hardware_filtering: [bool; 2],
    /// `shadowcolorNFormat` by index.
    pub color_formats: BTreeMap<u32, String>,
}

impl Default for ShadowSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            resolution: 1024,
            distance: 160.0,
            distance_render_mul: -1.0,
            interval_size: 2.0,
            entity_distance_mul: 1.0,
            hardware_filtering: [false; 2],
            color_formats: BTreeMap::new(),
        }
    }
}

/// Everything a renderer needs to run a pack in one dimension.
#[derive(Clone, Debug, PartialEq)]
pub struct PipelineDescription {
    /// The dimension folder used (`world0`, ...), or `None` for the root programs.
    pub dimension_folder: Option<String>,
    /// Resolved graphics programs in pipeline order.
    pub programs: Vec<ProgramDescription>,
    /// Compute shaders in pipeline order.
    pub compute: Vec<ComputeDescription>,
    /// Programs that failed to preprocess.
    pub program_errors: Vec<ProgramError>,
    /// Colour targets referenced by the pack, by colortex index.
    pub render_targets: BTreeMap<u32, RenderTarget>,
    /// Shadow settings.
    pub shadow: ShadowSettings,
    /// `sunPathRotation` in degrees (default 0).
    pub sun_path_rotation: f32,
    /// Every `const` directive found in program sources (last wins), e.g.
    /// `ambientOcclusionLevel`, `wetnessHalflife`, `noiseTextureResolution`.
    pub constants: BTreeMap<String, String>,
    /// The typed `shaders.properties` (custom textures, custom uniforms, flags).
    pub properties: ShaderProperties,
    /// `block.properties`.
    pub block_ids: IdMap,
    /// `item.properties`.
    pub item_ids: IdMap,
    /// `entity.properties`.
    pub entity_ids: IdMap,
    /// Non-fatal problems.
    pub diagnostics: Vec<Diagnostic>,
}

impl PipelineDescription {
    /// Looks up a program by name.
    #[must_use]
    pub fn program(&self, name: &str) -> Option<&ProgramDescription> {
        self.programs.iter().find(|p| p.name == name)
    }
}

/// A loaded shader pack.
#[derive(Clone, Debug)]
pub struct ShaderPack {
    files: PackFiles,
    options: OptionsModel,
    lang: Lang,
    dimensions: Vec<(String, Vec<String>)>,
    diagnostics: Vec<Diagnostic>,
}

const PROPERTIES_PATH: &str = "shaders.properties";

impl ShaderPack {
    /// Opens a pack directory or zip archive.
    ///
    /// # Errors
    ///
    /// Fails when the pack cannot be read or has no `shaders/` folder.
    pub fn open(path: &Path) -> Result<Self, PackError> {
        PackFiles::open(path).map(Self::load)
    }

    /// Loads options, profiles, screens, translations and dimension folders. Problems in
    /// `shaders.properties` become diagnostics.
    #[must_use]
    pub fn load(files: PackFiles) -> Self {
        let options = OptionSet::discover(&files);
        let mut diagnostics = options.diagnostics.clone();
        let defaults = options
            .options
            .values()
            .map(|o| (o.name.clone(), o.default_value()))
            .collect();
        let mut model = OptionsModel::new(options, &[]);
        let resolved = model.resolve(None, &defaults);
        let mut defines = Environment::new(GlslTarget::Core460).defines();
        defines.extend(resolved.defines(&model.options));
        let properties = read_properties(&files, PROPERTIES_PATH, &defines, &mut diagnostics);
        model = OptionsModel::new(model.options, &properties);
        let dimensions =
            read_properties(&files, "dimension.properties", &defines, &mut diagnostics)
                .into_iter()
                .filter_map(|p| {
                    let folder = p.key.strip_prefix("dimension.")?;
                    Some((
                        folder.to_owned(),
                        p.value.split_whitespace().map(str::to_owned).collect(),
                    ))
                })
                .collect();
        Self {
            lang: Lang::load(&files),
            files,
            options: model,
            dimensions,
            diagnostics,
        }
    }

    /// The pack's files.
    #[must_use]
    pub const fn files(&self) -> &PackFiles {
        &self.files
    }

    /// Options, profiles, screens and sliders.
    #[must_use]
    pub const fn options(&self) -> &OptionsModel {
        &self.options
    }

    /// Translations.
    #[must_use]
    pub const fn lang(&self) -> &Lang {
        &self.lang
    }

    /// Problems found while loading.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Effective option values for a profile plus user overrides.
    #[must_use]
    pub fn resolve_options(
        &self,
        profile: Option<&str>,
        user: &BTreeMap<String, String>,
    ) -> ResolvedOptions {
        self.options.resolve(profile, user)
    }

    /// The program folder for a dimension id such as `minecraft:the_nether`: an exact
    /// `dimension.properties` match, then its `*` entry, then the legacy `world0`/`world-1`/
    /// `world1` folders. `None` means the root programs.
    #[must_use]
    pub fn dimension_folder(&self, dimension: &str) -> Option<String> {
        let path = dimension
            .split_once(':')
            .map_or(dimension, |(_, path)| path);
        let exact = self.dimensions.iter().find(|(_, ids)| {
            ids.iter().any(|id| {
                id == dimension || id.split_once(':').map_or(id.as_str(), |(_, p)| p) == path
            })
        });
        if let Some((folder, _)) = exact.or_else(|| {
            self.dimensions
                .iter()
                .find(|(_, ids)| ids.iter().any(|id| id == "*"))
        }) {
            return Some(folder.clone());
        }
        let legacy = match path {
            "overworld" => "world0",
            "the_nether" => "world-1",
            "the_end" => "world1",
            _ => return None,
        };
        let has_folder = self
            .files
            .list()
            .iter()
            .any(|f| f.starts_with(&format!("{legacy}/")));
        has_folder.then(|| legacy.to_owned())
    }

    /// Resolves, preprocesses and collects directives for every program of `dimension`.
    #[must_use]
    pub fn build_pipeline(
        &self,
        dimension: &str,
        environment: &Environment,
        options: &ResolvedOptions,
    ) -> PipelineDescription {
        Builder::new(self, dimension, environment, options).build()
    }
}

fn read_properties(
    files: &PackFiles,
    path: &str,
    defines: &Defines,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<Property> {
    let Some(text) = files.read_text(path) else {
        return Vec::new();
    };
    match preprocess_properties(&text, path, defines) {
        Ok((text, found)) => {
            diagnostics.extend(found);
            parse_properties(&text)
        }
        Err(error) => {
            diagnostics.push(Diagnostic::new(Severity::Error, error.to_string()));
            parse_properties(&text)
        }
    }
}

/// Reads pack files with option values applied, caching each file.
struct OptionSource<'a> {
    files: &'a PackFiles,
    options: &'a ResolvedOptions,
    cache: RefCell<HashMap<String, Option<String>>>,
}

impl SourceProvider for OptionSource<'_> {
    fn read_source(&self, path: &str) -> Option<String> {
        if let Some(cached) = self.cache.borrow().get(path) {
            return cached.clone();
        }
        let text = self
            .files
            .read_text(path)
            .map(|t| self.options.apply_to_source(&t).into_owned());
        self.cache
            .borrow_mut()
            .insert(path.to_owned(), text.clone());
        text
    }
}

struct Builder<'a> {
    pack: &'a ShaderPack,
    folder: Option<String>,
    source: OptionSource<'a>,
    glsl_defines: Defines,
    property_defines: Defines,
    properties: ShaderProperties,
    diagnostics: Vec<Diagnostic>,
    target: GlslTarget,
}

impl<'a> Builder<'a> {
    fn new(
        pack: &'a ShaderPack,
        dimension: &str,
        environment: &Environment,
        options: &'a ResolvedOptions,
    ) -> Self {
        let glsl_defines = environment.defines();
        let mut property_defines = glsl_defines.clone();
        property_defines.extend(options.defines(&pack.options.options));
        let mut diagnostics = options.diagnostics.clone();
        let props = read_properties(
            &pack.files,
            PROPERTIES_PATH,
            &property_defines,
            &mut diagnostics,
        );
        let properties = ShaderProperties::parse(&props, PROPERTIES_PATH);
        diagnostics.extend(properties.diagnostics.iter().cloned());
        Self {
            pack,
            folder: pack.dimension_folder(dimension),
            source: OptionSource {
                files: &pack.files,
                options,
                cache: RefCell::new(HashMap::new()),
            },
            glsl_defines,
            property_defines,
            properties,
            diagnostics,
            target: environment.target,
        }
    }

    fn folders(&self) -> Vec<String> {
        let mut folders: Vec<String> = self.folder.iter().map(|f| format!("{f}/")).collect();
        folders.push(String::new());
        folders
    }

    fn enabled(&self, name: &str) -> bool {
        let condition = self
            .folder
            .as_ref()
            .and_then(|f| self.properties.program_enabled.get(&format!("{f}/{name}")))
            .or_else(|| self.properties.program_enabled.get(name));
        let Some(condition) = condition else {
            return true;
        };
        let lookup = |ident: &str| -> Option<f64> {
            Some(
                self.property_defines
                    .get(ident)
                    .map_or(0.0, |value| match value.trim() {
                        "" | "true" => 1.0,
                        "false" => 0.0,
                        number => number.trim_end_matches(['f', 'F']).parse().unwrap_or(1.0),
                    }),
            )
        };
        !condition.evaluate(&lookup).is_ok_and(|v| v == 0.0)
    }

    /// Finds `<folder>/<name>` with vertex and fragment shaders, trying fallbacks.
    fn locate(&self, name: &str) -> Option<String> {
        for candidate in fallback_chain(name) {
            if !self.enabled(candidate) {
                continue;
            }
            for folder in self.folders() {
                let base = format!("{folder}{candidate}");
                if self.pack.files.exists(&format!("{base}.vsh"))
                    && self.pack.files.exists(&format!("{base}.fsh"))
                {
                    return Some(base);
                }
            }
        }
        None
    }

    fn build(mut self) -> PipelineDescription {
        let mut programs = Vec::new();
        let mut compute = Vec::new();
        let mut program_errors = Vec::new();
        let mut constants: Vec<ConstDirective> = Vec::new();
        for (name, group) in all_programs() {
            if group != ProgramGroup::Gbuffers && group != ProgramGroup::Shadow {
                self.collect_compute(&name, &mut compute, &mut program_errors);
            }
            if group == ProgramGroup::Setup {
                continue;
            }
            let Some(base) = self.locate(&name) else {
                continue;
            };
            match self.program(&name, group, &base) {
                Ok(program) => {
                    for stage in program.stages.values() {
                        constants.extend(find_const_directives(&stage.body));
                    }
                    programs.push(program);
                }
                Err(error) => program_errors.push(ProgramError {
                    program: name.clone(),
                    error,
                }),
            }
        }
        for item in &compute {
            constants.extend(find_const_directives(&item.source.body));
        }
        if self.target == GlslTarget::Core410 && !compute.is_empty() {
            self.diagnostics.push(Diagnostic::new(
                Severity::Unsupported,
                format!(
                    "{} compute shader(s) cannot run on OpenGL 4.1 and will be skipped",
                    compute.len()
                ),
            ));
        }
        for feature in &self.properties.required_features {
            self.diagnostics.push(Diagnostic::new(
                Severity::Unsupported,
                format!("required Iris feature `{feature}` is not supported"),
            ));
        }
        let constants: BTreeMap<String, String> =
            constants.into_iter().map(|c| (c.name, c.value)).collect();
        let shadow = shadow_settings(&constants, &programs);
        let render_targets = self.render_targets(&constants, &programs);
        let sun_path_rotation = constants
            .get("sunPathRotation")
            .and_then(|v| parse_float(v))
            .unwrap_or(0.0);
        let mut diagnostics = self.diagnostics;
        let mut id_map = |path: &str, prefix: &str| {
            let props = read_properties(
                &self.pack.files,
                path,
                &self.property_defines,
                &mut diagnostics,
            );
            let map = IdMap::parse(&props, prefix, path);
            diagnostics.extend(map.diagnostics.iter().cloned());
            map
        };
        let block_ids = id_map("block.properties", "block");
        let item_ids = id_map("item.properties", "item");
        let entity_ids = id_map("entity.properties", "entity");
        PipelineDescription {
            dimension_folder: self.folder,
            programs,
            compute,
            program_errors,
            render_targets,
            shadow,
            sun_path_rotation,
            constants,
            properties: self.properties,
            block_ids,
            item_ids,
            entity_ids,
            diagnostics,
        }
    }

    fn collect_compute(
        &self,
        name: &str,
        compute: &mut Vec<ComputeDescription>,
        errors: &mut Vec<ProgramError>,
    ) {
        let suffixes = std::iter::once(String::new()).chain(('a'..='z').map(|c| format!("_{c}")));
        for suffix in suffixes {
            let Some(path) = self
                .folders()
                .into_iter()
                .map(|folder| format!("{folder}{name}{suffix}.csh"))
                .find(|path| self.pack.files.exists(path))
            else {
                continue;
            };
            match preprocess_glsl(&self.source, &path, &self.glsl_defines) {
                Ok(source) => compute.push(ComputeDescription {
                    program: name.to_owned(),
                    path,
                    source,
                }),
                Err(error) => errors.push(ProgramError {
                    program: format!("{name}{suffix}"),
                    error,
                }),
            }
        }
    }

    fn program(
        &self,
        name: &str,
        group: ProgramGroup,
        base: &str,
    ) -> Result<ProgramDescription, PreprocessError> {
        let mut stages = BTreeMap::new();
        for stage in GRAPHICS_STAGES {
            let path = format!("{base}.{}", stage.extension());
            if self.pack.files.exists(&path) {
                stages.insert(
                    stage,
                    preprocess_glsl(&self.source, &path, &self.glsl_defines)?,
                );
            }
        }
        let source_name = base.rsplit('/').next().unwrap_or(base);
        let lookup = |map_name: &str| -> Vec<String> {
            let mut keys = Vec::new();
            if let Some(folder) = &self.folder {
                keys.push(format!("{folder}/{map_name}"));
            }
            keys.push(map_name.to_owned());
            keys
        };
        let keys: Vec<String> = lookup(name)
            .into_iter()
            .chain(lookup(source_name))
            .collect();
        let find = |map: &dyn Fn(&str) -> bool| keys.iter().find(|k| map(k)).cloned();
        let fragment = stages.get(&ShaderStage::Fragment);
        let directive = fragment.and_then(|f| find_draw_buffers(&f.body));
        let blend = find(&|k| self.properties.blend.contains_key(k))
            .and_then(|k| self.properties.blend.get(&k).copied())
            .or_else(|| default_blend(name, group));
        let buffer_blend = find(&|k| self.properties.buffer_blend.contains_key(k))
            .and_then(|k| self.properties.buffer_blend.get(&k))
            .map_or_else(BTreeMap::new, by_index);
        let flips = find(&|k| self.properties.flip.contains_key(k))
            .and_then(|k| self.properties.flip.get(&k))
            .map_or_else(BTreeMap::new, by_index);
        let alpha_test = find(&|k| self.properties.alpha_test.contains_key(k))
            .and_then(|k| self.properties.alpha_test.get(&k).copied());
        let viewport_scale = find(&|k| self.properties.scale.contains_key(k))
            .and_then(|k| self.properties.scale.get(&k).copied());
        let mut mipmapped_buffers = BTreeSet::new();
        for directive in fragment.map_or_else(Vec::new, |f| find_const_directives(&f.body)) {
            let Some(buffer) = directive.name.strip_suffix("MipmapEnabled") else {
                continue;
            };
            let Some(index) = colortex_index(buffer) else {
                continue;
            };
            if directive.value == "true" {
                mipmapped_buffers.insert(index);
            } else {
                mipmapped_buffers.remove(&index);
            }
        }
        Ok(ProgramDescription {
            name: name.to_owned(),
            group,
            source_path: base.to_owned(),
            draw_buffers: directive
                .as_ref()
                .map_or_else(|| vec![0], |d| d.targets.clone()),
            draw_buffers_explicit: directive.is_some(),
            stages,
            blend,
            buffer_blend,
            alpha_test,
            viewport_scale,
            flips,
            mipmapped_buffers,
        })
    }

    fn render_targets(
        &mut self,
        constants: &BTreeMap<String, String>,
        programs: &[ProgramDescription],
    ) -> BTreeMap<u32, RenderTarget> {
        let mut used: BTreeSet<u32> = programs
            .iter()
            .filter(|p| p.group != ProgramGroup::Shadow)
            .flat_map(|p| p.draw_buffers.iter().copied())
            .collect();
        for program in programs {
            for stage in program.stages.values() {
                for tok in tokenize(&stage.body) {
                    if tok.kind == TokenKind::Ident
                        && let Some(index) = colortex_index(tok.text)
                    {
                        used.insert(index);
                    }
                }
            }
        }
        let mut targets: BTreeMap<u32, RenderTarget> = BTreeMap::new();
        for (name, value) in constants {
            let Some((buffer, setting)) = split_buffer_constant(name) else {
                continue;
            };
            let Some(index) = colortex_index(buffer) else {
                continue;
            };
            let target = targets.entry(index).or_default();
            match setting {
                "Format" => target.format.clone_from(value),
                "Clear" => target.clear = value != "false",
                "ClearColor" => target.clear_color = parse_vec4(value),
                _ => {}
            }
        }
        for (buffer, size) in &self.properties.buffer_sizes {
            if let Some(index) = colortex_index(buffer) {
                targets.entry(index).or_default().size = Some(*size);
            }
        }
        for index in used {
            targets.entry(index).or_default();
        }
        let too_many = targets.keys().any(|i| *i >= 16);
        if too_many {
            self.diagnostics.push(Diagnostic::new(
                Severity::Unsupported,
                "the pack uses more than 16 colour targets",
            ));
        }
        for target in targets.values() {
            if !KNOWN_FORMATS.contains(&target.format.as_str()) {
                self.diagnostics.push(Diagnostic::new(
                    Severity::Warning,
                    format!("unknown render target format `{}`", target.format),
                ));
            }
        }
        targets
    }
}

/// Internal formats Iris accepts for colour targets.
pub const KNOWN_FORMATS: [&str; 52] = [
    "R8",
    "RG8",
    "RGB8",
    "RGBA8",
    "R8_SNORM",
    "RG8_SNORM",
    "RGB8_SNORM",
    "RGBA8_SNORM",
    "R16",
    "RG16",
    "RGB16",
    "RGBA16",
    "R16_SNORM",
    "RG16_SNORM",
    "RGB16_SNORM",
    "RGBA16_SNORM",
    "R16F",
    "RG16F",
    "RGB16F",
    "RGBA16F",
    "R32F",
    "RG32F",
    "RGB32F",
    "RGBA32F",
    "R32I",
    "RG32I",
    "RGB32I",
    "RGBA32I",
    "R32UI",
    "RG32UI",
    "RGB32UI",
    "RGBA32UI",
    "R8I",
    "RG8I",
    "RGB8I",
    "RGBA8I",
    "R8UI",
    "RG8UI",
    "RGB8UI",
    "RGBA8UI",
    "R16I",
    "RG16I",
    "RGB16I",
    "RGBA16I",
    "R16UI",
    "RG16UI",
    "RGB16UI",
    "RGBA16UI",
    "R3_G3_B2",
    "RGB5_A1",
    "RGB10_A2",
    "R11F_G11F_B10F",
];

fn split_buffer_constant(name: &str) -> Option<(&str, &str)> {
    ["ClearColor", "Clear", "Format"]
        .into_iter()
        .find_map(|suffix| Some((name.strip_suffix(suffix)?, suffix)))
}

fn by_index<T: Copy>(map: &BTreeMap<String, T>) -> BTreeMap<u32, T> {
    map.iter()
        .filter_map(|(buffer, value)| Some((colortex_index(buffer)?, *value)))
        .collect()
}

fn default_blend(name: &str, group: ProgramGroup) -> Option<BlendSetting> {
    if group == ProgramGroup::Shadow {
        return Some(BlendSetting::Off);
    }
    (name == "gbuffers_spidereyes").then_some(BlendSetting::Mode(BlendMode {
        src_color: BlendFactor::SrcAlpha,
        dst_color: BlendFactor::One,
        src_alpha: BlendFactor::Zero,
        dst_alpha: BlendFactor::One,
    }))
}

fn parse_float(value: &str) -> Option<f32> {
    value.trim_end_matches(['f', 'F']).parse().ok()
}

fn parse_vec4(value: &str) -> Option<[f32; 4]> {
    let inner = value.strip_prefix("vec4(")?.strip_suffix(')')?;
    let parts: Vec<f32> = inner.split(',').map(parse_float).collect::<Option<_>>()?;
    match parts.as_slice() {
        [v] => Some([*v; 4]),
        [r, g, b, a] => Some([*r, *g, *b, *a]),
        _ => None,
    }
}

fn shadow_settings(
    constants: &BTreeMap<String, String>,
    programs: &[ProgramDescription],
) -> ShadowSettings {
    let float = |name: &str, default: f32| {
        constants
            .get(name)
            .and_then(|v| parse_float(v))
            .unwrap_or(default)
    };
    let flag = |name: &str| constants.get(name).is_some_and(|v| v == "true");
    let defaults = ShadowSettings::default();
    let color_formats = constants
        .iter()
        .filter_map(|(name, value)| {
            let index = name
                .strip_prefix("shadowcolor")?
                .strip_suffix("Format")?
                .parse()
                .ok()?;
            Some((index, value.clone()))
        })
        .collect();
    let any = flag("shadowHardwareFiltering");
    ShadowSettings {
        enabled: programs.iter().any(|p| p.name == "shadow"),
        resolution: constants
            .get("shadowMapResolution")
            .and_then(|v| v.parse().ok())
            .unwrap_or(defaults.resolution),
        distance: float("shadowDistance", defaults.distance),
        distance_render_mul: float("shadowDistanceRenderMul", defaults.distance_render_mul),
        interval_size: float("shadowIntervalSize", defaults.interval_size),
        entity_distance_mul: float("entityShadowDistanceMul", defaults.entity_distance_mul),
        hardware_filtering: [
            any || flag("shadowHardwareFiltering0"),
            any || flag("shadowHardwareFiltering1"),
        ],
        color_formats,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(files: &[(&str, &str)]) -> ShaderPack {
        ShaderPack::load(PackFiles::from_memory(files.iter().map(|(k, v)| (*k, *v))))
    }

    const VSH: &str = "#version 120\nvoid main() { gl_Position = ftransform(); }\n";

    #[test]
    fn resolves_fallbacks_dimensions_and_directives() {
        let pack = pack(&[
            (
                "shaders.properties",
                "program.composite1.enabled = BLOOM\nblend.gbuffers_textured_lit = off\nsize.buffer.colortex5 = 0.5 0.5\nalphaTest.gbuffers_terrain = GREATER 0.2\n",
            ),
            (
                "dimension.properties",
                "dimension.world0 = minecraft:overworld\ndimension.custom = *\n",
            ),
            ("lib/common.glsl", "//#define BLOOM\n#ifdef BLOOM\n#endif\n"),
            ("gbuffers_textured.vsh", VSH),
            (
                "gbuffers_textured.fsh",
                "#version 120\n/* DRAWBUFFERS:04 */\nvoid main() { gl_FragData[0] = vec4(1.0); }\n",
            ),
            ("world0/gbuffers_textured_lit.vsh", VSH),
            (
                "world0/gbuffers_textured_lit.fsh",
                "#version 120\n/* RENDERTARGETS: 1,2 */\n/* const int colortex2Format = RGBA16F; */\nconst bool colortex2MipmapEnabled = true;\nvoid main() {}\n",
            ),
            ("shadow.vsh", VSH),
            (
                "shadow.fsh",
                "#version 120\nconst int shadowMapResolution = 2048; // [1024 2048]\nconst float sunPathRotation = -40.0;\nvoid main() {}\n",
            ),
            ("composite1.vsh", VSH),
            ("composite1.fsh", "#version 120\nvoid main() {}\n"),
            (
                "composite.csh",
                "#version 430\nlayout(local_size_x = 1) in;\nvoid main() {}\n",
            ),
        ]);
        assert!(pack.options().options.options.contains_key("BLOOM"));
        let env = Environment::new(GlslTarget::Core410);
        let options = pack.resolve_options(None, &BTreeMap::new());
        let pipeline = pack.build_pipeline("minecraft:overworld", &env, &options);
        assert_eq!(pipeline.dimension_folder.as_deref(), Some("world0"));

        let terrain = pipeline.program("gbuffers_terrain").unwrap();
        assert_eq!(terrain.source_path, "world0/gbuffers_textured_lit");
        assert_eq!(terrain.draw_buffers, [1, 2]);
        assert_eq!(terrain.blend, Some(BlendSetting::Off));
        assert!(
            matches!(terrain.alpha_test, Some(AlphaTest::Test { reference, .. }) if (reference - 0.2).abs() < 1e-6)
        );
        assert!(terrain.mipmapped_buffers.contains(&2));
        let basic = pipeline.program("gbuffers_basic");
        assert!(basic.is_none());
        let textured = pipeline.program("gbuffers_skytextured").unwrap();
        assert_eq!(textured.source_path, "gbuffers_textured");
        assert_eq!(textured.draw_buffers, [0, 4]);

        assert!(
            pipeline.program("composite1").is_none(),
            "disabled by option"
        );
        assert_eq!(pipeline.shadow.resolution, 2048);
        assert!(pipeline.shadow.enabled);
        assert_eq!(
            pipeline.program("shadow").unwrap().blend,
            Some(BlendSetting::Off)
        );
        assert!((pipeline.sun_path_rotation + 40.0).abs() < 1e-6);
        assert_eq!(pipeline.render_targets[&2].format, "RGBA16F");
        assert_eq!(
            pipeline.render_targets[&5].size,
            Some(BufferSize::Relative {
                width: 0.5,
                height: 0.5
            })
        );
        assert!(pipeline.render_targets.contains_key(&4));
        assert_eq!(pipeline.compute.len(), 1);
        assert!(
            pipeline
                .diagnostics
                .iter()
                .any(|d| d.severity == Severity::Unsupported)
        );

        let user = BTreeMap::from([("BLOOM".to_owned(), "true".to_owned())]);
        let options = pack.resolve_options(None, &user);
        let pipeline = pack.build_pipeline("minecraft:the_nether", &env, &options);
        assert_eq!(pipeline.dimension_folder.as_deref(), Some("custom"));
        assert!(pipeline.program("composite1").is_some());
        assert_eq!(
            pipeline.program("gbuffers_terrain").unwrap().source_path,
            "gbuffers_textured"
        );
    }

    #[test]
    fn legacy_dimension_folders_and_preprocess_errors() {
        let pack = pack(&[
            ("world-1/final.vsh", VSH),
            (
                "world-1/final.fsh",
                "#version 120\n#include \"missing.glsl\"\n",
            ),
            ("final.vsh", VSH),
            ("final.fsh", "#version 120\nvoid main() {}\n"),
        ]);
        assert_eq!(
            pack.dimension_folder("minecraft:the_nether").as_deref(),
            Some("world-1")
        );
        assert_eq!(pack.dimension_folder("minecraft:the_end"), None);
        let env = Environment::new(GlslTarget::Core460);
        let options = pack.resolve_options(None, &BTreeMap::new());
        let nether = pack.build_pipeline("minecraft:the_nether", &env, &options);
        assert_eq!(nether.programs, []);
        assert_eq!(nether.program_errors.len(), 1);
        let end = pack.build_pipeline("minecraft:the_end", &env, &options);
        assert_eq!(end.programs.len(), 1);
    }
}
