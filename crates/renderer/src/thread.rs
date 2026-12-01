//! The render thread: owns the GL context, holds the scene on the GPU, and turns frame requests
//! into BGRA frames.

use std::sync::mpsc::{self, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use glow::HasContext;

use crate::camera::Camera;
use crate::context::{ContextInfo, HeadlessContext};
use crate::scene::Scene;
use crate::target::Target;
use crate::timer::GpuTimer;
use crate::world::{AtlasLevel, SectionKey, SectionUpload, World};

/// Asks the render thread for one frame.
#[derive(Clone, Copy, Debug)]
pub struct FrameRequest {
    /// Echoed back in [`Frame::sequence`] so the caller can match frames to requests.
    pub sequence: u64,
    pub width: u32,
    pub height: u32,
    pub camera: Camera,
    /// Linear RGBA background behind the scene (the theme's plate paper).
    pub clear_color: [f32; 4],
}

/// A rendered frame: tightly packed BGRA rows, top row first.
pub struct Frame {
    pub sequence: u64,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub stats: FrameStats,
}

/// Where the render thread spent its time on one frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    /// Recording draw calls on the CPU.
    pub submit: Duration,
    /// GPU time spent drawing the scene (zero if the driver has no timer queries).
    pub gpu_render: Duration,
    /// Waiting for the GPU to finish rendering and pack the pixels; includes `gpu_render`.
    pub gpu_wait: Duration,
    /// Copying pixels into system memory.
    pub copy: Duration,
}

pub enum RenderEvent {
    Frame(Frame),
    Failed(String),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RenderOptions {
    /// Draw the synthetic test terrain (development and benchmarks).
    pub test_scene: bool,
}

enum Command {
    Render(FrameRequest),
    SetAtlas(Vec<AtlasLevel>),
    Upload(Vec<SectionUpload>),
    Remove(Vec<SectionKey>),
    Clear,
    Shutdown,
}

/// Information reported once the thread has created its context.
#[derive(Clone, Debug)]
pub struct RendererInfo {
    pub context: ContextInfo,
    pub cube_count: i32,
}

/// Handle to the render thread. Dropping it stops the thread.
pub struct RenderThread {
    commands: mpsc::Sender<Command>,
    handle: Option<JoinHandle<()>>,
}

impl RenderThread {
    /// Starts the render thread and waits until its GL context is ready.
    ///
    /// `on_event` runs on the render thread for every finished frame or failure.
    ///
    /// # Errors
    ///
    /// Fails when the thread cannot start or no suitable GL context can be created.
    pub fn spawn(
        options: RenderOptions,
        on_event: impl FnMut(RenderEvent) + Send + 'static,
    ) -> Result<(Self, RendererInfo), String> {
        let (commands, receiver) = mpsc::channel();
        let (ready_sender, ready) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("lite-edit-render".to_owned())
            .spawn(move || run(options, &receiver, &ready_sender, on_event))
            .map_err(|error| format!("could not start the render thread: {error}"))?;

        let started = ready
            .recv()
            .map_err(|_| "the render thread stopped while starting".to_owned());
        match started.and_then(|result| result) {
            Ok(info) => Ok((
                Self {
                    commands,
                    handle: Some(handle),
                },
                info,
            )),
            Err(error) => {
                let _ = handle.join();
                Err(error)
            }
        }
    }

    /// Queues a frame. Requests queued while a frame renders are coalesced: only the newest runs.
    ///
    /// Returns `false` if the render thread has stopped.
    #[must_use]
    pub fn request(&self, request: FrameRequest) -> bool {
        self.send(Command::Render(request))
    }

    /// Replaces the block atlas (mip 0 first).
    #[must_use]
    pub fn set_atlas(&self, levels: Vec<AtlasLevel>) -> bool {
        self.send(Command::SetAtlas(levels))
    }

    /// Uploads meshed sections, replacing any with the same key.
    #[must_use]
    pub fn upload(&self, sections: Vec<SectionUpload>) -> bool {
        self.send(Command::Upload(sections))
    }

    #[must_use]
    pub fn remove(&self, keys: Vec<SectionKey>) -> bool {
        self.send(Command::Remove(keys))
    }

    /// Removes every section.
    #[must_use]
    pub fn clear(&self) -> bool {
        self.send(Command::Clear)
    }

    fn send(&self, command: Command) -> bool {
        self.commands.send(command).is_ok()
    }
}

impl Drop for RenderThread {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn run(
    options: RenderOptions,
    commands: &mpsc::Receiver<Command>,
    ready: &mpsc::Sender<Result<RendererInfo, String>>,
    mut on_event: impl FnMut(RenderEvent),
) {
    let context = match HeadlessContext::new() {
        Ok(context) => context,
        Err(error) => {
            let _ = ready.send(Err(error.to_string()));
            return;
        }
    };
    let gl = context.gl();
    let scene = if options.test_scene {
        match Scene::new(gl) {
            Ok(scene) => Some(scene),
            Err(error) => {
                let _ = ready.send(Err(error));
                return;
            }
        }
    } else {
        None
    };
    let mut world = match World::new(gl) {
        Ok(world) => world,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let info = RendererInfo {
        context: context.info().clone(),
        cube_count: scene.as_ref().map_or(0, Scene::cube_count),
    };
    if ready.send(Ok(info)).is_ok() {
        let timer = GpuTimer::new(gl);
        let mut target: Option<Target> = None;
        let mut failures = Vec::new();
        while let Some(request) = next_frame(commands, |command| {
            if let Err(error) = apply(&mut world, gl, command) {
                failures.push(error);
            }
        }) {
            for error in std::mem::take(&mut failures) {
                on_event(RenderEvent::Failed(error));
            }
            let drawn = render(
                gl,
                scene.as_ref(),
                &world,
                timer.as_ref(),
                &mut target,
                request,
            );
            match drawn {
                Ok(frame) => on_event(RenderEvent::Frame(frame)),
                Err(error) => on_event(RenderEvent::Failed(error)),
            }
        }
        if let Some(target) = target {
            target.delete(gl);
        }
        if let Some(timer) = timer {
            timer.delete(gl);
        }
    }
    world.delete(gl);
    if let Some(scene) = scene {
        scene.delete(gl);
    }
}

/// Applies one data command to the GPU scene.
fn apply(world: &mut World, gl: &glow::Context, command: Command) -> Result<(), String> {
    match command {
        Command::SetAtlas(levels) => world.set_atlas(gl, &levels),
        Command::Upload(sections) => world.upload(gl, sections),
        Command::Remove(keys) => {
            world.remove(gl, &keys);
            Ok(())
        }
        Command::Clear => {
            world.clear(gl);
            Ok(())
        }
        Command::Render(_) | Command::Shutdown => Ok(()),
    }
}

/// Applies data commands in arrival order and returns the newest frame request once the queue
/// is drained. Older frame requests are skipped. `None` means shut down.
fn next_frame(
    commands: &mpsc::Receiver<Command>,
    mut apply: impl FnMut(Command),
) -> Option<FrameRequest> {
    let mut latest = None;
    loop {
        let command = if latest.is_none() {
            commands.recv().ok()?
        } else {
            match commands.try_recv() {
                Ok(command) => command,
                Err(TryRecvError::Empty) => return latest,
                Err(TryRecvError::Disconnected) => return None,
            }
        };
        match command {
            Command::Render(request) => latest = Some(request),
            Command::Shutdown => return None,
            data => apply(data),
        }
    }
}

fn render(
    gl: &glow::Context,
    scene: Option<&Scene>,
    world: &World,
    timer: Option<&GpuTimer>,
    target: &mut Option<Target>,
    request: FrameRequest,
) -> Result<Frame, String> {
    let size = (request.width, request.height);
    if target.as_ref().map(Target::size) != Some(size) {
        if let Some(old) = target.take() {
            old.delete(gl);
        }
        *target = Some(Target::new(gl, request.width, request.height)?);
    }
    let Some(target) = target.as_ref() else {
        return Err("render target missing".to_owned());
    };

    let submitting = Instant::now();
    target.bind(gl);
    if let Some(timer) = timer {
        timer.begin(gl);
    }
    let [red, green, blue, alpha] = request.clear_color;
    // SAFETY: clears the bound framebuffer on the current context.
    unsafe {
        gl.clear_color(red, green, blue, alpha);
        gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
    }
    let view_projection = request
        .camera
        .view_projection(aspect(request.width, request.height));
    if let Some(scene) = scene {
        scene.draw(gl, view_projection);
    }
    world.draw(gl, view_projection, request.camera.eye());
    if timer.is_some() {
        GpuTimer::end(gl);
    }
    let submit = submitting.elapsed();
    let (bgra, readback) = target.read_back(gl)?;
    let gpu_render = timer.map_or(Duration::ZERO, |timer| timer.elapsed(gl));

    Ok(Frame {
        sequence: request.sequence,
        width: request.width,
        height: request.height,
        bgra,
        stats: FrameStats {
            submit,
            gpu_render,
            gpu_wait: readback.gpu_wait,
            copy: readback.copy,
        },
    })
}

fn aspect(width: u32, height: u32) -> f32 {
    let to_f32 = |value: u32| u16::try_from(value).map_or_else(|_| f32::from(u16::MAX), f32::from);
    to_f32(width) / to_f32(height).max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(sequence: u64) -> Command {
        Command::Render(FrameRequest {
            sequence,
            width: 1,
            height: 1,
            camera: Camera::default(),
            clear_color: [0.0; 4],
        })
    }

    #[test]
    fn queued_requests_collapse_to_the_newest() {
        let (sender, receiver) = mpsc::channel();
        for sequence in 1..=3 {
            sender.send(render(sequence)).unwrap();
        }
        assert_eq!(next_frame(&receiver, |_| ()).map(|r| r.sequence), Some(3));

        sender.send(render(4)).unwrap();
        assert_eq!(next_frame(&receiver, |_| ()).map(|r| r.sequence), Some(4));
    }

    #[test]
    fn data_commands_apply_in_order_without_being_skipped() {
        let (sender, receiver) = mpsc::channel();
        sender.send(Command::Clear).unwrap();
        sender.send(render(1)).unwrap();
        sender.send(Command::Remove(Vec::new())).unwrap();
        sender.send(render(2)).unwrap();
        let mut applied = 0;
        assert_eq!(
            next_frame(&receiver, |_| applied += 1).map(|r| r.sequence),
            Some(2)
        );
        assert_eq!(applied, 2);
    }

    #[test]
    fn shutdown_wins_over_queued_requests() {
        let (sender, receiver) = mpsc::channel();
        sender.send(render(1)).unwrap();
        sender.send(Command::Shutdown).unwrap();
        sender.send(render(2)).unwrap();
        assert!(next_frame(&receiver, |_| ()).is_none());
    }

    #[test]
    fn closed_channel_stops_the_thread() {
        let (sender, receiver) = mpsc::channel::<Command>();
        drop(sender);
        assert!(next_frame(&receiver, |_| ()).is_none());
    }
}
