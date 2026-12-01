//! macOS: CGL creates an OpenGL 4.1 core context with no window or surface. Apple froze OpenGL
//! at 4.1 and deprecated it, but it still ships on every Mac, including Apple silicon.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr;

use glow::HasContext;

use super::{ContextError, ContextInfo};

type PixelFormat = *mut c_void;
type Context = *mut c_void;
type CglError = c_int;

const K_CGL_PFA_ACCELERATED: c_int = 73;
const K_CGL_PFA_ALLOW_OFFLINE_RENDERERS: c_int = 96;
const K_CGL_PFA_OPENGL_PROFILE: c_int = 99;
const K_CGL_PFA_COLOR_SIZE: c_int = 8;
const K_CGL_PFA_DEPTH_SIZE: c_int = 12;
const K_CGL_OGLP_VERSION_GL4_CORE: c_int = 0x4100;
const RTLD_LAZY: c_int = 1;
const OPENGL_FRAMEWORK: &CStr = c"/System/Library/Frameworks/OpenGL.framework/OpenGL";

#[link(name = "OpenGL", kind = "framework")]
unsafe extern "C" {
    fn CGLChoosePixelFormat(
        attributes: *const c_int,
        format: *mut PixelFormat,
        count: *mut c_int,
    ) -> CglError;
    fn CGLDestroyPixelFormat(format: PixelFormat) -> CglError;
    fn CGLCreateContext(format: PixelFormat, share: Context, context: *mut Context) -> CglError;
    fn CGLDestroyContext(context: Context) -> CglError;
    fn CGLSetCurrentContext(context: Context) -> CglError;
    fn CGLGetCurrentContext() -> Context;
}

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

/// A surfaceless OpenGL 4.1 core context, current on the creating thread.
pub struct HeadlessContext {
    context: Context,
    gl: glow::Context,
    info: ContextInfo,
}

impl HeadlessContext {
    /// # Errors
    ///
    /// Fails when no renderer offers an OpenGL 4.1 core context.
    pub fn new() -> Result<Self, ContextError> {
        // Hardware first (allowing an idle discrete GPU), then Apple's software renderer.
        let hardware = [
            K_CGL_PFA_OPENGL_PROFILE,
            K_CGL_OGLP_VERSION_GL4_CORE,
            K_CGL_PFA_COLOR_SIZE,
            24,
            K_CGL_PFA_DEPTH_SIZE,
            24,
            K_CGL_PFA_ACCELERATED,
            K_CGL_PFA_ALLOW_OFFLINE_RENDERERS,
            0,
        ];
        let any = [
            K_CGL_PFA_OPENGL_PROFILE,
            K_CGL_OGLP_VERSION_GL4_CORE,
            K_CGL_PFA_COLOR_SIZE,
            24,
            K_CGL_PFA_DEPTH_SIZE,
            24,
            0,
        ];
        let context = [hardware.as_slice(), any.as_slice()]
            .into_iter()
            .find_map(create_context)
            .ok_or_else(|| ContextError("CGL: no OpenGL 4.1 core renderer".to_owned()))?;

        // SAFETY: `context` was just created; making it current on this thread is required
        // before loading functions.
        if unsafe { CGLSetCurrentContext(context) } != 0 {
            // SAFETY: destroys the context created above, which is not current.
            unsafe { CGLDestroyContext(context) };
            return Err(ContextError(
                "CGL: could not make the context current".to_owned(),
            ));
        }
        // SAFETY: the framework path is a valid NUL-terminated string.
        let framework = unsafe { dlopen(OPENGL_FRAMEWORK.as_ptr(), RTLD_LAZY) };
        // SAFETY: the context is current and the loader returns symbols from the framework that
        // created it.
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| {
                if framework.is_null() {
                    ptr::null()
                } else {
                    dlsym(framework, name.as_ptr()).cast_const()
                }
            })
        };
        // SAFETY: plain queries on the current context.
        let info = unsafe {
            ContextInfo {
                platform: "CGL",
                vendor: gl.get_parameter_string(glow::VENDOR),
                renderer: gl.get_parameter_string(glow::RENDERER),
                version: gl.get_parameter_string(glow::VERSION),
            }
        };
        Ok(Self { context, gl, info })
    }

    #[must_use]
    pub const fn gl(&self) -> &glow::Context {
        &self.gl
    }

    #[must_use]
    pub const fn info(&self) -> &ContextInfo {
        &self.info
    }
}

impl Drop for HeadlessContext {
    fn drop(&mut self) {
        // SAFETY: releases the context this value owns; only unbinds when it is current.
        unsafe {
            if CGLGetCurrentContext() == self.context {
                CGLSetCurrentContext(ptr::null_mut());
            }
            CGLDestroyContext(self.context);
        }
    }
}

fn create_context(attributes: &[c_int]) -> Option<Context> {
    let mut format: PixelFormat = ptr::null_mut();
    let mut count: c_int = 0;
    // SAFETY: `attributes` is zero-terminated; out-pointers are valid locals; the pixel format
    // is destroyed once the context holds its own reference.
    unsafe {
        if CGLChoosePixelFormat(attributes.as_ptr(), &raw mut format, &raw mut count) != 0
            || format.is_null()
        {
            return None;
        }
        let mut context: Context = ptr::null_mut();
        let error = CGLCreateContext(format, ptr::null_mut(), &raw mut context);
        CGLDestroyPixelFormat(format);
        (error == 0 && !context.is_null()).then_some(context)
    }
}
