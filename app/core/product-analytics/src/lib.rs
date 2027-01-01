//! Opt-in Product Analytics (ADR 0028).
//!
//! `docs/design/product-analytics.md` is the specification. This crate holds
//! the contract and everything that enforces it: consent, counters,
//! Installation Tokens, sealed batches, their transport and the flush loop. An
//! app brings what only it knows: where its settings are, which facts its State
//! Flags come from, and its version.
//!
//! Core gains no analytics concept, and no other binary compiles this in.

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![cfg_attr(not(test), warn(clippy::disallowed_methods, clippy::string_slice))]

mod batch;
mod consent;
mod flags;
mod flush;
mod period;
mod service;
pub mod settings;
mod tokens;
mod transport;
mod vocabulary;

pub use batch::ReportedPeriods;
pub use flags::{FlagSources, PreferenceFacts, cpu_vendor_class, gpu_vendor_class};
pub use flush::spawn_flush_loop;
pub use service::{AnalyticsService, ConsentStore, FlagSourceReader, Ports, SystemClock};
pub use transport::{LoggingTransport, Transport, build_transport};
pub use vocabulary::{
  Capability, CpuVendor, Database, Feature, GpuVendor, Insight, Navigation,
  PerformanceView, ProductEvent, Screen,
};

/// Whether this OS family has the optional sensor providers, whose outcomes
/// feed `provider_available.*` and `provider_not_answered.*`. Only Windows
/// does.
pub const OS_FAMILY_HAS_OPTIONAL_PROVIDERS: bool =
  matches!(vocabulary::OsFamily::CURRENT, vocabulary::OsFamily::Windows);
