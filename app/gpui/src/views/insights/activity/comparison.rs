//! The apps that kept the CPU or GPU busy next to each other: one row per app
//! over the whole period, with one reading of the machine to compare them by. A
//! row opens to the times the app was busy.

use std::{cmp::Ordering, collections::BTreeMap};

use chrono::{DateTime, Utc};
use gpui::{
  Anchor, AnyElement, App, Context, Div, FontWeight, ParentElement, Role, SharedString,
  Stateful, Styled, div, prelude::*, px,
};
use gpui_component::button::Button;
use hardviz_persistence::workload_period::{MetricSummary, WorkloadPeriod};

use super::{Activity, ActivityView, clock_span, notes};
use crate::{
  appearance::theme::Palette,
  insights::activity::{self, Day},
  saved::settings::{Settings, TemperatureUnit},
  text::{
    format,
    i18n::{Text, language, message, t},
  },
  ui::{
    icon::{Icon, icon},
    label::named,
    parts::{
      card, choice_menu, expander, note, numeric, reading_cell, sideways, sorted_header,
    },
  },
};

const NAME_WIDTH: f32 = 160.;
const STATISTIC_WIDTH: f32 = 72.;

/// What an activity recorded, of the app or of the whole machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
  AppCpu,
  AppGpu,
  CpuTemperature,
  GpuTemperature,
  CpuUsage,
  GpuUsage,
  MemoryUsage,
  GpuMemory,
  CpuPower,
  GpuPower,
  PackagePower,
  AnePower,
}

impl Reading {
  pub const MACHINE: [Self; 10] = [
    Self::CpuTemperature,
    Self::GpuTemperature,
    Self::CpuUsage,
    Self::GpuUsage,
    Self::MemoryUsage,
    Self::GpuMemory,
    Self::CpuPower,
    Self::GpuPower,
    Self::PackagePower,
    Self::AnePower,
  ];

  pub fn title(self) -> Text {
    match self {
      Self::AppCpu => Text::AppCpuUsage,
      Self::AppGpu => Text::AppGpuUsage,
      Self::CpuTemperature => Text::CpuTemperature,
      Self::GpuTemperature => Text::GpuTemperature,
      Self::CpuUsage => Text::MachineCpuUsage,
      Self::GpuUsage => Text::MachineGpuUsage,
      Self::MemoryUsage => Text::MachineMemoryUsage,
      Self::GpuMemory => Text::GpuMemory,
      Self::CpuPower => Text::CpuPowerHistory,
      Self::GpuPower => Text::GpuPowerHistory,
      Self::PackagePower => Text::PackagePowerHistory,
      Self::AnePower => Text::AnePowerHistory,
    }
  }

  /// Whether it is of the GPU the user chooses.
  pub fn is_of_gpu(self) -> bool {
    matches!(
      self,
      Self::GpuTemperature | Self::GpuUsage | Self::GpuMemory
    )
  }

  fn of(self, period: &WorkloadPeriod, gpu: Option<&str>) -> MetricSummary {
    let system = &period.system;
    let gpu = || activity::gpu(period, gpu);
    match self {
      Self::AppCpu => period.process_cpu_usage,
      Self::AppGpu => period.process_gpu_usage,
      Self::CpuTemperature => system.cpu_temperature,
      Self::GpuTemperature => gpu().map(|gpu| gpu.temperature).unwrap_or_default(),
      Self::CpuUsage => system.cpu_usage,
      Self::GpuUsage => gpu().map(|gpu| gpu.usage).unwrap_or_default(),
      Self::MemoryUsage => system.memory_usage,
      Self::GpuMemory => gpu().map(|gpu| gpu.dedicated_memory).unwrap_or_default(),
      Self::CpuPower => system.cpu_power,
      Self::GpuPower => system.gpu_power,
      Self::PackagePower => system.package_power,
      Self::AnePower => system.ane_power,
    }
  }

  fn show(self, value: f64, unit: TemperatureUnit) -> String {
    match self {
      Self::CpuTemperature | Self::GpuTemperature => {
        format::exact_temperature(value as f32, unit)
      }
      Self::CpuPower | Self::GpuPower | Self::PackagePower | Self::AnePower => {
        format!("{value:.1} W")
      }
      // Recorded in KiB.
      Self::GpuMemory => format!("{:.1} GB", value / 1024. / 1024.),
      _ => format!("{value:.1}%"),
    }
  }

  /// The highest peak of the periods, and their average. A period counts by the
  /// minutes it has a reading of.
  fn over(self, periods: &[&WorkloadPeriod], gpu: Option<&str>) -> MetricSummary {
    let known = periods.iter().filter_map(|period| {
      let summary = self.of(period, gpu);
      Some((summary.avg?, summary.recorded_minutes))
    });
    let (total, minutes) = known.fold((0., 0), |(total, all), (average, minutes)| {
      (total + average * f64::from(minutes), all + minutes)
    });
    let peaks = periods.iter().filter_map(|period| self.of(period, gpu).max);
    MetricSummary {
      avg: (minutes > 0).then(|| total / f64::from(minutes)),
      max: peaks.reduce(f64::max),
      recorded_minutes: minutes,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Statistic {
  Average,
  Maximum,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
  App,
  Latest,
  Minutes,
  Cpu(Statistic),
  Gpu(Statistic),
  Machine(Statistic),
}

impl Column {
  /// The first two go below the names when these need the room.
  pub fn shown(width: f32) -> Vec<Self> {
    use Statistic::{Average, Maximum};
    let mut shown = vec![Self::App, Self::Latest, Self::Minutes];
    for column in [Self::Cpu, Self::Gpu, Self::Machine] {
      shown.extend([column(Average), column(Maximum)]);
    }
    for optional in [Self::Latest, Self::Minutes] {
      let needed: f32 = shown.iter().filter_map(|column| column.width()).sum();
      if needed + NAME_WIDTH > width {
        shown.retain(|column| *column != optional);
      }
    }
    shown
  }

  pub fn title(self) -> Text {
    match self {
      Self::App => Text::App,
      Self::Latest => Text::LastActive,
      Self::Minutes => Text::MinutesUnderLoad,
      Self::Cpu(statistic) | Self::Gpu(statistic) | Self::Machine(statistic) => {
        match statistic {
          Statistic::Average => Text::Average,
          Statistic::Maximum => Text::Maximum,
        }
      }
    }
  }

  /// `None` takes the space the others leave.
  fn width(self) -> Option<f32> {
    match self {
      Self::App => None,
      Self::Latest => Some(130.),
      Self::Minutes => Some(130.),
      _ => Some(STATISTIC_WIDTH),
    }
  }

  pub fn sized(self) -> Div {
    match self.width() {
      Some(width) => div().w(px(width)).flex_none().text_right(),
      None => div().flex_1().min_w_0(),
    }
  }
}

/// The user's choices. The rows are ordered by one column, the latest or largest
/// first.
#[derive(Debug, Clone, Copy)]
pub struct Choice {
  pub sort: Column,
  pub machine: Reading,
}

impl Default for Choice {
  fn default() -> Self {
    Self {
      sort: Column::Latest,
      machine: Reading::CpuTemperature,
    }
  }
}

impl Choice {
  /// The whole name of a column, whose title can be below that of its reading.
  fn name(self, column: Column, cx: &App) -> String {
    let title = t(cx, column.title());
    let reading = match column {
      Column::Cpu(_) => Text::AppCpuUsage,
      Column::Gpu(_) => Text::AppGpuUsage,
      Column::Machine(_) => self.machine.title(),
      _ => return title.to_owned(),
    };
    format!("{} {title}", t(cx, reading))
  }

  fn value(
    self,
    column: Column,
    periods: &[&WorkloadPeriod],
    gpu: Option<&str>,
  ) -> Option<(Reading, f64)> {
    let (reading, statistic) = match column {
      Column::Cpu(statistic) => (Reading::AppCpu, statistic),
      Column::Gpu(statistic) => (Reading::AppGpu, statistic),
      Column::Machine(statistic) => (self.machine, statistic),
      Column::App | Column::Latest | Column::Minutes => return None,
    };
    let summary = reading.over(periods, gpu);
    let value = match statistic {
      Statistic::Average => summary.avg,
      Statistic::Maximum => summary.max,
    };
    Some((reading, value?))
  }

  /// What a column says about one activity, or about all those of an app.
  pub fn cell(
    self,
    column: Column,
    periods: &[&WorkloadPeriod],
    gpu: Option<&str>,
    unit: TemperatureUnit,
    date_time: &str,
    cx: &App,
  ) -> Stateful<Div> {
    let text = match column {
      Column::App => Some(String::new()),
      Column::Latest => Some(when(latest(periods), date_time)),
      Column::Minutes => Some(format::duration(minutes(periods) * 60, cx)),
      _ => self
        .value(column, periods, gpu)
        .map(|(reading, value)| reading.show(value, unit)),
    };
    let name = self.name(column, cx);
    let cell = column.sized().id(SharedString::from(name.clone()));
    let spoken = text.as_deref().unwrap_or(t(cx, Text::NotRecorded));
    reading_cell(cell, &name, spoken)
      .child(numeric(text.unwrap_or_else(|| format::MISSING.into())))
  }

  fn compare(
    self,
    a: &[&WorkloadPeriod],
    b: &[&WorkloadPeriod],
    gpu: Option<&str>,
  ) -> Ordering {
    let value = |periods| self.value(self.sort, periods, gpu).map(|(_, value)| value);
    let order = match self.sort {
      Column::App | Column::Latest => Ordering::Equal,
      Column::Minutes => minutes(b).cmp(&minutes(a)),
      _ => match (value(a), value(b)) {
        (Some(a), Some(b)) => b.total_cmp(&a),
        // Without a reading it is last, and not a zero.
        (a, b) => b.is_some().cmp(&a.is_some()),
      },
    };
    order.then_with(|| latest(b).cmp(&latest(a)))
  }

  /// Every app with its activities, the latest first.
  pub fn apps<'a>(
    self,
    days: &'a [Day],
    gpu: Option<&str>,
  ) -> Vec<(&'a str, Vec<&'a WorkloadPeriod>)> {
    let mut apps = BTreeMap::<&str, Vec<&WorkloadPeriod>>::new();
    for period in days.iter().flat_map(|day| &day.periods) {
      apps.entry(&period.process_name).or_default().push(period);
    }
    let mut apps: Vec<_> = apps.into_iter().collect();
    apps.sort_by(|(_, a), (_, b)| self.compare(a, b, gpu));
    apps
  }
}

/// The readings of the machine that were recorded at all, and the chosen one.
pub fn recorded(days: &[Day], chosen: Reading, gpu: Option<&str>) -> Vec<Reading> {
  let mut readings = Reading::MACHINE.to_vec();
  let periods = || days.iter().flat_map(|day| &day.periods);
  readings.retain(|reading| {
    *reading == chosen || periods().any(|period| reading.of(period, gpu).max.is_some())
  });
  readings
}

fn latest(periods: &[&WorkloadPeriod]) -> Option<DateTime<Utc>> {
  periods.iter().map(|period| period.end).max()
}

fn when(time: Option<DateTime<Utc>>, pattern: &str) -> String {
  let time = time.map(|time| time.with_timezone(&chrono::Local));
  time.map_or_else(String::new, |time| time.format(pattern).to_string())
}

fn minutes(periods: &[&WorkloadPeriod]) -> i64 {
  let minutes = periods
    .iter()
    .map(|period| i64::from(period.high_load_minutes));
  minutes.sum()
}

/// The names of the readings, above the average and the maximum of each.
pub fn groups(machine: Reading, cx: &App) -> Div {
  let group = |reading: Reading| {
    div()
      .w(px(STATISTIC_WIDTH * 2.))
      .flex_none()
      .pl_3()
      .text_right()
      .child(t(cx, reading.title()))
  };
  div()
    .flex()
    .items_end()
    .justify_end()
    .text_size(px(12.))
    .line_height(px(16.))
    .font_weight(FontWeight::MEDIUM)
    .children([Reading::AppCpu, Reading::AppGpu, machine].map(group))
}

impl ActivityView {
  /// The readings the machine recorded, of which one is next to those of the apps.
  pub(super) fn machine_choice(
    &self,
    activity: &Activity,
    gpu: Option<&str>,
    cx: &mut Context<Self>,
  ) -> Div {
    let current = self.choice.machine;
    let readings = recorded(&activity.days, current, gpu);
    let name = t(cx, Text::MachineReading);
    let view = cx.entity().downgrade();
    let button = Button::new("machine-reading")
      .label(t(cx, current.title()))
      .accessibility_label(format!("{name}: {}", t(cx, current.title())));
    let choices = readings
      .iter()
      .map(|reading| (t(cx, reading.title()).into(), *reading == current))
      .collect();
    let button = choice_menu(button, Anchor::TopLeft, choices, move |index, _, cx| {
      let _ = view.update(cx, |this, cx| {
        if let Some(reading) = readings.get(index) {
          this.choice.machine = *reading;
          cx.notify();
        }
      });
    });
    div()
      .flex()
      .flex_none()
      .items_center()
      .gap_3()
      .child(note(name, cx))
      .child(button)
  }

  pub(super) fn comparison(
    &self,
    activity: &Activity,
    gpu: Option<&str>,
    width: f32,
    graph_columns: usize,
    cx: &mut Context<Self>,
  ) -> Div {
    let palette = Palette::get(cx);
    let columns = Column::shown(width);
    let unit = Settings::get(cx).values().temperature_unit;
    let choice = self.choice;
    let date_time = format!("{} %H:%M", language(cx).short_date_pattern());
    let cells =
      |periods: &[&WorkloadPeriod], is_app: bool, cx: &App| -> Vec<AnyElement> {
        let cells = columns.iter().skip(1);
        cells
          .map(|column| match column {
            // The name of an activity is its time.
            Column::Latest if !is_app => column.sized().into_any_element(),
            _ => {
              let cell = choice.cell(*column, periods, gpu, unit, &date_time, cx);
              named(cell).into_any_element()
            }
          })
          .collect()
      };
    let line = palette.muted_foreground.opacity(0.2);
    let other: f32 = columns.iter().filter_map(|column| column.width()).sum();
    let mut table = div()
      .id("comparison-table")
      .role(Role::Table)
      .aria_label(t(cx, Text::ActivityByApp))
      .flex()
      .flex_col()
      .w_full()
      .min_w(px(other + NAME_WIDTH))
      .child(groups(choice.machine, cx))
      .child(self.comparison_header(&columns, cx));
    for (name, periods) in choice.apps(&activity.days, gpu) {
      let is_open = self.open_apps.contains(name);
      let mut about = vec![message::activity_count(cx, periods.len() as i64)];
      if !columns.contains(&Column::Latest) {
        about.push(when(latest(&periods), &date_time));
      }
      if !columns.contains(&Column::Minutes) {
        about.push(format::duration(minutes(&periods) * 60, cx));
      }
      let title = div()
        .min_w_0()
        .child(
          div()
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .child(name.to_owned()),
        )
        .child(named(
          div().flex().flex_wrap().gap_x_3().children(
            about
              .iter()
              // A line ends between two of them, not between a number and its unit.
              .map(|text| note(text.clone(), cx).whitespace_nowrap()),
          ),
        ))
        .when(
          periods.iter().any(|period| period.generic_runtime),
          |title| title.child(note(t(cx, Text::GenericRuntime), cx)),
        );
      let app = name.to_owned();
      let caret = if is_open {
        Icon::CaretUp
      } else {
        Icon::CaretDown
      };
      let row = div()
        .id(SharedString::from(format!("app-{name}")))
        .role(Role::Row)
        .aria_label(name.to_owned())
        .aria_description(about.join("   "))
        .tab_index(0)
        .flex()
        .items_center()
        .py_2()
        .border_t_1()
        .border_color(line)
        .cursor_pointer()
        .hover(|style| style.bg(palette.muted.opacity(0.5)))
        .focus_visible(|style| style.bg(palette.muted))
        .child(
          Column::App
            .sized()
            .flex()
            .items_center()
            .gap_2()
            .child(icon(caret, px(12.), palette.muted_foreground).flex_none())
            .child(self.icons.show(name, 20., cx))
            .child(title),
        )
        .children(cells(&periods, true, cx));
      let view = cx.weak_entity();
      table = table.child(expander(row, is_open, move |_, cx| {
        let _ = view.update(cx, |this, cx| {
          if !this.open_apps.remove(&app) {
            this.open_apps.insert(app.clone());
          }
          cx.notify();
        });
      }));
      if !is_open {
        continue;
      }
      for period in periods {
        let key = activity::key(period);
        let graphs = self.graphs.as_ref().filter(|graphs| graphs.of == key);
        let start = period.start.with_timezone(&chrono::Local);
        let day = start.format(language(cx).short_date_pattern());
        let span = clock_span(period.start, period.end, language(cx));
        let time = format!("{day} {span}");
        table = table
          .child(
            div()
              .id(SharedString::from(format!("activity-{key:?}")))
              .role(Role::Row)
              .aria_label(time.clone())
              .flex()
              .py_2()
              .border_t_1()
              .border_color(line)
              .child(
                Column::App
                  .sized()
                  .pl_5()
                  .child(named(numeric(time.clone())))
                  .children(notes(period, cx))
                  .child(div().flex().child(self.graphs_button(
                    key,
                    &time,
                    graphs.is_some(),
                    cx,
                  ))),
              )
              .children(cells(&[period], false, cx)),
          )
          // As wide as the window shows, where the table itself can be wider.
          .children(graphs.map(|graphs| {
            let charts = self.charts(graphs, graph_columns, cx);
            div().w_full().max_w(px(width)).child(charts)
          }));
      }
    }
    // Below the width of the table the rest is reached sideways, so that no name and
    // no reading is cut off.
    card(cx)
      .text_size(px(13.))
      .child(sideways("comparison", &self.table_scroll, table))
  }

  fn comparison_header(&self, columns: &[Column], cx: &mut Context<Self>) -> Div {
    let palette = Palette::get(cx);
    // What is below the names orders by a header above them.
    let below: Vec<_> = [Column::Latest, Column::Minutes]
      .into_iter()
      .filter(|column| !columns.contains(column))
      .collect();
    let mut headers = Vec::new();
    for column in columns {
      headers.push(match column {
        Column::App if below.is_empty() => {
          column.sized().truncate().child(t(cx, column.title()))
        }
        Column::App => {
          let below = below.iter().map(|column| self.order_by(*column, cx));
          column.sized().children(below.collect::<Vec<_>>())
        }
        _ => {
          let header = self.order_by(*column, cx);
          column.sized().child(header.justify_end())
        }
      });
    }
    div()
      .flex()
      .items_center()
      .min_h(px(32.))
      .font_weight(FontWeight::BOLD)
      .text_color(palette.muted_foreground)
      .children(headers)
  }

  fn order_by(&self, column: Column, cx: &mut Context<Self>) -> Stateful<Div> {
    let palette = Palette::get(cx);
    let title = t(cx, column.title());
    let is_sorted = self.choice.sort == column;
    let name = self.choice.name(column, cx);
    let header = div()
      .id(SharedString::from(name.clone()))
      .role(Role::ColumnHeader)
      .aria_label(name);
    sorted_header(header, is_sorted.then_some(true), cx)
      .tab_index(0)
      .flex()
      .items_center()
      .gap_1()
      .rounded(px(6.))
      .cursor_pointer()
      .child(div().min_w_0().truncate().child(title))
      .when(is_sorted, |header| {
        header.text_color(palette.foreground).child(icon(
          Icon::CaretDown,
          px(12.),
          palette.foreground,
        ))
      })
      .hover(|style| style.text_color(palette.foreground))
      .focus_visible(|style| style.bg(palette.muted))
      .on_click(cx.listener(move |this, _, _, cx| {
        this.choice.sort = column;
        cx.notify();
      }))
  }
}

#[cfg(test)]
mod tests {
  use chrono::{Duration, TimeZone};
  use hardviz_persistence::workload_period::SystemSummary;

  use super::*;

  fn period(name: &str, hour: i64, cpu: Option<f64>, minutes: u32) -> WorkloadPeriod {
    let start = Utc.timestamp_opt(1_800_000_000, 0).unwrap() + Duration::hours(hour);
    let summary = MetricSummary {
      avg: cpu,
      max: cpu.map(|cpu| cpu * 2.),
      recorded_minutes: cpu.map_or(0, |_| minutes),
    };
    WorkloadPeriod {
      process_name: name.into(),
      generic_runtime: false,
      start,
      end: start + Duration::minutes(minutes.into()),
      high_load_minutes: minutes,
      process_cpu_usage: summary,
      process_gpu_usage: MetricSummary::default(),
      gpu_usage_recorded: true,
      overlapping_process_names: Vec::new(),
      system: SystemSummary::default(),
      gpus: Vec::new(),
    }
  }

  #[test]
  fn a_long_activity_counts_more_and_an_unknown_one_not_at_all() {
    let (long, short) = (period("a", 0, Some(10.), 30), period("a", 2, Some(40.), 10));
    let unknown = period("a", 4, None, 60);
    let summary = Reading::AppCpu.over(&[&long, &short, &unknown], None);
    assert_eq!((summary.avg, summary.max), (Some(17.5), Some(80.)));
    let none = Reading::AppCpu.over(&[&unknown], None);
    assert_eq!((none.avg, none.max), (None, None));
  }

  #[test]
  fn the_apps_are_ordered_by_the_chosen_column() {
    let days = activity::by_day(vec![
      period("early", 0, Some(50.), 20),
      period("late", 3, Some(5.), 10),
      period("unknown", 1, None, 5),
      period("late", 2, Some(5.), 15),
    ]);
    let order = |sort| {
      let choice = Choice {
        sort,
        ..Choice::default()
      };
      let apps = choice.apps(&days, None);
      apps.into_iter().map(|(name, _)| name).collect::<Vec<_>>()
    };
    assert_eq!(order(Column::Latest), ["late", "unknown", "early"]);
    assert_eq!(order(Column::Minutes), ["late", "early", "unknown"]);
    let by_cpu = order(Column::Cpu(Statistic::Average));
    assert_eq!(by_cpu, ["early", "late", "unknown"]);
  }

  #[test]
  fn only_recorded_readings_are_offered() {
    let days = activity::by_day(vec![period("a", 0, Some(1.), 5)]);
    let offered = recorded(&days, Reading::CpuPower, None);
    assert_eq!(offered, [Reading::CpuPower]);
  }

  #[test]
  fn a_narrow_table_keeps_the_readings() {
    assert_eq!(Column::shown(1_000.).len(), 9);
    let narrow = Column::shown(600.);
    assert!(!narrow.contains(&Column::Minutes));
    assert!(narrow.contains(&Column::Machine(Statistic::Maximum)));
  }
}
