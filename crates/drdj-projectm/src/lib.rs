//! Offscreen projectM 4 rendering for a dedicated non-audio worker.
//!
//! Use a trusted projectM library installed next to the executable or set
//! `DRDJ_PROJECTM_LIBRARY` to its absolute path. Presets and textures are
//! processed by native code and must also be trusted. The Windows application
//! uses a separate, unsandboxed worker process. Linux renders in-process.

/// A bad preset is recoverable without rebuilding the render target.
#[derive(Debug)]
pub struct Rejected(pub String);

#[cfg(any(windows, target_os = "linux"))]
mod context;
#[cfg(windows)]
mod isolated;
#[cfg(any(windows, target_os = "linux"))]
mod native;
#[cfg(any(windows, target_os = "linux"))]
mod renderer;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use isolated::{run_if_helper, IsolatedRenderer};

#[cfg(any(windows, target_os = "linux"))]
pub use renderer::{availability, Renderer};

#[cfg(not(any(windows, target_os = "linux")))]
mod unsupported {
    use std::path::Path;

    fn reason() -> String {
        "projectM requires an offscreen OpenGL surface supported on Windows or Linux".into()
    }

    /// Explains why projectM cannot run on this platform.
    pub fn availability() -> Result<(), String> {
        Err(reason())
    }

    /// No instances can be created on platforms without a private render surface.
    pub enum Renderer {}

    impl Renderer {
        /// Returns the platform support error.
        pub fn new() -> Result<Self, String> {
            Err(reason())
        }

        /// Unreachable without a renderer.
        pub fn load(&mut self, _: &str, _: &Path) -> Result<(), String> {
            match *self {}
        }

        /// Unreachable without a renderer.
        pub fn try_preset(
            &mut self,
            _: &str,
            _: &Path,
        ) -> Result<Result<(), crate::Rejected>, String> {
            match *self {}
        }

        /// Unreachable without a renderer.
        pub fn render(&mut self, _: u32, _: u32, _: &[f32], _: &mut Vec<u8>) -> Result<(), String> {
            match *self {}
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
pub use unsupported::{availability, Renderer};
