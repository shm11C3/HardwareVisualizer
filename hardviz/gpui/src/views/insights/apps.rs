//! Which app used this PC in the period of the history: one row per app, the
//! largest use first, each with a bar. A row opens to the processes of the app.

use std::{cmp::Ordering, ops::Range as Span};

use chrono::Local;
use gpui::{
  AnyElement, App, Axis, Context, Div, Entity, FontWeight, IntoElement, ParentElement,
  Render, Role, SharedString, Styled, Subscription, Task, UniformListScrollHandle,
  Window, div, prelude::*, px, relative, uniform_list,
};
use gpui_component::{
  Sizable,
  input::{Input, InputEvent, InputState},
  scroll::{ScrollableElement, ScrollableMask},
  tooltip::Tooltip,
};
use hardviz_persistence::process_usage::{AppProcessUsage, AppUsage, PeriodUsage};

use crate::{
  appearance::theme::Palette,
  backend::{AppHistory, Backend},
  insights::history::Range,
  monitoring::live::Loadable,
  saved::{
    settings::{Load, Settings},
    view_state,
  },
  text::{
    format,
    i18n::{Text, message, t},
  },
  ui::{
    icon::{Icon, icon},
    label::named,
    parts::{
      CARD_PADDING, card, expander, heading, load_failure, note, numeric, placeholder,
      reading_cell, sorted_header,
    },
    scroll_hold::ScrollHold,
  },
};

const ROW_HEIGHT: f32 = 32.;
const HEIGHT: f32 = 480.;
/// Kept free on the right, where the scrollbar appears over the list.
const SCROLLBAR: f32 = 16.;
const NAME_WIDTH: f32 = 160.;
const SEARCH_WIDTH: f32 = 220.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
  Name,
  CpuUse,
  GpuUse,
  AvgCpu,
  AvgGpu,
  Memory,
  Recorded,
  LastSeen,
}

impl Column {
  const ALL: [Self; 8] = [
    Self::Name,
    Self::CpuUse,
    Self::GpuUse,
    Self::AvgCpu,
    Self::AvgGpu,
    Self::Memory,
    Self::Recorded,
    Self::LastSeen,
  ];

  /// The first to go when the names need the room comes first.
  const OPTIONAL: [Self; 4] =
    [Self::AvgGpu, Self::AvgCpu, Self::Recorded, Self::LastSeen];

  fn shown(width: f32) -> Vec<Self> {
    let mut shown = Self::ALL.to_vec();
    for column in Self::OPTIONAL {
      let needed: f32 = shown.iter().filter_map(|column| column.width()).sum();
      if needed + NAME_WIDTH + SCROLLBAR <= width {
        break;
      }
      shown.retain(|other| *other != column);
    }
    shown
  }

  fn title(self) -> Text {
    match self {
      Self::Name => Text::Name,
      Self::CpuUse => Text::AppCpuUse,
      Self::GpuUse => Text::AppGpuUse,
      Self::AvgCpu => Text::AvgCpuUsage,
      Self::AvgGpu => Text::AvgGpuUsage,
      Self::Memory => Text::AvgMemory,
      Self::Recorded => Text::RecordedTime,
      Self::LastSeen => Text::AppLastSeen,
    }
  }

  fn hint(self) -> Option<Text> {
    match self {
      Self::CpuUse => Some(Text::AppCpuUseHint),
      Self::GpuUse | Self::AvgGpu => Some(Text::AppGpuUseHint),
      _ => None,
    }
  }

  /// `None` takes the space the others leave.
  fn width(self) -> Option<f32> {
    match self {
      Self::Name => None,
      Self::CpuUse | Self::GpuUse => Some(170.),
      Self::AvgCpu | Self::AvgGpu => Some(150.),
      Self::Memory => Some(160.),
      Self::Recorded | Self::LastSeen => Some(120.),
    }
  }

  fn cell(self, usage: &PeriodUsage, cx: &App) -> String {
    let gpu = usage.gpu.as_ref();
    match self {
      Self::Name => String::new(),
      Self::CpuUse => minutes(usage.cpu_minutes, cx),
      Self::GpuUse => gpu.map_or_else(
        || format::MISSING.into(),
        |gpu| minutes(gpu.gpu_minutes, cx),
      ),
      Self::AvgCpu => format::percent(Some(usage.avg_cpu_usage as f32)),
      Self::AvgGpu => format::percent(gpu.map(|gpu| gpu.avg_usage as f32)),
      Self::Memory => format::mebibytes((usage.avg_memory_kib / 1024.) as f32),
      Self::Recorded => minutes(usage.recorded_minutes.into(), cx),
      Self::LastSeen => {
        let date = Settings::get(cx).language().short_date_pattern();
        let time = usage.last_seen.with_timezone(&Local);
        time.format(&format!("{date} %H:%M")).to_string()
      }
    }
  }
}

fn minutes(minutes: f64, cx: &App) -> String {
  format::duration((minutes * 60.).round() as i64, cx)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sort {
  column: Column,
  descending: bool,
}

impl Sort {
  /// Names read best from A, numbers from the largest.
  fn first_click(column: Column) -> Self {
    Self {
      column,
      descending: column != Column::Name,
    }
  }

  fn click(self, column: Column) -> Self {
    if self.column == column {
      Self {
        descending: !self.descending,
        ..self
      }
    } else {
      Self::first_click(column)
    }
  }

  /// `names` is the order of the two by name, which also settles a tie.
  fn compare(self, a: &PeriodUsage, b: &PeriodUsage, names: Ordering) -> Ordering {
    let gpu = |usage: &PeriodUsage| {
      let gpu = usage.gpu?;
      Some(match self.column {
        Column::GpuUse => gpu.gpu_minutes,
        _ => gpu.avg_usage,
      })
    };
    let order = match self.column {
      Column::Name => names,
      Column::CpuUse => a.cpu_minutes.total_cmp(&b.cpu_minutes),
      Column::AvgCpu => a.avg_cpu_usage.total_cmp(&b.avg_cpu_usage),
      Column::GpuUse | Column::AvgGpu => match (gpu(a), gpu(b)) {
        (Some(a), Some(b)) => a.total_cmp(&b),
        // An app without a reading goes last in either direction.
        (None, None) => return names,
        (None, Some(_)) => return Ordering::Greater,
        (Some(_), None) => return Ordering::Less,
      },
      Column::Memory => a.avg_memory_kib.total_cmp(&b.avg_memory_kib),
      Column::Recorded => a.recorded_minutes.cmp(&b.recorded_minutes),
      Column::LastSeen => a.last_seen.cmp(&b.last_seen),
    };
    let order = if self.descending {
      order.reverse()
    } else {
      order
    };
    order.then(names)
  }
}

fn arrange_apps(apps: &[AppUsage], query: &str, sort: Sort) -> Vec<AppUsage> {
  let query = query.trim().to_lowercase();
  let mut keyed: Vec<(String, &AppUsage)> = apps
    .iter()
    .map(|app| (app.process_name.to_lowercase(), app))
    .filter(|(name, _)| name.contains(&query))
    .collect();
  keyed.sort_by(|(a_name, a), (b_name, b)| {
    sort.compare(&a.usage, &b.usage, a_name.cmp(b_name))
  });
  keyed.into_iter().map(|(_, app)| app.clone()).collect()
}

/// The largest use of any app, which fills a bar.
#[derive(Debug, Clone, Copy, Default)]
struct Largest {
  cpu: f64,
  gpu: f64,
}

impl Largest {
  fn of(apps: &[AppUsage]) -> Self {
    let gpu = |app: &AppUsage| app.usage.gpu.map(|gpu| gpu.gpu_minutes);
    Self {
      cpu: apps
        .iter()
        .map(|app| app.usage.cpu_minutes)
        .fold(0., f64::max),
      gpu: apps.iter().filter_map(gpu).fold(0., f64::max),
    }
  }

  /// How much of the bar in `column` is filled, and its color.
  fn bar(self, column: Column, usage: &PeriodUsage) -> Option<(f32, Load)> {
    let (value, largest, load) = match column {
      Column::CpuUse => (usage.cpu_minutes, self.cpu, Load::Cpu),
      Column::GpuUse => (usage.gpu?.gpu_minutes, self.gpu, Load::Gpu),
      _ => return None,
    };
    (largest > 0.).then(|| ((value / largest).clamp(0., 1.) as f32, load))
  }
}

/// The app whose processes are listed below it.
struct Opened {
  name: String,
  processes: Loadable<Vec<AppProcessUsage>>,
  /// As in [`AppsView`]: the two reads end at different times.
  is_outdated: bool,
  reading: Option<Task<()>>,
}

/// One line of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
  App(usize),
  Process(usize),
  /// Stands for processes that are still being read, or could not be.
  Pending,
}

/// The lines for `apps`, with the processes of the opened one below it.
fn lines(apps: &[AppUsage], opened: Option<(&str, Option<usize>)>) -> Vec<Line> {
  let mut lines = Vec::with_capacity(apps.len());
  for (index, app) in apps.iter().enumerate() {
    lines.push(Line::App(index));
    match opened {
      Some((name, Some(count))) if name == app.process_name => {
        lines.extend((0..count).map(Line::Process));
      }
      Some((name, None)) if name == app.process_name => lines.push(Line::Pending),
      _ => {}
    }
  }
  lines
}

/// How the user left the list.
#[derive(Clone)]
struct Arrangement {
  sort: Sort,
  query: SharedString,
}

pub struct AppsView {
  apps: Loadable<AppHistory>,
  /// The period the list describes, or is about to.
  range: Option<Range>,
  reading: Option<Task<()>>,
  /// Another period is being read while the previous one stays on screen.
  is_outdated: bool,
  visible: Vec<AppUsage>,
  largest: Largest,
  lines: Vec<Line>,
  opened: Option<Opened>,
  sort: Sort,
  search: Entity<InputState>,
  scroll: UniformListScrollHandle,
  hold: ScrollHold,
  width: f32,
  _search_changed: Subscription,
}

impl AppsView {
  pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
    cx.on_release(|this, cx| {
      let arrangement = Arrangement {
        sort: this.sort,
        query: this.search.read(cx).value(),
      };
      view_state::leave(arrangement, cx);
    })
    .detach();
    let left = view_state::left(cx).unwrap_or_else(|| Arrangement {
      sort: Sort::first_click(Column::CpuUse),
      query: SharedString::default(),
    });
    let search = cx.new(|cx| {
      InputState::new(window, cx)
        .default_value(left.query)
        .placeholder(t(cx, Text::SearchApp))
        .clean_on_escape()
    });
    let search_changed = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
      if matches!(event, InputEvent::Change) {
        this.arrange(cx);
      }
    });
    // The placeholder is stored in the input, so it has to follow the language.
    cx.observe_global_in::<Settings>(window, |this, window, cx| {
      let placeholder = t(cx, Text::SearchApp);
      this.search.update(cx, |search, cx| {
        search.set_placeholder(placeholder, window, cx)
      });
    })
    .detach();
    Self {
      apps: Loadable::Loading,
      range: None,
      reading: None,
      is_outdated: false,
      visible: Vec::new(),
      largest: Largest::default(),
      lines: Vec::new(),
      opened: None,
      sort: left.sort,
      search,
      scroll: UniformListScrollHandle::new(),
      hold: ScrollHold::default(),
      width: 0.,
      _search_changed: search_changed,
    }
  }

  /// The width the owner gives the list, which decides what fits in it.
  pub fn set_width(&mut self, width: f32) {
    self.width = width - 2. * CARD_PADDING;
  }

  /// `is_new` tells another period from a later read of the same one.
  pub fn read(&mut self, range: Range, is_new: bool, cx: &mut Context<Self>) {
    self.range = Some(range);
    self.is_outdated |= is_new;
    let fetch = Backend::get(cx).apps(range);
    self.reading = Some(cx.spawn(async move |this, cx| {
      let result = fetch.settle().await;
      let _ = this.update(cx, |this, cx| {
        this.is_outdated = false;
        this.apps = match result {
          Ok(apps) => Loadable::Ready(apps),
          Err(error) => {
            tracing::warn!(%error, "app history read failed");
            Loadable::Failed
          }
        };
        this.arrange(cx);
      });
    }));
    if let Some(opened) = self.opened.take() {
      self.open(opened.name, opened.processes, cx);
      if let Some(reopened) = &mut self.opened {
        reopened.is_outdated = opened.is_outdated || is_new;
      }
    }
    cx.notify();
  }

  /// Nobody can see the list any more.
  pub fn stop(&mut self) {
    self.reading = None;
    if let Some(opened) = &mut self.opened {
      opened.reading = None;
    }
  }

  /// `known` stays on screen until the processes of the period are read.
  fn open(
    &mut self,
    name: String,
    known: Loadable<Vec<AppProcessUsage>>,
    cx: &mut Context<Self>,
  ) {
    let Some(range) = self.range else {
      return;
    };
    let fetch = Backend::get(cx).app_processes(name.clone(), range);
    let reading = cx.spawn(async move |this, cx| {
      let result = fetch.settle().await;
      let _ = this.update(cx, |this, cx| {
        if let Some(opened) = &mut this.opened {
          opened.is_outdated = false;
          opened.processes = match result {
            Ok(processes) => Loadable::Ready(processes),
            Err(error) => {
              tracing::warn!(%error, "app process history read failed");
              Loadable::Failed
            }
          };
        }
        this.arrange(cx);
      });
    });
    self.opened = Some(Opened {
      name,
      processes: known,
      is_outdated: false,
      reading: Some(reading),
    });
  }

  fn toggle(&mut self, name: &str, cx: &mut Context<Self>) {
    match self.opened.take() {
      Some(opened) if opened.name == name => {}
      _ => self.open(name.to_owned(), Loadable::Loading, cx),
    }
    self.arrange(cx);
  }

  fn arrange(&mut self, cx: &mut Context<Self>) {
    let query = self.search.read(cx).value();
    let apps = self
      .apps
      .ready()
      .map_or(&[][..], |history| history.apps.as_slice());
    self.largest = Largest::of(apps);
    self.visible = arrange_apps(apps, &query, self.sort);
    let sort = self.sort;
    let opened = self.opened.as_mut().map(|opened| {
      let count = match &mut opened.processes {
        Loadable::Ready(processes) => {
          processes.sort_by(|a, b| sort.compare(&a.usage, &b.usage, a.pid.cmp(&b.pid)));
          Some(processes.len())
        }
        _ => None,
      };
      (opened.name.as_str(), count)
    });
    self.lines = lines(&self.visible, opened);
    cx.notify();
  }

  fn header(&self, columns: &[Column], cx: &mut Context<Self>) -> Div {
    let palette = Palette::get(cx);
    div()
      .flex()
      .flex_none()
      .h(px(36.))
      .pr(px(SCROLLBAR))
      .border_b_1()
      .border_color(palette.muted_foreground.opacity(0.35))
      .children(columns.iter().copied().map(|column| {
        let title = t(cx, column.title());
        let is_sorted = self.sort.column == column;
        let arrow = if self.sort.descending {
          Icon::CaretDown
        } else {
          Icon::CaretUp
        };
        let header = sized(column)
          .id(title)
          .role(Role::ColumnHeader)
          .aria_label(title);
        sorted_header(header, is_sorted.then_some(self.sort.descending), cx)
          .tab_index(0)
          .flex()
          .items_center()
          .gap_1()
          .px_2()
          .rounded(px(8.))
          .when(column != Column::Name, |header| header.justify_end())
          .text_size(px(13.))
          .font_weight(FontWeight::BOLD)
          .text_color(if is_sorted {
            palette.foreground
          } else {
            palette.muted_foreground
          })
          .cursor_pointer()
          .hover(|style| style.text_color(palette.foreground))
          .focus_visible(|style| style.bg(palette.muted))
          .when_some(column.hint(), |header, hint| {
            header.tooltip(move |window, cx| Tooltip::new(t(cx, hint)).build(window, cx))
          })
          .on_click(cx.listener(move |this, _, _, cx| {
            this.sort = this.sort.click(column);
            this.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
            this.arrange(cx);
          }))
          .child(div().truncate().child(title))
          .when(is_sorted, |header| {
            header.child(icon(arrow, px(12.), palette.foreground))
          })
      }))
  }

  fn line(
    &self,
    index: usize,
    columns: &[Column],
    cx: &mut Context<Self>,
  ) -> Option<AnyElement> {
    let palette = Palette::get(cx);
    let row = div()
      .id(index)
      .role(Role::Row)
      .flex()
      .w_full()
      .items_center()
      .h(px(ROW_HEIGHT))
      .pr(px(SCROLLBAR))
      .border_b_1()
      .border_color(palette.muted_foreground.opacity(0.15))
      .text_size(px(13.));
    Some(match self.lines.get(index)? {
      Line::App(app) => {
        let app = self.visible.get(*app)?;
        let name = app.process_name.clone();
        let is_open = self.opened.as_ref().is_some_and(|open| open.name == name);
        let label = div()
          .flex()
          .items_center()
          .gap_1()
          .child(icon(
            if is_open {
              Icon::CaretUp
            } else {
              Icon::CaretDown
            },
            px(12.),
            palette.muted_foreground,
          ))
          .child(div().truncate().child(name.clone()));
        let view = cx.weak_entity();
        let row = row
          .tab_index(0)
          .aria_label(name.clone())
          .cursor_pointer()
          .hover(|style| style.bg(palette.muted.opacity(0.5)))
          .focus_visible(|style| style.bg(palette.muted))
          .children(self.cells(&app.process_name, label, &app.usage, columns, cx));
        expander(row, is_open, move |_, cx| {
          let _ = view.update(cx, |this, cx| this.toggle(&name, cx));
        })
        .into_any_element()
      }
      Line::Process(process) => {
        let processes = self.opened.as_ref()?.processes.ready()?;
        let process = processes.get(*process)?;
        let name = message::process_id(cx, process.pid);
        let label = div()
          .pl(px(16.))
          .truncate()
          .text_color(palette.muted_foreground)
          .child(name.clone());
        row
          .aria_label(name.clone())
          .bg(palette.muted.opacity(0.3))
          .children(self.cells(&name, label, &process.usage, columns, cx))
          .into_any_element()
      }
      Line::Pending => {
        let has_failed = self.opened.as_ref()?.processes.is_failed();
        let (text, hue) = if has_failed {
          (Text::LoadFailed, palette.danger)
        } else {
          (Text::Loading, palette.muted_foreground)
        };
        row
          .aria_label(t(cx, text))
          .bg(palette.muted.opacity(0.3))
          .pl(px(24.))
          .text_color(hue)
          .child(t(cx, text))
          .into_any_element()
      }
    })
  }

  fn cells(
    &self,
    name: &str,
    label: Div,
    usage: &PeriodUsage,
    columns: &[Column],
    cx: &App,
  ) -> Vec<AnyElement> {
    let palette = Palette::get(cx);
    let mut label = Some(label);
    // What the columns leave out for lack of room is still in the tooltip.
    let mut details = vec![name.to_owned()];
    details.extend(
      Column::ALL
        .into_iter()
        .filter(|column| !columns.contains(column))
        .map(|column| format!("{} {}", t(cx, column.title()), column.cell(usage, cx))),
    );
    let details = SharedString::from(details.join(" · "));
    columns
      .iter()
      .map(|&column| {
        let cell = sized(column).id(column as usize).px_2();
        if column == Column::Name {
          let details = details.clone();
          return cell
            .children(label.take())
            .tooltip(move |window, cx| Tooltip::new(details.clone()).build(window, cx))
            .into_any_element();
        }
        let is_missing =
          matches!(column, Column::GpuUse | Column::AvgGpu) && usage.gpu.is_none();
        let bar = self.largest.bar(column, usage).map(|(share, load)| {
          div()
            .flex_1()
            .h(px(6.))
            .rounded_full()
            .overflow_hidden()
            .bg(palette.muted)
            .child(div().h_full().w(relative(share)).bg(palette.load(load)))
        });
        let reading = column.cell(usage, cx);
        let spoken = if is_missing {
          t(cx, Text::AppGpuNotRecorded)
        } else {
          &reading
        };
        let cell = reading_cell(cell, t(cx, column.title()), spoken)
          .flex()
          .items_center()
          .justify_end()
          .gap_2()
          .children(bar)
          .child(
            numeric(reading)
              .truncate()
              .when(column.hint().is_some(), |text| text.min_w(px(56.)))
              .text_right(),
          )
          .when(is_missing, |cell| {
            cell
              .text_color(palette.muted_foreground)
              .tooltip(|window, cx| {
                Tooltip::new(t(cx, Text::AppGpuNotRecorded)).build(window, cx)
              })
          });
        named(cell).into_any_element()
      })
      .collect()
  }

  /// Why a part of the period has no GPU use.
  fn gpu_note(&self, cx: &App) -> Option<String> {
    let since = self.apps.ready()?.gpu_since;
    let Some(since) = since else {
      return Some(t(cx, Text::AppGpuNotRecordedYet).into());
    };
    let is_partial = self.range.is_some_and(|range| range.start < since);
    is_partial.then(|| {
      let date = since.with_timezone(&Local);
      let date = date.format(Settings::get(cx).language().date_pattern());
      message::app_gpu_recorded_since(cx, date)
    })
  }

  fn list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
    let columns = Column::shown(self.width);
    let header = self.header(&columns, cx);
    let body = if self.visible.is_empty() {
      placeholder(t(cx, Text::NoMatchingApp), cx)
    } else {
      div()
        .debug_selector(|| "apps".into())
        .relative()
        .flex_1()
        .min_h_0()
        .child(
          uniform_list(
            "apps",
            self.lines.len(),
            cx.processor(move |this, range: Span<usize>, _, cx| {
              range
                .filter_map(|index| this.line(index, &columns, cx))
                .collect::<Vec<_>>()
            }),
          )
          .track_scroll(&self.scroll)
          .size_full(),
        )
        .child(self.hold.over(&self.scroll))
        // Without it the page behind the list scrolls along with it.
        .child(ScrollableMask::new(Axis::Vertical, &self.scroll))
        .vertical_scrollbar(&self.scroll)
    };
    let is_outdated = self.is_outdated
      || self
        .opened
        .as_ref()
        .is_some_and(|opened| opened.is_outdated);
    div()
      .id("app-table")
      .role(Role::Table)
      .aria_label(t(cx, Text::ProcessHistory))
      .flex()
      .flex_col()
      .flex_1()
      .min_h_0()
      .when(is_outdated, |list| list.opacity(0.75))
      .child(header)
      .child(body)
  }
}

fn sized(column: Column) -> Div {
  match column.width() {
    Some(width) => div().w(px(width)).min_w_0(),
    None => div().flex_1().min_w(px(NAME_WIDTH)),
  }
}

impl Render for AppsView {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let count = self.apps.ready().map(|history| history.apps.len() as i64);
    let title = heading(
      Icon::List,
      Palette::get(cx).process,
      t(cx, Text::ProcessHistory),
      cx,
    );
    let search = Input::new(&self.search)
      .small()
      .cleanable(true)
      .prefix(icon(Icon::Search, px(14.), gpui::hsla(0., 0., 0.55, 1.)));
    let body = match &self.apps {
      Loadable::Loading => placeholder(t(cx, Text::Loading), cx).into_any_element(),
      Loadable::Failed => load_failure(
        "retry-apps",
        Text::LoadFailed,
        cx.listener(|this, _, _, cx| {
          if let Some(range) = this.range {
            this.read(range, true, cx);
          }
        }),
        cx,
      )
      .into_any_element(),
      Loadable::Ready(history) if history.apps.is_empty() => {
        placeholder(t(cx, Text::NoProcessData), cx).into_any_element()
      }
      Loadable::Ready(_) => self.list(cx).into_any_element(),
    };
    card(cx)
      .flex_none()
      .h(px(HEIGHT))
      .child(
        div()
          .flex()
          .justify_between()
          .items_center()
          .gap_2()
          .child(
            div()
              .flex()
              .items_baseline()
              .gap_2()
              .child(title)
              .children(count.map(|count| note(message::app_count(cx, count), cx))),
          )
          .child(div().w(px(SEARCH_WIDTH)).child(search)),
      )
      .child(
        div()
          .flex()
          .flex_col()
          .flex_1()
          .min_h_0()
          .mt_2()
          .child(body),
      )
      .child(
        div()
          .mt_2()
          .children(self.gpu_note(cx).map(|text| note(text, cx)))
          .child(note(t(cx, Text::AppFootnote), cx)),
      )
  }
}

#[cfg(test)]
mod tests {
  use chrono::{TimeZone, Utc};
  use hardviz_persistence::process_usage::PeriodGpuUsage;

  use super::*;

  fn app(name: &str, cpu: f64, gpu: Option<f64>) -> AppUsage {
    AppUsage {
      process_name: name.into(),
      usage: PeriodUsage {
        cpu_minutes: cpu,
        avg_cpu_usage: cpu,
        recorded_minutes: 1,
        avg_memory_kib: 1024.,
        gpu: gpu.map(|gpu_minutes| PeriodGpuUsage {
          gpu_minutes,
          avg_usage: gpu_minutes,
          known_minutes: 1,
        }),
        last_seen: Utc.timestamp_opt(0, 0).unwrap(),
      },
    }
  }

  fn names(apps: &[AppUsage]) -> Vec<&str> {
    apps.iter().map(|app| app.process_name.as_str()).collect()
  }

  #[test]
  fn the_largest_use_comes_first_and_a_missing_reading_last() {
    let apps = [
      app("b", 1., None),
      app("A", 1., Some(3.)),
      app("c", 9., Some(5.)),
    ];
    let sort = Sort::first_click(Column::CpuUse);
    assert_eq!(names(&arrange_apps(&apps, "", sort)), ["c", "A", "b"]);
    let sort = Sort::first_click(Column::GpuUse);
    assert_eq!(names(&arrange_apps(&apps, "", sort)), ["c", "A", "b"]);
    let sort = sort.click(Column::GpuUse);
    assert_eq!(names(&arrange_apps(&apps, "", sort)), ["A", "c", "b"]);
    let sort = Sort::first_click(Column::Name);
    assert_eq!(names(&arrange_apps(&apps, "", sort)), ["A", "b", "c"]);
    assert_eq!(names(&arrange_apps(&apps, " a", sort)), ["A"]);
  }

  #[test]
  fn the_processes_are_below_their_app() {
    let apps = [app("a", 2., None), app("b", 1., None)];
    use Line::{App, Pending, Process};
    assert_eq!(lines(&apps, None), [App(0), App(1)]);
    assert_eq!(
      lines(&apps, Some(("a", Some(2)))),
      [App(0), Process(0), Process(1), App(1)]
    );
    assert_eq!(lines(&apps, Some(("b", None))), [App(0), App(1), Pending]);
    // The search hides the app, and its processes with it.
    assert_eq!(lines(&apps[..1], Some(("b", Some(9)))), [App(0)]);
  }

  #[test]
  fn a_bar_is_a_share_of_the_largest_app() {
    let apps = [app("a", 8., Some(0.)), app("b", 2., None)];
    let largest = Largest::of(&apps);
    let share = |column, app: &AppUsage| Some(largest.bar(column, &app.usage)?.0);
    assert_eq!(share(Column::CpuUse, &apps[0]), Some(1.));
    assert_eq!(share(Column::CpuUse, &apps[1]), Some(0.25));
    assert_eq!(share(Column::GpuUse, &apps[0]), None);
    assert_eq!(share(Column::GpuUse, &apps[1]), None);
  }

  #[test]
  fn a_narrow_list_keeps_the_use() {
    assert_eq!(Column::shown(1_400.), Column::ALL);
    let narrow = Column::shown(600.);
    assert!(narrow.contains(&Column::CpuUse) && narrow.contains(&Column::GpuUse));
    assert!(!narrow.contains(&Column::AvgGpu));
  }
}
