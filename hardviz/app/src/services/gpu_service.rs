use crate::enums;
use crate::models::hardware::{GpuMemoryUsage, GpuUsageResult, NameValue};
use hardviz_core::enums::error::PlatformError;
use hardviz_core::platform::factory::PlatformFactory;

///
/// Get GPU usage (%) together with the data-source name
/// For multiple GPUs, depends on Platform implementation policy
///
pub async fn fetch_gpu_usage() -> Result<GpuUsageResult, PlatformError> {
  let platform = PlatformFactory::shared()?;
  let (usage, source) = platform.get_gpu_usage().await?;
  Ok(GpuUsageResult {
    usage: usage.round() as i32,
    source,
  })
}

///
/// Get list of GPU temperatures.
///
/// Core always returns raw °C; this layer formats into the user's
/// preferred unit so Core's API stays decoupled from UI preferences.
///
pub async fn fetch_gpu_temperature(
  temperature_unit: enums::settings::TemperatureUnit,
) -> Result<Vec<NameValue>, PlatformError> {
  let platform = PlatformFactory::shared()?;

  let core_temps = platform.get_gpu_temperature().await?;

  let unit: hardviz_core::enums::settings::TemperatureUnit = temperature_unit.into();
  Ok(
    core_temps
      .into_iter()
      .map(|t| NameValue {
        name: t.name,
        value: format_temperature(
          hardviz_core::enums::settings::TemperatureUnit::Celsius,
          unit.clone(),
          t.value,
        ),
      })
      .collect(),
  )
}

///
/// Get realtime GPU memory usage (best-effort).
///
/// "Best-effort" means that this function will try to query GPU memory
/// statistics on the current platform, but may return `Ok(None)` on
/// platforms where this information is not available or not yet
/// implemented by the underlying platform layer, instead of treating
/// that as an error.
///
/// This is only supported on platforms whose `Platform` implementation
/// exposes GPU memory metrics; other platforms will simply yield
/// `Ok(None)` to indicate that the feature is unsupported.
///
/// The returned [`GpuMemoryUsage`] contains aggregate GPU memory sizes
/// (for example, total and used memory) expressed in memory units
/// defined by that type (typically mebibytes, MiB). See
/// [`GpuMemoryUsage`] for field-level details.
///
pub async fn fetch_gpu_memory_usage() -> Result<Option<GpuMemoryUsage>, PlatformError> {
  let platform = PlatformFactory::shared()?;

  let core_mem = platform.get_gpu_memory_usage().await?;
  Ok(core_mem.map(GpuMemoryUsage::from))
}

///
/// Convert a whole-degree temperature from `current_unit` to the user's
/// preferred `unit`.
///
fn format_temperature(
  current_unit: hardviz_core::enums::settings::TemperatureUnit,
  unit: hardviz_core::enums::settings::TemperatureUnit,
  value: i32,
) -> i32 {
  use hardviz_core::enums::settings::TemperatureUnit;

  match (current_unit, unit) {
    (TemperatureUnit::Celsius, TemperatureUnit::Fahrenheit) => (value * 9 / 5) + 32,
    (TemperatureUnit::Fahrenheit, TemperatureUnit::Celsius) => (value - 32) * 5 / 9,
    _ => value,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use hardviz_core::enums::settings::TemperatureUnit;

  #[test]
  fn test_celsius_to_fahrenheit() {
    let result =
      format_temperature(TemperatureUnit::Celsius, TemperatureUnit::Fahrenheit, 100);
    assert_eq!(result, 212);
  }

  #[test]
  fn test_fahrenheit_to_celsius() {
    let result =
      format_temperature(TemperatureUnit::Fahrenheit, TemperatureUnit::Celsius, 212);
    assert_eq!(result, 100);
  }

  #[test]
  fn test_celsius_to_fahrenheit_negative() {
    let result =
      format_temperature(TemperatureUnit::Celsius, TemperatureUnit::Fahrenheit, -40);
    assert_eq!(result, -40);
  }

  #[test]
  fn test_fahrenheit_to_celsius_negative() {
    let result =
      format_temperature(TemperatureUnit::Fahrenheit, TemperatureUnit::Celsius, -40);
    assert_eq!(result, -40);
  }

  #[test]
  fn test_no_conversion() {
    let result =
      format_temperature(TemperatureUnit::Celsius, TemperatureUnit::Celsius, 25);
    assert_eq!(result, 25);
  }
}
