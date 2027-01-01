//! The live readings at the tray icon, and which of them the user wants.

use std::time::Duration;

use gpui::App;
use hardviz_core::models::MetricsSnapshot;
use serde::{Deserialize, Serialize};

use crate::{
  monitoring::live::Live,
  saved::{
    document::or_default,
    settings::{Settings, TemperatureUnit},
  },
  text::{
    format::{MISSING, temperature},
    i18n::{Text, t},
  },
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
  use gpui::{TestAppContext, prelude::*};
  use hardviz_core::event_bus::EventBus;

  use super::*;
  use crate::monitoring::live::tests::{gpu, snapshot};

  #[gpui::test]
  fn nothing_is_shown_until_it_is_wanted_and_known(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Settings::in_memory()));
    cx.update(|cx| crate::saved::view_state::ViewState::load(None, cx));
    let live = cx.new(|cx| Live::new(EventBus::new().subscribe(), cx));
    let shown = |cx: &mut TestAppContext| {
      cx.update(|cx| {
        let readings = readings(live.read(cx), cx)?;
        Some(labelled(&readings, " | ", cx))
      })
    };
    let enable = |values: &mut crate::saved::settings::Values| {
      values.language = Some(crate::text::i18n::Language::En);
      values.tray_widget.enabled = true;
      values.tray_widget.visible_metrics = vec![Metric::Gpu, Metric::Cpu];
      values.tray_widget.metric_order = vec![Metric::Gpu, Metric::Cpu];
    };
    let latest = snapshot(vec![gpu("a", Some(20.)), gpu("b", Some(70.4))]);

    live.update(cx, |live, _| live.latest = Some(latest.clone()));
    assert_eq!(shown(cx), None);
    cx.update(|cx| Settings::update(cx, enable));
    let (gpu, cpu) = (Text::GpuUsage, Text::CpuUsage);
    let [gpu, cpu] =
      [gpu, cpu].map(|text| text.in_language(crate::text::i18n::Language::En));
    let expected = format!("{gpu}: 70% | {cpu}: 10%");
    assert_eq!(shown(cx).as_deref(), Some(&*expected));
    live.update(cx, |live, _| live.latest = None);
    assert_eq!(shown(cx), None);
  }

  #[test]
  fn the_hottest_gpu_is_shown() {
    let with = |celsius| {
      let mut gpu = gpu("a", None);
      gpu.gpu_temperature = celsius;
      gpu
    };
    let hottest = |gpus| value(Metric::GpuTemp, &snapshot(gpus));
    assert_eq!(
      hottest(vec![with(Some(61.)), with(Some(72.)), with(None)]),
      Some(72.)
    );
    assert_eq!(hottest(vec![with(None)]), None);
    assert_eq!(value(Metric::Gpu, &snapshot(Vec::new())), None);
  }

  #[cfg(target_os = "macos")]
  #[test]
  fn the_menu_bar_names_each_reading() {
    let readings = [
      (Metric::Cpu, "10%".to_owned()),
      (Metric::Gpu, "70%".to_owned()),
    ];
    assert_eq!(title(&readings), "CPU 10%  GPU 70%");
  }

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
