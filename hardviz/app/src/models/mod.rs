pub mod archive_history;
pub mod background_image;
pub mod cooling_insight;
pub mod database_conversion;
pub mod elevation;
pub mod environmental_sensors;
pub mod external_component_guidance;
pub mod external_component_setup;
pub mod external_sensor_device;
pub mod hardware;
pub mod hardware_archive;
pub mod hardware_change;
pub mod product_analytics;
pub mod settings;
pub mod storage_health;
pub mod volume_capacity;

/// Export type for a float that is always finite. Specta types `f32` / `f64`
/// as `number | null` because serde writes NaN and infinities as `null`.
pub type FiniteNumber = specta_typescript::Number;
