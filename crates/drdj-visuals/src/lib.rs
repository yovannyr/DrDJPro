//! Offline MilkDrop library and deterministic visual show control.
//! No callbacks into Slint, native rendering or the audio device.
mod catalog;
pub use catalog::*;
mod show;
pub use show::*;
