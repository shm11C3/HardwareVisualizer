//! The recorded hardware changes, and what each of them did.

use std::array;

use chrono::NaiveDate;
use gpui::{
  AnyElement, App, Context, Div, FontWeight, IntoElement, ParentElement, Role,
  SharedString, Styled, div, prelude::*, px,
};
use gpui_component::{Sizable, button::Button};
use hardviz_persistence::{
  cooling_band_comparison::COOLING_BAND_COMPARISON_MINIMUM_SAMPLE_MINUTES,
  cooling_covariate_comparison::COOLING_COVARIATE_COMPARISON_MINIMUM_PAIRED_MINUTES,
  hardware_change::{HardwareChange, HardwareChangePart},
  hardware_change_comparison::{
    ChangeAmbientReading, ChangeBandDeltaComparison, ChangeBandMetricComparison,
    ChangeBeforeFans, ChangeBeforeReadings, ChangeComparisonState, ChangeFans,
    ChangePower, ChangeWindow, HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS,
    MetricWindowSummary,
  },
};

use super::{
  CoolingView, LOADS, Subject, comparison::load_name, dates, day, open_change,
  part_names, when,
};
use crate::{
  appearance::theme::Palette,
  backend::Cooling,
  saved::settings::{Settings, TemperatureUnit},
  text::{
    format,
    i18n::{Text, message, t},
  },
  ui::{
    icon::{Icon, icon},
    label::named,
    parts::{card, expander, heading, note, numeric, sideways},
  },
};

const NAME_WIDTH: f32 = 140.;
const CELL_WIDTH: f32 = 84.;

/// Which change shows what it did.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) enum OpenChange {
  #[default]
  Latest,
  One(NaiveDate),
  Nothing,
}

/// One reading, at each load.
struct Reading {
  name: String,
  /// Under the name.
  source: Option<String>,
  cells: [Cell; 4],
}

#[derive(Debug, Clone, PartialEq)]
enum Cell {
  /// Before, after and the difference.
  Compared([String; 3]),
  /// The minutes recorded on each side, if that is what is missing.
  Withheld(Option<(u32, u32)>),
  /// The value before the change, while the days after it are collected.
  Before(String),
  /// The minutes recorded before the change, too few to show a value.
  TooFewBefore(u32),
}

impl CoolingView {
  /// Every change, also those from before the chart, and where one is recorded.
  pub(super) fn changes(&self, cooling: &Cooling, cx: &mut Context<Self>) -> Div {
    let palette = Palette::get(cx);
    let changes = &cooling.changes;
    let open = match self.open_change {
      OpenChange::Latest => changes.list.last().map(|change| change.date),
      OpenChange::One(date) => Some(date),
      OpenChange::Nothing => None,
    };
    let rows: Vec<_> = changes
      .list
      .iter()
      .rev()
      .map(|change| {
        let is_open = open == Some(change.date);
        div()
          .flex()
          .flex_col()
          .border_t_1()
          .border_color(palette.muted)
          .child(self.change_title(cooling, change, is_open, cx))
          .when(is_open, |row| {
            row.children(self.change_effect(cooling, change, cx))
          })
      })
      .collect();
    card(cx)
      .flex_none()
      .gap_2()
      .child(
        div()
          .flex()
          .flex_wrap()
          .items_center()
          .justify_between()
          .gap_2()
          .child(heading(
            Icon::Wrench,
            palette.primary,
            t(cx, Text::HardwareChanges),
            cx,
          ))
          .child(
            Button::new("record-change")
              .outline()
              .small()
              .label(t(cx, Text::ChangeRecord))
              .on_click(open_change(changes, Subject::New, cx)),
          ),
      )
      .children(self.configurations(cooling, cx))
      .when(rows.is_empty(), |card| {
        card.child(note(t(cx, Text::HardwareChangesNone), cx))
      })
      .children(rows)
  }

  fn change_title(
    &self,
    cooling: &Cooling,
    change: &HardwareChange,
    is_open: bool,
    cx: &mut Context<Self>,
  ) -> Div {
    let palette = Palette::get(cx);
    let date = when(change, cx);
    let names = part_names(change, cx);
    let edit = Button::new(SharedString::from(format!("edit-change-{date}")))
      .outline()
      .small()
      .label(t(cx, Text::Edit))
      .accessibility_label(format!("{}: {date}", t(cx, Text::Edit)))
      .on_click(open_change(
        &cooling.changes,
        Subject::Edit(change.clone()),
        cx,
      ));
    let next = if is_open {
      OpenChange::Nothing
    } else {
      OpenChange::One(change.date)
    };
    let view = cx.weak_entity();
    let caret = if is_open {
      Icon::CaretUp
    } else {
      Icon::CaretDown
    };
    let title = div()
      .id(SharedString::from(format!("change-{date}")))
      .role(Role::Button)
      // The marks on the chart have the date and the parts as their name.
      .aria_label(format!("{}: {date}, {names}", t(cx, Text::ChangeEffect)))
      .tab_index(0)
      .flex()
      .flex_1()
      .min_w_0()
      .items_center()
      .gap_3()
      .px_2()
      .py_2()
      .rounded(px(8.))
      .cursor_pointer()
      .hover(|style| style.bg(palette.muted.opacity(0.5)))
      .focus_visible(|style| style.bg(palette.muted))
      .child(icon(caret, px(12.), palette.muted_foreground))
      .child(named(numeric(date).flex_none()))
      .child(
        div()
          .flex_1()
          .min_w_0()
          .child(names)
          .children(change.note.clone().map(|text| note(text, cx))),
      );
    div()
      .flex()
      .items_center()
      .gap_2()
      .py_1()
      .text_size(px(14.))
      .child(expander(title, is_open, move |_, cx| {
        let _ = view.update(cx, |this, cx| {
          this.open_change = next;
          cx.notify();
        });
      }))
      .child(edit)
  }

  /// The days just before the change against the days just after it.
  fn change_effect(
    &self,
    cooling: &Cooling,
    change: &HardwareChange,
    cx: &App,
  ) -> Option<Div> {
    let mut comparisons = cooling.comparisons.iter();
    let comparison = comparisons.find(|entry| entry.change_date == change.date)?;
    let body = div().flex().flex_col().gap_1().pl_8().pb_3();
    let (before, after) = match &comparison.state {
      ChangeComparisonState::EvidenceExpired => {
        return Some(body.child(note(t(cx, Text::ChangeExpired), cx)));
      }
      ChangeComparisonState::Collecting { before, after, .. }
      | ChangeComparisonState::Compared { before, after, .. } => (before, after),
    };
    let line = |name, side| format!("{}: {}", t(cx, name), window(side, cx));
    let body = body.child(
      div()
        .flex()
        .flex_wrap()
        .gap_x_5()
        .child(note(line(Text::ChangeBefore, before), cx))
        .child(note(line(Text::ChangeAfter, after), cx)),
    );
    let has_new_cpu = change
      .parts
      .iter()
      .any(|part| part == HardwareChangePart::Cpu);
    let unit = Settings::get(cx).values().temperature_unit;
    let (body, readings, mut notes) = match &comparison.state {
      ChangeComparisonState::Collecting {
        before_readings, ..
      } => {
        let required = HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS;
        let progress = message::change_collecting(cx, after.recorded_days, required);
        let body = body.child(note(progress, cx));
        if before.dates.is_none() {
          return Some(body);
        }
        (
          body.child(note(t(cx, Text::ChangeBeforeOnly), cx)),
          readings_before(before_readings, has_new_cpu, unit, cx),
          remarks_before(before_readings, has_new_cpu, cx),
        )
      }
      state => (
        body,
        readings(state, has_new_cpu, unit, cx),
        remarks(state, has_new_cpu, cx),
      ),
    };
    let has = |test: fn(&Cell) -> bool| {
      let mut cells = readings.iter().flat_map(|reading| &reading.cells);
      cells.any(test)
    };
    let minutes = COOLING_BAND_COMPARISON_MINIMUM_SAMPLE_MINUTES;
    if has(|cell| matches!(cell, Cell::TooFewBefore(_))) {
      notes.push(message::change_before_withheld(cx, minutes));
    }
    if has(|cell| matches!(cell, Cell::Withheld(_))) {
      let paired = COOLING_COVARIATE_COMPARISON_MINIMUM_PAIRED_MINUTES;
      notes.push(message::change_withheld(cx, minutes, paired));
    }
    // Below the width of the table the rest is reached sideways.
    let table = table(&readings, cx)
      .id("change-effect-table")
      .role(Role::Table)
      .aria_label(t(cx, Text::ChangeEffect));
    let table = sideways("change-effect", &self.change_scroll, table);
    let notes = notes.into_iter().map(|text| note(text, cx));
    Some(body.child(table).children(notes))
  }
}

/// The recorded days of one side, and why there are fewer than usual.
fn window(window: &ChangeWindow, cx: &App) -> String {
  let Some((start, end)) = window.dates else {
    return t(cx, Text::ChangeNoDays).to_owned();
  };
  let days = dates(start, end, cx);
  let required = HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS;
  let recorded = window.recorded_days;
  match window.cut_by {
    Some(date) => {
      let cut = message::change_window_cut(cx, recorded, required, day(date, cx));
      format!("{days} ({cut})")
    }
    None if recorded < required => {
      let short = message::change_window_short(cx, recorded, required);
      format!("{days} ({short})")
    }
    None => days,
  }
}

/// What the numbers alone do not say.
fn remarks(state: &ChangeComparisonState, has_new_cpu: bool, cx: &App) -> Vec<String> {
  let ChangeComparisonState::Compared {
    ambient,
    power,
    fans,
    ..
  } = state
  else {
    return Vec::new();
  };
  let list = |names: &[String]| list(names, cx);
  let mut remarks = Vec::new();
  if has_new_cpu {
    remarks.push(t(cx, Text::ChangeNewCpu).to_owned());
  }
  match ambient {
    ChangeAmbientReading::NoAmbientReading => {
      remarks.push(t(cx, Text::ChangeNoRoom).to_owned());
    }
    ChangeAmbientReading::SourceDiffers { before, after } => {
      let name = |source: &Option<String>| list(source.as_slice());
      remarks.push(message::change_room_differs(cx, name(before), name(after)));
    }
    ChangeAmbientReading::SameSource { .. } => {}
  }
  if matches!(power, ChangePower::NotArchived) {
    remarks.push(t(cx, Text::ChangeNoPower).to_owned());
  }
  match fans {
    ChangeFans::NotArchived => remarks.push(t(cx, Text::ChangeNoFans).to_owned()),
    ChangeFans::NotPaired { before, after } => {
      remarks.push(message::change_fans_not_paired(
        cx,
        list(before),
        list(after),
      ));
    }
    ChangeFans::Paired {
      before_only,
      after_only,
      ..
    } => {
      if !before_only.is_empty() {
        remarks.push(message::change_fans_before_only(cx, list(before_only)));
      }
      if !after_only.is_empty() {
        remarks.push(message::change_fans_after_only(cx, list(after_only)));
      }
    }
  }
  remarks
}

fn list(names: &[String], cx: &App) -> String {
  if names.is_empty() {
    t(cx, Text::ChangeNone).to_owned()
  } else {
    names.join(", ")
  }
}

/// [`remarks`], as far as the days before the change tell.
fn remarks_before(
  readings: &ChangeBeforeReadings,
  has_new_cpu: bool,
  cx: &App,
) -> Vec<String> {
  let mut remarks = Vec::new();
  if has_new_cpu {
    remarks.push(t(cx, Text::ChangeNewCpu).to_owned());
  }
  if readings.power.is_none() {
    remarks.push(t(cx, Text::ChangeNoPower).to_owned());
  }
  match &readings.fans {
    ChangeBeforeFans::NotArchived => {
      remarks.push(t(cx, Text::ChangeNoFans).to_owned());
    }
    ChangeBeforeFans::NotPaired(fans) => {
      remarks.push(message::change_fans_before_new_board(cx, list(fans, cx)));
    }
    ChangeBeforeFans::Measured(_) => {}
  }
  remarks
}

/// The rows of [`readings`], in the same order, with only the values before the
/// change.
fn readings_before(
  before: &ChangeBeforeReadings,
  has_new_cpu: bool,
  unit: TemperatureUnit,
  cx: &App,
) -> Vec<Reading> {
  let symbol = format::unit_symbol(unit);
  let named = |text, unit: &str| format!("{} ({unit})", t(cx, text));
  let mut readings = Vec::new();
  if let Some(room) = &before.ambient {
    readings.push(Reading {
      name: named(Text::CpuAboveRoom, symbol),
      source: Some(room.source.clone()),
      cells: room.bands.map(|band| {
        let value = band.delta_avg.map(|delta| delta * scale(unit));
        let value = value.filter(|_| band.is_comparable());
        cell_before(value, band.sample_minutes, 1)
      }),
    });
  }
  readings.push(Reading {
    name: named(Text::CpuTemperature, symbol),
    source: None,
    cells: before.bands.map(|band| {
      let value = band.temperature_avg.filter(|_| band.is_comparable());
      let value = value.map(|celsius| format::temperature_value(celsius, unit));
      cell_before(value, band.sample_minutes, 1)
    }),
  });
  let metric = |bands: &[MetricWindowSummary; 4], decimals| {
    bands.map(|band| {
      let value = band.avg.filter(|_| band.is_comparable());
      cell_before(value, band.sample_minutes, decimals)
    })
  };
  if let Some(bands) = &before.power {
    let reading = Reading {
      name: named(Text::CpuPackagePower, "W"),
      source: None,
      cells: metric(bands, 1),
    };
    let index = if has_new_cpu { 0 } else { readings.len() };
    readings.insert(index, reading);
  }
  if let ChangeBeforeFans::Measured(fans) = &before.fans {
    readings.extend(fans.iter().map(|fan| Reading {
      name: format!("{} (RPM)", fan.fan_source),
      source: None,
      cells: metric(&fan.bands, 0),
    }));
  }
  readings
}

fn cell_before(value: Option<f32>, minutes: u32, decimals: usize) -> Cell {
  value.map_or(Cell::TooFewBefore(minutes), |value| {
    Cell::Before(format!("{value:.decimals$}"))
  })
}

/// A difference scales with the unit, but has no zero point to shift.
fn scale(unit: TemperatureUnit) -> f32 {
  match unit {
    TemperatureUnit::Celsius => 1.,
    TemperatureUnit::Fahrenheit => 9. / 5.,
  }
}

fn readings(
  state: &ChangeComparisonState,
  has_new_cpu: bool,
  unit: TemperatureUnit,
  cx: &App,
) -> Vec<Reading> {
  let ChangeComparisonState::Compared {
    bands,
    ambient,
    power,
    fans,
    ..
  } = state
  else {
    return Vec::new();
  };
  let symbol = format::unit_symbol(unit);
  let named = |text, unit: &str| format!("{} ({unit})", t(cx, text));
  let scale = scale(unit);
  let mut readings = Vec::new();
  if let ChangeAmbientReading::SameSource { source, bands } = ambient {
    let above = |band: &ChangeBandDeltaComparison| {
      let minutes = (band.before.sample_minutes, band.after.sample_minutes);
      let values = band.before.delta_avg.zip(band.after.delta_avg);
      let values = values.map(|(before, after)| (before * scale, after * scale));
      cell(values, minutes, band.comparability.is_comparable(), 1)
    };
    readings.push(Reading {
      name: named(Text::CpuAboveRoom, symbol),
      source: Some(source.clone()),
      cells: array::from_fn(|index| above(&bands[index])),
    });
  }
  readings.push(Reading {
    name: named(Text::CpuTemperature, symbol),
    source: None,
    cells: array::from_fn(|index| {
      let band = &bands[index];
      let minutes = (band.before.sample_minutes, band.after.sample_minutes);
      let shown = |celsius| format::temperature_value(celsius, unit);
      let values = band.before.temperature_avg.map(shown);
      let values = values.zip(band.after.temperature_avg.map(shown));
      cell(values, minutes, band.comparability.is_comparable(), 1)
    }),
  });
  if let ChangeAmbientReading::SameSource { bands, .. } = ambient {
    let per_watt = |band: &ChangeBandDeltaComparison| {
      let fits = &band.delta_per_watt;
      // Many minutes whose power never changed have no slope either.
      let Some((before, after)) = fits.before.zip(fits.after) else {
        return Cell::Withheld(None);
      };
      let minutes = (before.paired_minutes, after.paired_minutes);
      let values = Some((before.slope * scale, after.slope * scale));
      cell(values, minutes, fits.comparability.is_comparable(), 2)
    };
    readings.push(Reading {
      name: named(Text::CpuAboveRoomPerWatt, &format!("{symbol}/W")),
      source: None,
      cells: array::from_fn(|index| per_watt(&bands[index])),
    });
  }
  if let ChangePower::Compared(bands) = power {
    let reading = Reading {
      name: named(Text::CpuPackagePower, "W"),
      source: None,
      cells: metric(bands, 1),
    };
    // The same load of another CPU is other work, and the power says how much.
    let index = if has_new_cpu { 0 } else { readings.len() };
    readings.insert(index, reading);
  }
  if let ChangeFans::Paired { fans, .. } = fans {
    readings.extend(fans.iter().map(|fan| Reading {
      name: format!("{} (RPM)", fan.fan_source),
      source: None,
      cells: metric(&fan.bands, 0),
    }));
  }
  readings
}

fn metric(bands: &[ChangeBandMetricComparison; 4], decimals: usize) -> [Cell; 4] {
  array::from_fn(|index| {
    let band = &bands[index];
    let minutes = (band.before.sample_minutes, band.after.sample_minutes);
    let values = band.before.avg.zip(band.after.avg);
    cell(
      values,
      minutes,
      band.comparability.is_comparable(),
      decimals,
    )
  })
}

fn cell(
  values: Option<(f32, f32)>,
  minutes: (u32, u32),
  is_comparable: bool,
  decimals: usize,
) -> Cell {
  match values {
    Some((before, after)) if is_comparable => Cell::Compared([
      format!("{before:.decimals$}"),
      format!("{after:.decimals$}"),
      format!("{:+.decimals$}", after - before),
    ]),
    _ => Cell::Withheld(Some(minutes)),
  }
}

fn table(readings: &[Reading], cx: &App) -> Div {
  let palette = Palette::get(cx);
  let loads = LOADS.map(load_name);
  let column = || div().flex_1().min_w(px(CELL_WIDTH)).text_right();
  let header =
    div()
      .flex()
      .items_end()
      .py_1()
      .child(note(t(cx, Text::CpuLoad), cx).flex_none().w(px(NAME_WIDTH)))
      .children(loads.map(|(name, usage)| {
        column().child(note(t(cx, name), cx)).child(note(usage, cx))
      }));
  let rows = readings.iter().map(|reading| {
    let spoken = reading.cells.iter().zip(loads).map(|(cell, (load, _))| {
      let (difference, detail) = cell_texts(cell, cx);
      let detail = detail.map_or_else(String::new, |detail| format!(" ({detail})"));
      format!("{} {difference}{detail}", t(cx, load))
    });
    let spoken = spoken.collect::<Vec<_>>().join(", ");
    let source = reading.source.as_ref();
    let source = source.map_or_else(String::new, |source| format!(" ({source})"));
    div()
      .id(SharedString::from(reading.name.clone()))
      .role(Role::Row)
      .aria_label(format!("{}{source}: {spoken}", reading.name))
      .flex()
      .items_center()
      .py(px(6.))
      .border_t_1()
      .border_color(palette.muted)
      .text_size(px(13.))
      .child(
        div()
          .flex_none()
          .w(px(NAME_WIDTH))
          .pr_2()
          .child(reading.name.clone())
          .children(reading.source.clone().map(|source| note(source, cx))),
      )
      .children(
        reading
          .cells
          .iter()
          .map(|cell| column().child(cell_text(cell, cx))),
      )
  });
  div()
    .flex()
    .flex_col()
    .min_w(px(NAME_WIDTH + 4. * CELL_WIDTH))
    .child(header)
    .children(rows.map(named))
}

/// The main text and the one below it: a difference and what it is made of, a value
/// from before the change, or the recorded time where that is too short.
fn cell_texts(cell: &Cell, cx: &App) -> (String, Option<String>) {
  let time = |minutes: u32| format::duration(i64::from(minutes) * 60, cx);
  match cell {
    Cell::Compared([before, after, difference]) => {
      (difference.clone(), Some(format!("{before} → {after}")))
    }
    Cell::Withheld(minutes) => {
      let recorded = |(before, after)| format!("{} → {}", time(before), time(after));
      (format::MISSING.to_owned(), minutes.map(recorded))
    }
    Cell::Before(value) => {
      let side = t(cx, Text::ChangeBefore).to_lowercase();
      (value.clone(), Some(side))
    }
    Cell::TooFewBefore(minutes) => (format::MISSING.to_owned(), Some(time(*minutes))),
  }
}

/// The difference, with the rest below.
fn cell_text(cell: &Cell, cx: &App) -> AnyElement {
  let small = |text: String| numeric(text).text_size(px(11.));
  let muted = Palette::get(cx).muted_foreground;
  let (difference, detail) = cell_texts(cell, cx);
  div()
    .flex()
    .flex_col()
    .child(numeric(difference).font_weight(FontWeight::BOLD))
    .children(detail.map(|detail| small(detail).text_color(muted)))
    .into_any_element()
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;

  use super::*;
  use crate::{backend::demo, text::i18n::Language};

  fn with_app(cx: &mut TestAppContext, test: impl FnOnce(&App)) {
    cx.update(|cx| {
      crate::prepare(Settings::in_memory(), cx);
      Settings::update(cx, |values| values.language = Some(Language::En));
      test(cx);
    });
  }

  /// The one with a room sensor.
  fn state() -> ChangeComparisonState {
    demo::cooling().comparisons.pop().unwrap().state
  }

  #[gpui::test]
  fn a_difference_is_not_shifted_in_fahrenheit(cx: &mut TestAppContext) {
    with_app(cx, |cx| {
      let readings = readings(&state(), false, TemperatureUnit::Fahrenheit, cx);
      let idle = |index: usize| match &readings[index].cells[0] {
        Cell::Compared(texts) => texts.each_ref().map(String::as_str),
        _ => panic!("{} is withheld", readings[index].name),
      };
      assert_eq!(idle(0), ["36.7", "32.0", "-4.7"]);
      assert_eq!(idle(1), ["109.0", "104.4", "-4.7"]);
      assert_eq!(readings[2].name, "Above the room per watt (°F/W)");
      assert_eq!(readings[2].cells[0], Cell::Withheld(None));
      assert_eq!(readings[1].cells[3], Cell::Withheld(Some((22, 74))));
      let (difference, detail) = cell_texts(&readings[1].cells[3], cx);
      assert_eq!(difference, format::MISSING);
      assert_eq!(detail.as_deref(), Some("22m → 1h 14m"));
    });
  }

  #[gpui::test]
  fn the_power_comes_first_after_a_new_cpu(cx: &mut TestAppContext) {
    with_app(cx, |cx| {
      let name = |has_new_cpu| {
        let readings = readings(&state(), has_new_cpu, TemperatureUnit::Celsius, cx);
        readings[0].name.clone()
      };
      assert_eq!(name(true), "CPU package power (W)");
      assert_eq!(name(false), "CPU above the room (°C)");
      assert_eq!(remarks(&state(), true, cx).len(), 1);
      assert!(remarks(&state(), false, cx).is_empty());
    });
  }

  fn before() -> ChangeBeforeReadings {
    match demo::collecting_change(crate::clock::local_now().date_naive()).state {
      ChangeComparisonState::Collecting {
        before_readings, ..
      } => *before_readings,
      _ => panic!("the demo change is not collecting"),
    }
  }

  #[gpui::test]
  fn only_values_before_the_change_show_while_it_collects(cx: &mut TestAppContext) {
    with_app(cx, |cx| {
      let celsius = readings_before(&before(), false, TemperatureUnit::Celsius, cx);
      let names: Vec<_> = celsius.iter().map(|row| row.name.as_str()).collect();
      let expected = [
        "CPU above the room (°C)",
        "CPU Temperature (°C)",
        "CPU package power (W)",
        "CPU Fan (RPM)",
        "Chassis Fan 1 (RPM)",
      ];
      assert_eq!(names, expected);
      assert_eq!(celsius[0].source.as_deref(), Some("Desk"));
      let idle = |index: usize| cell_texts(&celsius[index].cells[0], cx);
      let shown = |value: &str| (value.to_owned(), Some("before".to_owned()));
      let values = ["20.4", "42.8", "21.5", "815", "655"];
      for (index, value) in values.into_iter().enumerate() {
        assert_eq!(idle(index), shown(value));
        // Recorded for too short a time.
        let high = &celsius[index].cells[3];
        assert_eq!(*high, Cell::TooFewBefore(22));
      }
      let high = cell_texts(&celsius[1].cells[3], cx);
      assert_eq!(high, (format::MISSING.to_owned(), Some("22m".to_owned())));

      let unit = TemperatureUnit::Fahrenheit;
      let fahrenheit = readings_before(&before(), false, unit, cx);
      assert_eq!(fahrenheit[0].cells[0], Cell::Before("36.7".into()));
      assert_eq!(fahrenheit[1].cells[0], Cell::Before("109.0".into()));
      let new_cpu = readings_before(&before(), true, unit, cx);
      assert_eq!(new_cpu[0].name, expected[2]);
      // The finished comparison starts with the same rows.
      let finished = readings(&state(), true, TemperatureUnit::Celsius, cx);
      assert_eq!(finished[0].name, expected[2]);
    });
  }

  #[gpui::test]
  fn what_was_not_recorded_before_the_change_is_said(cx: &mut TestAppContext) {
    with_app(cx, |cx| {
      let mut before = before();
      assert!(remarks_before(&before, false, cx).is_empty());
      before.power = None;
      before.fans = ChangeBeforeFans::NotPaired(vec!["CPU Fan".into()]);
      let remarks = remarks_before(&before, true, cx);
      assert_eq!(remarks[0], t(cx, Text::ChangeNewCpu));
      assert_eq!(remarks[1], t(cx, Text::ChangeNoPower));
      assert!(remarks[2].ends_with("Before: CPU Fan."), "{}", remarks[2]);
      let unit = TemperatureUnit::Celsius;
      assert_eq!(readings_before(&before, false, unit, cx).len(), 2);
      before.fans = ChangeBeforeFans::NotArchived;
      let remarks = remarks_before(&before, false, cx);
      assert_eq!(remarks[1], t(cx, Text::ChangeNoFans));
    });
  }

  #[gpui::test]
  fn a_short_side_says_why(cx: &mut TestAppContext) {
    with_app(cx, |cx| {
      let date = |text: &str| text.parse::<NaiveDate>().unwrap();
      let mut side = ChangeWindow {
        dates: Some((date("2026-10-24"), date("2026-10-27"))),
        recorded_days: 4,
        cut_by: None,
      };
      let days = "2026-10-24 – 2026-10-27";
      assert_eq!(window(&side, cx), format!("{days} (4 of 7 days)"));
      side.cut_by = Some(date("2026-10-28"));
      let cut = "4 of 7 days, cut short by the change on 2026-10-28";
      assert_eq!(window(&side, cx), format!("{days} ({cut})"));
      side.dates = None;
      assert_eq!(window(&side, cx), "no recorded days");
    });
  }
}
