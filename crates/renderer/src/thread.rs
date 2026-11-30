//! The render thread: owns the GL context and turns frame requests into BGRA frames.

use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::context::{ContextInfo, HeadlessContext};
use crate::scene::Scene;
use crate::target::Target;
use crate::timer::GpuTimer;

/// Asks the render thread for one frame.
#[derive(Clone, Copy, Debug)]
pub struct FrameRequest {
    /// Echoed back in [`Frame::sequence`] so the caller can match frames to requests.
    pub sequence: u64,
    pub width: u32,
    pub height: u32,
    /// Scene time in seconds; drives the test camera.
    pub time: f32,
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

enum Command {
    Render(FrameRequest),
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
    /// Starts the render thread and waits until its GL context and scene are ready.
    ///
    /// `on_event` runs on the render thread for every finished frame or failure.
    ///
    /// # Errors
    ///
    /// Fails when the thread cannot start or no suitable GL context can be created.
    pub fn spawn(
        on_event: impl FnMut(RenderEvent) + Send + 'static,
    ) -> Result<(Self, RendererInfo), String> {
        let (commands, receiver) = mpsc::channel();
        let (ready_sender, ready) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("lite-edit-render".to_owned())
            .spawn(move || run(&receiver, &ready_sender, on_event))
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
        self.commands.send(Command::Render(request)).is_ok()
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
    let scene = match Scene::new(gl) {
        Ok(scene) => scene,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let info = RendererInfo {
        context: context.info().clone(),
        cube_count: scene.cube_count(),
    };
    if ready.send(Ok(info)).is_err() {
        scene.delete(gl);
        return;
    }

    let timer = GpuTimer::new(gl);
    let mut target: Option<Target> = None;
    while let Some(request) = next_request(commands) {
        match render(gl, &scene, timer.as_ref(), &mut target, request) {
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
    scene.delete(gl);
}

/// Blocks for the next request, then skips any older requests already queued behind it.
fn next_request(commands: &mpsc::Receiver<Command>) -> Option<FrameRequest> {
    let mut latest = match commands.recv().ok()? {
        Command::Render(request) => request,
        Command::Shutdown => return None,
    };
    while let Ok(command) = commands.try_recv() {
        match command {
            Command::Render(request) => latest = request,
            Command::Shutdown => return None,
        }
    }
    Some(latest)
}

fn render(
    gl: &glow::Context,
    scene: &Scene,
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
    scene.draw(gl, aspect(request.width, request.height), request.time);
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
            time: 0.0,
        })
    }

    #[test]
    fn queued_requests_collapse_to_the_newest() {
        let (sender, receiver) = mpsc::channel();
        for sequence in 1..=3 {
            sender.send(render(sequence)).unwrap();
        }
        assert_eq!(next_request(&receiver).map(|r| r.sequence), Some(3));

        sender.send(render(4)).unwrap();
        assert_eq!(next_request(&receiver).map(|r| r.sequence), Some(4));
    }

    #[test]
    fn shutdown_wins_over_queued_requests() {
        let (sender, receiver) = mpsc::channel();
        sender.send(render(1)).unwrap();
        sender.send(Command::Shutdown).unwrap();
        sender.send(render(2)).unwrap();
        assert!(next_request(&receiver).is_none());
    }

    #[test]
    fn closed_channel_stops_the_thread() {
        let (sender, receiver) = mpsc::channel::<Command>();
        drop(sender);
        assert!(next_request(&receiver).is_none());
    }
}
