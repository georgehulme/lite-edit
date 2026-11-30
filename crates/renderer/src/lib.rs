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
//! - **Linux** (implemented): libEGL loaded at runtime. Tries the Mesa surfaceless platform,
//!   then each EGL device (NVIDIA's proprietary driver), and prefers hardware over software.
//! - **macOS** (not yet): CGL can create a 4.1 core context without a surface.
//! - **Windows** (not yet): WGL needs a window, so a hidden one, then
//!   `wglCreateContextAttribsARB` for a core context.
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

mod context;
mod scene;
mod target;
mod thread;
mod timer;

pub use context::ContextInfo;
pub use thread::{Frame, FrameRequest, FrameStats, RenderEvent, RenderThread, RendererInfo};
