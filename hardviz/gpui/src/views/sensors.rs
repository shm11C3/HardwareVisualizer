//! Temperatures and fans of the machine, in groups the user can fold away.

mod devices;

use std::time::Duration;

use gpui::{
  AnyElement, App, Context, Div, Entity, IntoElement, ParentElement, Render, Role,
  SharedString, Styled, Task, Window, div, prelude::*, px,
};
use gpui_component::{
  Sizable,
  button::{Button, ButtonVariants},
};
use hardviz_core::models::{
  CpuTemperatureNotAnswered, ExternalSensorDeviceCollection,
  ExternalSensorDeviceEnumeration, FanSpeedStatus, MetricsSnapshot, MotherboardFanSpeed,
  MotherboardNotAnswered, MotherboardSensorBlocker, ProviderAttemptOutcome,
  SensorSupport,
};
use serde::{Deserialize, Serialize};

use super::panel_editor::panel_header;
use super::shell::ShowSensorSettings;
use crate::{
  appearance::theme::Palette,
  backend::{Backend, CpuTemperatures, Fetch},
  monitoring::{live::Live, panels::Panel},
  saved::{
    settings::{Settings, TemperatureUnit},
    view_state::ViewState,
  },
  text::{
    format,
    i18n::{Text, message, t},
  },
  ui::{
    icon::{Icon, icon},
    label::label,
    layout::columns,
    parts::{card, expander, note, numeric, pill, skeleton},
  },
};

const CPU_INTERVAL: Duration = Duration::from_secs(3);
const DEVICE_INTERVAL: Duration = Duration::from_secs(2);
const BLOCKER_INTERVAL: Duration = Duration::from_secs(10);
const ROW_WIDTH: f32 = 250.;
/// Core and CCD names are short and there are many of them.
const CORE_WIDTH: f32 = 170.;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Group {
  Cpu,
  Thermal,
  Motherboard,
  Devices,
}

impl Group {
  fn id(self) -> &'static str {
    match self {
      Self::Cpu => "sensors-cpu",
      Self::Thermal => "sensors-thermal",
      Self::Motherboard => "sensors-motherboard",
      Self::Devices => "sensors-devices",
    }
  }

  fn title(self) -> Text {
    match self {
      Self::Cpu => Text::CpuTemperatures,
      Self::Thermal => Text::ThermalSensors,
      Self::Motherboard => Text::MotherboardSensors,
      Self::Devices => Text::CoolingDevices,
    }
  }

  fn is_folded(self, cx: &App) -> bool {
    ViewState::get(cx).folded_sensors().contains(&self)
  }
}

pub struct Sensors {
  live: Entity<Live>,
  width: f32,
  is_visible: bool,
  /// `None` until the first answer.
  cpu: Option<CpuTemperatures>,
  is_cpu_failed: bool,
  cpu_poll: Option<Task<()>>,
  /// `None` until the first answer.
  devices: Option<ExternalSensorDeviceCollection>,
  device_poll: Option<Task<()>>,
  /// The program that keeps the motherboard sensors locked, if any.
  blocker: Option<MotherboardSensorBlocker>,
  blocker_poll: Option<Task<()>>,
}

impl Sensors {
  pub fn new(live: Entity<Live>, cx: &mut Context<Self>) -> Self {
    cx.observe(&live, |this, _, cx| this.sync(cx)).detach();
    Self {
      live,
      width: 0.,
      is_visible: false,
      cpu: None,
      is_cpu_failed: false,
      cpu_poll: None,
      devices: None,
      device_poll: None,
      blocker: None,
      blocker_poll: None,
    }
  }

  pub fn set_width(&mut self, width: f32) {
    self.width = width;
  }

  pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
    self.is_visible = visible;
    self.sync(cx);
  }

  /// Each of these reads costs a request to the sensor service or to the devices,
  /// so they run only while someone can see the result.
  fn sync(&mut self, cx: &mut Context<Self>) {
    if !self.is_visible || Group::Cpu.is_folded(cx) {
      self.cpu_poll = None;
      // The rows stay for the next time, but not readings that will be old by then.
      if let Some(cpu) = &mut self.cpu {
        cpu.forget_readings();
      }
    } else if self.cpu_poll.is_none() {
      self.cpu_poll = Some(Self::poll(
        CPU_INTERVAL,
        Backend::cpu_temperatures,
        Self::apply_cpu,
        cx,
      ));
    }
    if !self.is_visible || Group::Devices.is_folded(cx) {
      self.device_poll = None;
      self.devices = None;
    } else if self.device_poll.is_none() {
      self.device_poll = Some(Self::poll(
        DEVICE_INTERVAL,
        Backend::cooling_devices,
        Self::apply_devices,
        cx,
      ));
    }
    let snapshot = self.live.read(cx).latest.as_deref();
    let is_access_failed = snapshot.is_some_and(is_motherboard_access_failed);
    if !self.is_visible || Group::Motherboard.is_folded(cx) || !is_access_failed {
      self.blocker_poll = None;
      self.blocker = None;
    } else if self.blocker_poll.is_none() {
      self.blocker_poll = Some(Self::poll(
        BLOCKER_INTERVAL,
        Backend::motherboard_sensor_blocker,
        Self::apply_blocker,
        cx,
      ));
    }
  }

  fn poll<T: 'static>(
    interval: Duration,
    start: fn(&Backend) -> Fetch<T>,
    apply: fn(&mut Self, Result<T, String>, &mut Context<Self>),
    cx: &Context<Self>,
  ) -> Task<()> {
    cx.spawn(async move |this, cx| {
      loop {
        let fetch = cx.update(|cx| start(&Backend::get(cx)));
        let result = fetch.settle().await;
        if this.update(cx, |this, cx| apply(this, result, cx)).is_err() {
          break;
        }
        cx.background_executor().timer(interval).await;
      }
    })
  }

  fn apply_blocker(
    &mut self,
    result: Result<Option<MotherboardSensorBlocker>, String>,
    cx: &mut Context<Self>,
  ) {
    let blocker = result.unwrap_or_else(|error| {
      tracing::warn!(%error, "the blocker of the motherboard sensors is unknown");
      None
    });
    if self.blocker == blocker {
      return;
    }
    if let Some(blocker) = &blocker {
      let program = blocker.program.as_deref().unwrap_or("unknown");
      tracing::warn!(program, "another program blocks the motherboard sensors");
    }
    self.blocker = blocker;
    cx.notify();
  }

  fn apply_devices(
    &mut self,
    result: Result<ExternalSensorDeviceCollection, String>,
    cx: &mut Context<Self>,
  ) {
    self.devices = Some(result.unwrap_or_else(|error| {
      tracing::warn!(%error, "cooling and power devices could not be read");
      ExternalSensorDeviceCollection {
        platform_support: SensorSupport::Supported,
        enumeration: ExternalSensorDeviceEnumeration::Failed,
        devices: Vec::new(),
      }
    }));
    cx.notify();
  }

  fn apply_cpu(
    &mut self,
    result: Result<CpuTemperatures, String>,
    cx: &mut Context<Self>,
  ) {
    let was_failed = self.is_cpu_failed;
    self.is_cpu_failed = result.is_err();
    self.cpu = Some(result.unwrap_or_else(|error| {
      // It keeps failing for as long as the sensor service is missing.
      if !was_failed {
        tracing::warn!(%error, "CPU temperatures could not be read");
      }
      CpuTemperatures::default()
    }));
    cx.notify();
  }

  fn toggle(&mut self, group: Group, cx: &mut Context<Self>) {
    let is_folded = group.is_folded(cx);
    ViewState::fold_sensors(cx, group, !is_folded);
    self.sync(cx);
    cx.notify();
  }

  /// `body` is only built while the group is open.
  fn group(
    &self,
    group: Group,
    source: Option<&str>,
    body: impl FnOnce() -> Vec<AnyElement>,
    cx: &Context<Self>,
  ) -> Div {
    let palette = Palette::get(cx);
    let is_open = !group.is_folded(cx);
    let title = t(cx, group.title());
    let this = cx.weak_entity();
    let header = div()
      .id(group.id())
      .role(Role::Button)
      .aria_label(title)
      .tab_index(0)
      .flex()
      .items_center()
      .gap_2()
      .h(px(28.))
      .cursor_pointer()
      .text_size(px(13.))
      .rounded(px(6.))
      .border_1()
      .border_color(gpui::transparent_black())
      .hover(|style| style.bg(palette.muted))
      .focus_visible(|style| style.border_color(palette.foreground))
      .child(icon(
        if is_open {
          Icon::CaretUp
        } else {
          Icon::CaretDown
        },
        px(14.),
        palette.muted_foreground,
      ))
      .child(div().truncate().child(title))
      .children(source.map(|source| pill(source.to_owned(), cx).text_size(px(10.))));
    div()
      .flex()
      .flex_col()
      .child(expander(header, is_open, move |_, cx| {
        let _ = this.update(cx, |this, cx| this.toggle(group, cx));
      }))
      .when(is_open, |group| group.children(body()))
  }

  fn cpu(&self, snapshot: &MetricsSnapshot, cx: &Context<Self>) -> Option<Div> {
    let is_loading = self.cpu.is_none();
    let (cores, ccds) = self.cpu.as_ref().map_or((&[][..], &[][..]), |cpu| {
      (cpu.cores.as_slice(), cpu.ccds.as_slice())
    });
    let outcome = snapshot.optional_sensor_providers.cpu_package_temperature;
    let missing = if self.cpu.as_ref().is_some_and(CpuTemperatures::has_reading) {
      None
    } else {
      missing_cpu_reason(self.is_cpu_failed, outcome)
    };
    let is_empty =
      !is_loading && cores.is_empty() && ccds.is_empty() && missing.is_none();
    // Nothing is read while it is folded, so it cannot turn out empty then.
    if is_empty && !Group::Cpu.is_folded(cx) {
      return None;
    }
    let unit = Settings::get(cx).values().temperature_unit;
    let body = || {
      if let Some(reason) = missing {
        return missing_note("set-up-cpu-sensors", reason, cx);
      }
      if is_loading {
        return vec![skeleton(18.)];
      }
      let first_group = cores.first().map(|core| core.processor_group);
      let has_groups = cores
        .iter()
        .any(|core| Some(core.processor_group) != first_group);
      let cores = cores.iter().map(|core| {
        let name = if has_groups {
          message::core_in_group(cx, core.processor_group, core.logical_processor)
        } else {
          message::core_at_processor(cx, core.logical_processor)
        };
        (name.into(), reading(core.temperature_celsius, unit))
      });
      let ccds = ccds.iter().map(|ccd| {
        let name = format!("CCD {}", ccd.ccd_slot);
        (name.into(), reading(ccd.temperature_celsius, unit))
      });
      let width = if has_groups { ROW_WIDTH } else { CORE_WIDTH };
      vec![rows(ccds.chain(cores).collect(), self.width, width, cx).into_any_element()]
    };
    Some(self.group(Group::Cpu, None, body, cx))
  }

  fn thermal(&self, snapshot: &MetricsSnapshot, cx: &Context<Self>) -> Option<Div> {
    let sensors = &snapshot.sensor_temperatures;
    let unit = Settings::get(cx).values().temperature_unit;
    (!sensors.is_empty()).then(|| {
      let body = || {
        let readings = sensors.iter().map(|sensor| {
          (
            sensor.name.clone().into(),
            reading(Some(sensor.temperature), unit),
          )
        });
        vec![rows(readings.collect(), self.width, ROW_WIDTH, cx).into_any_element()]
      };
      self.group(Group::Thermal, None, body, cx)
    })
  }

  fn motherboard(&self, snapshot: &MetricsSnapshot, cx: &Context<Self>) -> Div {
    let temperatures = &snapshot.motherboard_temperatures;
    let fans = &snapshot.motherboard_fan_speeds;
    let source = temperatures
      .first()
      .map(|sensor| sensor.source.as_str())
      .or_else(|| fans.first().map(|fan| fan.source.as_str()));
    let unit = Settings::get(cx).values().temperature_unit;
    let body = || {
      let readings: Vec<_> = temperatures
        .iter()
        .map(|sensor| {
          (
            sensor.name.clone().into(),
            reading(Some(sensor.temperature), unit),
          )
        })
        .chain(
          fans
            .iter()
            .map(|fan| (fan.name.clone().into(), fan_speed(fan, cx))),
        )
        .collect();
      if let Some(blocker) = &self.blocker {
        let blocked = note(blocked_note(blocker, cx), cx);
        return vec![
          blocked
            .debug_selector(|| "motherboard-sensors-blocked".into())
            .into_any_element(),
        ];
      }
      let missing = missing_motherboard_reason(snapshot)
        .or_else(|| readings.is_empty().then_some(Text::NoMotherboardSensors))
        .map(|reason| missing_note("set-up-motherboard-sensors", reason, cx));
      let readings = (!readings.is_empty())
        .then(|| rows(readings, self.width, ROW_WIDTH, cx).into_any_element());
      readings
        .into_iter()
        .chain(missing.into_iter().flatten())
        .collect()
    };
    self.group(Group::Motherboard, source, body, cx)
  }
}

/// `width` is the whole width and `minimum` that of one row.
fn rows(
  rows: Vec<(SharedString, SharedString)>,
  width: f32,
  minimum: f32,
  cx: &App,
) -> Div {
  let palette = Palette::get(cx);
  div()
    .grid()
    .grid_cols(columns(width, minimum))
    .gap_x_6()
    .children(rows.into_iter().map(|(name, value)| {
      div()
        .flex()
        .justify_between()
        .gap_2()
        .py(px(6.))
        .border_b_1()
        .border_color(palette.muted_foreground.opacity(0.2))
        .text_size(px(13.))
        .child(
          div()
            .truncate()
            .text_color(palette.muted_foreground)
            .child(label(name)),
        )
        .child(numeric(value).flex_none())
    }))
}

fn reading(celsius: Option<f32>, unit: TemperatureUnit) -> SharedString {
  format::temperature(celsius, unit).into()
}

fn fan_speed(fan: &MotherboardFanSpeed, cx: &App) -> SharedString {
  match (fan.status, fan.rpm) {
    (FanSpeedStatus::Active, Some(rpm)) => format!("{rpm} RPM").into(),
    (FanSpeedStatus::Inactive, _) => t(cx, Text::FanStopped).into(),
    (FanSpeedStatus::Invalid, _) => t(cx, Text::FanInvalid).into(),
    (FanSpeedStatus::Active, None) => format::MISSING.into(),
  }
}

/// Why there is no reading. Without PawnIO the read succeeds and has none, so what
/// the package temperature ran into decides.
fn missing_cpu_reason(
  is_failed: bool,
  outcome: Option<ProviderAttemptOutcome<CpuTemperatureNotAnswered>>,
) -> Option<Text> {
  match outcome {
    Some(ProviderAttemptOutcome::NotAnswered(
      CpuTemperatureNotAnswered::ServiceUnavailable,
    )) => Some(Text::CpuSensorServiceMissing),
    Some(ProviderAttemptOutcome::NotAnswered(
      CpuTemperatureNotAnswered::PawnIoUnavailable,
    )) => Some(Text::CpuPawnIoMissing),
    _ => is_failed.then_some(Text::CpuTemperaturesFailed),
  }
}

/// The reason, and the way to where it is solved when that is in the settings.
fn missing_note(id: &'static str, reason: Text, cx: &App) -> Vec<AnyElement> {
  let is_solved_in_settings = matches!(
    reason,
    Text::CpuSensorServiceMissing
      | Text::CpuPawnIoMissing
      | Text::SensorServiceMissing
      | Text::PawnIoMissing
  );
  let button = is_solved_in_settings.then(|| {
    Button::new(id)
      .secondary()
      .small()
      .label(t(cx, Text::OpenSensorSettings))
      .on_click(|_, window, cx| {
        window.dispatch_action(Box::new(ShowSensorSettings), cx);
      })
  });
  // A button in a column would be as wide as the panel.
  let button = button.map(|button| div().flex().pt_1().child(button));
  std::iter::once(note(t(cx, reason), cx).into_any_element())
    .chain(button.map(IntoElement::into_any_element))
    .collect()
}

/// Why the motherboard has no readings, when the user can do something about it.
fn missing_motherboard_reason(snapshot: &MetricsSnapshot) -> Option<Text> {
  match snapshot.optional_sensor_providers.motherboard_sensors? {
    ProviderAttemptOutcome::NotAnswered(MotherboardNotAnswered::ServiceUnavailable) => {
      Some(Text::SensorServiceMissing)
    }
    ProviderAttemptOutcome::NotAnswered(MotherboardNotAnswered::PawnIoUnavailable) => {
      Some(Text::PawnIoMissing)
    }
    _ => None,
  }
}

/// Only then can a program that holds the lock be the reason.
fn is_motherboard_access_failed(snapshot: &MetricsSnapshot) -> bool {
  matches!(
    snapshot.optional_sensor_providers.motherboard_sensors,
    Some(ProviderAttemptOutcome::NotAnswered(
      MotherboardNotAnswered::AccessFailed
    ))
  )
}

fn blocked_note(blocker: &MotherboardSensorBlocker, cx: &App) -> SharedString {
  match &blocker.program {
    Some(program) => message::motherboard_sensors_blocked_by(cx, program).into(),
    None => t(cx, Text::MotherboardSensorsBlocked).into(),
  }
}

impl Render for Sensors {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let panel =
      card(cx)
        .flex_grow_1()
        .gap_2()
        .child(panel_header(Panel::Sensors, None, cx));
    let Some(snapshot) = self.live.read(cx).latest.clone() else {
      return panel;
    };
    panel
      .children(self.cpu(&snapshot, cx))
      .children(self.thermal(&snapshot, cx))
      .child(self.motherboard(&snapshot, cx))
      .child(self.group(
        Group::Devices,
        None,
        || match &self.devices {
          Some(collection) => devices::body(collection, self.width, cx),
          None => vec![skeleton(18.)],
        },
        cx,
      ))
  }
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;
  use hardviz_core::event_bus::EventBus;

  use super::*;
  use crate::{backend::demo, monitoring::live::tests::snapshot, views::tests::launch};

  fn sensors(cx: &mut TestAppContext) -> Entity<Sensors> {
    launch(Settings::in_memory(), None, false, cx);
    let live = cx.new(|cx| Live::new(EventBus::new().subscribe(), cx));
    cx.new(|cx| Sensors::new(live, cx))
  }

  /// A machine without such sensors gets no empty group, but a reason why there is
  /// nothing is always shown.
  #[gpui::test]
  fn the_cpu_group_is_left_out_only_when_there_is_nothing_to_say(
    cx: &mut TestAppContext,
  ) {
    let sensors = sensors(cx);
    let is_shown = |sensors: &Sensors, cx: &Context<Sensors>| {
      sensors.cpu(&snapshot(Vec::new()), cx).is_some()
    };
    sensors.update(cx, |sensors, cx| {
      assert!(is_shown(sensors, cx), "not read yet");
      sensors.apply_cpu(Err("no service".into()), cx);
      assert!(is_shown(sensors, cx), "failed");
      sensors.apply_cpu(Ok(CpuTemperatures::default()), cx);
      assert!(!is_shown(sensors, cx), "nothing measured");

      for part in ["cores", "ccds"] {
        let mut cpu = demo::cpu_temperatures();
        cpu.forget_readings();
        if part == "cores" {
          cpu.ccds.clear();
        } else {
          cpu.cores.clear();
        }
        sensors.apply_cpu(Ok(cpu), cx);
        assert!(is_shown(sensors, cx), "only {part}, without a reading");
      }

      sensors.apply_cpu(Ok(CpuTemperatures::default()), cx);
      sensors.toggle(Group::Cpu, cx);
      assert!(is_shown(sensors, cx), "folded");
    });
  }

  #[gpui::test]
  fn a_failed_read_of_the_devices_is_not_an_empty_list(cx: &mut TestAppContext) {
    let sensors = sensors(cx);
    sensors.update(cx, |sensors, cx| {
      sensors.apply_devices(Err("broken".into()), cx);
      let devices = sensors.devices.as_ref().unwrap();
      assert_eq!(devices.enumeration, ExternalSensorDeviceEnumeration::Failed);
      sensors.apply_devices(Ok(demo::cooling_devices()), cx);
      assert_eq!(sensors.devices.as_ref().unwrap().devices.len(), 2);
    });
  }

  #[gpui::test]
  fn a_hidden_reading_does_not_come_back_as_a_current_one(cx: &mut TestAppContext) {
    let sensors = sensors(cx);
    sensors.update(cx, |sensors, cx| {
      sensors.set_visible(true, cx);
      sensors.apply_cpu(Ok(demo::cpu_temperatures()), cx);
      sensors.apply_devices(Ok(demo::cooling_devices()), cx);
      sensors.set_visible(false, cx);
      let cpu = sensors.cpu.as_ref().unwrap();
      assert!(!cpu.has_reading() && !cpu.cores.is_empty());
      assert!(sensors.devices.is_none());
    });
  }

  #[test]
  fn the_motherboard_says_what_is_missing() {
    let reason = |outcome| {
      let mut snapshot = std::sync::Arc::unwrap_or_clone(snapshot(Vec::new()));
      snapshot.optional_sensor_providers.motherboard_sensors = outcome;
      missing_motherboard_reason(&snapshot)
    };
    let not_answered = |reason| Some(ProviderAttemptOutcome::NotAnswered(reason));
    let service = not_answered(MotherboardNotAnswered::ServiceUnavailable);
    let pawn_io = not_answered(MotherboardNotAnswered::PawnIoUnavailable);
    assert_eq!(reason(service), Some(Text::SensorServiceMissing));
    assert_eq!(reason(pawn_io), Some(Text::PawnIoMissing));
    assert_eq!(reason(None), None);
  }

  #[gpui::test]
  fn a_fan_without_a_speed_does_not_show_a_zero(cx: &mut TestAppContext) {
    use FanSpeedStatus::{Active, Inactive, Invalid};

    launch(Settings::in_memory(), None, false, cx);
    let speed = |status, rpm| {
      let fan = MotherboardFanSpeed {
        name: "Fan".into(),
        rpm,
        status,
        source: "Chip".into(),
      };
      cx.read(|cx| fan_speed(&fan, cx))
    };
    assert_eq!(speed(Active, Some(900)), "900 RPM");
    assert_eq!(speed(Active, None), format::MISSING);
    assert_eq!(speed(Inactive, Some(0)), "Stopped");
    assert_eq!(speed(Invalid, Some(65_535)), "Invalid reading");
  }

  #[test]
  fn a_missing_component_is_named_even_when_the_read_succeeds() {
    let not_answered = |reason| Some(ProviderAttemptOutcome::NotAnswered(reason));
    let pawn_io = not_answered(CpuTemperatureNotAnswered::PawnIoUnavailable);
    let service = not_answered(CpuTemperatureNotAnswered::ServiceUnavailable);
    let unsupported = not_answered(CpuTemperatureNotAnswered::UnsupportedCpu);
    let reason = missing_cpu_reason;
    assert_eq!(reason(false, pawn_io), Some(Text::CpuPawnIoMissing));
    assert_eq!(reason(true, service), Some(Text::CpuSensorServiceMissing));
    assert_eq!(reason(true, None), Some(Text::CpuTemperaturesFailed));
    assert_eq!(reason(false, unsupported), None);
  }
}
