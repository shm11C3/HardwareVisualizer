//! Which SwitchBot meter the room temperature comes from.

use std::time::Duration;

use gpui::{
  Context, IntoElement, ParentElement, Render, Styled, Task, Window, div, prelude::*, px,
};
use gpui_component::{
  radio::{Radio, RadioGroup},
  switch::Switch,
};
use hardviz_core::providers::switchbot_meter::DiscoveredSensor;

use super::row;
use crate::{
  backend::Backend,
  saved::settings::Settings,
  text::{
    format,
    i18n::{Text, t},
  },
  ui::{label::label, parts::note},
};

const REFRESH: Duration = Duration::from_secs(1);

pub struct RoomSensor {
  /// The meters in range. Several in one room can differ by degrees, so the user
  /// picks one by its reading.
  heard: Vec<DiscoveredSensor>,
  is_visible: bool,
  polling: Option<Task<()>>,
}

impl RoomSensor {
  pub fn new(cx: &mut Context<Self>) -> Self {
    cx.observe_global::<Settings>(|this, cx| {
      this.sync(cx);
      cx.notify();
    })
    .detach();
    Self {
      heard: Vec::new(),
      is_visible: false,
      polling: None,
    }
  }

  pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
    self.is_visible = visible;
    self.sync(cx);
  }

  fn sync(&mut self, cx: &mut Context<Self>) {
    if !self.is_visible || !is_listening(cx) {
      self.polling = None;
    } else if self.polling.is_none() {
      self.polling = Some(cx.spawn(async move |this, cx| {
        while this.update(cx, Self::read).is_ok() {
          cx.background_executor().timer(REFRESH).await;
        }
      }));
    }
  }

  fn read(&mut self, cx: &mut Context<Self>) {
    let heard = Backend::get(cx).room_sensors();
    if self.heard != heard {
      self.heard = heard;
      cx.notify();
    }
  }
}

/// The meter is read together with the history, so there is nothing to choose from
/// while that is off or cannot be opened.
fn is_listening(cx: &gpui::App) -> bool {
  let core = &Settings::get(cx).values().core;
  core.environmental_sensors.switchbot_meter_enabled
    && core.hardware_archive.enabled
    && Backend::get(cx).has_archive()
}

impl Render for RoomSensor {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let values = Settings::get(cx).values();
    let unit = values.temperature_unit;
    let records_history = values.core.hardware_archive.enabled;
    let sensors = &values.core.environmental_sensors;
    let is_on = sensors.switchbot_meter_enabled;
    let chosen = sensors.chosen_device().map(str::to_owned);

    let switch = Switch::new("room-sensor")
      .accessibility_label(t(cx, Text::RoomSensor))
      .checked(is_on)
      .on_click(|enabled, _, cx| {
        let enabled = *enabled;
        Settings::update(cx, |values| values.set_room_sensor(enabled));
      });

    let choice = if !records_history {
      note(t(cx, Text::RoomSensorNeedsHistory), cx).into_any_element()
    } else if !Backend::get(cx).has_archive() {
      note(t(cx, Text::ArchiveUnavailable), cx).into_any_element()
    } else if self.heard.is_empty() {
      note(t(cx, Text::RoomSensorSearching), cx).into_any_element()
    } else {
      let ids: Vec<_> = self.heard.iter().map(|s| s.device_id.clone()).collect();
      let selected = ids.iter().position(|id| Some(id) == chosen.as_ref());
      let options = self.heard.iter().map(|sensor| {
        let id = &sensor.device_id;
        let short = id.get(id.len().saturating_sub(4)..).unwrap_or(id);
        let humidity = sensor
          .humidity_percent
          .map_or_else(|| format::MISSING.into(), |value| format!("{value:.0}"));
        let temperature = format::exact_temperature(sensor.temperature_celsius, unit);
        let label = format!("{short} — {temperature} / {humidity} %");
        Radio::new(id.clone()).label(label)
      });
      div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
          div()
            .text_size(px(14.))
            .child(label(t(cx, Text::RoomSensorDevice))),
        )
        .child(
          RadioGroup::vertical("room-sensor-device")
            .selected_index(selected)
            .children(options)
            .on_change(move |index, _, cx| {
              if let Some(id) = ids.get(*index) {
                Settings::update(cx, |values| {
                  values.core.environmental_sensors.switchbot_meter_device =
                    Some(id.clone());
                });
              }
            }),
        )
        .into_any_element()
    };

    row(Text::RoomSensor, Some(Text::RoomSensorHint), switch, cx).when(is_on, |row| {
      row.child(
        div()
          .flex()
          .flex_col()
          .w_full()
          .gap_2()
          .child(note(t(cx, Text::RoomSensorPlacement), cx))
          .child(note(t(cx, Text::RoomSensorRequirements), cx))
          .child(note(t(cx, Text::RoomSensorSeries), cx))
          .child(choice),
      )
    })
  }
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;

  use super::*;
  use crate::views::tests::launch;

  /// Listening for the meters takes power.
  #[gpui::test]
  fn the_meters_are_listed_only_while_someone_can_choose(cx: &mut TestAppContext) {
    launch(Settings::in_memory(), None, false, cx);
    let sensor = cx.new(RoomSensor::new);
    let is_polling = |cx: &mut TestAppContext| {
      cx.executor().run_until_parked();
      sensor.read_with(cx, |sensor, _| sensor.polling.is_some())
    };
    let show = |visible, cx: &mut TestAppContext| {
      sensor.update(cx, |sensor, cx| sensor.set_visible(visible, cx));
    };
    let turn = |on, cx: &mut TestAppContext| {
      cx.update(|cx| Settings::update(cx, |values| values.set_room_sensor(on)));
    };
    show(true, cx);
    assert!(!is_polling(cx), "turned off");
    turn(true, cx);
    assert!(is_polling(cx));
    assert!(sensor.read_with(cx, |sensor, _| !sensor.heard.is_empty()));
    show(false, cx);
    assert!(!is_polling(cx), "hidden");
    show(true, cx);
    assert!(is_polling(cx));
    turn(false, cx);
    assert!(!is_polling(cx), "turned off again");
  }
}
