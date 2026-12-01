//! Headless OpenGL contexts. Everything platform-specific about context creation lives here.

use std::fmt;

/// Describes the context that was created, for diagnostics.
#[derive(Clone, Debug)]
pub struct ContextInfo {
    /// How the context was obtained, e.g. "EGL surfaceless".
    pub platform: &'static str,
    pub vendor: String,
    pub renderer: String,
    pub version: String,
}

impl ContextInfo {
    /// Whether the driver renders on the CPU (e.g. Mesa llvmpipe), which makes timings meaningless.
    #[must_use]
    pub fn is_software(&self) -> bool {
        let renderer = self.renderer.to_ascii_lowercase();
        ["llvmpipe", "softpipe", "swrast", "software"]
            .iter()
            .any(|name| renderer.contains(name))
    }
}

impl fmt::Display for ContextInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} via {} ({}, {})",
            self.renderer, self.platform, self.vendor, self.version
        )
    }
}

#[derive(Debug)]
pub struct ContextError(String);

impl fmt::Display for ContextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ContextError {}

#[cfg(target_os = "macos")]
mod cgl;
#[cfg(target_os = "windows")]
mod wgl;

#[cfg(target_os = "macos")]
pub use cgl::HeadlessContext;
#[cfg(target_os = "linux")]
pub use linux::HeadlessContext;
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub use unsupported::HeadlessContext;
#[cfg(target_os = "windows")]
pub use wgl::HeadlessContext;

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{CStr, c_void};
    use std::ptr;
    use std::rc::Rc;

    use glow::HasContext;
    use khronos_egl as egl;

    use super::{ContextError, ContextInfo};

    type Egl = egl::DynamicInstance<egl::EGL1_5>;
    type QueryDevices =
        unsafe extern "system" fn(egl::Int, *mut *mut c_void, *mut egl::Int) -> egl::Boolean;

    /// `EGL_MESA_platform_surfaceless`: Mesa drivers, including D3D12 under WSL.
    const PLATFORM_SURFACELESS_MESA: egl::Enum = 0x31DD;
    /// `EGL_EXT_platform_device`: NVIDIA's proprietary driver and most Mesa drivers.
    const PLATFORM_DEVICE_EXT: egl::Enum = 0x313F;
    const MAX_DEVICES: usize = 8;

    /// An OpenGL 4.1+ core context with no window or surface, current on the creating thread.
    pub struct HeadlessContext {
        egl: Rc<Egl>,
        display: egl::Display,
        context: egl::Context,
        gl: glow::Context,
        info: ContextInfo,
    }

    impl HeadlessContext {
        /// Creates a context on the calling thread, preferring hardware over software drivers.
        ///
        /// # Errors
        ///
        /// Fails when libEGL cannot be loaded or no EGL display provides an OpenGL 4.1 core
        /// context. The message lists why each candidate display failed.
        pub fn new() -> Result<Self, ContextError> {
            // SAFETY: loads the system libEGL, whose exports match the EGL 1.5 signatures that
            // khronos-egl declares.
            let egl = Rc::new(
                unsafe { Egl::load_required() }
                    .map_err(|error| ContextError(format!("could not load libEGL: {error}")))?,
            );
            let extensions = egl.query_string(None, egl::EXTENSIONS).map_or_else(
                |_| String::new(),
                |text| text.to_string_lossy().into_owned(),
            );

            let mut failures = Vec::new();
            let mut software: Option<Self> = None;
            for (platform, display) in candidate_displays(&egl, &extensions) {
                match make_context(&egl, display) {
                    Ok(context) => {
                        let candidate = Self::finish(Rc::clone(&egl), display, context, platform);
                        if !candidate.info.is_software() {
                            return Ok(candidate);
                        }
                        if software.is_none() {
                            software = Some(candidate);
                        }
                    }
                    Err(error) => failures.push(format!("{platform}: {error}")),
                }
            }
            if let Some(software) = software {
                // Later candidates were made current while searching for hardware.
                software.make_current().map_err(|error| {
                    ContextError(format!("could not re-select the software context: {error}"))
                })?;
                return Ok(software);
            }
            Err(ContextError(format!(
                "no EGL display offers an OpenGL 4.1 core context ({})",
                if failures.is_empty() {
                    "no supported EGL platforms".to_owned()
                } else {
                    failures.join("; ")
                }
            )))
        }

        fn make_current(&self) -> Result<(), egl::Error> {
            self.egl
                .make_current(self.display, None, None, Some(self.context))
        }

        fn finish(
            egl: Rc<Egl>,
            display: egl::Display,
            context: egl::Context,
            platform: &'static str,
        ) -> Self {
            // SAFETY: the context is current on this thread, and the loader returns entry
            // points from the same libEGL that created it.
            let gl = unsafe {
                glow::Context::from_loader_function_cstr(|name| proc_address(&egl, name))
            };
            // SAFETY: plain queries on the current context.
            let info = unsafe {
                ContextInfo {
                    platform,
                    vendor: gl.get_parameter_string(glow::VENDOR),
                    renderer: gl.get_parameter_string(glow::RENDERER),
                    version: gl.get_parameter_string(glow::VERSION),
                }
            };
            Self {
                egl,
                display,
                context,
                gl,
                info,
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
            // Releasing with no context unbinds whatever is current on this thread, so only do
            // it when that is this context. Teardown failures leave nothing to recover.
            if self.egl.get_current_context() == Some(self.context) {
                let _ = self.egl.make_current(self.display, None, None, None);
            }
            let _ = self.egl.destroy_context(self.display, self.context);
            let _ = self.egl.terminate(self.display);
        }
    }

    fn candidate_displays(egl: &Egl, extensions: &str) -> Vec<(&'static str, egl::Display)> {
        let mut displays = Vec::new();
        if extensions.contains("EGL_MESA_platform_surfaceless") {
            // SAFETY: the surfaceless platform takes no native display.
            let display = unsafe {
                egl.get_platform_display(
                    PLATFORM_SURFACELESS_MESA,
                    egl::DEFAULT_DISPLAY,
                    &[egl::ATTRIB_NONE],
                )
            };
            if let Ok(display) = display {
                displays.push(("EGL surfaceless", display));
            }
        }
        if extensions.contains("EGL_EXT_platform_device")
            && extensions.contains("EGL_EXT_device_enumeration")
        {
            for device in devices(egl) {
                // SAFETY: `device` came from eglQueryDevicesEXT on this libEGL.
                let display = unsafe {
                    egl.get_platform_display(PLATFORM_DEVICE_EXT, device, &[egl::ATTRIB_NONE])
                };
                if let Ok(display) = display {
                    displays.push(("EGL device", display));
                }
            }
        }
        displays
    }

    fn devices(egl: &Egl) -> Vec<*mut c_void> {
        let Some(address) = egl.get_proc_address("eglQueryDevicesEXT") else {
            return Vec::new();
        };
        // SAFETY: eglQueryDevicesEXT has this signature in EGL_EXT_device_enumeration.
        let query: QueryDevices = unsafe { std::mem::transmute(address) };
        let mut devices = vec![ptr::null_mut(); MAX_DEVICES];
        let capacity = egl::Int::try_from(devices.len()).unwrap_or(0);
        let mut count: egl::Int = 0;
        // SAFETY: `devices` has room for `capacity` entries, and `count` is a valid out-pointer.
        let ok = unsafe { query(capacity, devices.as_mut_ptr(), &raw mut count) };
        if ok == egl::FALSE {
            return Vec::new();
        }
        devices.truncate(usize::try_from(count).unwrap_or(0));
        devices
    }

    fn make_context(egl: &Egl, display: egl::Display) -> Result<egl::Context, String> {
        let result = try_make_context(egl, display);
        if result.is_err() {
            let _ = egl.terminate(display);
        }
        result
    }

    fn try_make_context(egl: &Egl, display: egl::Display) -> Result<egl::Context, String> {
        egl.initialize(display)
            .map_err(|error| format!("initialise: {error}"))?;
        egl.bind_api(egl::OPENGL_API)
            .map_err(|error| format!("bind OpenGL: {error}"))?;
        // Surface type 0 matches every config: rendering goes to framebuffer objects.
        let config = egl
            .choose_first_config(
                display,
                &[
                    egl::RENDERABLE_TYPE,
                    egl::OPENGL_BIT,
                    egl::SURFACE_TYPE,
                    0,
                    egl::NONE,
                ],
            )
            .map_err(|error| format!("choose config: {error}"))?
            .ok_or("no OpenGL config")?;
        // Requesting 4.1 core yields the newest compatible core version the driver has.
        let context = egl
            .create_context(
                display,
                config,
                None,
                &[
                    egl::CONTEXT_MAJOR_VERSION,
                    4,
                    egl::CONTEXT_MINOR_VERSION,
                    1,
                    egl::CONTEXT_OPENGL_PROFILE_MASK,
                    egl::CONTEXT_OPENGL_CORE_PROFILE_BIT,
                    egl::NONE,
                ],
            )
            .map_err(|error| format!("create 4.1 core context: {error}"))?;
        if let Err(error) = egl.make_current(display, None, None, Some(context)) {
            let _ = egl.destroy_context(display, context);
            return Err(format!("make current without a surface: {error}"));
        }
        Ok(context)
    }

    #[expect(
        clippy::as_conversions,
        reason = "a function pointer can only become a data pointer through a cast"
    )]
    fn proc_address(egl: &Egl, name: &CStr) -> *const c_void {
        name.to_str()
            .ok()
            .and_then(|name| egl.get_proc_address(name))
            .map_or(ptr::null(), |address| address as *const c_void)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod unsupported {
    use std::convert::Infallible;

    use super::{ContextError, ContextInfo};

    /// Headless contexts are implemented for Linux (EGL), macOS (CGL) and Windows (WGL) only.
    pub struct HeadlessContext {
        never: Infallible,
    }

    impl HeadlessContext {
        /// # Errors
        ///
        /// Always fails: this OS has no headless context implementation yet.
        pub fn new() -> Result<Self, ContextError> {
            Err(ContextError(
                "headless OpenGL is not implemented on this OS yet".to_owned(),
            ))
        }

        #[must_use]
        pub const fn gl(&self) -> &glow::Context {
            match self.never {}
        }

        #[must_use]
        pub const fn info(&self) -> &ContextInfo {
            match self.never {}
        }
    }
}
