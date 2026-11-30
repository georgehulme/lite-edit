//! GPU-side timing with `GL_TIME_ELAPSED` queries.

use std::time::Duration;

use glow::HasContext;

/// Measures GPU time between [`GpuTimer::begin`] and [`GpuTimer::end`].
pub struct GpuTimer {
    query: glow::Query,
}

impl GpuTimer {
    /// Returns `None` if the driver cannot create a query object.
    pub fn new(gl: &glow::Context) -> Option<Self> {
        // SAFETY: plain object creation on the current context.
        unsafe { gl.create_query() }
            .ok()
            .map(|query| Self { query })
    }

    pub fn begin(&self, gl: &glow::Context) {
        // SAFETY: the query belongs to this context and no other TIME_ELAPSED query is active.
        unsafe { gl.begin_query(glow::TIME_ELAPSED, self.query) };
    }

    pub fn end(gl: &glow::Context) {
        // SAFETY: ends the TIME_ELAPSED query started by `begin`.
        unsafe { gl.end_query(glow::TIME_ELAPSED) };
    }

    /// Reads the result. Call only after the GPU has finished the measured commands (e.g. after
    /// waiting on a fence), otherwise this stalls until it has.
    pub fn elapsed(&self, gl: &glow::Context) -> Duration {
        // SAFETY: reads the result of a finished query owned by this timer.
        Duration::from_nanos(unsafe { gl.get_query_parameter_u64(self.query, glow::QUERY_RESULT) })
    }

    pub fn delete(self, gl: &glow::Context) {
        // SAFETY: deletes the query owned by this timer, which is consumed.
        unsafe { gl.delete_query(self.query) };
    }
}
