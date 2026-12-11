//! Tauri-independent data models shared across the core crate.

pub mod external_component_guidance;
pub mod external_sensor_device;
pub mod hardware;
mod metrics;

pub use external_component_guidance::{
  ExternalComponent, ExternalComponentGuidanceCandidate, ExternalComponentReasonKind,
  ExternalComponentUsage, SmartInfoCollectionOutcome,
};
pub use external_sensor_device::{
  DuplicateExternalSensorChannel, ExternalSensorChannel, ExternalSensorChannelRole,
  ExternalSensorDevice, ExternalSensorDeviceAvailability, ExternalSensorDeviceCollection,
  ExternalSensorDeviceEnumeration, ExternalSensorDeviceKey, ExternalSensorDeviceKind,
  ExternalSensorDeviceProviderKind, ExternalSensorDeviceUnavailableReason,
  ExternalSensorQuantity, ExternalSensorQuantityKind, ExternalSensorValue, Rail,
};
pub use metrics::{
  CpuCcdTemperature, CpuCoreTemperature, CpuPackageThermalStatus, FanSpeedStatus,
  GpuMetric, GpuSample, MetricsSnapshot, MotherboardFanSpeed,
  MotherboardSensorCollection, MotherboardSensorSample, MotherboardTemperature,
  MotherboardVoltage, OptionalSensorProviderOutcomes, PowerDraw, ProcessGpuUsageSpan,
  ProcessSample, ProviderAttemptOutcome, SensorAvailability, SensorEnablement,
  SensorSupport, SensorTemperature, SuperIoIdentification, TemperatureSample,
};
