//! Tauri-independent core for HardwareVisualizer.
//!
//! Module bodies are populated incrementally across the phases of #1402.
//! The Cargo dependency graph enforces "no `tauri::*` under `hardviz/core/src/`"
//! at compile time.

pub mod collector;

pub mod persistence;

pub mod monitoring;

pub mod event_bus;

pub mod settings;

/// Storage Health device identity and SMART attribute values shared by Live
/// Storage Health and the Storage Health Record.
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
