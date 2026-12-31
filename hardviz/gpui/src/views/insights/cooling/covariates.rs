//! What else is not as it was in the baseline.

use gpui::{
  App, Context, Div, FontWeight, IntoElement, ParentElement, Role, Styled, div,
  prelude::*, px, relative,
};
use hardviz_persistence::cooling_covariate_comparison::{
  CoolingCovariateComparison, EstablishedCovariateComparison, FactorComparison,
  FactorJudgement, LeastSquaresFit,
};

use super::{CoolingView, comparison::load_name, dates, establishing};
use crate::{
  appearance::theme::{Palette, color, metric},
  backend::Cooling,
  saved::settings::{Settings, TemperatureUnit},
  text::{
    format,
    i18n::{Text, message, t},
  },
  ui::{
    chart::{Axis, Chart, Series},
    icon::Icon,
    label::{heading_label, label, named},
    parts::{card, heading, note, numeric, sideways},
  },
};

const VALUE_WIDTH: f32 = 84.;
const TAG_WIDTH: f32 = 130.;
/// Below this width the chart goes under the table, which then scrolls sideways.
const TABLE_WIDTH: f32 = 520.;
const CHART_WIDTH: f32 = 340.;
/// Points of a fitted line, which is enough to mark a power on it.
const STEPS: usize = 101;

/// One value, in the baseline and recently.
#[derive(Debug, Clone, PartialEq)]
struct Factor {
  name: String,
  /// Baseline, recently and the difference, as far as they were recorded.
  values: [Option<String>; 3],
  tag: Text,
  /// `None` for what is not judged.
  judgement: Option<FactorJudgement>,
}

impl Factor {
  fn new(
    name: String,
    factor: &FactorComparison,
    show: impl Fn(f32) -> String,
    difference: impl Fn(f32) -> String,
  ) -> Self {
    let tag = match factor.judgement {
      FactorJudgement::Moved => Text::FactorMoved,
      FactorJudgement::WithinRange => Text::FactorWithinRange,
      FactorJudgement::NotComparable => Text::FactorNotComparable,
      FactorJudgement::Absent => Text::NotRecorded,
    };
    Self {
      name,
      values: [
        factor.baseline.map(&show),
        factor.recent.map(&show),
        factor.change.map(difference),
      ],
      tag,
      judgement: Some(factor.judgement),
    }
  }
}

impl CoolingView {
  /// `None` on a PC without a room sensor, which has nothing to say here.
  pub(super) fn covariates(&self, cooling: &Cooling, cx: &Context<Self>) -> Option<Div> {
    let title = heading(
      Icon::ThermometerLine,
      color(metric::TEMPERATURE),
      t(cx, Text::MovedWithIt),
      cx,
    );
    let card = card(cx).flex_none().gap_3().child(title);
    let comparison = match &cooling.covariates {
      CoolingCovariateComparison::Establishing {
        qualifying_days: 0, ..
      } => return None,
      CoolingCovariateComparison::Establishing {
        qualifying_days,
        required_days,
      } => {
        let text = establishing(cooling, *qualifying_days, *required_days, cx);
        return Some(card.child(note(text, cx)));
      }
      CoolingCovariateComparison::Established(comparison) => comparison,
    };

    let unit = Settings::get(cx).values().temperature_unit;
    let (load, usage) = load_name(comparison.band);
    let time = |minutes: u32| format::duration(i64::from(minutes) * 60, cx);
    let window = |name, start, end, minutes| {
      let text = format!("{}: {} ({minutes})", t(cx, name), dates(start, end, cx));
      note(text, cx)
    };
    let windows = div()
      .flex()
      .flex_wrap()
      .gap_x_5()
      .child(note(
        format!("{}: {} ({usage})", t(cx, Text::CpuLoad), t(cx, load)),
        cx,
      ))
      .child(window(
        Text::Baseline,
        comparison.baseline_window_start_date,
        comparison.baseline_window_end_date,
        time(comparison.baseline_paired_minutes),
      ))
      .child(window(
        Text::Recently,
        comparison.recent_window_start_date,
        comparison.recent_window_end_date,
        time(comparison.recent_paired_minutes),
      ));
    let factors = factors(comparison, unit, cx);
    let summary = if comparison.comparable {
      summary(comparison, &factors, unit, cx)
    } else {
      vec![t(cx, Text::LoadTooFewRecords).to_owned()]
    };
    let summary = div()
      .flex()
      .flex_col()
      .gap_1()
      .text_size(px(14.))
      .children(summary.into_iter().map(|line| label(line)));
    let table = div()
      .flex()
      .flex_col()
      .flex_grow(1.)
      .flex_basis(px(TABLE_WIDTH))
      .min_w_0()
      .gap_2()
      .child(sideways(
        "cooling-factors-scroll",
        &self.factors_scroll,
        table(&factors, cx),
      ))
      .child(note(t(cx, Text::FactorNote), cx));
    // Lines are only drawn against each other when the days can be compared.
    let lines = comparison
      .comparable
      .then(|| Lines::new(comparison, unit))
      .flatten();
    let body = div()
      .flex()
      .flex_wrap()
      .gap_5()
      .child(table)
      .children(lines.map(|lines| lines.chart(comparison, unit, cx)));
    Some(card.child(windows).child(summary).child(body))
  }
}

fn factors(
  comparison: &EstablishedCovariateComparison,
  unit: TemperatureUnit,
  cx: &App,
) -> Vec<Factor> {
  let difference = |celsius| format::temperature_difference(celsius, unit);
  let mut factors = Vec::new();
  let power = comparison.package_power.baseline;
  let fits = comparison.baseline_fit.zip(comparison.recent_fit);
  if let Some(((baseline, recent), (power, change))) =
    fits.zip(power.zip(comparison.delta_at_baseline_median_power))
  {
    factors.push(Factor {
      name: t(cx, Text::CpuAboveRoom).to_owned(),
      values: [baseline.at(power), recent.at(power), change]
        .map(|value| Some(difference(value))),
      tag: Text::FactorSamePower,
      judgement: None,
    });
  }
  factors.push(Factor::new(
    t(cx, Text::CpuPackagePower).to_owned(),
    &comparison.package_power,
    |watts| format!("{watts:.1} W"),
    |watts| format!("{watts:+.1} W"),
  ));
  factors.extend(comparison.fans.iter().map(|fan| {
    Factor::new(
      fan.fan_source.clone(),
      &fan.speed,
      |speed| format!("{speed:.0} RPM"),
      |speed| format!("{speed:+.0} RPM"),
    )
  }));
  let (load, _) = load_name(comparison.band);
  factors.push(Factor::new(
    message::factor_load_share(cx, t(cx, load)),
    &comparison.load_band_share,
    |share| format!("{:.1}%", share * 100.),
    |share| message::factor_points(cx, format!("{:+.1}", share * 100.)),
  ));
  let mut room = Factor::new(
    t(cx, Text::RoomTemperature).to_owned(),
    &comparison.ambient_temperature,
    |celsius| format::exact_temperature(celsius, unit),
    difference,
  );
  // The room is already taken out of every difference to it.
  if matches!(
    comparison.ambient_temperature.judgement,
    FactorJudgement::Moved | FactorJudgement::WithinRange
  ) {
    room.tag = Text::FactorRemoved;
    room.judgement = None;
  }
  factors.push(room);
  factors
}

/// The table in up to three sentences.
fn summary(
  comparison: &EstablishedCovariateComparison,
  factors: &[Factor],
  unit: TemperatureUnit,
  cx: &App,
) -> Vec<String> {
  let list = |judgement| {
    let judged = factors
      .iter()
      .filter(|factor| factor.judgement == Some(judgement));
    let names = judged.map(|factor| match &factor.values[2] {
      Some(change) if judgement == FactorJudgement::Moved => {
        format!("{} ({change})", factor.name)
      }
      _ => factor.name.clone(),
    });
    let names: Vec<_> = names.collect();
    (!names.is_empty()).then(|| names.join(", "))
  };
  let at_same_power = comparison.delta_at_baseline_median_power.map(|change| {
    message::above_room_at_same_power(cx, format::temperature_difference(change, unit))
  });
  let moved = list(FactorJudgement::Moved).map(|names| message::factors_moved(cx, names));
  let within = list(FactorJudgement::WithinRange)
    .map(|names| message::factors_within_range(cx, names));
  [at_same_power, moved, within]
    .into_iter()
    .flatten()
    .collect()
}

fn table(factors: &[Factor], cx: &App) -> impl IntoElement + use<> {
  let palette = Palette::get(cx);
  let value = |text: String| {
    numeric(text)
      .flex_none()
      .w(px(VALUE_WIDTH))
      .text_right()
      .text_size(px(13.))
  };
  let names = [Text::Baseline, Text::Recently, Text::Difference].map(|name| {
    let name = note(t(cx, name), cx);
    name.flex_none().w(px(VALUE_WIDTH)).text_right()
  });
  let rows = factors.iter().map(|factor| {
    let [baseline, recent, change] = factor
      .values
      .clone()
      .map(|value| value.unwrap_or_else(|| "—".into()));
    let tag = t(cx, factor.tag);
    let is_moved = factor.judgement == Some(FactorJudgement::Moved);
    div()
      .id(gpui::SharedString::from(factor.name.clone()))
      .role(Role::Row)
      .aria_label(format!(
        "{}: {baseline}, {recent}, {change}, {tag}",
        factor.name
      ))
      .flex()
      .items_center()
      .gap_3()
      .py_2()
      .border_t_1()
      .border_color(palette.muted)
      .text_size(px(14.))
      .child(div().flex_1().min_w_0().child(factor.name.clone()))
      .child(value(baseline).text_color(palette.muted_foreground))
      .child(value(recent))
      .child(value(change).font_weight(FontWeight::BOLD))
      .child(
        note(tag, cx)
          .flex_none()
          .w(px(TAG_WIDTH))
          .when(is_moved, |tag| {
            tag
              .text_color(palette.foreground)
              .font_weight(FontWeight::BOLD)
          }),
      )
  });
  div()
    .id("cooling-factors")
    .role(Role::Table)
    .aria_label(t(cx, Text::MovedWithIt))
    .min_w(px(TABLE_WIDTH))
    .flex()
    .flex_col()
    .child(
      div()
        .flex()
        .gap_3()
        .pb_1()
        .child(div().flex_1())
        .children(names)
        .child(div().flex_none().w(px(TAG_WIDTH))),
    )
    .children(rows.map(named))
}

/// The difference to the room at each power, as a line through the records.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lines {
  /// From the left to the right edge, in watts.
  power: (f32, f32),
  /// The usual power in the baseline.
  anchor: f32,
  /// Celsius per watt is shown in the chosen unit.
  scale: f32,
}

impl Lines {
  fn new(
    comparison: &EstablishedCovariateComparison,
    unit: TemperatureUnit,
  ) -> Option<Self> {
    comparison.baseline_fit.or(comparison.recent_fit)?;
    let anchor = comparison.package_power.baseline?;
    let recent = comparison.package_power.recent.unwrap_or(anchor);
    // The lowest and highest power are not kept. Half the usual one to either
    // side is about what a load varies by.
    let low = (anchor.min(recent) * 0.5).floor();
    let high = (anchor.max(recent) * 1.5).ceil();
    let scale = match unit {
      TemperatureUnit::Celsius => 1.,
      TemperatureUnit::Fahrenheit => 9. / 5.,
    };
    (high > low).then_some(Self {
      power: (low, high),
      anchor,
      scale,
    })
  }

  fn points(&self, fit: &LeastSquaresFit) -> Vec<Option<f32>> {
    let (low, high) = self.power;
    let step = (high - low) / (STEPS - 1) as f32;
    let power = |index| low + step * index as f32;
    (0..STEPS)
      .map(|index| Some(fit.at(power(index)) * self.scale))
      .collect()
  }

  /// Where the usual power is, from 0 at the left edge to 1 at the right edge.
  fn place(&self) -> f32 {
    let (low, high) = self.power;
    (self.anchor - low) / (high - low)
  }

  fn chart(
    &self,
    comparison: &EstablishedCovariateComparison,
    unit: TemperatureUnit,
    cx: &App,
  ) -> Div {
    let palette = Palette::get(cx);
    let symbol = format::unit_symbol(unit);
    let mut series = Vec::new();
    let mut legend = Vec::new();
    let mut spoken = Vec::new();
    let hue = color(metric::TEMPERATURE);
    for (name, fit, hue) in [
      (
        Text::Baseline,
        &comparison.baseline_fit,
        palette.muted_foreground,
      ),
      (Text::Recently, &comparison.recent_fit, hue),
    ] {
      let Some(fit) = fit else { continue };
      let line = Series::line(hue, self.points(fit));
      series.push(if name == Text::Baseline {
        line.dashed()
      } else {
        line
      });
      let slope = fit.slope * self.scale;
      let text = format!("{}: {slope:.2} {symbol}/W", t(cx, name));
      spoken.push(text.clone());
      legend.push(
        div()
          .flex()
          .items_center()
          .gap_2()
          .child(div().w(px(12.)).h(px(3.)).rounded_full().bg(hue))
          .child(note(text, cx)),
      );
    }
    let values = series.iter().flat_map(|series| &series.points);
    let axis = Axis::around(values.flatten().copied(), |value| format!("{value:.0}°"));
    let (low, high) = self.power;
    let watts = [0., 0.5, 1.].map(|place| {
      let power = low + (high - low) * place;
      (place, format!("{power:.0} W").into())
    });
    let mark = (self.place() * (STEPS - 1) as f32).round() as usize;
    let title = format!("{} ({symbol})", t(cx, Text::AboveRoomByPower));
    div()
      .flex()
      .flex_col()
      .flex_grow(1.)
      .flex_basis(px(CHART_WIDTH))
      .min_w_0()
      .gap_2()
      .child(
        div()
          .text_size(px(14.))
          .child(heading_label(title.clone(), 3)),
      )
      .child(div().flex().flex_wrap().gap_x_5().children(legend))
      .child(
        div()
          .id("cooling-by-power")
          .role(Role::Image)
          .aria_label(format!("{title}: {}", spoken.join(", ")))
          .h(px(180.))
          .w_full()
          .child(
            Chart::new(series, axis)
              .fixed_times(watts.to_vec())
              .marks(vec![mark]),
          ),
      )
      .child(
        note(
          message::above_room_lines_note(cx, format!("{:.1} W", self.anchor)),
          cx,
        )
        .max_w(relative(1.)),
      )
  }
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;

  use super::*;
  use crate::{backend::demo, text::i18n::Language};

  fn comparison() -> EstablishedCovariateComparison {
    match demo::cooling().covariates {
      CoolingCovariateComparison::Established(comparison) => *comparison,
      CoolingCovariateComparison::Establishing { .. } => panic!("no baseline"),
    }
  }

  #[test]
  fn the_lines_cover_the_usual_power_of_both() {
    let mut comparison = comparison();
    comparison.package_power.baseline = Some(20.);
    comparison.package_power.recent = Some(40.);
    let lines = Lines::new(&comparison, TemperatureUnit::Fahrenheit).unwrap();
    assert_eq!(lines.power, (10., 60.));
    assert_eq!(lines.place(), 0.2);
    let fit = LeastSquaresFit {
      slope: 0.5,
      intercept: 5.,
      pearson_r: 1.,
      paired_minutes: 60,
    };
    let points = lines.points(&fit);
    assert_eq!(points.first(), Some(&Some(18.)));
    assert_eq!(points.last(), Some(&Some(63.)));

    let unit = TemperatureUnit::Celsius;
    comparison.package_power.recent = None;
    assert_eq!(Lines::new(&comparison, unit).unwrap().power, (10., 30.));
    comparison.package_power.baseline = None;
    assert_eq!(Lines::new(&comparison, unit), None);
  }

  #[gpui::test]
  fn what_moved_is_named_with_its_change(cx: &mut TestAppContext) {
    cx.update(|cx| {
      crate::prepare(Settings::in_memory(), cx);
      Settings::update(cx, |values| values.language = Some(Language::En));
      let unit = TemperatureUnit::Celsius;
      let mut comparison = comparison();
      let rows = factors(&comparison, unit, cx);
      assert_eq!(
        summary(&comparison, &rows, unit, cx),
        [
          "At the same package power, the difference between the CPU and the room \
           changed by +0.8°C from the baseline.",
          "Moved with it: CPU Fan (+29 RPM).",
          "Within the range of the baseline: CPU package power, Chassis Fan 1, Time \
           at CPU load “Idle”.",
        ]
      );

      // What was never recorded is neither zero nor within the range.
      comparison.package_power = FactorComparison {
        baseline: None,
        recent: None,
        change: None,
        judgement: FactorJudgement::Absent,
      };
      comparison.delta_at_baseline_median_power = None;
      let rows = factors(&comparison, unit, cx);
      assert_eq!(rows[0].values, [None, None, None]);
      assert_eq!(rows[0].tag, Text::NotRecorded);
      let lines = summary(&comparison, &rows, unit, cx);
      assert_eq!(lines.len(), 2);
      assert!(!lines[1].contains("power"), "{}", lines[1]);
    });
  }
}
