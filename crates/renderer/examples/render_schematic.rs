//! Renders a schematic headlessly to a PNG, for checking the renderer without the UI:
//! `cargo run --release -p renderer --example render_schematic -- <schematic> <client.jar> <out.png>`

use std::sync::{Arc, mpsc};

use assets::model::BlockModels;
use blockdata::BlockTable;
use mesher::{LightData, MeshContext, MeshOptions, NoBlockIds};
use renderer::{
    AtlasLevel, Camera, FrameRequest, RenderEvent, RenderOptions, RenderThread, SectionUpload,
    StandardView,
};

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (Some(schematic_path), Some(jar), Some(out)) = (args.next(), args.next(), args.next())
    else {
        return Err("usage: render_schematic <schematic> <client.jar> <out.png>".to_owned());
    };
    let bytes = std::fs::read(&schematic_path).map_err(|e| e.to_string())?;
    let schematic = schematic::read_any(&bytes).map_err(|e| e.to_string())?;
    let table = BlockTable::for_data_version(schematic.data_version.unwrap_or(3953));
    let (stack, _) = assets::vanilla::open_client(jar.as_ref()).map_err(|e| e.to_string())?;
    let models = Arc::new(BlockModels::load(stack).map_err(|e| e.to_string())?);
    println!("diagnostics: {}", models.diagnostics().len());

    let atlas: Vec<AtlasLevel> = models
        .atlas()
        .color_levels()
        .iter()
        .map(|image| AtlasLevel {
            width: image.width(),
            height: image.height(),
            rgba: image.as_raw().clone(),
        })
        .collect();
    let mut sections = Vec::new();
    let mut quads = 0_usize;
    for (index, region) in (0_u32..).zip(schematic.regions()) {
        let light = LightData::compute(region, table);
        let context = MeshContext {
            models: &models,
            table,
            light: &light,
            ids: &NoBlockIds,
            options: MeshOptions::default(),
        };
        for mesh in mesher::mesh_region(region, &context) {
            quads = quads.saturating_add(mesh.layers.iter().map(|l| l.indices.len() / 6).sum());
            sections.push(SectionUpload {
                key: (index, mesh.coord),
                region_origin: region.position(),
                mesh,
            });
        }
    }
    let bounds = schematic.bounds().ok_or("empty schematic")?;
    println!(
        "sections: {}, quads: {quads}, bounds: {bounds:?}",
        sections.len()
    );

    let (sender, events) = mpsc::channel();
    let (renderer, info) = RenderThread::spawn(RenderOptions::default(), move |event| {
        let _ = sender.send(event);
    })?;
    println!("renderer: {}", info.context);
    let to = |[x, y, z]: [i32; 3]| {
        glam::Vec3::new(
            f32::from(i16::try_from(x).unwrap_or(0)),
            f32::from(i16::try_from(y).unwrap_or(0)),
            f32::from(i16::try_from(z).unwrap_or(0)),
        )
    };
    let mut camera = Camera::default();
    camera.standard_view(StandardView::Isometric, to(bounds.0), to(bounds.1), 1.6);
    let sent = renderer.set_atlas(atlas)
        && renderer.upload(sections)
        && renderer.request(FrameRequest {
            sequence: 1,
            width: WIDTH,
            height: HEIGHT,
            camera,
            clear_color: [0.851, 0.804, 0.706, 1.0],
        });
    if !sent {
        return Err("render thread stopped".to_owned());
    }
    loop {
        match events.recv().map_err(|e| e.to_string())? {
            RenderEvent::Failed(error) => println!("render failure: {error}"),
            RenderEvent::Frame(frame) => {
                // BGRA → RGBA for PNG.
                let mut rgba = frame.bgra;
                for pixel in rgba.chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                }
                image::RgbaImage::from_raw(frame.width, frame.height, rgba)
                    .ok_or("bad frame size")?
                    .save(&out)
                    .map_err(|e| e.to_string())?;
                println!("wrote {out}");
                return Ok(());
            }
        }
    }
}
