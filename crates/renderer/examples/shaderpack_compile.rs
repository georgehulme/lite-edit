//! Compiles every program of a shader pack with the core-profile patcher and prints a pass/fail
//! table: `cargo run -p renderer --example shaderpack_compile -- <pack.zip|dir> [options]`.
//!
//! Options: `--target 410|460|both` (default both), `--dimension <id>` (default
//! `minecraft:overworld`), `--profile <name>`, `--dump <dir>` (write patched sources), `--verbose` (full logs).
//! A 4.1 target is checked by compiling `#version 410 core` sources on whatever core context the
//! driver provides.

#[cfg(target_os = "linux")]
fn main() -> Result<(), String> {
    linux::run()
}

#[cfg(not(target_os = "linux"))]
fn main() -> Result<(), String> {
    Err("this example creates its GL context with EGL and only runs on Linux".to_owned())
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::BTreeMap;
    use std::ffi::{CStr, c_void};
    use std::path::{Path, PathBuf};
    use std::ptr;

    use glow::HasContext;
    use khronos_egl as egl;
    use shaderpack::patch::{
        CompatVaryings, PatchOptions, PatchedProgram, patch_program, patch_stage,
    };
    use shaderpack::preprocess::SourceMap;
    use shaderpack::{Environment, GlslTarget, Severity, ShaderPack, ShaderStage};

    type Egl = egl::DynamicInstance<egl::EGL1_5>;

    /// `EGL_MESA_platform_surfaceless`.
    const PLATFORM_SURFACELESS_MESA: egl::Enum = 0x31DD;

    struct Args {
        pack: PathBuf,
        targets: Vec<GlslTarget>,
        dimension: String,
        dump: Option<PathBuf>,
        profile: Option<String>,
        verbose: bool,
    }

    fn parse_args() -> Result<Args, String> {
        let mut args = std::env::args().skip(1);
        let mut pack = None;
        let mut targets = vec![GlslTarget::Core410, GlslTarget::Core460];
        let mut dimension = "minecraft:overworld".to_owned();
        let mut dump = None;
        let mut profile = None;
        let mut verbose = false;
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--target" => {
                    targets = match args.next().as_deref() {
                        Some("410") => vec![GlslTarget::Core410],
                        Some("460") => vec![GlslTarget::Core460],
                        Some("both") => vec![GlslTarget::Core410, GlslTarget::Core460],
                        other => return Err(format!("invalid --target {other:?}")),
                    };
                }
                "--dimension" => dimension = args.next().ok_or("--dimension needs a value")?,
                "--dump" => dump = Some(PathBuf::from(args.next().ok_or("--dump needs a value")?)),
                "--profile" => profile = Some(args.next().ok_or("--profile needs a value")?),
                "--verbose" => verbose = true,
                _ if pack.is_none() => pack = Some(PathBuf::from(arg)),
                _ => return Err(format!("unexpected argument {arg}")),
            }
        }
        Ok(Args {
            pack: pack.ok_or("usage: shaderpack_compile <pack> [--target 410|460|both] [--dimension id] [--profile name] [--dump dir] [--verbose]")?,
            targets,
            dimension,
            dump,
            profile,
            verbose,
        })
    }

    pub fn run() -> Result<(), String> {
        let args = parse_args()?;
        let pack = ShaderPack::open(&args.pack).map_err(|e| e.to_string())?;
        println!(
            "pack: {} ({} options, {} profiles)",
            args.pack.display(),
            pack.options().options.options.len(),
            pack.options().profiles.len()
        );
        for diagnostic in pack.diagnostics() {
            println!("  {diagnostic}");
        }
        let context = GlCompiler::new()?;
        println!(
            "context: {} / {} / {}",
            context.vendor, context.renderer, context.version
        );
        let mut failures = 0usize;
        for target in &args.targets {
            failures = failures.saturating_add(run_target(&pack, &context, *target, &args)?);
        }
        if failures > 0 {
            return Err(format!("{failures} program(s) failed"));
        }
        Ok(())
    }

    fn run_target(
        pack: &ShaderPack,
        context: &GlCompiler,
        target: GlslTarget,
        args: &Args,
    ) -> Result<usize, String> {
        let mut environment = Environment::new(target);
        environment.gl_vendor.clone_from(&context.vendor);
        environment.gl_renderer.clone_from(&context.renderer);
        let options = pack.resolve_options(args.profile.as_deref(), &BTreeMap::new());
        for diagnostic in &options.diagnostics {
            println!("  {diagnostic}");
        }
        let pipeline = pack.build_pipeline(&args.dimension, &environment, &options);
        println!(
            "\n=== #version {} core, dimension {} (folder {}) ===",
            target.version(),
            args.dimension,
            pipeline.dimension_folder.as_deref().unwrap_or("<root>")
        );
        for diagnostic in &pipeline.diagnostics {
            println!("  {diagnostic}");
        }
        let mut passed = 0usize;
        let mut failed = 0usize;
        println!("{:<34} {:<40} result", "program", "source");
        for error in &pipeline.program_errors {
            failed = failed.saturating_add(1);
            println!(
                "{:<34} {:<40} FAIL preprocess: {}",
                error.program, "-", error.error
            );
        }
        for program in &pipeline.programs {
            let patched = patch_program(program, target);
            if let Some(dir) = &args.dump {
                dump(dir, target, &patched)?;
            }
            let result = context.build(&patched);
            let notes: Vec<String> = patched
                .diagnostics
                .iter()
                .filter(|d| d.severity >= Severity::Unsupported)
                .map(ToString::to_string)
                .collect();
            match result {
                Ok(()) => {
                    passed = passed.saturating_add(1);
                    println!("{:<34} {:<40} ok", program.name, program.source_path);
                }
                Err(log) => {
                    failed = failed.saturating_add(1);
                    let shown = if args.verbose {
                        log
                    } else {
                        log.lines()
                            .find(|l| l.to_ascii_lowercase().contains("error"))
                            .unwrap_or("")
                            .to_owned()
                    };
                    println!(
                        "{:<34} {:<40} FAIL {shown}",
                        program.name, program.source_path
                    );
                }
            }
            for note in notes {
                println!("    {note}");
            }
        }
        for compute in &pipeline.compute {
            if target == GlslTarget::Core410 {
                println!(
                    "{:<34} {:<40} skipped (compute needs GL 4.3)",
                    compute.program, compute.path
                );
                continue;
            }
            let options = PatchOptions {
                target,
                draw_buffers: Vec::new(),
                alpha_test: None,
                varyings: CompatVaryings::default(),
            };
            let (stage, _) = patch_stage(&compute.source, ShaderStage::Compute, &options);
            match context.compile(ShaderStage::Compute, &stage.source, &stage.source_map) {
                Ok(shader) => {
                    // SAFETY: `shader` was created by this context, which is current.
                    unsafe { context.gl.delete_shader(shader) };
                    passed = passed.saturating_add(1);
                    println!("{:<34} {:<40} ok", compute.program, compute.path);
                }
                Err(log) => {
                    failed = failed.saturating_add(1);
                    println!(
                        "{:<34} {:<40} FAIL {}",
                        compute.program,
                        compute.path,
                        log.lines().next().unwrap_or("")
                    );
                }
            }
        }
        println!("--- {}: {passed} passed, {failed} failed", target.version());
        Ok(failed)
    }

    fn dump(dir: &Path, target: GlslTarget, program: &PatchedProgram) -> Result<(), String> {
        let dir = dir.join(target.version().to_string());
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for (stage, patched) in &program.stages {
            let path = dir.join(format!("{}.{}", program.name, stage.extension()));
            std::fs::write(&path, &patched.source)
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(())
    }

    struct GlCompiler {
        egl: Egl,
        display: egl::Display,
        context: egl::Context,
        gl: glow::Context,
        vendor: String,
        renderer: String,
        version: String,
    }

    impl GlCompiler {
        fn new() -> Result<Self, String> {
            // SAFETY: loads the system libEGL, whose exports match the EGL 1.5 signatures.
            let egl = unsafe { Egl::load_required() }.map_err(|e| format!("libEGL: {e}"))?;
            // SAFETY: the surfaceless platform takes no native display.
            let display = unsafe {
                egl.get_platform_display(
                    PLATFORM_SURFACELESS_MESA,
                    egl::DEFAULT_DISPLAY,
                    &[egl::ATTRIB_NONE],
                )
            }
            .map_err(|e| format!("surfaceless display: {e}"))?;
            egl.initialize(display)
                .map_err(|e| format!("initialise: {e}"))?;
            egl.bind_api(egl::OPENGL_API)
                .map_err(|e| format!("bind OpenGL: {e}"))?;
            let config = egl
                .choose_first_config(
                    display,
                    &[
                        egl::RENDERABLE_TYPE,
                        egl::OPENGL_BIT,
                        egl::SURFACE_TYPE,
                        0,
                        egl::NONE,
                    ],
                )
                .map_err(|e| format!("choose config: {e}"))?
                .ok_or("no OpenGL config")?;
            let context = egl
                .create_context(
                    display,
                    config,
                    None,
                    &[
                        egl::CONTEXT_MAJOR_VERSION,
                        4,
                        egl::CONTEXT_MINOR_VERSION,
                        1,
                        egl::CONTEXT_OPENGL_PROFILE_MASK,
                        egl::CONTEXT_OPENGL_CORE_PROFILE_BIT,
                        egl::NONE,
                    ],
                )
                .map_err(|e| format!("create 4.1 core context: {e}"))?;
            egl.make_current(display, None, None, Some(context))
                .map_err(|e| format!("make current: {e}"))?;
            // SAFETY: the context is current on this thread; entry points come from its libEGL.
            let gl = unsafe {
                glow::Context::from_loader_function_cstr(|name| proc_address(&egl, name))
            };
            // SAFETY: plain string queries on the current context.
            let (vendor, renderer, version) = unsafe {
                (
                    gl.get_parameter_string(glow::VENDOR),
                    gl.get_parameter_string(glow::RENDERER),
                    gl.get_parameter_string(glow::VERSION),
                )
            };
            Ok(Self {
                egl,
                display,
                context,
                gl,
                vendor,
                renderer,
                version,
            })
        }

        fn compile(
            &self,
            stage: ShaderStage,
            source: &str,
            map: &SourceMap,
        ) -> Result<glow::Shader, String> {
            let kind = match stage {
                ShaderStage::Vertex => glow::VERTEX_SHADER,
                ShaderStage::TessControl => glow::TESS_CONTROL_SHADER,
                ShaderStage::TessEvaluation => glow::TESS_EVALUATION_SHADER,
                ShaderStage::Geometry => glow::GEOMETRY_SHADER,
                ShaderStage::Fragment => glow::FRAGMENT_SHADER,
                ShaderStage::Compute => glow::COMPUTE_SHADER,
            };
            // SAFETY: shader calls on the current context with valid handles.
            unsafe {
                let shader = self.gl.create_shader(kind)?;
                self.gl.shader_source(shader, source);
                self.gl.compile_shader(shader);
                if self.gl.get_shader_compile_status(shader) {
                    return Ok(shader);
                }
                let log = self.gl.get_shader_info_log(shader);
                self.gl.delete_shader(shader);
                Err(format!(
                    "{}: {}",
                    stage.extension(),
                    map.map_log(log.trim())
                ))
            }
        }

        fn build(&self, program: &PatchedProgram) -> Result<(), String> {
            let mut shaders = Vec::new();
            let mut result = Ok(());
            for (stage, patched) in &program.stages {
                match self.compile(*stage, &patched.source, &patched.source_map) {
                    Ok(shader) => shaders.push(shader),
                    Err(log) => {
                        result = Err(log);
                        break;
                    }
                }
            }
            // SAFETY: program calls on the current context; every handle was created here.
            unsafe {
                if result.is_ok() {
                    let handle = self.gl.create_program()?;
                    for shader in &shaders {
                        self.gl.attach_shader(handle, *shader);
                    }
                    self.gl.link_program(handle);
                    if !self.gl.get_program_link_status(handle) {
                        result = Err(format!(
                            "link: {}",
                            self.gl.get_program_info_log(handle).trim()
                        ));
                    }
                    self.gl.delete_program(handle);
                }
                for shader in shaders {
                    self.gl.delete_shader(shader);
                }
            }
            result
        }
    }

    impl Drop for GlCompiler {
        fn drop(&mut self) {
            // Teardown failures leave nothing to recover.
            let _ = self.egl.make_current(self.display, None, None, None);
            let _ = self.egl.destroy_context(self.display, self.context);
            let _ = self.egl.terminate(self.display);
        }
    }

    #[expect(
        clippy::as_conversions,
        reason = "a function pointer can only become a data pointer through a cast"
    )]
    fn proc_address(egl: &Egl, name: &CStr) -> *const c_void {
        name.to_str()
            .ok()
            .and_then(|name| egl.get_proc_address(name))
            .map_or(ptr::null(), |address| address as *const c_void)
    }
}
