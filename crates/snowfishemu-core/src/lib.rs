//! SnowFishEmu Core
//!
//! Platform-independent emulator core for SnowFish (SFA) feature-phone
//! applications. This crate provides:
//! - `.app` package loading and relocation processing
//! - `.zip` game-package extraction and entry-point resolution
//! - ARM/Thumb guest execution and platform service bridging
//! - Display, input, file, and timer services
//! - Framebuffer and runtime state management

pub mod archive_loader;
pub mod audio;
pub mod consts;
pub mod cpu;
pub mod font;
pub mod gdi;
pub mod lz;
pub mod machine;
pub mod mem;
pub mod plat;
pub mod res;
pub mod save;
mod sdk;
pub mod sfa;
pub mod temp;
pub mod virtual_keypad;

pub use cpu::ArmCpu;
pub use lz::LzError;
pub use machine::SnowFishMachine;
pub use mem::GuestMem;
pub use save::{SaveStateError, SAVE_STATE_FORMAT};
pub use sfa::{SfaError, SfaHeader, SfaImage};
