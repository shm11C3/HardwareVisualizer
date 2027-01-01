//! Searchable, sortable list of the running processes.

use std::{
  cmp::Ordering,
  collections::{HashMap, HashSet},
  ops::Range,
  sync::Arc,
};

use gpui::{
  AnyElement, App, Axis, Context, Div, ElementId, Entity, FontWeight, IntoElement,
  ParentElement, Render, RenderImage, Role, SharedString, Styled, Subscription,
  UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use gpui_component::{
  Sizable,
  input::{Input, InputEvent, InputState},
  scroll::{ScrollableElement, ScrollableMask},
  tooltip::Tooltip,
};
use hardviz_core::models::hardware::ProcessInfo;
use serde::{Deserialize, Serialize};

use crate::{
  appearance::theme::Palette,
  monitoring::process_icons::ProcessIcons,
  saved::{
    settings::Settings,
    view_state::{self, ViewState},
  },
  text::{
    format,
    i18n::{Language, Text, message, t},
  },
  ui::{
    app_icon::app_icon,
    icon::{Icon, icon},
    label::named,
    parts::{expander, numeric, placeholder, reading_cell, sorted_header},
  },
};

const ROW_HEIGHT: f32 = 32.;
/// Kept free on the right, where the scrollbar appears over the list.
const SCROLLBAR: f32 = 16.;
/// Narrowest and widest.
const SEARCH_WIDTHS: (f32, f32) = (140., 220.);
const NAME_WIDTH: f32 = 140.;
const ICON: f32 = 16.;
const CARET: f32 = 12.;
/// Between the caret, the icon and the name.
const GAP: f32 = 6.;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
  pub pid: i64,
  pub name: SharedString,
  pub cpu: f32,
  pub gpu: Option<f32>,
  pub memory_mib: f32,
  pub icon: Option<Arc<RenderImage>>,
}

impl Row {
  pub fn new(process: &ProcessInfo, icons: &ProcessIcons) -> Self {
    Self {
      pid: process.pid.into(),
      name: process.name.clone().into(),
      cpu: process.cpu_usage,
      gpu: process.gpu_usage,
      memory_mib: process.memory_usage,
      icon: icons.of(process),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Column {
  Name,
  Pid,
  Cpu,
  Gpu,
  Memory,
}

impl Column {
  const ALL: [Self; 5] = [Self::Name, Self::Pid, Self::Cpu, Self::Gpu, Self::Memory];

  /// PID is the first to go when the names need the room.
  fn shown(width: f32) -> impl Iterator<Item = Self> {
    let all = Self::ALL.into_iter();
    let others: f32 = all.clone().filter_map(|column| column.width()).sum();
    let has_pid = width >= others + NAME_WIDTH + SCROLLBAR;
    all.filter(move |column| *column != Self::Pid || has_pid)
  }

  fn title(self) -> Text {
    match self {
      Self::Name => Text::Name,
      Self::Pid => Text::Pid,
      Self::Cpu => Text::CpuUsage,
      Self::Gpu => Text::GpuUsage,
      Self::Memory => Text::MemoryAmount,
    }
  }

  /// `None` takes the space the others leave.
  fn width(self) -> Option<f32> {
    match self {
      Self::Name => None,
      Self::Pid => Some(72.),
      Self::Cpu | Self::Gpu => Some(120.),
      Self::Memory => Some(88.),
    }
  }

  fn cell(self, row: &Row) -> SharedString {
    match self {
      Self::Name => row.name.clone(),
      Self::Pid => row.pid.to_string().into(),
      Self::Cpu => format::percent(Some(row.cpu)).into(),
      Self::Gpu => format::percent(row.gpu).into(),
      Self::Memory => format::mebibytes(row.memory_mib).into(),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sort {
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

/// One line of the list, and the processes that can be opened below it.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
  row: Row,
  /// Empty for a single process.
  members: Vec<Row>,
}

impl Entry {
  fn matches(&self, query: &str) -> bool {
    let has_pid = |row: &Row| row.pid.to_string().starts_with(query);
    query.is_empty()
      || self.row.name.to_lowercase().contains(query)
      || has_pid(&self.row)
      || self.members.iter().any(has_pid)
  }
}

/// An app is the processes of one exact name, as in the history of processes.
fn by_app(rows: &[Row]) -> Vec<Entry> {
  let mut places = HashMap::new();
  let mut apps: Vec<Vec<Row>> = Vec::new();
  for row in rows {
    let place = *places.entry(row.name.clone()).or_insert_with(|| {
      apps.push(Vec::new());
      apps.len() - 1
    });
    apps[place].push(row.clone());
  }
  let total = |members: Vec<Row>| {
    let mut row = members[0].clone();
    if members.len() == 1 {
      return Entry {
        row,
        members: Vec::new(),
      };
    }
    // The lowest, so that equal apps keep their order.
    row.pid = members.iter().map(|row| row.pid).min().unwrap_or(row.pid);
    row.cpu = members.iter().map(|row| row.cpu).sum();
    row.memory_mib = members.iter().map(|row| row.memory_mib).sum();
    row.gpu = members
      .iter()
      .filter_map(|row| row.gpu)
      .reduce(|a, b| a + b);
    row.icon = members.iter().find_map(|row| row.icon.clone());
    Entry { row, members }
  };
  apps.into_iter().map(total).collect()
}

fn single(row: &Row) -> Entry {
  Entry {
    row: row.clone(),
    members: Vec::new(),
  }
}

/// The search leaves an app whole: a part of it would have a smaller total.
fn arrange(mut entries: Vec<Entry>, query: &str, sort: Sort) -> Vec<Entry> {
  let query = query.trim().to_lowercase();
  entries.retain(|entry| entry.matches(&query));
  entries.sort_by(|a, b| sort.compare(&a.row, &b.row));
  for entry in &mut entries {
    entry.members.sort_by(|a, b| sort.compare(a, b));
  }
  entries
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
  Entry(usize),
  Member(usize, usize),
}

fn process_id(row: &Row) -> ElementId {
  ElementId::NamedInteger(row.name.clone(), row.pid as u64)
}

fn lines(entries: &[Entry], opened: &HashSet<SharedString>) -> Vec<Line> {
  let mut lines = Vec::with_capacity(entries.len());
  for (index, entry) in entries.iter().enumerate() {
    lines.push(Line::Entry(index));
    if opened.contains(&entry.row.name) {
      let members = 0..entry.members.len();
      lines.extend(members.map(|member| Line::Member(index, member)));
    }
  }
  lines
}

/// What the user searched for.
#[derive(Clone)]
struct Query(SharedString);

pub struct ProcessTable {
  rows: Vec<Row>,
  visible: Vec<Entry>,
  lines: Vec<Line>,
  /// The apps whose processes are listed.
  opened: HashSet<SharedString>,
  sort: Sort,
  search: Entity<InputState>,
  scroll: UniformListScrollHandle,
  width: f32,
  _search_changed: Subscription,
}

impl ProcessTable {
  pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
    cx.on_release(|this, cx| {
      let query = this.search.read(cx).value();
      view_state::leave(Query(query), cx);
    })
    .detach();
    let query =
      view_state::left(cx).map_or_else(SharedString::default, |Query(query)| query);
    let sort = ViewState::get(cx).process_sort;
    let sort = sort.unwrap_or(Sort::first_click(Column::Cpu));
    ViewState::observe(cx, Self::arrange);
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
      rows: Vec::new(),
      visible: Vec::new(),
      lines: Vec::new(),
      opened: HashSet::new(),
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
    div()
      .flex_1()
      .min_w(px(SEARCH_WIDTHS.0))
      .max_w(px(SEARCH_WIDTHS.1))
      .child(
        Input::new(&self.search)
          .small()
          .cleanable(true)
          .prefix(icon(Icon::Search, px(14.), gpui::hsla(0., 0., 0.55, 1.))),
      )
  }

  fn arrange(&mut self, cx: &mut Context<Self>) {
    let query = self.search.read(cx).value();
    let entries = if ViewState::get(cx).processes_by_app {
      by_app(&self.rows)
    } else {
      self.rows.iter().map(single).collect()
    };
    self.visible = arrange(entries, &query, self.sort);
    self.lines = lines(&self.visible, &self.opened);
    cx.notify();
  }

  fn sort_by(&mut self, column: Column, cx: &mut Context<Self>) {
    self.sort = self.sort.click(column);
    self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
    self.arrange(cx);
    let sort = self.sort;
    ViewState::update(cx, |state| state.process_sort = Some(sort));
  }

  fn toggle(&mut self, app: &SharedString, cx: &mut Context<Self>) {
    if !self.opened.remove(app) {
      self.opened.insert(app.clone());
    }
    self.arrange(cx);
  }

  fn header(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
    let palette = Palette::get(cx);
    div()
      .flex()
      .flex_none()
      .h(px(36.))
      .pr(px(SCROLLBAR))
      .border_b_1()
      .border_color(palette.muted_foreground.opacity(0.35))
      .children(Column::shown(width).map(|column| {
        let title = t(cx, column.title());
        let sorted = self.sort.column == column;
        let arrow = if self.sort.descending {
          Icon::CaretDown
        } else {
          Icon::CaretUp
        };
        let header = sized(column)
          .id(title)
          .role(Role::ColumnHeader)
          .aria_label(title);
        sorted_header(header, sorted.then_some(self.sort.descending), cx)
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
          .when(column == Column::Gpu, |header| {
            header.tooltip(|window, cx| {
              Tooltip::new(t(cx, Text::GpuTotalHint)).build(window, cx)
            })
          })
          .on_click(cx.listener(move |this, _, _, cx| this.sort_by(column, cx)))
          .child(div().truncate().child(title))
          .when(sorted, |header| {
            header.child(icon(arrow, px(12.), palette.foreground))
          })
      }))
  }

  fn line(&self, index: usize, width: f32, cx: &Context<Self>) -> Option<AnyElement> {
    let palette = Palette::get(cx);
    let line = *self.lines.get(index)?;
    // The focus stays on an app or a process when a new reading moves it.
    let id = match line {
      Line::Entry(entry) => {
        let Entry { row, members } = self.visible.get(entry)?;
        if members.is_empty() {
          process_id(row)
        } else {
          ElementId::from(row.name.clone())
        }
      }
      Line::Member(entry, member) => {
        process_id(self.visible.get(entry)?.members.get(member)?)
      }
    };
    let element = div()
      .id(id)
      .role(Role::Row)
      .flex()
      .w_full()
      .items_center()
      .h(px(ROW_HEIGHT))
      .pr(px(SCROLLBAR))
      .border_b_1()
      .border_color(palette.muted_foreground.opacity(0.15))
      .text_size(px(13.))
      .hover(|style| style.bg(palette.muted.opacity(0.5)));
    Some(match line {
      Line::Entry(entry) => {
        let Entry { row, members } = self.visible.get(entry)?;
        let name = row.name.clone();
        if members.is_empty() {
          // In the list of apps its icon stands below those of the others.
          let indent = if ViewState::get(cx).processes_by_app {
            CARET + GAP
          } else {
            0.
          };
          let label = div()
            .flex()
            .items_center()
            .gap(px(GAP))
            .pl(px(indent))
            .child(app_icon(row.icon.as_ref(), ICON, cx))
            .child(div().truncate().child(name.clone()));
          return Some(
            element
              .aria_label(name)
              .children(self.cells(row, label, true, width, cx))
              .into_any_element(),
          );
        }
        let is_open = self.opened.contains(&name);
        let symbol = if is_open {
          Icon::CaretUp
        } else {
          Icon::CaretDown
        };
        let label = div()
          .flex()
          .items_center()
          .gap(px(GAP))
          .child(icon(symbol, px(CARET), palette.muted_foreground))
          .child(app_icon(row.icon.as_ref(), ICON, cx))
          .child(div().truncate().child(name.clone()))
          .child(
            numeric(format!("×{}", members.len()))
              .flex_none()
              .text_size(px(11.))
              .text_color(palette.muted_foreground),
          );
        let element = element
          .aria_label(message::app_processes(cx, members.len() as i64, &name))
          .tab_index(0)
          .cursor_pointer()
          .focus_visible(|style| style.bg(palette.muted));
        let this = cx.weak_entity();
        expander(element, is_open, move |_, cx| {
          let _ = this.update(cx, |this, cx| this.toggle(&name, cx));
        })
        .children(self.cells(row, label, false, width, cx))
        .into_any_element()
      }
      Line::Member(entry, member) => {
        let row = self.visible.get(entry)?.members.get(member)?;
        let label = div()
          .pl(px(CARET + GAP + ICON + GAP))
          .truncate()
          .text_color(palette.muted_foreground)
          .child(message::member_process(cx, row.pid));
        element
          .aria_label(message::member_process(cx, row.pid))
          .bg(palette.muted.opacity(0.3))
          .children(self.cells(row, label, false, width, cx))
          .into_any_element()
      }
    })
  }

  /// An app has no PID of its own, and its processes have theirs in the label.
  fn cells(
    &self,
    row: &Row,
    label: Div,
    has_pid: bool,
    width: f32,
    cx: &App,
  ) -> Vec<AnyElement> {
    let muted = Palette::get(cx).muted_foreground;
    let mut label = Some(label);
    Column::shown(width)
      .map(|column| {
        let cell = sized(column)
          .id(column.title().in_language(Language::En))
          .px_2();
        if column == Column::Name {
          let name = row.name.clone();
          return cell
            .children(label.take())
            .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
            .into_any_element();
        }
        if column == Column::Pid && !has_pid {
          return cell.into_any_element();
        }
        let missing = column == Column::Gpu && row.gpu.is_none();
        let reading = column.cell(row);
        let spoken = if missing {
          t(cx, Text::GpuUnavailableHint)
        } else {
          &reading
        };
        let cell = reading_cell(cell, t(cx, column.title()), spoken)
          .child(numeric(reading.clone()).truncate().text_right())
          .when(missing || column == Column::Pid, |cell| {
            cell.text_color(muted)
          })
          .when(missing, |cell| {
            cell.tooltip(|window, cx| {
              Tooltip::new(t(cx, Text::GpuUnavailableHint)).build(window, cx)
            })
          });
        named(cell).into_any_element()
      })
      .collect()
  }
}

fn sized(column: Column) -> Div {
  match column.width() {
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
            self.lines.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
              let lines = range.filter_map(|index| this.line(index, width, cx));
              lines.collect::<Vec<_>>()
            }),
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
      .id("process-table")
      .role(Role::Table)
      .aria_label(t(cx, Text::LiveProcesses))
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
  use gpui::{KeyDownEvent, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext};

  use super::*;

  fn row(pid: i64, name: &str, cpu: f32, gpu: Option<f32>) -> Row {
    Row {
      pid,
      name: name.to_owned().into(),
      cpu,
      gpu,
      memory_mib: 1.,
      icon: None,
    }
  }

  fn pids(entries: &[Entry]) -> Vec<i64> {
    entries.iter().map(|entry| entry.row.pid).collect()
  }

  /// The processes one by one, as they are listed.
  fn arrange(rows: &[Row], query: &str, sort: Sort) -> Vec<Entry> {
    super::arrange(rows.iter().map(single).collect(), query, sort)
  }

  #[test]
  fn an_app_adds_up_its_processes_and_lists_them_when_opened() {
    let rows = [
      row(1, "alone", 5., Some(1.)),
      row(9, "many", 2., Some(3.)),
      row(4, "many", 4., None),
    ];
    let sort = Sort::first_click(Column::Cpu);
    let apps = super::arrange(by_app(&rows), "", sort);
    assert_eq!(pids(&apps), [4, 1]);
    let many = &apps[0];
    assert_eq!((many.row.cpu, many.row.gpu), (6., Some(3.)));
    assert_eq!(many.row.memory_mib, 2.);
    assert_eq!(many.members, [rows[2].clone(), rows[1].clone()]);
    assert_eq!(apps[1], single(&rows[0]));

    use Line::*;
    let opened = HashSet::from([SharedString::from("many"), "alone".into()]);
    assert_eq!(lines(&apps, &HashSet::new()), [Entry(0), Entry(1)]);
    let all = [Entry(0), Member(0, 0), Member(0, 1), Entry(1)];
    assert_eq!(lines(&apps, &opened), all);
  }

  #[gpui::test]
  fn the_focus_follows_an_app_that_a_new_reading_moves(cx: &mut TestAppContext) {
    cx.update(|cx| {
      crate::prepare(Settings::in_memory(), cx);
      ViewState::load(None, cx);
      ViewState::update(cx, |state| state.processes_by_app = true);
    });
    let rows = |first: f32, second: f32| {
      let row = |pid, name, cpu| row(pid, name, cpu, None);
      vec![
        row(1, "first", first),
        row(2, "first", first),
        row(3, "second", second),
        row(4, "second", second),
      ]
    };
    let (table, cx) = cx.add_window_view(ProcessTable::new);
    table.update(cx, |table, cx| {
      table.set_width(600.);
      table.set_rows(rows(9., 5.), cx);
    });
    cx.run_until_parked();
    // The headers come first.
    for _ in 0..=Column::shown(600.).count() {
      cx.update(|window, cx| window.focus_next(cx));
      cx.run_until_parked();
    }
    let press_enter = |cx: &mut VisualTestContext| {
      let keystroke = Keystroke::parse("enter").unwrap();
      cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
      });
      cx.simulate_event(KeyUpEvent { keystroke });
      cx.run_until_parked();
    };
    let opened = |cx: &mut VisualTestContext| {
      table.read_with(cx, |table, _| {
        table.opened.iter().cloned().collect::<Vec<_>>()
      })
    };
    press_enter(cx);
    assert_eq!(opened(cx), ["first"]);
    table.update(cx, |table, cx| table.set_rows(rows(5., 9.), cx));
    cx.run_until_parked();
    press_enter(cx);
    assert!(opened(cx).is_empty());
  }

  #[test]
  fn an_app_without_any_gpu_reading_has_none() {
    let rows = [row(1, "a", 0., None), row(2, "a", 0., None)];
    assert_eq!(by_app(&rows)[0].row.gpu, None);
  }

  #[test]
  fn a_search_for_one_process_keeps_its_app_whole() {
    let rows = [row(12, "a", 1., None), row(34, "a", 2., None)];
    let sort = Sort::first_click(Column::Cpu);
    let found = super::arrange(by_app(&rows), "34", sort);
    assert_eq!(found[0].members.len(), 2);
    assert_eq!(found[0].row.cpu, 3.);
    assert!(super::arrange(by_app(&rows), "5", sort).is_empty());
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
      icon: None,
    };
    let other = Row {
      pid: 8,
      name: "archiver".into(),
      cpu: 2.,
      gpu: None,
      memory_mib: 512.,
      icon: None,
    };
    let cells = |row: &Row| Column::ALL.iter().map(|c| c.cell(row)).collect::<Vec<_>>();
    assert_eq!(cells(&one), ["Browser", "7", "1.5%", "9%", "2.0 GB"]);
    let expected = ["archiver", "8", "2%", format::MISSING, "512 MB"];
    assert_eq!(cells(&other), expected);

    let rows = [one, other];
    let first = |column| arrange(&rows, "", Sort::first_click(column))[0].row.pid;
    assert_eq!(Column::ALL.map(first), [8, 8, 8, 7, 7]);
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
    let has_pid = |width| Column::shown(width).any(|column| column == Column::Pid);
    assert!(has_pid(560.));
    assert!(!has_pid(540.));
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
