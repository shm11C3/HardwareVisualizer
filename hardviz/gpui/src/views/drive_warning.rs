//! What a drive warns about, in the language and unit of the user.

use gpui::App;
use hardviz_core::storage_health::StorageWarningReason;

use crate::{
  saved::settings::Settings,
  text::{
    format,
    i18n::{Text, message, t},
  },
};

/// `stored` is a reason as a Storage Health Record has it. One that this version
/// does not know is shown as it was stored.
pub fn warning_text(stored: &str, cx: &App) -> String {
  let Ok(reason) = stored.parse() else {
    return stored.to_owned();
  };
  let celsius = |celsius: f32| {
    let unit = Settings::get(cx).values().temperature_unit;
    format::temperature(Some(celsius), unit)
  };
  let percent = |percent: f32| format!("{percent:.0}");
  match reason {
    StorageWarningReason::SmartFailed => t(cx, Text::DriveSmartFailed).into(),
    StorageWarningReason::TemperatureCritical(value) => {
      message::drive_temperature_critical(cx, celsius(value))
    }
    StorageWarningReason::TemperatureElevated(value) => {
      message::drive_temperature_elevated(cx, celsius(value))
    }
    StorageWarningReason::WearCritical(value) => {
      message::drive_wear_critical(cx, percent(value))
    }
    StorageWarningReason::WearHigh(value) => message::drive_wear_high(cx, percent(value)),
    StorageWarningReason::SpareCritical(value) => {
      message::drive_spare_critical(cx, percent(value))
    }
    StorageWarningReason::SpareLow(value) => message::drive_spare_low(cx, percent(value)),
    StorageWarningReason::ReallocatedSectors => {
      t(cx, Text::DriveReallocatedSectors).into()
    }
    StorageWarningReason::PendingSectors => t(cx, Text::DrivePendingSectors).into(),
    StorageWarningReason::UncorrectableSectors => {
      t(cx, Text::DriveUncorrectableSectors).into()
    }
    StorageWarningReason::MediaErrors => t(cx, Text::DriveMediaErrors).into(),
  }
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;

  use super::*;
  use crate::{saved::settings::TemperatureUnit, text::i18n::Language};

  #[gpui::test]
  fn a_reason_is_told_in_the_language_and_unit_of_the_user(cx: &mut TestAppContext) {
    cx.update(|cx| {
      cx.set_global(Settings::in_memory());
      Settings::update(cx, |values| {
        values.language = Some(Language::Ja);
        values.temperature_unit = TemperatureUnit::Fahrenheit;
      });
      for (stored, shown) in [
        (
          "Temperature is critical (75°C)",
          "温度が危険な高さです（167°F）",
        ),
        (
          "NVMe percentage used is high (83%)",
          "消耗率が高くなっています（83%）",
        ),
        ("NVMe media errors are present", "メディアエラーがあります"),
        // Written by a later version.
        ("Something new", "Something new"),
      ] {
        assert_eq!(warning_text(stored, cx), shown);
      }
    });
  }
}
