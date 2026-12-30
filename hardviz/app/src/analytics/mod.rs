//! Wires Product Analytics (ADR 0028) into this app.
//!
//! The contract, the consent rules, the batches and their transport are in
//! `hardviz-product-analytics`. Here are the ports it reads settings, hardware
//! facts and the database in use through.

mod preferences;
mod runtime;

// Only the Windows tray flyout, a separate window with no frontend hook, records
// a capability from Rust.
pub(crate) use hardviz_product_analytics::{
  AnalyticsService, LoggingTransport, OS_FAMILY_HAS_OPTIONAL_PROVIDERS, Ports,
  SystemClock, build_transport, spawn_flush_loop,
};
#[cfg(windows)]
pub(crate) use hardviz_product_analytics::{Capability, ProductEvent};
pub(crate) use runtime::{AppConsentStore, AppFlagSources};
