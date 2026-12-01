//! OpenGL render thread, pipeline executor, overlays, and frame readback.
//!
//! # How frames reach the screen
//!
//! A dedicated thread owns a headless OpenGL 4.1+ core context. It renders into a framebuffer
//! object, reads the pixels back as BGRA through a pixel-pack buffer, and hands the `Vec<u8>`
//! to the UI, which wraps it in a gpui image without copying. gpui 0.2.2 offers no way to share
//! a GPU texture, so this GPU → CPU → GPU round trip is the cost of embedding. Frames are only
//! rendered on request (camera, scene or size changes), so an idle viewport costs nothing.
//!
//! # Contexts per OS
//!
//! - **Linux**: libEGL loaded at runtime. Tries the Mesa surfaceless platform, then each EGL
//!   device (NVIDIA's proprietary driver), and prefers hardware over software.
//! - **macOS**: CGL creates a 4.1 core context without a surface, hardware first, then Apple's
//!   software renderer.
//! - **Windows**: WGL needs a window, so a hidden 1×1 one; a throwaway legacy context finds
//!   `wglCreateContextAttribsARB`, which creates a 4.6 (else 4.1) core context.
//!
//! macOS and Windows are type-checked by cross-compilation but not yet run on real machines.
//!
//! # Measured cost (viewport spike)
//!
//! WSL2 + Mesa D3D12 on an RTX 4080 SUPER, 134k instanced cubes, render thread time per frame:
//!
//! | Target | GPU draw | Pack wait | Copy | Total  | In the app (vsync 60 Hz) |
//! |--------|----------|-----------|------|--------|--------------------------|
//! | 1080p  | 1.4 ms   | 3.4 ms    | 0.3 ms | 5.7 ms | 60 fps                 |
//! | 4K     | 1.9 ms   | 13 ms     | 1.4–3 ms | 17–19 ms | 30 fps             |
//!
//! The pixel transfer dominates, not drawing. Resolution policy that follows from this: render
//! at full resolution when the camera is still; while it moves, drop the render scale whenever
//! the last frame exceeded the refresh budget, then render one full-resolution frame when
//! motion stops. Reproduce with `cargo run --release -p renderer --example readback_bench`.

mod camera;
mod context;
mod scene;
mod target;
mod thread;
mod timer;
mod world;

pub use camera::{Camera, Projection, StandardView};
pub use context::ContextInfo;
pub use scene::{bounds as test_scene_bounds, orbit_camera as test_scene_orbit};
pub use thread::{
    Frame, FrameRequest, FrameStats, RenderEvent, RenderOptions, RenderThread, RendererInfo,
};
pub use world::{AtlasLevel, SectionKey, SectionUpload};

fn to_f32(value: i32) -> f32 {
    num_traits::ToPrimitive::to_f32(&value).unwrap_or_default()
}
