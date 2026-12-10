//! Windows integration. CONTRACT (orchestrator): public signatures are fixed.
//!
//! - [`taskbar`]: positions the widget window over the taskbar, left of the tray area.
//! - [`theme`]: reads the taskbar light/dark setting.
//! - [`autostart`]: HKCU Run key entry.
//! - [`single_instance`]: named-mutex guard.

mod dwm;
mod geometry;
mod registry;

pub mod autostart;
pub mod single_instance;
pub mod taskbar;
pub mod theme;
