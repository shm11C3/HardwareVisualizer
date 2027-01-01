//! How hot this PC normally runs, for each configuration of its hardware.

use chrono::NaiveDate;
use gpui::{
  App, Context, Div, FontWeight, IntoElement, ParentElement, Role, SharedString, Styled,
  div, prelude::*, px,
};
use hardviz_persistence::{
  baseline_period::BaselinePeriod,
  hardware_change::{HardwareChange, HardwareChangePart},
  period_temperature::{PeriodTemperature, PeriodTemperatures},
};

use super::{CoolingView, LOADS, comparison::load_name, dates, day, part_names};
use crate::{
  appearance::theme::Palette,
  backend::Cooling,
  saved::settings::{Settings, TemperatureUnit},
  text::{
    format,
    i18n::{Text, message, t},
  },
  ui::{
    label::{heading_label, named},
    parts::{note, numeric, pill, segmented, sideways},
  },
};

const NAME_WIDTH: f32 = 190.;
const CELL_WIDTH: f32 = 116.;
const CELL_MIN_WIDTH: f32 = 84.;

/// The average at one load, `None` where too little was recorded, and the minutes.
type Average = (Option<String>, u32);

struct Row {
  name: String,
  is_current: bool,
  days: String,
  has_expired_days: bool,
  /// `None` without readings from the room sensor.
  averages: Option<[Average; 4]>,
  /// The CPU is another one than in the row below.
  has_new_cpu: bool,
}

impl CoolingView {
  /// `None` until a day is recorded.
  pub(super) fn configurations(
    &self,
    cooling: &Cooling,
    cx: &mut Context<Self>,
  ) -> Option<Div> {
    let temperatures = &cooling.temperatures;
    let has_days = |period: &PeriodTemperature| period.dates.is_some();
    if cooling.has_no_temperature || !temperatures.periods.iter().any(has_days) {
      return None;
    }
    let source = temperatures.ambient_source.as_ref();
    let above_room = source.filter(|_| self.configurations_above_room);
    let unit = Settings::get(cx).values().temperature_unit;
    let changes = &cooling.changes.list;
    let rows = rows(temperatures, changes, above_room.is_some(), unit, cx);
    let about = match above_room {
      Some(source) => message::configurations_above_room(cx, source),
      None => t(cx, Text::ConfigurationsAverage).to_owned(),
    };
    let title = t(cx, Text::ConfigurationsTitle);
    let head = div()
      .flex()
      .flex_wrap()
      .items_center()
      .justify_between()
      .gap_2()
      .child(
        div()
          .text_size(px(14.))
          .font_weight(FontWeight::SEMIBOLD)
          .child(heading_label(title, 3)),
      )
      .when(source.is_some(), |head| {
        let labels = [Text::CpuTemperature, Text::CpuAboveRoom];
        head.child(segmented(
          "configurations-reading",
          labels.map(|label| t(cx, label).into()),
          usize::from(above_room.is_some()),
          cx.listener(|this, index: &usize, _, cx| {
            this.configurations_above_room = *index == 1;
            cx.notify();
          }),
        ))
      });
    let table = table(&rows, cx).id("configurations");
    let table = table.role(Role::Table).aria_label(title);
    Some(
      div()
        .flex()
        .flex_col()
        .gap_1()
        .pb_2()
        .child(head)
        .child(sideways(
          "configurations-scroll",
          &self.configurations_scroll,
          table,
        ))
        .child(note(about, cx)),
    )
  }
}

/// One for each configuration, the current one first.
fn rows(
  temperatures: &PeriodTemperatures,
  changes: &[HardwareChange],
  above_room: bool,
  unit: TemperatureUnit,
  cx: &App,
) -> Vec<Row> {
  let periods = &temperatures.periods;
  let newest_first = periods.iter().enumerate().rev();
  newest_first
    .map(|(index, period)| {
      let is_current = index + 1 == periods.len();
      let below = index.checked_sub(1).map(|index| periods[index].period);
      Row {
        name: name(period.period, changes, cx),
        is_current,
        days: days(period, is_current, cx),
        has_expired_days: period.has_expired_days,
        averages: if above_room {
          period.above_ambient.map(|bands| {
            bands.map(|band| {
              let value = band.delta_avg.filter(|_| band.is_comparable());
              let value = value.map(|celsius| difference(celsius, unit));
              (value, band.sample_minutes)
            })
          })
        } else {
          Some(period.bands.map(|band| {
            let value = band.temperature_avg.filter(|_| band.is_comparable());
            let value = value.map(|celsius| format::exact_temperature(celsius, unit));
            (value, band.sample_minutes)
          }))
        },
        has_new_cpu: below
          .is_some_and(|below| is_cpu_replaced(below, period.period, changes)),
      }
    })
    .collect()
}

fn name(period: BaselinePeriod, changes: &[HardwareChange], cx: &App) -> String {
  let Some(date) = period.change_date() else {
    let text = if changes.is_empty() {
      Text::ConfigurationThisPc
    } else {
      Text::ConfigurationBeforeChanges
    };
    return t(cx, text).to_owned();
  };
  let change = changes.iter().find(|change| change.date == date);
  change.map_or_else(|| day(date, cx), |change| part_names(change, cx))
}

fn days(period: &PeriodTemperature, is_current: bool, cx: &App) -> String {
  let Some((start, end)) = period.dates else {
    return t(cx, Text::ChangeNoDays).to_owned();
  };
  let span = if is_current {
    message::configuration_since(cx, day(start, cx))
  } else {
    dates(start, end, cx)
  };
  let recorded = message::recorded_days(cx, i64::from(period.recorded_days));
  format!("{span} · {recorded}")
}

/// Whether a change after the start of `older`, up to that of `newer`, names the CPU.
/// A configuration between them can be without a row.
fn is_cpu_replaced(
  older: BaselinePeriod,
  newer: BaselinePeriod,
  changes: &[HardwareChange],
) -> bool {
  let is_between = |date: NaiveDate| {
    older.change_date().is_none_or(|start| date > start)
      && newer.change_date().is_some_and(|start| date <= start)
  };
  changes.iter().any(|change| {
    is_between(change.date)
      && change
        .parts
        .iter()
        .any(|part| part == HardwareChangePart::Cpu)
  })
}

/// How far the CPU is above the room. It scales with the unit, but does not shift.
fn difference(celsius: f32, unit: TemperatureUnit) -> String {
  let value = match unit {
    TemperatureUnit::Celsius => celsius,
    TemperatureUnit::Fahrenheit => celsius * 9. / 5.,
  };
  format!("{value:.1} {}", format::unit_symbol(unit))
}

/// The average and the time it is made of, or how short that time was.
fn texts((value, minutes): &Average, cx: &App) -> (String, String) {
  let time = format::duration(i64::from(*minutes) * 60, cx);
  match value {
    Some(value) => (value.clone(), time),
    None => (
      format::MISSING.to_owned(),
      message::configuration_recorded(cx, time),
    ),
  }
}

fn table(rows: &[Row], cx: &App) -> Div {
  let palette = Palette::get(cx);
  let name = || div().flex_1().min_w(px(NAME_WIDTH)).pr_2();
  let cell = || {
    let cell = div().flex_shrink(1.).flex_basis(px(CELL_WIDTH));
    cell.min_w(px(CELL_MIN_WIDTH)).text_right()
  };
  let loads = LOADS.map(load_name);
  let header = div()
    .flex()
    .items_end()
    .py_1()
    .child(name().child(note(t(cx, Text::Configuration), cx)))
    .children(
      loads
        .map(|(load, usage)| cell().child(note(t(cx, load), cx)).child(note(usage, cx))),
    );
  let line = || div().border_t_1().border_color(palette.muted);
  let missing = t(cx, Text::ConfigurationNoRoom);
  let rows = rows.iter().enumerate().flat_map(|(index, row)| {
    let expired = row
      .has_expired_days
      .then(|| t(cx, Text::ConfigurationExpired));
    let averages = row.averages.as_ref();
    let averages =
      averages.map(|averages| averages.each_ref().map(|value| texts(value, cx)));
    let mut spoken = vec![row.name.clone()];
    spoken.extend(row.is_current.then(|| t(cx, Text::Now).to_owned()));
    spoken.push(row.days.clone());
    spoken.extend(expired.map(str::to_owned));
    match &averages {
      Some(averages) => spoken.extend(
        averages
          .iter()
          .zip(loads)
          .map(|((value, time), (load, _))| format!("{} {value} ({time})", t(cx, load))),
      ),
      None => spoken.push(missing.to_owned()),
    }
    let hue = if row.is_current {
      palette.temperature
    } else {
      palette.foreground
    };
    let shown = line()
      .id(SharedString::from(format!("configuration-{index}")))
      .role(Role::Row)
      .aria_label(spoken.join(", "))
      .flex()
      .items_center()
      .py_2()
      .child(
        name()
          .child(
            div()
              .flex()
              .flex_wrap()
              .items_center()
              .gap_2()
              .text_size(px(14.))
              .child(row.name.clone())
              .children(row.is_current.then(|| pill(t(cx, Text::Now), cx))),
          )
          .child(note(row.days.clone(), cx))
          .children(expired.map(|text| note(text, cx))),
      )
      .map(|shown| match averages {
        Some(averages) => shown.children(averages.map(|(value, time)| {
          cell()
            .child(
              numeric(value)
                .text_size(px(15.))
                .font_weight(FontWeight::BOLD)
                .text_color(hue),
            )
            .child(
              numeric(time)
                .text_size(px(11.))
                .text_color(palette.muted_foreground),
            )
        })),
        // Starts where the values would, which a narrow window shows without scrolling.
        None => shown.child(
          note(missing, cx)
            .flex_shrink(1.)
            .flex_basis(px(4. * CELL_WIDTH))
            .min_w(px(4. * CELL_MIN_WIDTH))
            .pl_4(),
        ),
      });
    let replaced = row.has_new_cpu.then(|| {
      line()
        .py_2()
        .child(note(t(cx, Text::ConfigurationNewCpu), cx))
    });
    [
      Some(named(shown).into_any_element()),
      replaced.map(IntoElement::into_any_element),
    ]
  });
  div()
    .flex()
    .flex_col()
    .min_w(px(NAME_WIDTH + 4. * CELL_MIN_WIDTH))
    .child(header)
    .children(rows.flatten())
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;
  use hardviz_persistence::{
    cooling_band_comparison::BandWindowSummary, hardware_change::HardwareChangeParts,
  };

  use super::*;
  use crate::{backend::demo, text::i18n::Language};

  fn with_app(cx: &mut TestAppContext, test: impl FnOnce(&App)) {
    cx.update(|cx| {
      crate::prepare(Settings::in_memory(), cx);
      Settings::update(cx, |values| values.language = Some(Language::En));
      test(cx);
    });
  }

  fn date(text: &str) -> NaiveDate {
    text.parse().unwrap()
  }

  fn change(text: &str, part: HardwareChangePart) -> HardwareChange {
    let parts = HardwareChangeParts::new([part]).unwrap();
    HardwareChange::new(date(text), parts, None)
  }

  fn period(change: Option<&str>, days: Option<(&str, &str)>) -> PeriodTemperature {
    PeriodTemperature {
      period: change.map_or(BaselinePeriod::FromHistoryStart, |change| {
        BaselinePeriod::AfterChange(date(change))
      }),
      dates: days.map(|(start, end)| (date(start), date(end))),
      recorded_days: u32::from(days.is_some()),
      has_expired_days: false,
      bands: [BandWindowSummary::default(); 4],
      above_ambient: None,
    }
  }

  fn rows_of(
    periods: Vec<PeriodTemperature>,
    changes: &[HardwareChange],
    cx: &App,
  ) -> Vec<Row> {
    let temperatures = PeriodTemperatures {
      ambient_source: None,
      periods,
    };
    rows(&temperatures, changes, false, TemperatureUnit::Celsius, cx)
  }

  #[gpui::test]
  fn a_pc_without_a_change_has_one_row(cx: &mut TestAppContext) {
    with_app(cx, |cx| {
      let days = Some(("2026-12-18", "2026-12-18"));
      let rows = rows_of(vec![period(None, days)], &[], cx);
      assert_eq!(rows.len(), 1);
      assert_eq!(rows[0].name, "This PC");
      assert_eq!(rows[0].days, "since 2026-12-18 · 1 recorded day");
      assert!(rows[0].is_current && !rows[0].has_new_cpu);
    });
  }

  #[gpui::test]
  fn the_current_configuration_has_a_row_before_its_first_day(cx: &mut TestAppContext) {
    with_app(cx, |cx| {
      let changes = [change("2026-10-10", HardwareChangePart::Cooler)];
      let periods = vec![
        period(None, Some(("2026-10-01", "2026-10-09"))),
        period(Some("2026-10-10"), None),
      ];
      let rows = rows_of(periods, &changes, cx);
      let texts = rows
        .iter()
        .map(|row| (row.name.as_str(), row.days.as_str()));
      let expected = [
        ("CPU cooler", "no recorded days"),
        (
          "Before the first change",
          "2026-10-01 – 2026-10-09 · 1 recorded day",
        ),
      ];
      assert_eq!(texts.collect::<Vec<_>>(), expected);
    });
  }

  #[gpui::test]
  fn a_replaced_cpu_divides_the_rows(cx: &mut TestAppContext) {
    with_app(cx, |cx| {
      let days = Some(("2026-10-01", "2026-10-01"));
      let changes = [
        change("2026-09-01", HardwareChangePart::Fan),
        change("2026-10-05", HardwareChangePart::Cpu),
        change("2026-10-06", HardwareChangePart::Cooler),
      ];
      let divides = |starts: &[Option<&str>]| -> Vec<bool> {
        let periods = starts.iter().map(|start| period(*start, days)).collect();
        let rows = rows_of(periods, &changes, cx);
        rows.iter().map(|row| row.has_new_cpu).collect()
      };
      let (fans, cpu, cooler) = ("2026-09-01", "2026-10-05", "2026-10-06");
      let all = [None, Some(fans), Some(cpu), Some(cooler)];
      assert_eq!(divides(&all), [false, true, false, false]);
      // Nothing was recorded with the new CPU before the cooler.
      let without = [None, Some(fans), Some(cooler)];
      assert_eq!(divides(&without), [true, false, false]);
    });
  }

  #[gpui::test]
  fn too_short_a_time_shows_no_average(cx: &mut TestAppContext) {
    with_app(cx, |cx| {
      let cooling = demo::cooling();
      let changes = &cooling.changes.list;
      let shown = |above_room, unit| {
        let rows = rows(&cooling.temperatures, changes, above_room, unit, cx);
        let texts = |row: &Row| {
          let averages = row.averages.as_ref()?;
          Some([0, 3].map(|index: usize| texts(&averages[index], cx)))
        };
        rows.iter().map(texts).collect::<Vec<_>>()
      };
      let text = |value: &str, time: &str| (value.to_owned(), time.to_owned());

      let celsius = shown(false, TemperatureUnit::Celsius);
      let now = [text("40.7 °C", "412h 00m"), text("71.8 °C", "19h 00m")];
      assert_eq!(celsius[0], Some(now));
      let first = [text("43.6 °C", "371h 30m"), text("—", "22m recorded")];
      assert_eq!(celsius[2], Some(first));

      // A difference scales, but is not shifted. The first row had no room sensor.
      let above = shown(true, TemperatureUnit::Fahrenheit);
      assert_eq!(above[0].as_ref().unwrap()[0].0, "32.0 °F");
      assert_eq!(above[2], None);
    });
  }
}
