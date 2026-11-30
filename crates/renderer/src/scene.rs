//! A synthetic test scene: a field of instanced cubes. Stands in for meshed schematics until the
//! mesher exists, so the viewport path can be exercised and measured.

use glam::Vec3;
use glam::camera::rh::{proj::opengl, view};
use glow::HasContext;

const VERTEX_SHADER: &str = r"#version 410 core
layout(location = 0) in vec3 a_position;
layout(location = 1) in vec3 a_normal;
layout(location = 2) in vec3 a_offset;

uniform mat4 u_view_projection;

out vec3 v_normal;
out vec3 v_color;

void main() {
    gl_Position = u_view_projection * vec4(a_position + a_offset, 1.0);
    // GL reads pixels back bottom row first; flipping Y here makes the readback top row first,
    // which is what gpui images expect.
    gl_Position.y = -gl_Position.y;
    v_normal = a_normal;
    v_color = 0.35 + 0.65 * fract(a_offset * vec3(0.071, 0.113, 0.053));
}
";

const FRAGMENT_SHADER: &str = r"#version 410 core
in vec3 v_normal;
in vec3 v_color;

out vec4 o_color;

void main() {
    float light = 0.55 + 0.45 * max(dot(normalize(v_normal), normalize(vec3(0.4, 0.9, 0.3))), 0.0);
    o_color = vec4(v_color * light, 1.0);
}
";

/// Unit cube as 36 vertices of (position, normal).
#[rustfmt::skip]
const CUBE: [f32; 216] = [
    // +X
    1.,0.,0., 1.,0.,0.,  1.,1.,0., 1.,0.,0.,  1.,1.,1., 1.,0.,0.,
    1.,0.,0., 1.,0.,0.,  1.,1.,1., 1.,0.,0.,  1.,0.,1., 1.,0.,0.,
    // -X
    0.,0.,1., -1.,0.,0.,  0.,1.,1., -1.,0.,0.,  0.,1.,0., -1.,0.,0.,
    0.,0.,1., -1.,0.,0.,  0.,1.,0., -1.,0.,0.,  0.,0.,0., -1.,0.,0.,
    // +Y
    0.,1.,0., 0.,1.,0.,  0.,1.,1., 0.,1.,0.,  1.,1.,1., 0.,1.,0.,
    0.,1.,0., 0.,1.,0.,  1.,1.,1., 0.,1.,0.,  1.,1.,0., 0.,1.,0.,
    // -Y
    0.,0.,1., 0.,-1.,0.,  0.,0.,0., 0.,-1.,0.,  1.,0.,0., 0.,-1.,0.,
    0.,0.,1., 0.,-1.,0.,  1.,0.,0., 0.,-1.,0.,  1.,0.,1., 0.,-1.,0.,
    // +Z
    1.,0.,1., 0.,0.,1.,  1.,1.,1., 0.,0.,1.,  0.,1.,1., 0.,0.,1.,
    1.,0.,1., 0.,0.,1.,  0.,1.,1., 0.,0.,1.,  0.,0.,1., 0.,0.,1.,
    // -Z
    0.,0.,0., 0.,0.,-1.,  0.,1.,0., 0.,0.,-1.,  1.,1.,0., 0.,0.,-1.,
    0.,0.,0., 0.,0.,-1.,  1.,1.,0., 0.,0.,-1.,  1.,0.,0., 0.,0.,-1.,
];
const CUBE_VERTICES: i32 = 36;
/// Bytes per cube vertex: position and normal, three f32 each.
const CUBE_STRIDE: i32 = 24;
const NORMAL_OFFSET: i32 = 12;
/// Bytes per instance: one f32 offset vector.
const INSTANCE_STRIDE: i32 = 12;

/// Edge length of the square terrain, in blocks.
const FIELD: u16 = 96;
const MAX_HEIGHT: u16 = 24;
const MIN_HEIGHT: u16 = 4;
const HEIGHT_RANGE: u16 = MAX_HEIGHT - MIN_HEIGHT;

pub struct Scene {
    program: glow::Program,
    view_projection: Option<glow::UniformLocation>,
    vertex_array: glow::VertexArray,
    buffers: [glow::Buffer; 2],
    instances: i32,
}

impl Scene {
    /// # Errors
    ///
    /// Fails when the shaders do not compile or link, or GL objects cannot be created.
    pub fn new(gl: &glow::Context) -> Result<Self, String> {
        let offsets = terrain();
        let instances = i32::try_from(offsets.len().checked_div(3).unwrap_or(0))
            .map_err(|_| "too many test cubes".to_owned())?;
        let program = link_program(gl)?;

        // SAFETY: object creation and uploads on the current context, from slices that live
        // for the duration of each call.
        unsafe {
            let view_projection = gl.get_uniform_location(program, "u_view_projection");
            let vertex_array = gl.create_vertex_array()?;
            let cube = gl.create_buffer()?;
            let offsets_buffer = gl.create_buffer()?;
            gl.bind_vertex_array(Some(vertex_array));

            gl.bind_buffer(glow::ARRAY_BUFFER, Some(cube));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, f32_bytes(&CUBE), glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, CUBE_STRIDE, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, CUBE_STRIDE, NORMAL_OFFSET);

            gl.bind_buffer(glow::ARRAY_BUFFER, Some(offsets_buffer));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, f32_bytes(&offsets), glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(2);
            gl.vertex_attrib_pointer_f32(2, 3, glow::FLOAT, false, INSTANCE_STRIDE, 0);
            gl.vertex_attrib_divisor(2, 1);

            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            Ok(Self {
                program,
                view_projection,
                vertex_array,
                buffers: [cube, offsets_buffer],
                instances,
            })
        }
    }

    /// Number of cubes drawn per frame.
    #[must_use]
    pub const fn cube_count(&self) -> i32 {
        self.instances
    }

    /// Draws the scene into the bound framebuffer, orbiting the camera with `time` (seconds).
    pub fn draw(&self, gl: &glow::Context, aspect: f32, time: f32) {
        let half = f32::from(FIELD) * 0.5;
        let centre = Vec3::new(half, f32::from(MAX_HEIGHT) * 0.4, half);
        let radius = f32::from(FIELD) * 0.95;
        let angle = time * 0.4;
        let eye = Vec3::new(
            radius.mul_add(angle.cos(), centre.x),
            radius.mul_add(0.55, centre.y),
            radius.mul_add(angle.sin(), centre.z),
        );
        let view = view::look_at_mat4(eye, centre, Vec3::Y);
        let projection = opengl::perspective(45_f32.to_radians(), aspect, 0.5, 600.0);
        let view_projection = projection.mul_mat4(&view);

        // SAFETY: draws with objects owned by this scene on the current context.
        unsafe {
            gl.enable(glow::DEPTH_TEST);
            gl.clear_color(0.851, 0.804, 0.706, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            gl.use_program(Some(self.program));
            gl.uniform_matrix_4_f32_slice(
                self.view_projection.as_ref(),
                false,
                &view_projection.to_cols_array(),
            );
            gl.bind_vertex_array(Some(self.vertex_array));
            gl.draw_arrays_instanced(glow::TRIANGLES, 0, CUBE_VERTICES, self.instances);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
    }

    pub fn delete(self, gl: &glow::Context) {
        // SAFETY: deletes objects owned by this scene, which is consumed.
        unsafe {
            gl.delete_program(self.program);
            gl.delete_vertex_array(self.vertex_array);
            for buffer in self.buffers {
                gl.delete_buffer(buffer);
            }
        }
    }
}

/// Cube offsets for a rolling terrain, filled down to the ground.
fn terrain() -> Vec<f32> {
    let mut offsets = Vec::new();
    for x in 0..FIELD {
        for z in 0..FIELD {
            let (fx, fz) = (f32::from(x), f32::from(z));
            let wave = (fx * 0.11).sin().mul_add((fz * 0.07).cos(), 1.0);
            let height = (f32::from(HEIGHT_RANGE) * 0.5).mul_add(wave, f32::from(MIN_HEIGHT));
            for y in 0..MAX_HEIGHT {
                let fy = f32::from(y);
                if fy > height {
                    break;
                }
                offsets.extend([fx, fy, fz]);
            }
        }
    }
    offsets
}

fn link_program(gl: &glow::Context) -> Result<glow::Program, String> {
    // SAFETY: compiles and links shaders on the current context; intermediate shader objects
    // are deleted on every path.
    unsafe {
        let program = gl.create_program()?;
        let mut shaders = Vec::new();
        for (kind, source) in [
            (glow::VERTEX_SHADER, VERTEX_SHADER),
            (glow::FRAGMENT_SHADER, FRAGMENT_SHADER),
        ] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                let log = gl.get_shader_info_log(shader);
                gl.delete_shader(shader);
                for shader in shaders {
                    gl.delete_shader(shader);
                }
                gl.delete_program(program);
                return Err(format!("test shader failed to compile: {log}"));
            }
            gl.attach_shader(program, shader);
            shaders.push(shader);
        }
        gl.link_program(program);
        for shader in shaders {
            gl.detach_shader(program, shader);
            gl.delete_shader(shader);
        }
        if !gl.get_program_link_status(program) {
            let log = gl.get_program_info_log(program);
            gl.delete_program(program);
            return Err(format!("test shader failed to link: {log}"));
        }
        Ok(program)
    }
}

const fn f32_bytes(values: &[f32]) -> &[u8] {
    // SAFETY: f32 has no padding or invalid bit patterns, u8 has alignment 1, and the length
    // covers exactly the same bytes.
    unsafe {
        std::slice::from_raw_parts(values.as_ptr().cast::<u8>(), std::mem::size_of_val(values))
    }
}
