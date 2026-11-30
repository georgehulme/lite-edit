//! Offscreen framebuffer and CPU readback.

use std::time::{Duration, Instant};

use glow::HasContext;

/// How long readback waits for the GPU before giving up on a frame.
const FENCE_TIMEOUT_NANOS: i32 = 1_000_000_000;

/// Time spent reading one frame back to the CPU.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReadbackTimings {
    /// Waiting for the GPU to finish rendering and packing pixels into the buffer.
    pub gpu_wait: Duration,
    /// Copying the packed pixels into system memory.
    pub copy: Duration,
}

/// A colour + depth framebuffer of a fixed size with a pixel-pack buffer for readback.
pub struct Target {
    framebuffer: glow::Framebuffer,
    color: glow::Renderbuffer,
    depth: glow::Renderbuffer,
    pack_buffer: glow::Buffer,
    width: u32,
    height: u32,
    gl_width: i32,
    gl_height: i32,
    byte_len: usize,
}

impl Target {
    /// # Errors
    ///
    /// Fails when the size is zero or too large for GL, or the driver rejects the framebuffer.
    pub fn new(gl: &glow::Context, width: u32, height: u32) -> Result<Self, String> {
        let gl_width = i32::try_from(width).map_err(|_| format!("width {width} too large"))?;
        let gl_height = i32::try_from(height).map_err(|_| format!("height {height} too large"))?;
        if gl_width == 0 || gl_height == 0 {
            return Err(format!("cannot render to an empty {width}x{height} target"));
        }
        let byte_len = usize::try_from(width)
            .ok()
            .and_then(|w| w.checked_mul(usize::try_from(height).ok()?))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| format!("{width}x{height} target is too large"))?;
        let pack_size =
            i32::try_from(byte_len).map_err(|_| format!("{width}x{height} target is too large"))?;

        // SAFETY: plain object creation on the current context. Objects are deleted in `delete`,
        // or below if the framebuffer is incomplete. If a later creation fails, earlier objects
        // leak; that only happens when the context is lost, and the context is dropped then.
        unsafe {
            let framebuffer = gl.create_framebuffer()?;
            let color = gl.create_renderbuffer()?;
            let depth = gl.create_renderbuffer()?;
            let pack_buffer = gl.create_buffer()?;

            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(color));
            gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, gl_width, gl_height);
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
            gl.renderbuffer_storage(
                glow::RENDERBUFFER,
                glow::DEPTH_COMPONENT24,
                gl_width,
                gl_height,
            );
            gl.bind_renderbuffer(glow::RENDERBUFFER, None);

            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::RENDERBUFFER,
                Some(color),
            );
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(depth),
            );
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);

            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(pack_buffer));
            gl.buffer_data_size(glow::PIXEL_PACK_BUFFER, pack_size, glow::STREAM_READ);
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);

            let target = Self {
                framebuffer,
                color,
                depth,
                pack_buffer,
                width,
                height,
                gl_width,
                gl_height,
                byte_len,
            };
            if status != glow::FRAMEBUFFER_COMPLETE {
                target.delete(gl);
                return Err(format!("framebuffer incomplete (status {status:#x})"));
            }
            Ok(target)
        }
    }

    #[must_use]
    pub const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Makes this the draw target and sets the viewport to cover it.
    pub fn bind(&self, gl: &glow::Context) {
        // SAFETY: binds objects owned by this target on the current context.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            gl.viewport(0, 0, self.gl_width, self.gl_height);
        }
    }

    /// Reads the colour buffer as tightly packed BGRA rows, in the order GL stores them.
    ///
    /// # Errors
    ///
    /// Fails when the GPU does not finish within the fence timeout.
    pub fn read_back(&self, gl: &glow::Context) -> Result<(Vec<u8>, ReadbackTimings), String> {
        let mut pixels = vec![0; self.byte_len];
        // SAFETY: reads from this target's framebuffer into its own pack buffer, which was
        // sized for exactly `byte_len` bytes; the fence is deleted on every path.
        unsafe {
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.framebuffer));
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(self.pack_buffer));
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            gl.read_pixels(
                0,
                0,
                self.gl_width,
                self.gl_height,
                glow::BGRA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::BufferOffset(0),
            );
            let fence = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0)?;

            let waiting = Instant::now();
            let status =
                gl.client_wait_sync(fence, glow::SYNC_FLUSH_COMMANDS_BIT, FENCE_TIMEOUT_NANOS);
            gl.delete_sync(fence);
            let gpu_wait = waiting.elapsed();
            if status == glow::TIMEOUT_EXPIRED || status == glow::WAIT_FAILED {
                gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
                return Err(format!("GPU did not finish the frame (status {status:#x})"));
            }

            let copying = Instant::now();
            gl.get_buffer_sub_data(glow::PIXEL_PACK_BUFFER, 0, &mut pixels);
            let copy = copying.elapsed();
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
            Ok((pixels, ReadbackTimings { gpu_wait, copy }))
        }
    }

    pub fn delete(self, gl: &glow::Context) {
        // SAFETY: deletes objects owned by this target, which is consumed.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.delete_framebuffer(self.framebuffer);
            gl.delete_renderbuffer(self.color);
            gl.delete_renderbuffer(self.depth);
            gl.delete_buffer(self.pack_buffer);
        }
    }
}
