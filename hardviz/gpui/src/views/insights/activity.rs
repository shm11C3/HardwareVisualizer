//! Which apps kept the CPU or GPU busy, day by day, and what the machine did
//! meanwhile.

mod comparison;

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Datelike, Local, NaiveDate, Utc};
use gpui::{
  AnyElement, App, Context, Div, FontWeight, Hsla, IntoElement, ParentElement, Render,
  Role, ScrollHandle, SharedString, Stateful, Styled, Task, Window, div, prelude::*, px,
  relative,
};
use gpui_component::{
  Sizable,
  button::{Button, ButtonVariants},
};
use hardviz_persistence::workload_period::{MetricSummary, WorkloadPeriod};

use self::comparison::Choice;
use super::{
  chart_card::{CHART_HEIGHT, Metric, Pointer},
  column,
  timeline::{AppIcons, driver_color, timeline},
};
use crate::{
  appearance::theme::{Palette, color, metric},
  backend::Backend,
  insights::{
    activity::{self, Day, Driver, Hours, Key, Reach, Rule},
    history::{Band, History, Range, Read},
  },
  monitoring::live::Loadable,
  notices::history_problem,
  saved::{
    settings::{self, Settings, TemperatureUnit},
    view_state::ViewState,
  },
  text::{
    format,
    i18n::{Language, Text, language, message, t},
  },
  ui::{
    chart::{Axis, ChartEvent},
    icon::{Icon, icon},
    label::{heading_label, label},
    layout::content_width,
    parts::{
      CARD_PADDING, card, expander, load_failure, note, numeric, placeholder, segmented,
      skeleton,
    },
  },
};

const TWO_COLUMNS: f32 = 860.;

struct Activity {
  rule: Rule,
  days: Vec<Day>,
  gpus: Vec<String>,
  busiest_gpu: Option<String>,
}

impl Activity {
  fn find(&self, key: &Key) -> Option<&WorkloadPeriod> {
    let mut periods = self.days.iter().flat_map(|day| &day.periods);
    periods.find(|period| activity::key(period) == *key)
  }

  /// The GPU the user chose, or the one that did the most work.
  fn gpu(&self, cx: &App) -> Option<String> {
    let chosen = ViewState::get(cx).activity_gpu.clone();
    chosen
      .filter(|name| self.gpus.contains(name))
      .or_else(|| self.busiest_gpu.clone())
  }
}

/// The graphs of the machine during one activity, below its card.
struct Graphs {
  of: Key,
  gpu: Option<String>,
  history: Loadable<History>,
  reading: Option<Task<()>>,
  hover: Option<usize>,
}

/// The load of the machine on one day, for its timeline.
struct Load {
  range: Range,
  gpu: Option<String>,
  /// `None` when it could not be read.
  read_at: Option<DateTime<Utc>>,
  history: Option<History>,
  _reading: Task<()>,
}

impl Load {
  /// What could not be read is read again the next time, and what was known of it
  /// stays. The timeline says when each app was busy without it.
  fn apply(&mut self, result: Result<History, String>) {
    let is_complete = match result {
      Ok(mut history) => {
        let known = self.history.take();
        let is_read = |band: &mut Read<Band>, known: Option<Read<Band>>| {
          let Err(error) = band else { return true };
          tracing::warn!(%error, "part of the activity load could not be read");
          if let Some(known) = known.filter(Result::is_ok) {
            *band = known;
          }
          false
        };
        let (cpu, gpu) = known.map(|known| (known.cpu, known.gpu)).unzip();
        let has_cpu = is_read(&mut history.cpu, cpu);
        let gpu = gpu.flatten().map(|gpu| gpu.usage);
        let has_gpu = match &mut history.gpu {
          Some(new) => is_read(&mut new.usage, gpu),
          None => true,
        };
        self.history = Some(history);
        has_cpu && has_gpu
      }
      Err(error) => {
        tracing::warn!(%error, "activity load read failed");
        false
      }
    };
    if !is_complete {
      self.read_at = None;
    }
  }
}

pub struct ActivityView {
  activity: Loadable<Activity>,
  reading: Option<Task<()>>,
  is_visible: bool,
  /// Whether a day is open, for the days the user opened or closed. Without that
  /// only the latest one is.
  toggled: BTreeMap<NaiveDate, bool>,
  /// Shows a row per app instead of the days.
  compares: bool,
  choice: Choice,
  /// The apps whose activities are listed below them.
  open_apps: BTreeSet<String>,
  table_scroll: ScrollHandle,
  graphs: Option<Graphs>,
  loads: BTreeMap<NaiveDate, Load>,
  icons: AppIcons,
  /// The apps `icons` was read for.
  known: BTreeSet<String>,
  reading_icons: Option<Task<()>>,
}

impl ActivityView {
  pub fn new() -> Self {
    Self {
      activity: Loadable::Loading,
      reading: None,
      is_visible: false,
      toggled: BTreeMap::new(),
      compares: false,
      choice: Choice::default(),
      open_apps: BTreeSet::new(),
      table_scroll: ScrollHandle::new(),
      graphs: None,
      loads: BTreeMap::new(),
      icons: AppIcons::default(),
      known: BTreeSet::new(),
      reading_icons: None,
    }
  }

  pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
    if self.is_visible == visible {
      return;
    }
    self.is_visible = visible;
    if visible {
      self.read(cx);
    } else {
      self.reading = None;
    }
  }

  /// The load of every open day that is not known yet, or not to its end.
  fn read_loads(&mut self, cx: &mut Context<Self>) {
    let Some(activity) = self.activity.ready() else {
      return;
    };
    let gpu = activity.gpu(cx);
    let open = activity.days.iter().enumerate();
    let open = open.filter(|(index, day)| self.is_open(*index, day.date));
    let missing: Vec<_> = open
      .map(|(_, day)| (day.date, Hours::around(&day.periods).range()))
      .filter(|(date, range)| {
        let load = self.loads.get(date);
        load.is_none_or(|load| {
          let is_complete = load.read_at.is_some_and(|time| time > range.end);
          !is_complete || load.range != *range || load.gpu != gpu
        })
      })
      .collect();
    for (date, range) in missing {
      let fetch = Backend::get(cx).history(range, gpu.clone());
      let reading = cx.spawn(async move |this, cx| {
        let result = fetch.settle().await;
        let _ = this.update(cx, |this, cx| {
          if let Some(load) = this.loads.get_mut(&date) {
            load.apply(result);
          }
          cx.notify();
        });
      });
      // What was read of the same hours stays on screen meanwhile.
      let known = self.loads.remove(&date);
      let known = known.filter(|load| load.range == range && load.gpu == gpu);
      let load = Load {
        range,
        gpu: gpu.clone(),
        read_at: Some(crate::clock::now()),
        history: known.and_then(|load| load.history),
        _reading: reading,
      };
      self.loads.insert(date, load);
    }
  }

  fn read_icons(&mut self, cx: &mut Context<Self>) {
    let Some(activity) = self.activity.ready() else {
      return;
    };
    let names = activity.days.iter().flat_map(|day| day.names());
    let names: BTreeSet<String> = names.map(str::to_owned).collect();
    if names.is_subset(&self.known) {
      return;
    }
    let fetch = Backend::get(cx).app_icons(names.iter().cloned().collect());
    self.reading_icons = Some(cx.spawn(async move |this, cx| {
      let result = fetch.settle().await;
      let _ = this.update(cx, |this, cx| match result {
        Ok(icons) => {
          std::mem::replace(&mut this.icons, AppIcons::new(icons)).release(cx);
          this.known = names;
          cx.notify();
        }
        // Every app has the general icon then.
        Err(error) => tracing::warn!(%error, "app icons read failed"),
      });
    }));
  }

  fn is_open(&self, index: usize, date: NaiveDate) -> bool {
    self.toggled.get(&date).copied().unwrap_or(index == 0)
  }

  fn toggle_graphs(&mut self, of: Key, cx: &mut Context<Self>) {
    if self.graphs.take_if(|graphs| graphs.of == of).is_none() {
      self.graphs = Some(Graphs {
        of,
        gpu: None,
        history: Loadable::Loading,
        reading: None,
        hover: None,
      });
      self.read_graphs(cx);
    }
    cx.notify();
  }

  /// What was read before stays on screen until the new values are there, but never
  /// under the name of another GPU.
  fn read_graphs(&mut self, cx: &mut Context<Self>) {
    let (Some(graphs), Some(activity)) = (&mut self.graphs, self.activity.ready()) else {
      return;
    };
    let Some(period) = activity.find(&graphs.of) else {
      return;
    };
    let range = activity::graph_range(period, crate::clock::now());
    let gpu = activity.gpu(cx);
    if graphs.gpu != gpu {
      graphs.gpu = gpu.clone();
      graphs.history = Loadable::Loading;
    }
    let fetch = Backend::get(cx).history(range, gpu);
    graphs.reading = Some(cx.spawn(async move |this, cx| {
      let result = fetch.settle().await;
      let _ = this.update(cx, |this, cx| {
        if let Some(graphs) = &mut this.graphs {
          graphs.history = match result {
            Ok(history) => Loadable::Ready(history),
            Err(error) => {
              tracing::warn!(%error, "activity graphs read failed");
              Loadable::Failed
            }
          };
          cx.notify();
        }
      });
    }));
  }

  fn read(&mut self, cx: &mut Context<Self>) {
    let backend = Backend::get(cx);
    if !backend.has_archive() {
      return;
    }
    let end = crate::clock::now();
    let start = end - ViewState::get(cx).activity_reach.length();
    let fetch = backend.workload_periods(start, end);
    self.reading = Some(cx.spawn(async move |this, cx| {
      let result = fetch.settle().await;
      let _ = this.update(cx, |this, cx| {
        this.reading = None;
        this.activity = match result {
          Ok(found) => Loadable::Ready(Activity {
            rule: Rule::new(found.logical_processors),
            gpus: activity::gpu_names(&found.periods),
            busiest_gpu: activity::busiest_gpu(&found.periods),
            days: activity::by_day(found.periods),
          }),
          Err(error) => {
            tracing::warn!(%error, "activity read failed");
            Loadable::Failed
          }
        };
        // An activity that goes on has a later end now, and another GPU may be the
        // busiest one.
        this.read_graphs(cx);
        this.read_loads(cx);
        this.read_icons(cx);
        cx.notify();
      });
    }));
    cx.notify();
  }

  fn reach_choice(&self, cx: &mut Context<Self>) -> Div {
    let reach = ViewState::get(cx).activity_reach;
    let selected = Reach::ALL.iter().position(|other| *other == reach);
    let labels =
      Reach::ALL.map(|reach| message::period_days(cx, reach.length().num_days()).into());
    div().flex().flex_none().child(segmented(
      "activity-reach",
      labels,
      selected.unwrap_or(0),
      cx.listener(|this, index: &usize, _, cx| {
        if let Some(reach) = Reach::ALL.get(*index) {
          ViewState::update(cx, |state| state.activity_reach = *reach);
          this.read(cx);
        }
      }),
    ))
  }

  fn view_choice(&self, cx: &mut Context<Self>) -> Div {
    let views = [Text::ActivityByDay, Text::ActivityByApp];
    div().flex().flex_none().child(segmented(
      "activity-view",
      views.map(|view| t(cx, view).into()),
      usize::from(self.compares),
      cx.listener(|this, index: &usize, _, cx| {
        this.compares = *index == 1;
        cx.notify();
      }),
    ))
  }

  fn gpu_choice(gpus: &[String], shown: Option<&str>, cx: &mut Context<Self>) -> Div {
    let selected = gpus.iter().position(|name| Some(name.as_str()) == shown);
    let labels = gpus
      .iter()
      .map(|name| SharedString::from(format::short_gpu_name(name).to_owned()));
    let gpus = gpus.to_vec();
    div().flex().flex_none().child(segmented(
      "activity-gpu",
      labels.collect::<Vec<_>>(),
      selected.unwrap_or(0),
      cx.listener(move |this, index: &usize, _, cx| {
        let name = gpus.get(*index).cloned();
        ViewState::update(cx, |state| state.activity_gpu = name);
        this.read_graphs(cx);
        this.read_loads(cx);
        cx.notify();
      }),
    ))
  }

  fn parts(&self, width: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
    if let Some(notice) = history_problem::notice(cx) {
      return vec![notice];
    }
    let mut parts = vec![self.reach_choice(cx).into_any_element()];
    if !Settings::get(cx).values().core.hardware_archive.enabled {
      parts.push(note(t(cx, Text::RecordingOff), cx).into_any_element());
    }
    let activity = match &self.activity {
      Loadable::Ready(activity) => activity,
      Loadable::Loading => {
        parts.push(skeleton(256.));
        return parts;
      }
      Loadable::Failed => {
        parts.push(
          load_failure(
            "retry-activity",
            Text::LoadFailed,
            cx.listener(|this, _, _, cx| {
              this.activity = Loadable::Loading;
              this.read(cx);
            }),
            cx,
          )
          .into_any_element(),
        );
        return parts;
      }
    };
    let rule = activity.rule;
    parts.push(
      note(
        message::activity_rule(
          cx,
          format!("{:.1}", rule.cpu),
          rule.gpu,
          rule.minutes,
          rule.heavy_cpu.round(),
          rule.heavy_gpu.round(),
          rule.gap,
        ),
        cx,
      )
      .flex_none()
      .into_any_element(),
    );
    if activity.days.is_empty() {
      parts.push(placeholder(t(cx, Text::ActivityNone), cx).into_any_element());
      return parts;
    }
    let gpu = activity.gpu(cx);
    parts.push(self.view_choice(cx).into_any_element());
    // On one line, so that the GPU does not push the table down when graphs open.
    let mut choices = div().flex().flex_none().flex_wrap().gap_3();
    if self.compares {
      choices = choices.child(self.machine_choice(activity, gpu.as_deref(), cx));
    }
    // The graphs of an activity show a GPU in either view.
    let shows_gpu = activity.gpus.len() > 1
      && (!self.compares || self.graphs.is_some() || self.choice.machine.is_of_gpu());
    if shows_gpu {
      choices = choices.child(Self::gpu_choice(&activity.gpus, gpu.as_deref(), cx));
    }
    if self.compares || shows_gpu {
      parts.push(choices.into_any_element());
    }
    let columns = if width >= TWO_COLUMNS { 2 } else { 1 };
    let is_refreshing = self.reading.is_some();
    let footnote = note(t(cx, Text::ActivityFootnote), cx).flex_none();
    if self.compares {
      let inner = width - CARD_PADDING * 2.;
      let table = self.comparison(activity, gpu.as_deref(), inner, columns, cx);
      let table = table.flex_none();
      let table = table.when(is_refreshing, |table| table.opacity(0.75));
      parts.extend([table.into_any_element(), footnote.into_any_element()]);
      return parts;
    }
    let days = activity.days.iter().enumerate().map(|(index, day)| {
      let is_open = self.is_open(index, day.date);
      div()
        .flex()
        .flex_col()
        .flex_none()
        .gap_3()
        .when(is_refreshing, |day| day.opacity(0.75))
        .child(self.day_title(day, is_open, cx))
        .when(is_open, |part| {
          let load = self.loads.get(&day.date);
          let load = load.and_then(|load| load.history.as_ref());
          part
            .child(timeline(day, rule, load, &self.icons, cx))
            .child(self.cards(day, rule, gpu.as_deref(), columns, cx))
        })
        .into_any_element()
    });
    parts.extend(days.collect::<Vec<_>>());
    parts.push(footnote.into_any_element());
    parts
  }

  /// Opens and closes the day. The apps are named, so a closed one still tells
  /// what it holds.
  fn day_title(&self, day: &Day, is_open: bool, cx: &mut Context<Self>) -> Stateful<Div> {
    let palette = Palette::get(cx);
    let title = day_name(day.date, cx);
    let date = day.date;
    let view = cx.weak_entity();
    let button = div()
      .id(SharedString::from(date.to_string()))
      .role(Role::Button)
      .aria_label(title.clone())
      .tab_index(0)
      .flex()
      .items_center()
      .gap_3()
      .px_2()
      .py_2()
      .rounded(px(8.))
      .border_b_1()
      .border_color(palette.muted_foreground.opacity(0.25))
      .cursor_pointer()
      .hover(|style| style.bg(palette.muted.opacity(0.5)))
      .focus_visible(|style| style.bg(palette.muted))
      .child(icon(
        if is_open {
          Icon::CaretUp
        } else {
          Icon::CaretDown
        },
        px(12.),
        palette.muted_foreground,
      ))
      .child(
        div()
          .flex_none()
          .text_size(px(15.))
          .font_weight(FontWeight::SEMIBOLD)
          .child(title),
      )
      .child(note(message::activity_count(cx, day.periods.len() as i64), cx).flex_none())
      .child(note(day.names().join(", "), cx).min_w_0().truncate());
    expander(button, is_open, move |_, cx| {
      let _ = view.update(cx, |this, cx| {
        this.toggled.insert(date, !is_open);
        this.read_loads(cx);
        cx.notify();
      });
    })
  }

  /// `time` tells the button from those of the other activities.
  fn graphs_button(
    &self,
    of: Key,
    time: &str,
    is_open: bool,
    cx: &mut Context<Self>,
  ) -> Button {
    let label = t(
      cx,
      if is_open {
        Text::ActivityHideGraphs
      } else {
        Text::ActivityShowGraphs
      },
    );
    Button::new(SharedString::from(format!("graphs-{}-{}", of.0, of.1)))
      .link()
      .small()
      .label(label)
      .accessibility_label(format!("{label}: {}, {time}", of.0))
      .on_click(cx.listener(move |this, _, _, cx| {
        this.toggle_graphs(of.clone(), cx);
      }))
  }

  fn cards(
    &self,
    day: &Day,
    rule: Rule,
    gpu: Option<&str>,
    columns: usize,
    cx: &mut Context<Self>,
  ) -> Div {
    let mut rows = div().flex().flex_col().gap_3();
    for periods in day.periods.chunks(columns) {
      let mut row = div().flex().gap_3();
      let mut graphs = None;
      for period in periods {
        let key = activity::key(period);
        let opened = self.graphs.as_ref().filter(|graphs| graphs.of == key);
        let is_open = opened.is_some();
        let time = clock_span(period.start, period.end, language(cx));
        let button = self.graphs_button(key, &time, is_open, cx);
        row = row.child(
          activity_card(period, rule, gpu, &self.icons, cx)
            .flex_1()
            .min_w_0()
            // There for every card, so that none moves when its graphs open.
            .border_1()
            .border_color(if is_open {
              Palette::get(cx).primary
            } else {
              gpui::transparent_black()
            })
            // At the bottom, also when the other card of the row is higher.
            .child(
              div()
                .flex()
                .flex_1()
                .items_end()
                .justify_end()
                .child(button),
            ),
        );
        graphs = graphs.or(opened);
      }
      if periods.len() < columns {
        // The last card is as wide as the ones above it.
        row = row.child(div().flex_1().px(px(CARD_PADDING + 1.)));
      }
      rows = rows.child(row);
      if let Some(graphs) = graphs {
        rows = rows.child(self.charts(graphs, columns, cx));
      }
    }
    rows
  }

  fn charts(
    &self,
    graphs: &Graphs,
    columns: usize,
    cx: &mut Context<Self>,
  ) -> AnyElement {
    let history = match &graphs.history {
      Loadable::Ready(history) => history,
      Loadable::Loading => return skeleton(CHART_HEIGHT),
      Loadable::Failed => {
        let retry = cx.listener(|this, _, _, cx| this.read_graphs(cx));
        return load_failure("retry-graphs", Text::LoadFailed, retry, cx)
          .into_any_element();
      }
    };
    let pointer = Pointer {
      hover: graphs.hover,
      ..Pointer::default()
    };
    let unit = Settings::get(cx).values().temperature_unit;
    let mut charts = metrics(history, unit, &Palette::get(cx))
      .into_iter()
      .peekable();
    let mut grid = div()
      .id("activity-graphs")
      .flex()
      .flex_col()
      .gap_3()
      .on_hover(cx.listener(|this, inside: &bool, _, cx| {
        if let Some(graphs) = this.graphs.as_mut().filter(|_| !inside) {
          graphs.hover = None;
          cx.notify();
        }
      }));
    while charts.peek().is_some() {
      let row = charts.by_ref().take(columns).map(|metric| {
        let on_event = cx.listener(|this, event: &ChartEvent, _, cx| {
          if let (ChartEvent::Hover(index), Some(graphs)) = (event, &mut this.graphs)
            && graphs.hover != Some(*index)
          {
            graphs.hover = Some(*index);
            cx.notify();
          }
        });
        let on_retry = cx.listener(|this, _, _, cx| this.read_graphs(cx));
        metric.card(
          history,
          pointer,
          move |event, window, cx| on_event(&event, window, cx),
          on_retry,
          cx,
        )
      });
      grid = grid.child(div().flex().gap_3().children(row.collect::<Vec<_>>()));
    }
    grid.into_any_element()
  }
}

/// Load, temperature and power, so that a cause is next to its effect.
fn metrics(history: &History, unit: TemperatureUnit, palette: &Palette) -> Vec<Metric> {
  let percent = |value: f32| format!("{value:.0}%");
  let usage = |id, title, symbol, hue, band| {
    Metric::new(id, title, symbol, hue, band).show(Axis::percent(), percent)
  };
  let temperature = |id, title, band| {
    let symbol = Icon::ThermometerLine;
    Metric::new(id, title, symbol, color(metric::TEMPERATURE), band).temperature(unit)
  };
  let power = |id, title, symbol, hue, band| {
    Metric::new(id, title, symbol, hue, band).if_reported(
      10.,
      |value| format!("{value:.0} W"),
      |value| format!("{value:.1} W"),
    )
  };
  let (cpu, card) = (Icon::Cpu, Icon::GraphicsCard);
  let gpu = history.gpu.as_ref();
  let mut metrics = vec![usage(
    "cpu",
    Text::CpuUsage,
    cpu,
    palette.load(settings::Load::Cpu),
    &history.cpu,
  )];
  metrics.extend(gpu.map(|gpu| {
    usage(
      "gpu",
      Text::GpuUsage,
      card,
      palette.load(settings::Load::Gpu),
      &gpu.usage,
    )
  }));
  metrics.push(temperature(
    "cpu-temperature",
    Text::CpuTemperature,
    &history.cpu_temperature,
  ));
  metrics.extend(
    gpu.map(|gpu| temperature("gpu-temperature", Text::GpuTemperature, &gpu.temperature)),
  );
  let watts = &history.power;
  metrics.extend(power(
    "cpu-power",
    Text::CpuPowerHistory,
    cpu,
    palette.load(settings::Load::Cpu),
    &watts.cpu,
  ));
  metrics.extend(power(
    "gpu-power",
    Text::GpuPowerHistory,
    card,
    palette.load(settings::Load::Gpu),
    &watts.gpu,
  ));
  metrics
}

fn day_name(date: NaiveDate, cx: &App) -> String {
  // One text, from Monday to Sunday.
  let weekday = date.weekday().num_days_from_monday() as usize;
  let weekday = t(cx, Text::Weekdays).split(' ').nth(weekday);
  let date = date.format(language(cx).date_pattern());
  format!("{date} ({})", weekday.unwrap_or_default())
}

/// The time below a title that names the day it started on.
pub fn clock_span(
  start: DateTime<Utc>,
  end: DateTime<Utc>,
  language: Language,
) -> String {
  let (start, end) = (start.with_timezone(&Local), end.with_timezone(&Local));
  let dated = format!("{} %H:%M", language.short_date_pattern());
  let is_one_day = start.date_naive() == end.date_naive();
  let until = if is_one_day { "%H:%M" } else { &dated };
  format!("{} – {}", start.format("%H:%M"), end.format(until))
}

fn activity_card(
  period: &WorkloadPeriod,
  rule: Rule,
  gpu: Option<&str>,
  icons: &AppIcons,
  cx: &App,
) -> Div {
  let palette = Palette::get(cx);
  let driver = Driver::of(period, rule);
  let (symbol, mainly) = match driver {
    Driver::Cpu => (Icon::Cpu, Text::MainlyCpu),
    Driver::Gpu => (Icon::GraphicsCard, Text::MainlyGpu),
  };
  let duration = format::duration(i64::from(period.high_load_minutes) * 60, cx);
  let title = div()
    .flex()
    .justify_between()
    .gap_3()
    .child(icons.show(&period.process_name, 24., cx))
    .child(
      div()
        .flex_1()
        .min_w_0()
        .child(
          div()
            .truncate()
            .font_weight(FontWeight::SEMIBOLD)
            .child(heading_label(period.process_name.clone(), 3)),
        )
        .child(note(clock_span(period.start, period.end, language(cx)), cx)),
    )
    .child(
      div()
        .flex()
        .flex_col()
        .flex_none()
        .items_end()
        .child(numeric(message::time_under_load(cx, duration)))
        .child(
          div()
            .flex()
            .items_center()
            .gap_1()
            .child(icon(symbol, px(14.), driver_color(driver, cx)))
            .child(note(t(cx, mainly), cx)),
        ),
    );
  // A busy thread is a few percent of a CPU with many, which alone does not show
  // why the app is listed.
  let threads = activity::average_threads(period, rule)
    .filter(|_| driver == Driver::Cpu)
    .map(|threads| note(message::average_threads(cx, format!("{threads:.1}")), cx));
  let unit = Settings::get(cx).values().temperature_unit;
  let machine = peaks(period, gpu, unit)
    .into_iter()
    .map(|(name, value)| {
      div()
        .flex()
        .gap_1()
        .child(note(
          format!("{} {}", t(cx, name), t(cx, Text::Maximum)),
          cx,
        ))
        .child(numeric(value).text_size(px(12.)).line_height(px(18.)))
    })
    .collect::<Vec<_>>();
  card(cx)
    .gap_3()
    .text_size(px(14.))
    .text_color(palette.foreground)
    .child(title)
    .child(usage(
      Text::AppCpuUsage,
      palette.load(settings::Load::Cpu),
      period.process_cpu_usage,
      cx,
    ))
    .children(threads)
    .child(usage(
      Text::AppGpuUsage,
      palette.load(settings::Load::Gpu),
      period.process_gpu_usage,
      cx,
    ))
    .when(!machine.is_empty(), |card| {
      card.child(div().flex().flex_wrap().gap_x_4().children(machine))
    })
    .children(notes(period, cx))
    .when(period.generic_runtime, |card| {
      card.child(note(t(cx, Text::GenericRuntime), cx))
    })
}

/// What to know about the readings of an activity.
fn notes(period: &WorkloadPeriod, cx: &App) -> Vec<Div> {
  let mut notes = Vec::new();
  if !period.gpu_usage_recorded {
    notes.push(t(cx, Text::ActivityGpuNotRecorded).to_owned());
  }
  if !period.overlapping_process_names.is_empty() {
    let names = period.overlapping_process_names.join(", ");
    notes.push(message::activity_overlaps(cx, names));
  }
  notes.into_iter().map(|text| note(text, cx)).collect()
}

/// The highest readings of the machine during the activity. What it did not
/// record is left out.
fn peaks(
  period: &WorkloadPeriod,
  gpu: Option<&str>,
  unit: TemperatureUnit,
) -> Vec<(Text, String)> {
  let gpu = activity::gpu(period, gpu).and_then(|gpu| gpu.temperature.max);
  let system = &period.system;
  let temperature = |value: f64| format::exact_temperature(value as f32, unit);
  let power = |value: f64| format!("{value:.1} W");
  let peaks = [
    (
      Text::CpuTemperature,
      system.cpu_temperature.max.map(temperature),
    ),
    (Text::GpuTemperature, gpu.map(temperature)),
    (Text::CpuPowerHistory, system.cpu_power.max.map(power)),
    (Text::GpuPowerHistory, system.gpu_power.max.map(power)),
  ];
  let recorded = peaks
    .into_iter()
    .filter_map(|(name, value)| Some((name, value?)));
  recorded.collect()
}

/// The average as a bar, with the peak behind it.
fn usage(name: Text, color: Hsla, usage: MetricSummary, cx: &App) -> Div {
  let palette = Palette::get(cx);
  let percent = |value: Option<f64>| {
    value.map_or_else(|| format::MISSING.into(), |value| format!("{value:.1}%"))
  };
  // GPU use is the sum over every GPU and engine, so it can pass 100%.
  let share = |value: Option<f64>| (value.unwrap_or(0.) as f32 / 100.).clamp(0., 1.);
  let bar = |value, opacity| {
    div()
      .absolute()
      .left_0()
      .h_full()
      .w(relative(share(value)))
      .rounded_full()
      .bg(color.opacity(opacity))
  };
  div()
    .child(
      div()
        .flex()
        .justify_between()
        .gap_3()
        .text_size(px(13.))
        .child(label(t(cx, name)))
        .child(numeric(format!(
          "{} {}   {} {}",
          t(cx, Text::Average),
          percent(usage.avg),
          t(cx, Text::Maximum),
          percent(usage.max)
        ))),
    )
    .child(
      div()
        .relative()
        .mt_1()
        .h(px(8.))
        .rounded_full()
        .overflow_hidden()
        .bg(palette.muted)
        .child(bar(usage.max, 0.35))
        .child(bar(usage.avg, 1.)),
    )
}

impl Render for ActivityView {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    // Windows does not report the pointer leaving the window as a move.
    if let Some(graphs) = &mut self.graphs
      && !window.is_window_hovered()
    {
      graphs.hover = None;
    }
    let width = content_width(window, cx);
    column(self.parts(width, cx))
  }
}

#[cfg(test)]
mod tests {
  use chrono::TimeZone;

  use super::*;
  use crate::{backend::demo, insights::history::Selection};

  #[test]
  fn an_activity_past_midnight_names_the_day_it_ended() {
    let at = |day, hour| {
      let time = Local.with_ymd_and_hms(2026, 6, day, hour, 5, 0);
      time.unwrap().with_timezone(&Utc)
    };
    let span = |start, end| clock_span(start, end, Language::En);
    assert_eq!(span(at(1, 13), at(1, 15)), "13:05 – 15:05");
    assert_eq!(span(at(1, 23), at(2, 1)), "23:05 – 06/02 01:05");
  }

  #[test]
  fn a_load_that_could_not_be_read_keeps_what_was_known() {
    let end = crate::clock::now();
    let start = end - chrono::Duration::hours(3);
    let range = Selection::Fixed { start, end }.resolve(end);
    let gpu = demo::gpu_names().into_iter().next();
    let known = demo::history(range, gpu.as_deref());
    let mut load = Load {
      range,
      gpu,
      read_at: Some(end),
      history: None,
      _reading: Task::ready(()),
    };
    load.apply(Ok(known.clone()));
    assert_eq!(load.read_at, Some(end));

    let mut partly = known.clone();
    partly.gpu.as_mut().unwrap().usage = Err("locked".into());
    load.apply(Ok(partly));
    assert_eq!(load.read_at, None);
    assert_eq!(load.history, Some(known.clone()));

    load.read_at = Some(end);
    load.apply(Err("closed".into()));
    assert_eq!(load.read_at, None);
    assert_eq!(load.history, Some(known));
  }
}
