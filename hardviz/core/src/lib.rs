//! Tauri-independent core for HardwareVisualizer.
//!
//! Module bodies are populated incrementally across the phases of #1402.
//! The Cargo dependency graph enforces "no `tauri::*` under `hardviz/core/src/`"
//! at compile time.

#![cfg_attr(
  all(not(test), any(feature = "full", target_os = "windows")),
  deny(unused_crate_dependencies)
)]
#![cfg_attr(not(test), warn(clippy::disallowed_methods, clippy::string_slice))]

#[cfg(feature = "full")]
pub mod collector;

#[cfg(feature = "full")]
pub mod monitoring;

#[cfg(feature = "full")]
pub mod event_bus;

#[cfg(feature = "full")]
pub mod settings;

/// Storage Health device identity and SMART attribute values shared by Live
/// Storage Health and the Storage Health Record.
#[cfg(feature = "full")]
pub mod storage_health;

pub mod platform;

pub mod infrastructure;

pub mod enums;

pub mod models;

/// External Component Setup: pinned catalog and setup execution.
pub mod external_component_setup;

/// Local, authenticated Windows sensor-service boundary (ADR 0029).
pub mod sensor_service;

pub mod utils;
