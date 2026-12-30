//! The live readings at the tray icon, and which of them the user wants.

use std::time::Duration;

use gpui::App;
use hardviz_core::models::MetricsSnapshot;
use serde::{Deserialize, Serialize};

use crate::{
  document::or_default,
  format::{MISSING, temperature},
  i18n::{Text, t},
  live::Live,
  settings::{Settings, TemperatureUnit},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Metric {
  Cpu,
  Gpu,
  GpuTemp,
}

impl Metric {
  /// Core reads no GPU temperature on macOS.
  const ALL: &[Self] = if cfg!(target_os = "macos") {
    &[Self::Cpu, Self::Gpu]
  } else {
    &[Self::Cpu, Self::Gpu, Self::GpuTemp]
  };

  pub fn label(self) -> Text {
    match self {
      Self::Cpu => Text::CpuUsage,
      Self::Gpu => Text::GpuUsage,
      Self::GpuTemp => Text::GpuTemperature,
    }
  }
}

/// `trayWidget` in `settings.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WidgetSettings {
  #[serde(deserialize_with = "or_default")]
  pub enabled: bool,
  #[serde(deserialize_with = "or_default")]
  metric_order: Vec<Metric>,
  #[serde(deserialize_with = "or_default")]
  visible_metrics: Vec<Metric>,
  #[serde(deserialize_with = "or_default")]
  pub update_interval_secs: u64,
}

impl Default for WidgetSettings {
  fn default() -> Self {
    Self {
      enabled: false,
      metric_order: Metric::ALL.to_vec(),
      visible_metrics: Metric::ALL.to_vec(),
      update_interval_secs: Self::INTERVALS[0],
    }
  }
}

impl WidgetSettings {
  pub const INTERVALS: [u64; 3] = [1, 2, 5];

  /// Every reading once, in the order the user chose.
  pub fn order(&self) -> Vec<Metric> {
    let mut order = Vec::with_capacity(Metric::ALL.len());
    for metric in self.metric_order.iter().chain(Metric::ALL) {
      if Metric::ALL.contains(metric) && !order.contains(metric) {
        order.push(*metric);
      }
    }
    order
  }

  /// Never empty. Without a usable choice, all of them.
  pub fn visible(&self) -> Vec<Metric> {
    let mut visible = self.order();
    visible.retain(|metric| self.visible_metrics.contains(metric));
    if visible.is_empty() {
      self.order()
    } else {
      visible
    }
  }

  /// The last visible reading stays.
  pub fn set_visible(&mut self, metric: Metric, is_visible: bool) {
    let mut visible = self.visible();
    visible.retain(|other| *other != metric);
    if is_visible {
      visible.push(metric);
    }
    if !visible.is_empty() {
      self.visible_metrics = visible;
    }
  }

  /// Moves a reading to a place of [`Self::order`]. The others close the gap.
  pub fn move_to(&mut self, metric: Metric, place: usize) {
    let mut order = self.order();
    order.retain(|other| *other != metric);
    order.insert(place.min(order.len()), metric);
    self.metric_order = order;
  }

  pub fn interval(&self) -> u64 {
    if Self::INTERVALS.contains(&self.update_interval_secs) {
      self.update_interval_secs
    } else {
      Self::INTERVALS[0]
    }
  }

  /// Readings arrive once per second, but not to the millisecond.
  pub fn is_due(&self, since_last: Duration) -> bool {
    since_last + Duration::from_millis(500) >= Duration::from_secs(self.interval())
  }
}

/// The chosen readings, or `None` when they are turned off or none has arrived.
pub fn readings(live: &Live, cx: &App) -> Option<Vec<(Metric, String)>> {
  let values = Settings::get(cx).values();
  let latest = live.latest.as_ref();
  let latest = latest.filter(|_| values.tray_widget.enabled)?;
  let unit = values.temperature_unit;
  let readings = values.tray_widget.visible().into_iter();
  Some(
    readings
      .map(|metric| (metric, text(metric, value(metric, latest), unit)))
      .collect(),
  )
}

/// Of several GPUs, the highest reading. One that did not report now is left out.
fn value(metric: Metric, latest: &MetricsSnapshot) -> Option<f32> {
  let gpus = latest.gpus.iter();
  match metric {
    Metric::Cpu => Some(latest.cpu_usage),
    Metric::Gpu => gpus.filter_map(|gpu| gpu.gpu_usage).max_by(f32::total_cmp),
    Metric::GpuTemp => gpus
      .filter_map(|gpu| gpu.gpu_temperature)
      .max_by(f32::total_cmp),
  }
}

/// Without decimals, so the text beside the icon keeps still.
fn text(metric: Metric, value: Option<f32>, unit: TemperatureUnit) -> String {
  match metric {
    Metric::Cpu | Metric::Gpu => {
      value.map_or_else(|| MISSING.into(), |value| format!("{value:.0}%"))
    }
    Metric::GpuTemp => temperature(value, unit),
  }
}

/// One reading per line, or all in one line.
pub fn labelled(readings: &[(Metric, String)], separator: &str, cx: &App) -> String {
  readings
    .iter()
    .map(|(metric, text)| format!("{}: {text}", t(cx, metric.label())))
    .collect::<Vec<_>>()
    .join(separator)
}

/// Short enough for the macOS menu bar.
#[cfg(target_os = "macos")]
pub fn title(readings: &[(Metric, String)]) -> String {
  readings
    .iter()
    .map(|(metric, text)| match metric {
      Metric::Cpu => format!("CPU {text}"),
      Metric::Gpu | Metric::GpuTemp => format!("GPU {text}"),
    })
    .collect::<Vec<_>>()
    .join("  ")
}

#[cfg(test)]
mod tests {
  use super::*;

  fn saved(json: &str) -> WidgetSettings {
    serde_json::from_str(json).unwrap()
  }

  #[test]
  fn a_missing_reading_is_neither_zero_nor_left_out() {
    let unit = TemperatureUnit::Celsius;
    assert_eq!(text(Metric::Gpu, None, unit), MISSING);
    assert_eq!(text(Metric::GpuTemp, None, unit), MISSING);
    assert_eq!(text(Metric::Gpu, Some(0.), unit), "0%");
    assert_eq!(text(Metric::Cpu, Some(12.6), unit), "13%");
  }

  #[test]
  fn an_unusable_choice_shows_everything_every_second() {
    for json in [
      "{}",
      r#"{"metricOrder":[],"visibleMetrics":[],"updateIntervalSecs":0}"#,
      r#"{"metricOrder":["fan"],"visibleMetrics":"all","updateIntervalSecs":3}"#,
    ] {
      let settings = saved(json);
      assert!(!settings.enabled);
      assert_eq!(settings.visible(), Metric::ALL, "{json}");
      assert_eq!(settings.interval(), 1);
    }
  }

  #[test]
  fn the_readings_keep_the_chosen_order() {
    let mut settings = saved(
      r#"{"enabled":true,"metricOrder":["gpu","gpu"],"visibleMetrics":["cpu","gpu"]}"#,
    );
    assert_eq!(settings.visible(), [Metric::Gpu, Metric::Cpu]);
    settings.move_to(Metric::Cpu, 0);
    assert_eq!(settings.visible(), [Metric::Cpu, Metric::Gpu]);
    settings.move_to(Metric::Cpu, Metric::ALL.len() - 1);
    assert_eq!(settings.order().last(), Some(&Metric::Cpu));
    assert_eq!(settings.order().len(), Metric::ALL.len());
  }

  #[test]
  fn the_last_reading_cannot_be_hidden() {
    let mut settings = saved(r#"{"visibleMetrics":["cpu","gpu"]}"#);
    settings.set_visible(Metric::Cpu, false);
    settings.set_visible(Metric::Gpu, false);
    assert_eq!(settings.visible(), [Metric::Gpu]);
    settings.set_visible(Metric::Cpu, true);
    assert_eq!(settings.visible(), [Metric::Cpu, Metric::Gpu]);
  }

  #[test]
  fn a_reading_that_comes_a_little_early_is_not_skipped() {
    let mut settings = WidgetSettings::default();
    assert!(settings.is_due(Duration::from_millis(980)));
    settings.update_interval_secs = 2;
    assert!(!settings.is_due(Duration::from_millis(1_020)));
    assert!(settings.is_due(Duration::from_millis(1_980)));
  }
}
