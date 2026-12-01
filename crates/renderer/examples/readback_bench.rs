//! Measures render + readback cost without any UI: `cargo run --release -p renderer --example readback_bench`.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use renderer::{Frame, FrameRequest, FrameStats, RenderEvent, RenderThread};

const WARMUP_FRAMES: u32 = 10;
const MEASURED_FRAMES: u32 = 120;
const SIZES: [(&str, u32, u32); 3] = [
    ("720p", 1280, 720),
    ("1080p", 1920, 1080),
    ("4K", 3840, 2160),
];
/// The test scene's clear colour as BGRA bytes.
const CLEAR_BGRA: [u8; 4] = [180, 205, 217, 255];

fn main() -> Result<(), String> {
    let (sender, frames) = mpsc::channel();
    let (renderer, info) =
        RenderThread::spawn(renderer::RenderOptions { test_scene: true }, move |event| {
            let _ = sender.send(event);
        })?;
    println!("renderer: {}", info.context);
    println!("scene:    {} instanced cubes", info.cube_count);
    if info.context.is_software() {
        println!("warning:  software rendering; timings do not reflect a GPU");
    }

    let mut sequence = 0_u64;
    for (name, width, height) in SIZES {
        let mut samples = Vec::new();
        for index in 0..WARMUP_FRAMES.saturating_add(MEASURED_FRAMES) {
            sequence = sequence.saturating_add(1);
            let request = FrameRequest {
                sequence,
                width,
                height,
                camera: renderer::test_scene_orbit(seconds(index)),
                clear_color: [0.851, 0.804, 0.706, 1.0],
            };
            let started = Instant::now();
            if !renderer.request(request) {
                return Err("render thread stopped".to_owned());
            }
            let frame = match frames.recv() {
                Ok(RenderEvent::Frame(frame)) => frame,
                Ok(RenderEvent::Failed(error)) => return Err(error),
                Err(_) => return Err("render thread stopped".to_owned()),
            };
            let round_trip = started.elapsed();
            if index == 0 {
                check_orientation(&frame)?;
            }
            if index >= WARMUP_FRAMES {
                samples.push((frame.stats, round_trip));
            }
        }
        report(name, width, height, &samples);
    }
    Ok(())
}

/// The camera looks down on the terrain, so the top-left corner is sky (clear colour) and the
/// bottom centre is terrain. If the image were upside down, both checks would fail.
fn check_orientation(frame: &Frame) -> Result<(), String> {
    let pixel = |x: u32, y: u32| -> Option<[u8; 4]> {
        let index = usize::try_from(y.checked_mul(frame.width)?.checked_add(x)?)
            .ok()?
            .checked_mul(4)?;
        let bytes = frame.bgra.get(index..index.checked_add(4)?)?;
        bytes.try_into().ok()
    };
    let top_left = pixel(0, 0).ok_or("frame too small")?;
    let bottom_centre =
        pixel(frame.width / 2, frame.height.saturating_sub(1)).ok_or("frame too small")?;
    if top_left != CLEAR_BGRA {
        return Err(format!(
            "top-left pixel {top_left:?} is not the sky colour; image is flipped or empty"
        ));
    }
    if bottom_centre == CLEAR_BGRA {
        return Err(
            "bottom-centre pixel is sky; image is flipped or the scene did not draw".to_owned(),
        );
    }
    println!(
        "  orientation ok: top-left sky {top_left:?}, bottom-centre terrain {bottom_centre:?}"
    );
    Ok(())
}

fn report(name: &str, width: u32, height: u32, samples: &[(FrameStats, Duration)]) {
    let median = |pick: fn(&(FrameStats, Duration)) -> Duration| {
        let mut values: Vec<Duration> = samples.iter().map(pick).collect();
        values.sort_unstable();
        values.get(values.len() / 2).copied().unwrap_or_default()
    };
    let submit = median(|(stats, _)| stats.submit);
    let gpu_render = median(|(stats, _)| stats.gpu_render);
    let pack = median(|(stats, _)| stats.gpu_wait.saturating_sub(stats.gpu_render));
    let copy = median(|(stats, _)| stats.copy);
    let round_trip = median(|(_, round_trip)| *round_trip);
    let fps = if round_trip.is_zero() {
        0.0
    } else {
        round_trip.as_secs_f64().recip()
    };
    println!(
        "{name:>6} {width}x{height}: round trip {:6.2} ms ({fps:4.0} fps) | submit {:5.2} ms | \
         gpu draw {:6.2} ms | pack wait {:6.2} ms | copy {:5.2} ms  [medians of {}]",
        ms(round_trip),
        ms(submit),
        ms(gpu_render),
        ms(pack),
        ms(copy),
        samples.len(),
    );
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn seconds(frame: u32) -> f32 {
    u16::try_from(frame).map_or(0.0, |frame| f32::from(frame) / 60.0)
}
