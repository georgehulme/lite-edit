//! The plate (DESIGN.md §3): the 3D viewport.
//!
//! The render thread draws offscreen and reads each frame back; the plate paints the latest
//! frame as an image and releases the previous one from gpui's atlas.
//!
//! Spike instrumentation (stderr): `LITE_EDIT_PLATE_CONTINUOUS=1` renders back to back and
//! prints throughput every two seconds; `LITE_EDIT_PLATE_SIZE=3840x2160` renders at a fixed
//! size, scaled into the plate, instead of the plate's own size.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AsyncApp, Bounds, Context, Corners, DevicePixels, IntoElement, ParentElement, Pixels, Render,
    RenderImage, Styled, Task, WeakEntity, Window, canvas, div,
};
use image::{Frame as ImageFrame, RgbaImage};
use renderer::{Frame, FrameRequest, FrameStats, RenderEvent, RenderThread};

use crate::theme::Theme;

const STATS_INTERVAL: Duration = Duration::from_secs(2);

pub struct Plate {
    renderer: Option<RenderThread>,
    started: Instant,
    /// Size of the render target in device pixels.
    size: Option<(u32, u32)>,
    forced_size: Option<(u32, u32)>,
    continuous: bool,
    next_sequence: u64,
    in_flight: Option<Requested>,
    /// A newer frame is wanted than the one in flight.
    stale: bool,
    shown: Option<Shown>,
    painted_sequence: u64,
    /// Images no longer shown, released from the atlas on the next render.
    retired: Vec<Arc<RenderImage>>,
    stats: SpikeStats,
    _events: Task<()>,
}

#[derive(Clone, Copy)]
struct Requested {
    sequence: u64,
    at: Instant,
}

struct Shown {
    image: Arc<RenderImage>,
    sequence: u64,
    requested_at: Instant,
    render: FrameStats,
    image_build: Duration,
}

impl Plate {
    pub fn new(cx: &Context<Self>) -> Self {
        let (sender, events) = async_channel::unbounded();
        let renderer = match RenderThread::spawn(move |event| {
            let _ = sender.send_blocking(event);
        }) {
            Ok((renderer, info)) => {
                eprintln!(
                    "lite-edit: plate renderer {} ({} test cubes)",
                    info.context, info.cube_count
                );
                if info.context.is_software() {
                    eprintln!("lite-edit: plate is using software OpenGL; expect low frame rates");
                }
                Some(renderer)
            }
            Err(error) => {
                // TODO(colophon): report through the colophon once it exists (DESIGN.md §2).
                eprintln!("lite-edit: the viewport cannot render: {error}");
                None
            }
        };
        let task = cx.spawn(async move |plate: WeakEntity<Self>, cx: &mut AsyncApp| {
            while let Ok(event) = events.recv().await {
                if plate
                    .update(cx, |plate, cx| plate.receive(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            renderer,
            started: Instant::now(),
            size: None,
            forced_size: std::env::var("LITE_EDIT_PLATE_SIZE")
                .ok()
                .as_deref()
                .and_then(parse_size),
            continuous: std::env::var_os("LITE_EDIT_PLATE_CONTINUOUS").is_some(),
            next_sequence: 0,
            in_flight: None,
            stale: false,
            shown: None,
            painted_sequence: 0,
            retired: Vec::new(),
            stats: SpikeStats::new(),
            _events: task,
        }
    }

    fn resize(&mut self, laid_out: (u32, u32)) {
        let size = self.forced_size.unwrap_or(laid_out);
        if self.size != Some(size) {
            self.size = Some(size);
            self.request_frame();
        }
    }

    fn request_frame(&mut self) {
        if self.in_flight.is_some() {
            self.stale = true;
            return;
        }
        let (Some(renderer), Some((width, height))) = (self.renderer.as_ref(), self.size) else {
            return;
        };
        self.next_sequence = self.next_sequence.saturating_add(1);
        let request = FrameRequest {
            sequence: self.next_sequence,
            width,
            height,
            time: self.started.elapsed().as_secs_f32(),
        };
        if renderer.request(request) {
            self.stale = false;
            self.in_flight = Some(Requested {
                sequence: request.sequence,
                at: Instant::now(),
            });
        } else {
            eprintln!("lite-edit: the render thread stopped");
            self.renderer = None;
        }
    }

    fn receive(&mut self, event: RenderEvent, cx: &mut Context<Self>) {
        let requested = self.in_flight.take();
        match event {
            RenderEvent::Frame(frame) => {
                let sequence = frame.sequence;
                let render = frame.stats;
                let building = Instant::now();
                if let Some(image) = to_image(frame) {
                    let shown = Shown {
                        image,
                        sequence,
                        requested_at: requested
                            .filter(|requested| requested.sequence == sequence)
                            .map_or_else(Instant::now, |requested| requested.at),
                        render,
                        image_build: building.elapsed(),
                    };
                    if let Some(old) = self.shown.replace(shown) {
                        self.retired.push(old.image);
                    }
                    cx.notify();
                }
            }
            RenderEvent::Failed(error) => eprintln!("lite-edit: frame failed: {error}"),
        }
        if self.stale {
            self.request_frame();
        }
    }

    /// Called after the plate is painted; records when each new frame first reached the screen.
    fn painted(&mut self) {
        let Some(shown) = self.shown.as_ref() else {
            return;
        };
        if shown.sequence == self.painted_sequence {
            return;
        }
        self.painted_sequence = shown.sequence;
        self.stats.record(shown, self.size);
        if self.continuous {
            self.request_frame();
        }
    }
}

impl Render for Plate {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for image in self.retired.drain(..) {
            let _ = window.drop_image(image);
        }
        let image = self.shown.as_ref().map(|shown| Arc::clone(&shown.image));
        let layout = cx.weak_entity();
        let painted = layout.clone();
        let theme = cx.global::<Theme>();

        div().size_full().bg(theme.paper.plate).child(
            canvas(
                move |bounds, window, cx| {
                    if let Some(size) = device_size(bounds, window.scale_factor()) {
                        let _ = layout.update(cx, |plate, _| plate.resize(size));
                    }
                },
                move |bounds, (), window, cx| {
                    if let Some(image) = image {
                        let _ = window.paint_image(bounds, Corners::default(), image, 0, false);
                    }
                    let _ = painted.update(cx, |plate, _| plate.painted());
                },
            )
            .size_full(),
        )
    }
}

fn to_image(frame: Frame) -> Option<Arc<RenderImage>> {
    // gpui's RenderImage stores BGRA bytes in an RgbaImage container.
    let buffer = RgbaImage::from_raw(frame.width, frame.height, frame.bgra)?;
    Some(Arc::new(RenderImage::new([ImageFrame::new(buffer)])))
}

fn device_size(bounds: Bounds<Pixels>, scale_factor: f32) -> Option<(u32, u32)> {
    let size = bounds.size.scale(scale_factor);
    let width = u32::try_from(DevicePixels::from(size.width).0).ok()?;
    let height = u32::try_from(DevicePixels::from(size.height).0).ok()?;
    (width > 0 && height > 0).then_some((width, height))
}

fn parse_size(text: &str) -> Option<(u32, u32)> {
    let (width, height) = text.split_once('x')?;
    let size = (width.trim().parse().ok()?, height.trim().parse().ok()?);
    (size.0 > 0 && size.1 > 0).then_some(size)
}

/// Throughput and per-stage timings, printed to stderr every [`STATS_INTERVAL`].
struct SpikeStats {
    since: Instant,
    frames: u32,
    request_to_paint: Duration,
    gpu_draw: Duration,
    pack_wait: Duration,
    copy: Duration,
    image_build: Duration,
}

impl SpikeStats {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            request_to_paint: Duration::ZERO,
            gpu_draw: Duration::ZERO,
            pack_wait: Duration::ZERO,
            copy: Duration::ZERO,
            image_build: Duration::ZERO,
        }
    }

    fn record(&mut self, shown: &Shown, size: Option<(u32, u32)>) {
        self.frames = self.frames.saturating_add(1);
        let render = shown.render;
        self.request_to_paint = self
            .request_to_paint
            .saturating_add(shown.requested_at.elapsed());
        self.gpu_draw = self.gpu_draw.saturating_add(render.gpu_render);
        self.pack_wait = self
            .pack_wait
            .saturating_add(render.gpu_wait.saturating_sub(render.gpu_render));
        self.copy = self.copy.saturating_add(render.copy);
        self.image_build = self.image_build.saturating_add(shown.image_build);

        let elapsed = self.since.elapsed();
        if elapsed < STATS_INTERVAL {
            return;
        }
        let average = |total: Duration| {
            total
                .checked_div(self.frames)
                .unwrap_or_default()
                .as_secs_f64()
                * 1000.0
        };
        let (width, height) = size.unwrap_or_default();
        eprintln!(
            "plate {width}x{height}: {:5.1} fps | request→paint {:6.2} ms | gpu draw {:5.2} ms | \
             pack wait {:6.2} ms | copy {:5.2} ms | image {:5.2} ms",
            f64::from(self.frames) / elapsed.as_secs_f64(),
            average(self.request_to_paint),
            average(self.gpu_draw),
            average(self.pack_wait),
            average(self.copy),
            average(self.image_build),
        );
        *self = Self::new();
    }
}

#[cfg(test)]
mod tests {
    use super::parse_size;

    #[test]
    fn parses_forced_sizes() {
        assert_eq!(parse_size("3840x2160"), Some((3840, 2160)));
        assert_eq!(parse_size(" 1920 x 1080 "), Some((1920, 1080)));
    }

    #[test]
    fn rejects_malformed_or_empty_sizes() {
        for text in ["4k", "1920", "x1080", "1920x", "0x1080", "1920x0", "-1x10"] {
            assert_eq!(parse_size(text), None, "{text}");
        }
    }
}
