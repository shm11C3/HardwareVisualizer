//! Tauri-independent data models shared across the core crate.

pub mod external_component_guidance;
pub mod external_sensor_device;
pub mod hardware;
mod metrics;
mod provider_outcome;

pub use external_component_guidance::{
  ExternalComponent, ExternalComponentGuidanceCandidate, ExternalComponentReasonKind,
  ExternalComponentUsage, SmartInfoCollectionOutcome, UnreadDrive,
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
  GpuClockLimitReason, GpuClockLimits, GpuClocks, GpuMetric, GpuPower, GpuSample,
  MetricsSnapshot, MotherboardFanSpeed, MotherboardSensorCollection,
  MotherboardSensorSample, MotherboardTemperature, MotherboardVoltage,
  OptionalSensorProviderOutcomes, PowerDraw, ProcessGpuUsageSpan, ProcessSample,
  SensorAvailability, SensorEnablement, SensorSupport, SensorTemperature,
  SuperIoIdentification, TemperatureSample,
};
pub use provider_outcome::{
  AttemptResult, ConfigurationSequence, CpuTemperatureNotAnswered,
  MotherboardNotAnswered, MotherboardSensorBlocker, ProviderAttemptOutcome,
};
