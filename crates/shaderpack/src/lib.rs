//! Shader pack loading, options, GLSL patching, and pipeline description.
//!
//! Typical use:
//! 1. [`ShaderPack::open`] a directory or zip; inspect [`ShaderPack::options`] for the UI.
//! 2. [`ShaderPack::resolve_options`] with the chosen profile and user values.
//! 3. [`ShaderPack::build_pipeline`] for a dimension and [`Environment`] to get a
//!    [`PipelineDescription`] of preprocessed programs and their settings.
//! 4. [`patch::patch_program`] each program for the context's [`GlslTarget`] and compile.

pub mod diagnostics;
pub mod directives;
pub mod environment;
pub mod expr;
pub mod idmap;
pub mod lang;
pub mod lexer;
pub mod options;
pub mod patch;
pub mod pipeline;
pub mod preprocess;
pub mod programs;
pub mod properties;
pub mod shader_properties;
pub mod source;

pub use diagnostics::{Diagnostic, Severity, SourceLocation};
pub use environment::{Environment, GlslTarget};
pub use pipeline::{PipelineDescription, ProgramDescription, ShaderPack, ShaderStage};
pub use source::{PackError, PackFiles};
