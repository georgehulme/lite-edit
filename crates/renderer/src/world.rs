//! Meshed schematic sections on the GPU, drawn with a built-in vanilla-look program.
//!
//! Layers draw in vanilla order: solid, cutout (alpha-tested), then translucent with blending and
//! no depth writes, sections sorted back to front. Shader packs will replace these programs.

use std::collections::HashMap;

use glam::{Mat4, Vec3};
use glow::HasContext;
use mesher::{AttributeType, Layer, SectionMesh, Vertex};

/// A section's identity: region index and section coordinate within it.
pub type SectionKey = (u32, [i32; 3]);

/// One mip level of the block atlas, RGBA8, tightly packed.
pub struct AtlasLevel {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A meshed section and where its region sits in the world.
pub struct SectionUpload {
    pub key: SectionKey,
    /// World position of the region's minimum corner.
    pub region_origin: [i32; 3],
    pub mesh: SectionMesh,
}

const VERTEX_SHADER: &str = r"#version 410 core
layout(location = 0) in vec3 vaPosition;
layout(location = 1) in vec4 vaColor;
layout(location = 2) in vec2 vaUV0;
layout(location = 3) in uvec2 vaUV2;

uniform mat4 u_view_projection;
uniform vec3 u_origin;

out vec4 v_color;
out vec2 v_uv;
out vec2 v_light;

void main() {
    gl_Position = u_view_projection * vec4(vaPosition + u_origin, 1.0);
    // GL reads pixels back bottom row first; flipping Y makes the readback top row first.
    gl_Position.y = -gl_Position.y;
    v_color = vaColor;
    v_uv = vaUV0;
    // Vanilla stores light * 16 and samples the lightmap at (uv2 + 8) / 256.
    v_light = (vec2(vaUV2) + 8.0) / 256.0;
}
";

const FRAGMENT_SHADER: &str = r"#version 410 core
in vec4 v_color;
in vec2 v_uv;
in vec2 v_light;

uniform sampler2D u_atlas;
uniform float u_alpha_cutoff;

out vec4 o_color;

// Vanilla's brightness curve for a light level fraction, with a small ambient floor.
float brightness(float level) {
    float f = clamp((level * 256.0 - 8.0) / 240.0, 0.0, 1.0);
    return mix(0.05, 1.0, f / (4.0 - 3.0 * f));
}

void main() {
    vec4 texel = texture(u_atlas, v_uv);
    if (texel.a < u_alpha_cutoff) {
        discard;
    }
    float light = max(brightness(v_light.x), brightness(v_light.y));
    o_color = vec4(texel.rgb * v_color.rgb * light, texel.a * v_color.a);
}
";

const CUTOUT_ALPHA: f32 = 0.5;
/// Position, colour, texture and lightmap coordinates: the first four mesher attributes.
const USED_ATTRIBUTES: usize = 4;
const TRANSLUCENT_ALPHA: f32 = 0.004;

struct LayerBuffers {
    vertex_array: glow::VertexArray,
    vertices: glow::Buffer,
    indices: glow::Buffer,
    count: i32,
}

struct SectionGpu {
    /// World position of the section's minimum corner.
    origin: Vec3,
    layers: [Option<LayerBuffers>; 4],
}

pub struct World {
    program: glow::Program,
    view_projection: Option<glow::UniformLocation>,
    origin: Option<glow::UniformLocation>,
    alpha_cutoff: Option<glow::UniformLocation>,
    atlas: Option<glow::Texture>,
    sections: HashMap<SectionKey, SectionGpu>,
}

impl World {
    /// # Errors
    ///
    /// Fails when the terrain program does not compile or link.
    pub fn new(gl: &glow::Context) -> Result<Self, String> {
        let program = crate::scene::link(gl, VERTEX_SHADER, FRAGMENT_SHADER)?;
        // SAFETY: uniform queries and setup on the current context for a linked program.
        unsafe {
            gl.use_program(Some(program));
            let atlas = gl.get_uniform_location(program, "u_atlas");
            gl.uniform_1_i32(atlas.as_ref(), 0);
            gl.use_program(None);
            Ok(Self {
                view_projection: gl.get_uniform_location(program, "u_view_projection"),
                origin: gl.get_uniform_location(program, "u_origin"),
                alpha_cutoff: gl.get_uniform_location(program, "u_alpha_cutoff"),
                program,
                atlas: None,
                sections: HashMap::new(),
            })
        }
    }

    /// Replaces the block atlas. Levels are mip 0 first.
    ///
    /// # Errors
    ///
    /// Fails when a level's byte length doesn't match its size or GL rejects the texture.
    pub fn set_atlas(&mut self, gl: &glow::Context, levels: &[AtlasLevel]) -> Result<(), String> {
        let max_level = i32::try_from(levels.len().saturating_sub(1)).map_err(|e| e.to_string())?;
        // SAFETY: creates and fills a texture on the current context from slices whose lengths
        // are checked against the declared sizes first.
        unsafe {
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            for (level, image) in levels.iter().enumerate() {
                let expected = usize::try_from(image.width)
                    .ok()
                    .zip(usize::try_from(image.height).ok())
                    .and_then(|(w, h)| w.checked_mul(h)?.checked_mul(4));
                if expected != Some(image.rgba.len()) {
                    gl.delete_texture(texture);
                    return Err(format!("atlas level {level} has the wrong byte length"));
                }
                let level = i32::try_from(level).map_err(|e| e.to_string())?;
                let width = i32::try_from(image.width).map_err(|e| e.to_string())?;
                let height = i32::try_from(image.height).map_err(|e| e.to_string())?;
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    level,
                    i32::try_from(glow::RGBA8).unwrap_or(0),
                    width,
                    height,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&image.rgba)),
                );
            }
            let parameter = |name, value: u32| {
                gl.tex_parameter_i32(glow::TEXTURE_2D, name, i32::try_from(value).unwrap_or(0));
            };
            parameter(glow::TEXTURE_MIN_FILTER, glow::NEAREST_MIPMAP_LINEAR);
            parameter(glow::TEXTURE_MAG_FILTER, glow::NEAREST);
            parameter(glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE);
            parameter(glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, max_level);
            gl.bind_texture(glow::TEXTURE_2D, None);
            if let Some(old) = self.atlas.replace(texture) {
                gl.delete_texture(old);
            }
        }
        Ok(())
    }

    /// Uploads sections, replacing any already stored under the same key. Empty meshes remove
    /// the section.
    ///
    /// # Errors
    ///
    /// Fails when GL cannot create buffers; sections uploaded before the failure are kept.
    pub fn upload(
        &mut self,
        gl: &glow::Context,
        uploads: Vec<SectionUpload>,
    ) -> Result<(), String> {
        for upload in uploads {
            if let Some(old) = self.sections.remove(&upload.key) {
                delete_section(gl, old);
            }
            let [rx, ry, rz] = upload.region_origin;
            let [sx, sy, sz] = upload.mesh.coord;
            let corner = |region: i32, section: i32| {
                let world = i64::from(region).saturating_add(i64::from(section).saturating_mul(16));
                i32::try_from(world).map_or(0.0, crate::to_f32)
            };
            let origin = Vec3::new(corner(rx, sx), corner(ry, sy), corner(rz, sz));
            let mut layers: [Option<LayerBuffers>; 4] = [None, None, None, None];
            for (slot, layer) in layers.iter_mut().zip(upload.mesh.layers.iter()) {
                if !layer.indices.is_empty() {
                    *slot = Some(upload_layer(gl, &layer.vertices, &layer.indices)?);
                }
            }
            if layers.iter().any(Option::is_some) {
                self.sections
                    .insert(upload.key, SectionGpu { origin, layers });
            }
        }
        Ok(())
    }

    /// Removes the given sections.
    pub fn remove(&mut self, gl: &glow::Context, keys: &[SectionKey]) {
        for key in keys {
            if let Some(section) = self.sections.remove(key) {
                delete_section(gl, section);
            }
        }
    }

    /// Removes every section (e.g. when a different schematic is opened).
    pub fn clear(&mut self, gl: &glow::Context) {
        for (_, section) in self.sections.drain() {
            delete_section(gl, section);
        }
    }

    /// Draws all sections into the bound framebuffer.
    pub fn draw(&self, gl: &glow::Context, view_projection: Mat4, eye: Vec3) {
        let Some(atlas) = self.atlas else {
            return;
        };
        let mut translucent: Vec<&SectionGpu> = self.sections.values().collect();
        translucent.sort_by(|a, b| {
            let distance =
                |section: &SectionGpu| (section.origin + Vec3::splat(8.0)).distance_squared(eye);
            distance(b).total_cmp(&distance(a))
        });
        // SAFETY: draws with objects owned by this world on the current context.
        unsafe {
            gl.use_program(Some(self.program));
            gl.uniform_matrix_4_f32_slice(
                self.view_projection.as_ref(),
                false,
                &view_projection.to_cols_array(),
            );
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(atlas));
            gl.enable(glow::DEPTH_TEST);
            gl.enable(glow::CULL_FACE);
            // The Y flip in the vertex shader reverses winding.
            gl.front_face(glow::CW);

            for (layer, cutoff) in [
                (Layer::Solid, 0.0),
                (Layer::Cutout, CUTOUT_ALPHA),
                (Layer::CutoutMipped, CUTOUT_ALPHA),
            ] {
                gl.uniform_1_f32(self.alpha_cutoff.as_ref(), cutoff);
                for section in self.sections.values() {
                    self.draw_layer(gl, section, layer);
                }
            }

            gl.enable(glow::BLEND);
            gl.blend_func_separate(
                glow::SRC_ALPHA,
                glow::ONE_MINUS_SRC_ALPHA,
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
            );
            gl.depth_mask(false);
            gl.uniform_1_f32(self.alpha_cutoff.as_ref(), TRANSLUCENT_ALPHA);
            for section in translucent {
                self.draw_layer(gl, section, Layer::Translucent);
            }
            gl.depth_mask(true);
            gl.disable(glow::BLEND);
            gl.disable(glow::CULL_FACE);
            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.use_program(None);
        }
    }

    fn draw_layer(&self, gl: &glow::Context, section: &SectionGpu, layer: Layer) {
        let Some(buffers) = section
            .layers
            .get(layer_index(layer))
            .and_then(Option::as_ref)
        else {
            return;
        };
        // SAFETY: draws a vertex array owned by this world with its own index count.
        unsafe {
            gl.uniform_3_f32(
                self.origin.as_ref(),
                section.origin.x,
                section.origin.y,
                section.origin.z,
            );
            gl.bind_vertex_array(Some(buffers.vertex_array));
            gl.draw_elements(glow::TRIANGLES, buffers.count, glow::UNSIGNED_INT, 0);
        }
    }

    pub fn delete(mut self, gl: &glow::Context) {
        self.clear(gl);
        // SAFETY: deletes objects owned by this world, which is consumed.
        unsafe {
            if let Some(atlas) = self.atlas.take() {
                gl.delete_texture(atlas);
            }
            gl.delete_program(self.program);
        }
    }
}

const fn layer_index(layer: Layer) -> usize {
    match layer {
        Layer::Solid => 0,
        Layer::Cutout => 1,
        Layer::CutoutMipped => 2,
        Layer::Translucent => 3,
    }
}

fn upload_layer(
    gl: &glow::Context,
    vertices: &[Vertex],
    indices: &[u32],
) -> Result<LayerBuffers, String> {
    let count =
        i32::try_from(indices.len()).map_err(|_| "section has too many indices".to_owned())?;
    let stride = i32::try_from(Vertex::SIZE).map_err(|e| e.to_string())?;
    let index_bytes: Vec<u8> = indices
        .iter()
        .flat_map(|index| index.to_ne_bytes())
        .collect();
    // SAFETY: creates buffers and a vertex array on the current context and fills them from
    // slices that outlive the calls; attribute offsets come from the mesher's layout table.
    unsafe {
        let vertex_array = gl.create_vertex_array()?;
        let vertex_buffer = gl.create_buffer()?;
        let index_buffer = gl.create_buffer()?;
        gl.bind_vertex_array(Some(vertex_array));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vertex_buffer));
        gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            &mesher::vertex_bytes(vertices),
            glow::STATIC_DRAW,
        );
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(index_buffer));
        gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, &index_bytes, glow::STATIC_DRAW);
        // Only the attributes the built-in program reads. Integer data that isn't normalised goes
        // through the integer path: converting it to float in the input assembler is emulated
        // (and has hung) on Mesa's D3D12 driver.
        for (location, attribute) in (0_u32..).zip(Vertex::ATTRIBUTES.iter().take(USED_ATTRIBUTES))
        {
            let data_type = match attribute.ty {
                AttributeType::F32 => glow::FLOAT,
                AttributeType::U8 => glow::UNSIGNED_BYTE,
                AttributeType::I8 => glow::BYTE,
                AttributeType::U16 => glow::UNSIGNED_SHORT,
                AttributeType::I16 => glow::SHORT,
            };
            let offset = i32::try_from(attribute.offset).map_err(|e| e.to_string())?;
            let components = i32::from(attribute.components);
            gl.enable_vertex_attrib_array(location);
            if attribute.ty == AttributeType::F32 || attribute.normalized {
                gl.vertex_attrib_pointer_f32(
                    location,
                    components,
                    data_type,
                    attribute.normalized,
                    stride,
                    offset,
                );
            } else {
                gl.vertex_attrib_pointer_i32(location, components, data_type, stride, offset);
            }
        }
        gl.bind_vertex_array(None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        Ok(LayerBuffers {
            vertex_array,
            vertices: vertex_buffer,
            indices: index_buffer,
            count,
        })
    }
}

fn delete_section(gl: &glow::Context, section: SectionGpu) {
    for buffers in section.layers.into_iter().flatten() {
        // SAFETY: deletes objects owned by the removed section.
        unsafe {
            gl.delete_vertex_array(buffers.vertex_array);
            gl.delete_buffer(buffers.vertices);
            gl.delete_buffer(buffers.indices);
        }
    }
}
