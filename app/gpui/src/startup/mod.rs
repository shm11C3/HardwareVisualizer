//! How the process starts, and what happens when it crashes.

pub mod autostart;
pub mod crash;
#[cfg(windows)]
pub mod elevation;
pub mod executable;
#[cfg(windows)]
pub mod former_setup;
#[cfg(windows)]
pub mod installer;
pub mod instance;
pub mod logging;
pub mod mcp;
