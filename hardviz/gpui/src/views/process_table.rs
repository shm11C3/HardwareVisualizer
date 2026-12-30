//! Searchable, sortable process list, used for both the live list and the one
//! that belongs to a period of history.

use std::{cmp::Ordering, collections::HashMap, ops::Range};

use gpui::{
  AnyElement, App, Axis, Context, Entity, FontWeight, IntoElement, ParentElement, Render,
  Role, SharedString, Styled, Subscription, UniformListScrollHandle, Window, div,
  prelude::*, px, uniform_list,
};
use gpui_component::{
  Sizable,
  input::{Input, InputEvent, InputState},
  scroll::{ScrollableElement, ScrollableMask},
  tooltip::Tooltip,
};

use crate::{
  format,
  history::ProcessHistoryRow,
  i18n::{Language, Text, t},
  settings::Settings,
  theme::Palette,
  ui::{
    icon::{Icon, icon},
    parts::{numeric, placeholder},
  },
  view_state,
};

const ROW_HEIGHT: f32 = 32.;
/// Kept free on the right, where the scrollbar appears over the list.
const SCROLLBAR: f32 = 16.;
const SEARCH_WIDTH: f32 = 220.;
const NAME_WIDTH: f32 = 140.;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
  pub pid: i64,
  pub name: SharedString,
  pub cpu: f32,
  pub gpu: Option<f32>,
  pub memory_mib: f32,
  /// Only known for a period of history.
  pub seconds: i64,
}

impl From<&hardviz_core::models::hardware::ProcessInfo> for Row {
  fn from(process: &hardviz_core::models::hardware::ProcessInfo) -> Self {
    Self {
      pid: process.pid.into(),
      name: process.name.clone().into(),
      cpu: process.cpu_usage,
      gpu: process.gpu_usage,
      memory_mib: process.memory_usage,
      seconds: 0,
    }
  }
}

impl From<&ProcessHistoryRow> for Row {
  fn from(process: &ProcessHistoryRow) -> Self {
    Self {
      pid: process.pid,
      name: process.name.clone().into(),
      cpu: process.cpu,
      gpu: process.gpu,
      memory_mib: process.memory_mib,
      seconds: process.seconds,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
  Live,
  History,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
  Name,
  Pid,
  Cpu,
  Gpu,
  Memory,
  Time,
}

impl Column {
  /// PID is the first to go when the names need the room.
  fn shown(kind: Kind, width: f32) -> impl Iterator<Item = Self> {
    let all = Self::all(kind).iter().copied();
    let others: f32 = all.clone().filter_map(|column| column.width(kind)).sum();
    let has_pid = width >= others + NAME_WIDTH + SCROLLBAR;
    all.filter(move |column| *column != Self::Pid || has_pid)
  }

  fn all(kind: Kind) -> &'static [Self] {
    const ALL: [Column; 6] = [
      Column::Name,
      Column::Pid,
      Column::Cpu,
      Column::Gpu,
      Column::Memory,
      Column::Time,
    ];
    match kind {
      Kind::Live => &ALL[..5],
      Kind::History => &ALL,
    }
  }

  fn title(self, kind: Kind) -> Text {
    match (self, kind) {
      (Self::Name, _) => Text::Name,
      (Self::Pid, _) => Text::Pid,
      (Self::Cpu, Kind::Live) => Text::CpuUsage,
      (Self::Cpu, Kind::History) => Text::AvgCpuUsage,
      (Self::Gpu, Kind::Live) => Text::GpuUsage,
      (Self::Gpu, Kind::History) => Text::AvgGpuUsage,
      (Self::Memory, Kind::Live) => Text::MemoryAmount,
      (Self::Memory, Kind::History) => Text::AvgMemory,
      (Self::Time, _) => Text::ExecutionTime,
    }
  }

  /// `None` takes the space the others leave.
  fn width(self, kind: Kind) -> Option<f32> {
    let extra = match kind {
      Kind::Live => 0.,
      Kind::History => 64.,
    };
    match self {
      Self::Name => None,
      Self::Pid => Some(72.),
      Self::Cpu | Self::Gpu => Some(120. + extra),
      Self::Memory => Some(88. + extra),
      Self::Time => Some(150.),
    }
  }

  fn cell(self, row: &Row) -> SharedString {
    match self {
      Self::Name => row.name.clone(),
      Self::Pid => row.pid.to_string().into(),
      Self::Cpu => format::percent(Some(row.cpu)).into(),
      Self::Gpu => format::percent(row.gpu).into(),
      Self::Memory => format::mebibytes(row.memory_mib).into(),
      Self::Time => format::duration(row.seconds).into(),
    }
  }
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

  fn compare(self, a: &Row, b: &Row) -> Ordering {
    let order = match self.column {
      Column::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
      Column::Pid => a.pid.cmp(&b.pid),
      Column::Cpu => a.cpu.total_cmp(&b.cpu),
      Column::Gpu => match (a.gpu, b.gpu) {
        (Some(a), Some(b)) => a.total_cmp(&b),
        // A process without a reading goes last in either direction.
        (None, None) => Ordering::Equal,
        (None, Some(_)) => return Ordering::Greater,
        (Some(_), None) => return Ordering::Less,
      },
      Column::Memory => a.memory_mib.total_cmp(&b.memory_mib),
      Column::Time => a.seconds.cmp(&b.seconds),
    };
    let order = if self.descending {
      order.reverse()
    } else {
      order
    };
    // Equal rows keep their place from one refresh to the next.
    order.then_with(|| a.pid.cmp(&b.pid))
  }
}

fn arrange(rows: &[Row], query: &str, sort: Sort) -> Vec<Row> {
  let query = query.trim().to_lowercase();
  let mut visible: Vec<Row> = rows
    .iter()
    .filter(|row| {
      query.is_empty()
        || row.name.to_lowercase().contains(&query)
        || row.pid.to_string().starts_with(&query)
    })
    .cloned()
    .collect();
  visible.sort_by(|a, b| sort.compare(a, b));
  visible
}

/// How the user left each table.
type Arrangements = HashMap<Kind, (Sort, SharedString)>;

pub struct ProcessTable {
  kind: Kind,
  rows: Vec<Row>,
  visible: Vec<Row>,
  sort: Sort,
  search: Entity<InputState>,
  scroll: UniformListScrollHandle,
  width: f32,
  _search_changed: Subscription,
}

impl ProcessTable {
  pub fn new(kind: Kind, window: &mut Window, cx: &mut Context<Self>) -> Self {
    cx.on_release(|this, cx| {
      let mut all: Arrangements = view_state::left(cx).unwrap_or_default();
      all.insert(this.kind, (this.sort, this.search.read(cx).value()));
      view_state::leave(all, cx);
    })
    .detach();
    let (sort, query) = view_state::left::<Arrangements>(cx)
      .and_then(|mut all| all.remove(&kind))
      .unwrap_or_else(|| (Sort::first_click(Column::Cpu), SharedString::default()));
    let search = cx.new(|cx| {
      InputState::new(window, cx)
        .default_value(query)
        .placeholder(t(cx, Text::SearchProcess))
        .clean_on_escape()
    });
    let search_changed = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
      if matches!(event, InputEvent::Change) {
        this.arrange(cx);
      }
    });
    // The placeholder is stored in the input, so it has to follow the language.
    cx.observe_global_in::<Settings>(window, |this, window, cx| {
      let placeholder = t(cx, Text::SearchProcess);
      this.search.update(cx, |search, cx| {
        search.set_placeholder(placeholder, window, cx)
      });
    })
    .detach();
    Self {
      kind,
      rows: Vec::new(),
      visible: Vec::new(),
      sort,
      search,
      scroll: UniformListScrollHandle::new(),
      width: 0.,
      _search_changed: search_changed,
    }
  }

  pub fn set_rows(&mut self, rows: Vec<Row>, cx: &mut Context<Self>) {
    self.rows = rows;
    self.arrange(cx);
  }

  /// The width the owner gives the table, which decides what fits in it.
  pub fn set_width(&mut self, width: f32) {
    self.width = width;
  }

  /// The search field, which the owner places beside its own heading.
  pub fn search_field(&self) -> impl IntoElement + use<> {
    div().w(px(SEARCH_WIDTH)).child(
      Input::new(&self.search)
        .small()
        .cleanable(true)
        .prefix(icon(Icon::Search, px(14.), gpui::hsla(0., 0., 0.55, 1.))),
    )
  }

  fn arrange(&mut self, cx: &mut Context<Self>) {
    let query = self.search.read(cx).value();
    self.visible = arrange(&self.rows, &query, self.sort);
    cx.notify();
  }

  fn header(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
    let palette = Palette::get(cx);
    let kind = self.kind;
    div()
      .flex()
      .flex_none()
      .h(px(36.))
      .pr(px(SCROLLBAR))
      .border_b_1()
      .border_color(palette.muted_foreground.opacity(0.35))
      .children(Column::shown(kind, width).map(|column| {
        let title = t(cx, column.title(kind));
        let sorted = self.sort.column == column;
        let arrow = if self.sort.descending {
          Icon::CaretDown
        } else {
          Icon::CaretUp
        };
        sized(column, kind)
          .id(title)
          .role(Role::ColumnHeader)
          .aria_label(title)
          .aria_selected(sorted)
          .tab_index(0)
          .flex()
          .items_center()
          .gap_1()
          .px_2()
          .rounded(px(8.))
          .when(column != Column::Name, |header| header.justify_end())
          .text_size(px(13.))
          .font_weight(FontWeight::BOLD)
          .text_color(if sorted {
            palette.foreground
          } else {
            palette.muted_foreground
          })
          .cursor_pointer()
          .hover(|style| style.text_color(palette.foreground))
          .focus_visible(|style| style.bg(palette.muted))
          .when(column == Column::Gpu && kind == Kind::Live, |header| {
            header.tooltip(|window, cx| {
              Tooltip::new(t(cx, Text::GpuTotalHint)).build(window, cx)
            })
          })
          .on_click(cx.listener(move |this, _, _, cx| {
            this.sort = this.sort.click(column);
            this.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
            this.arrange(cx);
          }))
          .child(div().truncate().child(title))
          .when(sorted, |header| {
            header.child(icon(arrow, px(12.), palette.foreground))
          })
      }))
  }

  fn rows(&self, range: Range<usize>, width: f32, cx: &App) -> Vec<AnyElement> {
    let palette = Palette::get(cx);
    let kind = self.kind;
    range
      .filter_map(|index| Some((index, self.visible.get(index)?)))
      .map(|(index, row)| {
        div()
          .id(index)
          .role(Role::Row)
          .flex()
          .w_full()
          .items_center()
          .h(px(ROW_HEIGHT))
          .pr(px(SCROLLBAR))
          .border_b_1()
          .border_color(palette.muted_foreground.opacity(0.15))
          .text_size(px(13.))
          .hover(|style| style.bg(palette.muted.opacity(0.5)))
          .children(Column::shown(kind, width).map(|column| {
            let text = column.cell(row);
            let missing = column == Column::Gpu && row.gpu.is_none();
            let is_name = column == Column::Name;
            let cell = if is_name {
              div().truncate().child(text)
            } else {
              numeric(text).truncate().text_right()
            };
            let name = row.name.clone();
            sized(column, kind)
              .id(column.title(kind).in_language(Language::En))
              .px_2()
              .child(cell)
              .when(missing || column == Column::Pid, |cell| {
                cell.text_color(palette.muted_foreground)
              })
              .when(is_name, |cell| {
                cell
                  .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
              })
              .when(missing && kind == Kind::Live, |cell| {
                cell.tooltip(|window, cx| {
                  Tooltip::new(t(cx, Text::GpuUnavailableHint)).build(window, cx)
                })
              })
          }))
          .into_any_element()
      })
      .collect()
  }
}

fn sized(column: Column, kind: Kind) -> gpui::Div {
  match column.width(kind) {
    Some(width) => div().w(px(width)).min_w_0(),
    None => div().flex_1().min_w(px(NAME_WIDTH)),
  }
}

impl Render for ProcessTable {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let width = self.width;
    let header = self.header(width, cx).into_any_element();
    let body = if self.visible.is_empty() {
      placeholder(t(cx, Text::NoMatchingProcess), cx).into_any_element()
    } else {
      div()
        .relative()
        .flex_1()
        .min_h_0()
        .child(
          uniform_list(
            "rows",
            self.visible.len(),
            cx.processor(move |this, range, _, cx| this.rows(range, width, cx)),
          )
          .track_scroll(&self.scroll)
          .size_full(),
        )
        // Without it the page behind the list scrolls along with it.
        .child(ScrollableMask::new(Axis::Vertical, &self.scroll))
        .vertical_scrollbar(&self.scroll)
        .into_any_element()
    };
    div()
      .flex()
      .flex_col()
      .size_full()
      .min_h_0()
      .child(header)
      .child(body)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn row(pid: i64, name: &str, cpu: f32, gpu: Option<f32>) -> Row {
    Row {
      pid,
      name: name.to_owned().into(),
      cpu,
      gpu,
      memory_mib: 1.,
      seconds: 0,
    }
  }

  fn pids(rows: &[Row]) -> Vec<i64> {
    rows.iter().map(|row| row.pid).collect()
  }

  #[test]
  fn the_busiest_process_comes_first() {
    let rows = [
      row(1, "a", 1., None),
      row(2, "b", 9., None),
      row(3, "c", 1., None),
    ];
    let sort = Sort::first_click(Column::Cpu);
    assert_eq!(pids(&arrange(&rows, "", sort)), [2, 1, 3]);
    assert_eq!(
      pids(&arrange(&rows, "", sort.click(Column::Cpu))),
      [1, 3, 2]
    );
  }

  #[test]
  fn each_column_shows_and_sorts_by_its_own_value() {
    let one = Row {
      pid: 7,
      name: "Browser".into(),
      cpu: 1.5,
      gpu: Some(9.),
      memory_mib: 2_048.,
      seconds: 60,
    };
    let other = Row {
      pid: 8,
      name: "archiver".into(),
      cpu: 2.,
      gpu: None,
      memory_mib: 512.,
      seconds: 3_600,
    };
    let all = Column::all(Kind::History);
    let cells = |row: &Row| all.iter().map(|c| c.cell(row)).collect::<Vec<_>>();
    assert_eq!(cells(&one), ["Browser", "7", "1.5%", "9%", "2.0 GB", "1m"]);
    let expected = ["archiver", "8", "2%", format::MISSING, "512 MB", "1h 00m"];
    assert_eq!(cells(&other), expected);

    let rows = [one, other];
    let first = |column| arrange(&rows, "", Sort::first_click(column))[0].pid;
    let first = all.iter().map(|column| first(*column)).collect::<Vec<_>>();
    assert_eq!(first, [8, 8, 8, 7, 7, 8]);
  }

  #[test]
  fn a_missing_gpu_reading_is_last_in_both_directions() {
    let rows = [
      row(1, "a", 0., None),
      row(2, "b", 0., Some(0.)),
      row(3, "c", 0., Some(5.)),
    ];
    let sort = Sort::first_click(Column::Gpu);
    assert_eq!(pids(&arrange(&rows, "", sort)), [3, 2, 1]);
    assert_eq!(
      pids(&arrange(&rows, "", sort.click(Column::Gpu))),
      [2, 3, 1]
    );
  }

  #[test]
  fn the_pid_gives_way_to_the_names() {
    let has_pid = |kind, width| Column::shown(kind, width).any(|c| c == Column::Pid);
    assert!(has_pid(Kind::Live, 560.));
    assert!(!has_pid(Kind::Live, 540.));
    // History has a wider set of columns.
    assert!(!has_pid(Kind::History, 880.));
    assert!(has_pid(Kind::History, 900.));
  }

  #[test]
  fn search_matches_a_name_or_the_start_of_a_pid() {
    let rows = [row(120, "Browser", 0., None), row(12, "shell", 0., None)];
    let sort = Sort::first_click(Column::Pid);
    assert_eq!(pids(&arrange(&rows, "BROW", sort)), [120]);
    assert_eq!(pids(&arrange(&rows, "12", sort)), [120, 12]);
    assert_eq!(pids(&arrange(&rows, "120", sort)), [120]);
    assert!(arrange(&rows, "none", sort).is_empty());
  }
}
