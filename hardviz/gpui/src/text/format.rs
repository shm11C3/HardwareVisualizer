//! How numbers are written on screen.

use gpui::App;

use crate::{saved::settings::TemperatureUnit, text::i18n::message};

/// Shown where a reading does not exist. A missing reading is never `0`.
pub const MISSING: &str = "—";

pub fn percent(value: Option<f32>) -> String {
  value.map_or_else(|| MISSING.into(), |value| format!("{}%", tenths(value)))
}

/// Whole numbers without decimals, everything else with one, as the existing
/// process table does.
fn tenths(value: f32) -> String {
  let rounded = (value * 10.).round() / 10.;
  if rounded.fract() == 0. {
    format!("{rounded:.0}")
  } else {
    format!("{rounded:.1}")
  }
}

/// A share from 0 to 1. Only a complete one is 100%, and only nothing is 0%.
pub fn share(share: f32) -> String {
  match share * 100. {
    percent if percent > 0. && percent < 1. => "<1%".into(),
    percent => format!("{:.0}%", percent.floor()),
  }
}

pub fn temperature_value(celsius: f32, unit: TemperatureUnit) -> f32 {
  match unit {
    TemperatureUnit::Celsius => celsius,
    TemperatureUnit::Fahrenheit => celsius * 9. / 5. + 32.,
  }
}

pub fn unit_symbol(unit: TemperatureUnit) -> &'static str {
  match unit {
    TemperatureUnit::Celsius => "°C",
    TemperatureUnit::Fahrenheit => "°F",
  }
}

pub fn temperature(celsius: Option<f32>, unit: TemperatureUnit) -> String {
  celsius.map_or_else(
    || MISSING.into(),
    |celsius| {
      format!(
        "{:.0}{}",
        temperature_value(celsius, unit),
        unit_symbol(unit)
      )
    },
  )
}

/// With its tenths, for readings that are compared with each other.
pub fn exact_temperature(celsius: f32, unit: TemperatureUnit) -> String {
  let value = temperature_value(celsius, unit);
  format!("{value:.1} {}", unit_symbol(unit))
}

/// A difference between two temperatures, which scales but does not shift.
pub fn temperature_difference(celsius: f32, unit: TemperatureUnit) -> String {
  let value = match unit {
    TemperatureUnit::Celsius => celsius,
    TemperatureUnit::Fahrenheit => celsius * 9. / 5.,
  };
  format!("{value:+.1}{}", unit_symbol(unit))
}

/// Process memory, in the unit that keeps the number short.
pub fn mebibytes(value: f32) -> String {
  if value >= 1024. {
    format!("{:.1} GB", value / 1024.)
  } else {
    format!("{value:.0} MB")
  }
}

/// A file, in the unit that keeps the number short.
pub fn file_size(bytes: u64) -> String {
  let mut size = bytes as f64;
  let mut unit = "B";
  for larger in ["KB", "MB", "GB"] {
    if size < 1024. {
      break;
    }
    size /= 1024.;
    unit = larger;
  }
  format!("{} {unit}", tenths(size as f32))
}

/// In decimal units, which drive makers state sizes in.
pub fn drive_size(bytes: f64) -> String {
  // Anything that would round to 1000 is written in the larger unit.
  if bytes >= 999.5e9 {
    format!("{:.1} TB", bytes / 1e12)
  } else if bytes >= 999.5e6 {
    format!("{:.0} GB", bytes / 1e9)
  } else {
    format!("{:.0} MB", bytes / 1e6)
  }
}

pub fn gibibytes(bytes: u64) -> f32 {
  bytes as f32 / (1024. * 1024. * 1024.)
}

/// Link speeds use decimal units.
pub fn link_speed(bits_per_second: u64) -> String {
  let megabits = bits_per_second as f64 / 1e6;
  if megabits >= 1000. {
    format!("{} Gb/s", tenths((megabits / 1000.) as f32))
  } else {
    format!("{megabits:.0} Mb/s")
  }
}

pub fn duration(seconds: i64, cx: &App) -> String {
  let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
  if hours > 0 {
    message::duration_hours(cx, hours, format!("{minutes:02}"))
  } else if minutes > 0 {
    message::duration_minutes(cx, minutes)
  } else {
    message::duration_seconds(cx, seconds)
  }
}

pub fn megahertz(value: Option<f32>) -> String {
  value.map_or_else(|| MISSING.to_owned(), |clock| format!("{clock:.0} MHz"))
}

pub fn watts(value: Option<f32>) -> String {
  value.map_or_else(|| MISSING.to_owned(), |watts| format!("{watts:.1} W"))
}

/// Drop the vendor words from an adapter name, as the existing GPU pills do.
pub fn short_gpu_name(name: &str) -> &str {
  [
    "NVIDIA GeForce ",
    "NVIDIA ",
    "AMD Radeon ",
    "AMD ",
    "Intel(R) ",
  ]
  .iter()
  .find_map(|prefix| name.strip_prefix(prefix))
  .unwrap_or(name)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{
    insights::history::Period, saved::settings::Settings, text::i18n::Language,
  };

  #[test]
  fn a_missing_reading_is_not_zero() {
    assert_eq!(percent(None), MISSING);
    assert_eq!(watts(None), MISSING);
    assert_eq!(watts(Some(0.)), "0.0 W");
    assert_eq!(temperature(None, TemperatureUnit::Celsius), MISSING);
    assert_eq!(percent(Some(0.)), "0%");
  }

  #[test]
  fn a_share_is_complete_or_empty_only_when_it_is() {
    let shares = [0., 0.004, 0.5, 0.999, 1.].map(share);
    assert_eq!(shares, ["0%", "<1%", "50%", "99%", "100%"]);
  }

  #[test]
  fn percent_drops_a_zero_decimal() {
    assert_eq!(percent(Some(12.)), "12%");
    assert_eq!(percent(Some(3.24)), "3.2%");
    assert_eq!(percent(Some(99.96)), "100%");
  }

  #[test]
  fn a_difference_scales_without_the_offset() {
    assert_eq!(temperature(Some(50.), TemperatureUnit::Fahrenheit), "122°F");
    assert_eq!(
      temperature_difference(5., TemperatureUnit::Fahrenheit),
      "+9.0°F"
    );
  }

  #[test]
  fn an_exact_temperature_keeps_its_tenths() {
    assert_eq!(
      exact_temperature(24.96, TemperatureUnit::Celsius),
      "25.0 °C"
    );
    assert_eq!(
      exact_temperature(24.5, TemperatureUnit::Fahrenheit),
      "76.1 °F"
    );
  }

  #[test]
  fn units_step_up() {
    assert_eq!(mebibytes(900.4), "900 MB");
    assert_eq!(mebibytes(2048.), "2.0 GB");
    assert_eq!(drive_size(4e8), "400 MB");
    assert_eq!(drive_size(999.4e9), "999 GB");
    assert_eq!(drive_size(999.99e9), "1.0 TB");
    assert_eq!(drive_size(1.92e12), "1.9 TB");
    assert_eq!(link_speed(2_500_000_000), "2.5 Gb/s");
    assert_eq!(link_speed(866_000_000), "866 Mb/s");
    assert_eq!(file_size(1_023), "1023 B");
    assert_eq!(file_size(1_024), "1 KB");
    assert_eq!(file_size(5 << 29), "2.5 GB");
    assert_eq!(file_size(3 << 40), "3072 GB");
    assert_eq!(gibibytes(3 << 29), 1.5);
  }

  #[gpui::test]
  fn a_duration_is_in_the_chosen_language(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
      cx.set_global(Settings::in_memory());
      let mut durations = |language| {
        Settings::update(cx, |values| values.language = Some(language));
        [59, 60, 3_660].map(|seconds| duration(seconds, cx))
      };
      assert_eq!(durations(Language::En), ["59s", "1m", "1h 01m"]);
      assert_eq!(durations(Language::Ja), ["59秒", "1分", "1時間01分"]);
      assert_eq!(durations(Language::Ru), ["59 с", "1 мин", "1 ч 01 мин"]);

      let mut periods = |language| {
        Settings::update(cx, |values| values.language = Some(language));
        [Period::TenMinutes, Period::Day, Period::Week, Period::Year]
          .map(|period| period.name(cx))
      };
      assert_eq!(periods(Language::En), ["10m", "24h", "7d", "1y"]);
      assert_eq!(periods(Language::Ja), ["10分", "24時間", "7日", "1年"]);
      assert_eq!(periods(Language::Ru), ["10 мин", "24 ч", "7 дн.", "1 г."]);
    });
  }

  #[test]
  fn gpu_names_lose_only_a_known_prefix() {
    assert_eq!(short_gpu_name("NVIDIA GeForce RTX 5080"), "RTX 5080");
    assert_eq!(short_gpu_name("Arc A770"), "Arc A770");
  }
}
