//! External Sensor Device provider abstraction (#2527, #2531).
//!
//! One provider per pinned sensor spec reads its identity-matched endpoints
//! and keeps their per-endpoint state (resume rule, label qualification)
//! between samples. Providers are owned and sampled only by
//! [`crate::collector::ExternalSensorDeviceCollector`]; nothing else reads
//! them, so they never feed the periodic `MetricsSnapshot`.

use crate::models::ExternalSensorDevice;

/// A source of External Sensor Devices.
///
/// `sample` may block (a PSU exchange can wait up to its timeout), so it runs
/// on a blocking worker. A provider lists every identity-matched endpoint,
/// including one that fails a later gate, with its availability; `Err` means
/// the provider could not enumerate at all in this sample.
pub trait ExternalSensorDeviceProvider: Send {
  fn sample(&mut self) -> Result<Vec<ExternalSensorDevice>, String>;
}
