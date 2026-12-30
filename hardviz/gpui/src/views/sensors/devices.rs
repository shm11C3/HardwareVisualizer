//! Coolers and power supplies on USB. Their readings belong to the device and
//! never count as the motherboard's or as power draw.

use gpui::{
  AnyElement, App, Div, FontWeight, IntoElement, ParentElement, SharedString, Styled,
  div, prelude::*, px,
};
use hardviz_core::models::{
  ExternalSensorChannelRole as Role, ExternalSensorDevice,
  ExternalSensorDeviceAvailability, ExternalSensorDeviceCollection,
  ExternalSensorDeviceEnumeration, ExternalSensorDeviceUnavailableReason as Unavailable,
  ExternalSensorQuantity as Quantity, ExternalSensorQuantityKind as QuantityKind,
  ExternalSensorValue, Rail, SensorSupport,
};

use super::{ROW_WIDTH, rows};
use crate::{
  format,
  i18n::{Text, t},
  settings::{Settings, TemperatureUnit},
  theme::Palette,
  ui::parts::{note, numeric, pill},
};

/// Everything but the rails, in the order it is shown.
const CHANNELS: [(Role, Text); 7] = [
  (Role::Coolant, Text::CoolantTemperature),
  (Role::PsuVrm, Text::PsuVrmTemperature),
  (Role::PsuCase, Text::PsuCaseTemperature),
  (Role::Fan, Text::DeviceFan),
  (Role::Pump, Text::DevicePump),
  (Role::AcInput, Text::AcInputVoltage),
  (Role::TotalOutput, Text::PsuTotalOutput),
];
const RAILS: [(Rail, &str); 3] = [
  (Rail::Plus12V, "+12 V"),
  (Rail::Plus5V, "+5 V"),
  (Rail::Plus3V3, "+3.3 V"),
];
const RAIL_QUANTITIES: [(QuantityKind, Text); 3] = [
  (QuantityKind::Voltage, Text::RailVoltage),
  (QuantityKind::Current, Text::RailCurrent),
  (QuantityKind::Power, Text::RailPower),
];
/// Keeps the columns next to their rail on a wide screen.
const RAILS_WIDTH: f32 = 450.;

pub fn body(
  collection: &ExternalSensorDeviceCollection,
  width: f32,
  cx: &App,
) -> Vec<AnyElement> {
  let message = |text| note(t(cx, text), cx).into_any_element();
  if collection.platform_support == SensorSupport::Unsupported {
    return vec![message(Text::DevicesUnsupported)];
  }
  let incomplete = match collection.enumeration {
    ExternalSensorDeviceEnumeration::Failed => {
      return vec![message(Text::DevicesFailed)];
    }
    // Then it cannot say that nothing is connected.
    ExternalSensorDeviceEnumeration::Partial => Some(message(Text::DevicesIncomplete)),
    ExternalSensorDeviceEnumeration::Complete => collection
      .devices
      .is_empty()
      .then(|| message(Text::NoDevices)),
  };
  let devices = &collection.devices;
  incomplete
    .into_iter()
    .chain(devices.iter().enumerate().map(|(index, item)| {
      device(item, title(devices, index), width, cx).into_any_element()
    }))
    .collect()
}

/// Numbers devices of the same name. The number can change when one is unplugged,
/// so nothing may refer to it.
fn title(devices: &[ExternalSensorDevice], index: usize) -> String {
  let name = &devices[index].display_name;
  let same = |devices: &[ExternalSensorDevice]| {
    devices
      .iter()
      .filter(|device| device.display_name == *name)
      .count()
  };
  if same(devices) < 2 {
    return name.clone();
  }
  let before = devices.iter().take(index);
  let number = before.filter(|device| device.display_name == *name).count() + 1;
  format!("{name} #{number}")
}

fn device(device: &ExternalSensorDevice, title: String, width: f32, cx: &App) -> Div {
  let unit = Settings::get(cx).values().temperature_unit;
  let reason = match device.availability {
    ExternalSensorDeviceAvailability::Available => None,
    ExternalSensorDeviceAvailability::Unavailable { reason } => Some(match reason {
      Unavailable::EndpointNotQualified => Text::DeviceNotQualified,
      Unavailable::AwaitingFreshReadings => Text::DeviceAwaitingReadings,
      Unavailable::NotResponding => Text::DeviceNotResponding,
      Unavailable::NoUsableReadings => Text::DeviceNoReadings,
    }),
  };
  let channels: Vec<_> = CHANNELS
    .iter()
    .filter_map(|(role, name)| {
      let channel = device.channels().iter().find(|c| c.role == *role)?;
      Some((t(cx, *name).into(), value(&channel.quantity, unit, cx)))
    })
    .collect();
  div()
    .flex()
    .flex_col()
    .pt_1()
    .pb_2()
    .child(
      div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .text_size(px(13.))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(pill(device.source.clone(), cx).text_size(px(10.))),
    )
    .children(reason.map(|reason| note(t(cx, reason), cx).pt_1()))
    .when(!channels.is_empty(), |device| {
      device.child(rows(channels, width, ROW_WIDTH, cx))
    })
    .children(rails(device, unit, cx))
}

fn rails(device: &ExternalSensorDevice, unit: TemperatureUnit, cx: &App) -> Option<Div> {
  let palette = Palette::get(cx);
  let row = |name: SharedString| {
    div()
      .flex()
      .gap_2()
      .py(px(6.))
      .border_b_1()
      .border_color(palette.muted_foreground.opacity(0.2))
      .child(
        div()
          .flex_1()
          .min_w_0()
          .truncate()
          .text_color(palette.muted_foreground)
          .child(name),
      )
  };
  let lines: Vec<_> = RAILS
    .iter()
    .filter_map(|(rail, name)| {
      let of_rail = || {
        let channels = device.channels().iter();
        channels.filter(|channel| channel.role == Role::RailOutput(*rail))
      };
      of_rail().next()?;
      let values = RAIL_QUANTITIES.map(|(kind, _)| {
        let channel = of_rail().find(|channel| channel.quantity.kind() == kind);
        let text = channel.map_or_else(
          || format::MISSING.into(),
          |channel| value(&channel.quantity, unit, cx),
        );
        numeric(text).flex_1().text_right()
      });
      Some(row((*name).into()).children(values))
    })
    .collect();
  if lines.is_empty() {
    return None;
  }
  let names = RAIL_QUANTITIES.map(|(_, name)| {
    div()
      .flex_1()
      .min_w_0()
      .truncate()
      .text_right()
      .text_color(palette.muted_foreground)
      .child(t(cx, name))
  });
  Some(
    div()
      .flex()
      .flex_col()
      .max_w(px(RAILS_WIDTH))
      .text_size(px(13.))
      .child(
        row(t(cx, Text::Rail).into())
          .text_size(px(12.))
          .children(names),
      )
      .children(lines),
  )
}

fn value(quantity: &Quantity, unit: TemperatureUnit, cx: &App) -> SharedString {
  let known = |value: &ExternalSensorValue<f32>| match value {
    ExternalSensorValue::Reading(value) => Some(*value),
    ExternalSensorValue::Unavailable => None,
  };
  let text = match quantity {
    Quantity::Temperature(value) => {
      known(value).map(|celsius| format::exact_temperature(celsius, unit))
    }
    Quantity::RotationalSpeed(ExternalSensorValue::Reading(0)) => {
      Some(t(cx, Text::FanStopped).into())
    }
    Quantity::RotationalSpeed(ExternalSensorValue::Reading(rpm)) => {
      Some(format!("{rpm} RPM"))
    }
    Quantity::RotationalSpeed(ExternalSensorValue::Unavailable) => None,
    Quantity::Voltage(value) => known(value).map(|volts| format!("{volts:.2} V")),
    Quantity::Current(value) => known(value).map(|amperes| format!("{amperes:.2} A")),
    Quantity::Power(value) => Some(format::watts(known(value))),
  };
  text.unwrap_or_else(|| format::MISSING.into()).into()
}

#[cfg(test)]
mod tests {
  use super::*;
  use hardviz_core::models::{
    ExternalSensorDeviceKey, ExternalSensorDeviceKind, ExternalSensorDeviceProviderKind,
  };

  #[test]
  fn only_devices_of_the_same_name_are_numbered() {
    let devices = ["Kraken", "HX750i", "HX750i"].map(|name| {
      ExternalSensorDevice::new(
        ExternalSensorDeviceKey::new(name),
        ExternalSensorDeviceProviderKind::LinuxCorsairPsuHwmon,
        ExternalSensorDeviceKind::PowerSupply,
        name,
        "test",
        ExternalSensorDeviceAvailability::Available,
        [],
      )
      .unwrap()
    });
    let titles = [0, 1, 2].map(|index| title(&devices, index));
    assert_eq!(titles, ["Kraken", "HX750i #1", "HX750i #2"]);
  }
}
