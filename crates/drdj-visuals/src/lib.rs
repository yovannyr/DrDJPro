//! Offline MilkDrop library and deterministic visual show control.
//! No callbacks into Slint, native rendering or the audio device.
mod catalog;
pub use catalog::*;
pub mod lan;
mod show;
pub use show::*;
