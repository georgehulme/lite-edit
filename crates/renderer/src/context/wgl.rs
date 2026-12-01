//! Windows: a hidden window gives WGL a device context; the context itself renders only to
//! framebuffer objects, so the window is never shown.

use std::ffi::{CStr, c_void};
use std::ptr;

use glow::HasContext;
use windows_sys::Win32::Foundation::{HMODULE, HWND};
use windows_sys::Win32::Graphics::Gdi::{GetDC, HDC, ReleaseDC};
use windows_sys::Win32::Graphics::OpenGL::{
    ChoosePixelFormat, HGLRC, PFD_DRAW_TO_WINDOW, PFD_MAIN_PLANE, PFD_SUPPORT_OPENGL,
    PFD_TYPE_RGBA, PIXELFORMATDESCRIPTOR, SetPixelFormat, wglCreateContext, wglDeleteContext,
    wglGetCurrentContext, wglGetProcAddress, wglMakeCurrent,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryA};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, WNDCLASSEXW,
};

use super::{ContextError, ContextInfo};

const WGL_CONTEXT_MAJOR_VERSION_ARB: i32 = 0x2091;
const WGL_CONTEXT_MINOR_VERSION_ARB: i32 = 0x2092;
const WGL_CONTEXT_PROFILE_MASK_ARB: i32 = 0x9126;
const WGL_CONTEXT_CORE_PROFILE_BIT_ARB: i32 = 0x0001;
/// Newest first; 4.1 is the floor the renderer supports everywhere.
const VERSIONS: [(i32, i32); 2] = [(4, 6), (4, 1)];

type CreateContextAttribs = unsafe extern "system" fn(HDC, HGLRC, *const i32) -> HGLRC;

/// A hidden-window OpenGL 4.1+ core context, current on the creating thread.
pub struct HeadlessContext {
    window: HWND,
    dc: HDC,
    context: HGLRC,
    gl: glow::Context,
    info: ContextInfo,
}

impl HeadlessContext {
    /// # Errors
    ///
    /// Fails when the hidden window, pixel format or a 4.1+ core context cannot be created.
    pub fn new() -> Result<Self, ContextError> {
        let fail = |what: &str| ContextError(format!("WGL: {what}"));
        let (window, dc) =
            hidden_window().ok_or_else(|| fail("could not create the hidden window"))?;
        // SAFETY: Win32 calls with valid, owned handles; every handle created here is released
        // on the error paths below or in Drop.
        unsafe {
            let cleanup_window = || {
                ReleaseDC(window, dc);
                DestroyWindow(window);
            };

            let format = PIXELFORMATDESCRIPTOR {
                nSize: u16::try_from(size_of::<PIXELFORMATDESCRIPTOR>()).unwrap_or(0),
                nVersion: 1,
                dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL,
                iPixelType: PFD_TYPE_RGBA,
                cColorBits: 32,
                cDepthBits: 24,
                iLayerType: PFD_MAIN_PLANE.to_ne_bytes()[0],
                ..std::mem::zeroed()
            };
            let index = ChoosePixelFormat(dc, &raw const format);
            if index == 0 || SetPixelFormat(dc, index, &raw const format) == 0 {
                cleanup_window();
                return Err(fail("no OpenGL pixel format"));
            }

            // A legacy context is needed only to look up wglCreateContextAttribsARB.
            let legacy = wglCreateContext(dc);
            if legacy.is_null() || wglMakeCurrent(dc, legacy) == 0 {
                cleanup_window();
                return Err(fail("no OpenGL driver for this window"));
            }
            let create_attribs = wglGetProcAddress(c"wglCreateContextAttribsARB".as_ptr().cast());
            let context = create_attribs.and_then(|address| {
                let create: CreateContextAttribs = std::mem::transmute(address);
                VERSIONS.into_iter().find_map(|(major, minor)| {
                    let attributes = [
                        WGL_CONTEXT_MAJOR_VERSION_ARB,
                        major,
                        WGL_CONTEXT_MINOR_VERSION_ARB,
                        minor,
                        WGL_CONTEXT_PROFILE_MASK_ARB,
                        WGL_CONTEXT_CORE_PROFILE_BIT_ARB,
                        0,
                    ];
                    let context = create(dc, ptr::null_mut(), attributes.as_ptr());
                    (!context.is_null()).then_some(context)
                })
            });
            wglMakeCurrent(dc, ptr::null_mut());
            wglDeleteContext(legacy);
            let Some(context) = context else {
                cleanup_window();
                return Err(fail("the driver offers no OpenGL 4.1 core context"));
            };
            if wglMakeCurrent(dc, context) == 0 {
                wglDeleteContext(context);
                cleanup_window();
                return Err(fail("could not make the core context current"));
            }

            let opengl32 = LoadLibraryA(c"opengl32.dll".as_ptr().cast());
            let gl = glow::Context::from_loader_function_cstr(|name| proc_address(opengl32, name));
            let info = ContextInfo {
                platform: "WGL",
                vendor: gl.get_parameter_string(glow::VENDOR),
                renderer: gl.get_parameter_string(glow::RENDERER),
                version: gl.get_parameter_string(glow::VERSION),
            };
            Ok(Self {
                window,
                dc,
                context,
                gl,
                info,
            })
        }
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
        // SAFETY: releases handles this context owns; only unbinds when it is current.
        unsafe {
            if wglGetCurrentContext() == self.context {
                wglMakeCurrent(ptr::null_mut(), ptr::null_mut());
            }
            wglDeleteContext(self.context);
            ReleaseDC(self.window, self.dc);
            DestroyWindow(self.window);
        }
    }
}

/// Creates the invisible 1×1 window whose device context WGL needs.
fn hidden_window() -> Option<(HWND, HDC)> {
    // SAFETY: registers a class and creates a window with valid arguments; the caller owns the
    // returned handles.
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("lite-edit-gl");
        let class = WNDCLASSEXW {
            cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap_or(0),
            style: 0,
            lpfnWndProc: Some(DefWindowProcW),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: ptr::null_mut(),
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        // Fails harmlessly when another render thread already registered the class.
        RegisterClassExW(&raw const class);
        let window = CreateWindowExW(
            0,
            class_name.as_ptr(),
            class_name.as_ptr(),
            0,
            0,
            0,
            1,
            1,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null(),
        );
        if window.is_null() {
            return None;
        }
        Some((window, GetDC(window)))
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// GL 1.2+ entry points come from the driver via `wglGetProcAddress`; GL 1.1 ones are exported
/// by opengl32.dll itself, and `wglGetProcAddress` returns a small sentinel for them.
#[expect(
    clippy::as_conversions,
    reason = "a function pointer can only become a data pointer through a cast"
)]
fn proc_address(opengl32: HMODULE, name: &CStr) -> *const c_void {
    // SAFETY: `name` is NUL-terminated and the context is current on this thread.
    let address = unsafe { wglGetProcAddress(name.as_ptr().cast()) };
    let valid = address.filter(|function| {
        let value = *function as usize;
        !matches!(value, 1..=3) && value != usize::MAX
    });
    // SAFETY: `opengl32` is a loaded module handle (or null, which GetProcAddress rejects).
    valid
        .or_else(|| unsafe { GetProcAddress(opengl32, name.as_ptr().cast()) })
        .map_or(ptr::null(), |function| function as *const c_void)
}
