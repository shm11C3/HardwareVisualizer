//! The same load, now and in the baseline.

use chrono::NaiveDate;
use gpui::{
  App, Context, Div, FontWeight, IntoElement, ParentElement, Role, Styled, div,
  prelude::*, px, relative,
};
use hardviz_persistence::{
  cooling_band_comparison::{
    BandComparison, COOLING_AMBIENT_ADJUSTED_MINIMUM_SAMPLE_MINUTES,
    COOLING_BAND_COMPARISON_MINIMUM_SAMPLE_MINUTES, CoolingBandComparison,
  },
  cooling_delta_baseline::DeltaBaselineState,
  cooling_rollup::CpuLoadBand,
};

use super::{CoolingView, dates, establishing};
use crate::{
  appearance::theme::{Palette, color, metric},
  backend::Cooling,
  saved::settings::{Settings, TemperatureUnit},
  text::{
    format,
    i18n::{Text, message, t},
  },
  ui::{
    icon::Icon,
    label::named,
    parts::{card, heading, note, numeric, segmented},
  },
};

const NAME_WIDTH: f32 = 130.;
const VALUE_WIDTH: f32 = 76.;
const DOT: f32 = 10.;

type Dates = (NaiveDate, NaiveDate);

/// One load, as a temperature or as a difference to the room.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Row {
  band: CpuLoadBand,
  baseline: Option<f32>,
  recent: Option<f32>,
  /// Recorded in the baseline and recently.
  minutes: (u32, u32),
  /// A load that was rare at first has a longer baseline than the others.
  window: Option<Dates>,
  is_comparable: bool,
}

impl Row {
  fn temperature(comparison: &BandComparison) -> Self {
    Self {
      band: comparison.band,
      baseline: comparison.baseline.temperature_avg,
      recent: comparison.recent.temperature_avg,
      minutes: (
        comparison.baseline.sample_minutes,
        comparison.recent.sample_minutes,
      ),
      window: Some((
        comparison.baseline_window_start_date,
        comparison.baseline_window_end_date,
      )),
      is_comparable: comparison.comparability.is_comparable(),
    }
  }

  fn above_room(comparison: &BandComparison) -> Self {
    let above = comparison.ambient_adjusted.as_ref();
    Self {
      band: comparison.band,
      baseline: above.and_then(|above| above.baseline.delta_avg),
      recent: above.and_then(|above| above.recent.delta_avg),
      minutes: above.map_or((0, 0), |above| {
        (above.baseline.sample_minutes, above.recent.sample_minutes)
      }),
      window: above.map(|above| {
        (
          above.baseline_window_start_date,
          above.baseline_window_end_date,
        )
      }),
      is_comparable: above.is_some_and(|above| above.comparability.is_comparable()),
    }
  }

  /// Both averages, if they can be compared.
  fn values(&self) -> Option<(f32, f32)> {
    self
      .baseline
      .zip(self.recent)
      .filter(|_| self.is_comparable)
  }
}

impl CoolingView {
  pub(super) fn comparison(&self, cooling: &Cooling, cx: &mut Context<Self>) -> Div {
    let title = heading(
      Icon::ThermometerLine,
      color(metric::TEMPERATURE),
      t(cx, Text::LoadComparison),
      cx,
    );
    let head = div()
      .flex()
      .flex_wrap()
      .items_center()
      .justify_between()
      .gap_2()
      .child(title);
    let card = card(cx).flex_none().gap_3();
    let (baseline, recent, bands, room) = match &cooling.bands {
      CoolingBandComparison::Establishing {
        qualifying_days,
        required_days,
      } => {
        let text = establishing(cooling, *qualifying_days, *required_days, cx);
        return card.child(head).child(note(text, cx));
      }
      CoolingBandComparison::Established {
        baseline_window_start_date: start,
        baseline_window_end_date: end,
        recent_window_start_date: recent_start,
        recent_window_end_date: recent_end,
        bands,
        ambient_adjusted_baseline: room,
      } => ((*start, *end), (*recent_start, *recent_end), bands, room),
    };

    let has_room = match room {
      DeltaBaselineState::Established { .. } => true,
      DeltaBaselineState::Establishing {
        qualifying_days, ..
      } => *qualifying_days > 0,
    };
    let above_room = has_room
      && self
        .above_room
        .unwrap_or_else(|| has_room_now(room, &bands[..]));
    let head = head.when(has_room, |head| {
      let labels = [Text::CpuAboveRoom, Text::CpuTemperature];
      head.child(segmented(
        "cooling-comparison-reading",
        labels.map(|label| t(cx, label).into()),
        usize::from(!above_room),
        cx.listener(|this, index: &usize, _, cx| {
          this.above_room = Some(*index == 0);
          cx.notify();
        }),
      ))
    });
    let card = card.child(head);

    let (baseline, sensor, rows) = match room {
      DeltaBaselineState::Established {
        source,
        window_start_date: start,
        window_end_date: end,
        ..
      } if above_room => {
        let rows = bands.iter().map(Row::above_room);
        ((*start, *end), Some(source), rows.collect::<Vec<_>>())
      }
      DeltaBaselineState::Establishing {
        qualifying_days,
        required_days,
      } if above_room => {
        let text = establishing(cooling, *qualifying_days, *required_days, cx);
        return card.child(note(text, cx));
      }
      _ => (baseline, None, bands.iter().map(Row::temperature).collect()),
    };
    let dates =
      |name, (start, end): Dates| format!("{}: {}", t(cx, name), dates(start, end, cx));
    let windows = div()
      .flex()
      .flex_wrap()
      .gap_x_5()
      .child(note(dates(Text::Baseline, baseline), cx))
      .child(note(dates(Text::Recently, recent), cx))
      .children(sensor.map(|name| note(message::comparison_room_sensor(cx, name), cx)));
    let unit = Settings::get(cx).values().temperature_unit;
    let table = Table {
      span: span(&rows),
      baseline,
      above_room,
      unit,
    };
    card.child(windows).child(
      div()
        .id("cooling-comparison")
        .role(Role::Table)
        .aria_label(t(cx, Text::LoadComparison))
        .flex()
        .flex_col()
        .child(columns(cx))
        .children(rows.iter().map(|row| table.row(row, cx))),
    )
  }
}

/// Whether the room was also measured recently. A sensor that was taken away
/// leaves its baseline.
fn has_room_now(room: &DeltaBaselineState, bands: &[BandComparison]) -> bool {
  let mut rows = bands.iter().map(Row::above_room);
  matches!(room, DeltaBaselineState::Established { .. })
    && rows.any(|row| row.minutes.1 > 0)
}

/// What the rows have in common.
struct Table {
  span: (f32, f32),
  baseline: Dates,
  above_room: bool,
  unit: TemperatureUnit,
}

impl Table {
  fn row(&self, row: &Row, cx: &App) -> impl IntoElement + use<> {
    let palette = Palette::get(cx);
    let show = |value: f32| {
      if self.above_room {
        format::temperature_difference(value, self.unit)
      } else {
        format::exact_temperature(value, self.unit)
      }
    };
    let (name, load) = load_name(row.band);
    let name = t(cx, name);
    let line = div().flex().items_center().gap_3();
    let line = line.child(
      div()
        .flex()
        .flex_none()
        .items_baseline()
        .gap_2()
        .w(px(NAME_WIDTH))
        .text_size(px(14.))
        .child(name)
        .child(note(load, cx)),
    );
    let (line, spoken) = if let Some((baseline, recent)) = row.values() {
      let difference = format::temperature_difference(recent - baseline, self.unit);
      let values = [show(baseline), show(recent), difference];
      let spoken = values.join(", ");
      let [baseline_text, recent_text, difference] = values.map(|value| {
        numeric(value)
          .flex_none()
          .w(px(VALUE_WIDTH))
          .text_size(px(13.))
          .text_right()
      });
      let line = line
        .child(self.track(baseline, recent, cx))
        .child(baseline_text.text_color(palette.muted_foreground))
        .child(recent_text)
        .child(difference.font_weight(FontWeight::BOLD));
      (line, spoken)
    } else {
      let reason = self.reason(row, cx);
      (
        line.child(note(reason.clone(), cx).flex_1().min_w_0()),
        reason,
      )
    };
    div()
      .id(name)
      .role(Role::Row)
      .aria_label(format!("{name} ({load}): {spoken}"))
      .flex()
      .flex_col()
      .py_2()
      .border_t_1()
      .border_color(palette.muted)
      .child(named(line))
      .child(note(self.recorded(row, cx), cx))
  }

  /// Two dots on one scale for all loads, with what lies between them.
  fn track(&self, baseline: f32, recent: f32, cx: &App) -> Div {
    let palette = Palette::get(cx);
    let (low, high) = self.span;
    let place = |value: f32| (value - low) / (high - low);
    let (before, now) = (place(baseline), place(recent));
    let dot = |place: f32, hue| {
      div()
        .absolute()
        .top(px(-DOT / 2. + 2.))
        .left(relative(place))
        .ml(px(-DOT / 2.))
        .size(px(DOT))
        .rounded_full()
        .bg(hue)
    };
    div()
      .relative()
      .flex_1()
      .min_w_0()
      .h(px(4.))
      .rounded_full()
      .bg(palette.muted)
      .child(
        div()
          .absolute()
          .h_full()
          .left(relative(before.min(now)))
          .w(relative((now - before).abs()))
          .bg(color(metric::TEMPERATURE).opacity(0.5)),
      )
      .child(dot(before, palette.muted_foreground))
      .child(dot(now, color(metric::TEMPERATURE)))
  }

  /// Why a load has no difference, and how much is missing.
  fn reason(&self, row: &Row, cx: &App) -> String {
    let required = if self.above_room {
      COOLING_AMBIENT_ADJUSTED_MINIMUM_SAMPLE_MINUTES
    } else {
      COOLING_BAND_COMPARISON_MINIMUM_SAMPLE_MINUTES
    };
    let (baseline, recent) = row.minutes;
    let mut parts = vec![t(cx, Text::LoadTooFewRecords).to_owned()];
    if recent < required {
      parts.push(message::load_recent_missing(cx, required - recent));
    }
    if baseline < required {
      parts.push(message::load_baseline_missing(cx, baseline, required));
    }
    parts.join(" · ")
  }

  fn recorded(&self, row: &Row, cx: &App) -> String {
    let time = |minutes: u32| format::duration(i64::from(minutes) * 60, cx);
    let (baseline, recent) = row.minutes;
    let mut baseline = time(baseline);
    if let Some((start, end)) = row.window.filter(|window| *window != self.baseline) {
      baseline = format!("{baseline} ({})", dates(start, end, cx));
    }
    message::load_recorded(cx, baseline, time(recent))
  }
}

/// A load, and the CPU usage it stands for.
pub(super) fn load_name(band: CpuLoadBand) -> (Text, &'static str) {
  match band {
    CpuLoadBand::Idle => (Text::Idle, "< 10%"),
    CpuLoadBand::Low => (Text::LoadLow, "10 – 30%"),
    CpuLoadBand::Mid => (Text::LoadMiddle, "30 – 60%"),
    CpuLoadBand::High => (Text::LoadHigh, "≥ 60%"),
  }
}

fn columns(cx: &App) -> Div {
  let names = [Text::Baseline, Text::Recently, Text::Difference];
  let names = names.map(|name| {
    let name = note(t(cx, name), cx);
    name.flex_none().w(px(VALUE_WIDTH)).text_right()
  });
  div()
    .flex()
    .items_end()
    .gap_3()
    .pb_1()
    .child(note(t(cx, Text::CpuLoad), cx).flex_1().min_w_0())
    .children(names)
}

/// The ends of the scale, with some room beside the outermost dots.
fn span(rows: &[Row]) -> (f32, f32) {
  let values = rows.iter().filter_map(Row::values);
  let (low, high) = values
    .map(|(baseline, recent)| (baseline.min(recent), baseline.max(recent)))
    .reduce(|(low, high), (least, most)| (low.min(least), high.max(most)))
    .unwrap_or_default();
  let margin = ((high - low) * 0.05).max(1.);
  (low - margin, high + margin)
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;

  use super::*;
  use crate::{backend::demo, text::i18n::Language};

  fn bands() -> [BandComparison; 4] {
    match demo::cooling().bands {
      CoolingBandComparison::Established { bands, .. } => *bands,
      CoolingBandComparison::Establishing { .. } => panic!("no baseline"),
    }
  }

  #[test]
  fn the_scale_holds_every_load_that_can_be_compared() {
    let mut rows = bands().map(|band| Row::temperature(&band));
    let (low, high) = span(&rows);
    assert!(low < 40.2 && high > 73.);
    rows[3].is_comparable = false;
    assert!(span(&rows).1 < 73.);
    // One value alone still has a scale.
    let (low, high) = span(&[]);
    assert!(low < high);
  }

  #[test]
  fn without_a_room_temperature_nothing_is_compared_with_the_room() {
    let mut band = bands()[0];
    assert!(Row::above_room(&band).values().is_some());
    band.ambient_adjusted = None;
    assert_eq!(Row::above_room(&band).values(), None);
    assert!(Row::temperature(&band).values().is_some());
  }

  #[test]
  fn a_room_sensor_that_is_gone_is_not_shown_at_first() {
    let CoolingBandComparison::Established {
      mut bands,
      ambient_adjusted_baseline: room,
      ..
    } = demo::cooling().bands
    else {
      panic!("no baseline")
    };
    assert!(has_room_now(&room, &bands[..]));
    for band in bands.iter_mut() {
      band
        .ambient_adjusted
        .as_mut()
        .unwrap()
        .recent
        .sample_minutes = 0;
    }
    assert!(!has_room_now(&room, &bands[..]));
  }

  #[gpui::test]
  fn a_load_with_few_records_says_what_is_missing(cx: &mut TestAppContext) {
    cx.update(|cx| {
      crate::prepare(Settings::in_memory(), cx);
      Settings::update(cx, |values| values.language = Some(Language::En));
      let mut row = Row::temperature(&bands()[1]);
      let table = Table {
        span: (0., 1.),
        baseline: row.window.unwrap(),
        above_room: false,
        unit: TemperatureUnit::Celsius,
      };
      row.minutes = (12, 25);
      assert_eq!(
        table.reason(&row, cx),
        "Not enough records to compare · Recently: 5 min more needed · Baseline: 12 \
         of 30 min"
      );
      row.minutes = (75, 25);
      assert!(!table.reason(&row, cx).contains("Baseline"));
      assert_eq!(
        table.recorded(&row, cx),
        "Recorded: 1h 15m in the baseline, 25m recently"
      );
    });
  }
}
