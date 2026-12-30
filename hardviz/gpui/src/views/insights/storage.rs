//! How the drives of this PC fill up.

use chrono::NaiveDateTime;
use gpui::{
  AnyElement, App, Context, Div, Entity, IntoElement, ParentElement, Render, Role,
  SharedString, Styled, Task, Window, div, prelude::*, px,
};

use super::{column, drives::DrivesView};
use crate::{
  backend::Backend,
  format,
  i18n::{Language, Text, message, t},
  live::Loadable,
  settings::Settings,
  theme::Palette,
  ui::{
    chart::{Axis, Chart, ChartEvent, Series},
    icon::Icon,
    layout::content_width,
    parts::{
      card, heading, load_failure, note, numeric, placeholder, segmented, skeleton,
    },
  },
  view_state::ViewState,
  volume_capacity::{CapacityPeriod, LastRecorded, Times, Volume, VolumeCapacity},
};

const CHART_HEIGHT: f32 = 210.;
/// From this width the charts are in two columns.
const TWO_COLUMNS: f32 = 860.;

pub struct StorageView {
  drives: Entity<DrivesView>,
  capacity: Loadable<VolumeCapacity>,
  /// The same time on every chart.
  hover: Option<usize>,
  reading: Option<Task<()>>,
}

impl StorageView {
  pub fn new(cx: &mut Context<Self>) -> Self {
    Self {
      drives: cx.new(DrivesView::new),
      capacity: Loadable::Loading,
      hover: None,
      reading: None,
    }
  }

  pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
    self
      .drives
      .update(cx, |drives, cx| drives.set_visible(visible, cx));
    if visible {
      self.read(cx);
    } else {
      self.reading = None;
    }
  }

  /// Replacing the task drops the one before, so the answer for a period the user
  /// has left never arrives.
  fn read(&mut self, cx: &mut Context<Self>) {
    if !Backend::get(cx).has_archive() {
      return;
    }
    let retention = Settings::get(cx)
      .values()
      .core
      .storage_health
      .retention_days;
    let days = ViewState::get(cx).capacity_period.days(retention);
    let fetch = Backend::get(cx).volume_capacity(days);
    self.reading = Some(cx.spawn(async move |this, cx| {
      let result = fetch.settle().await;
      let _ = this.update(cx, |this, cx| {
        this.capacity = match result {
          Ok(capacity) => Loadable::Ready(capacity),
          Err(error) => {
            tracing::warn!(%error, "volume capacity read failed");
            Loadable::Failed
          }
        };
        cx.notify();
      });
    }));
  }

  fn select(&mut self, period: CapacityPeriod, cx: &mut Context<Self>) {
    if ViewState::get(cx).capacity_period == period {
      return;
    }
    ViewState::update(cx, |state| state.capacity_period = period);
    self.capacity = Loadable::Loading;
    self.hover = None;
    self.read(cx);
    cx.notify();
  }

  fn header(&self, cx: &mut Context<Self>) -> Div {
    let period = ViewState::get(cx).capacity_period;
    let labels = CapacityPeriod::ALL.map(|period| {
      let label = period.label().unwrap_or_else(|| t(cx, Text::AllRecords));
      SharedString::from(label)
    });
    div()
      .flex()
      .flex_wrap()
      .flex_none()
      .items_center()
      .justify_between()
      .gap_3()
      .child(
        div()
          .min_w_0()
          .child(heading(
            Icon::HardDrives,
            Palette::get(cx).storage,
            t(cx, Text::VolumeCapacity),
            cx,
          ))
          .child(note(t(cx, Text::VolumeCapacityHint), cx)),
      )
      .child(segmented(
        "capacity-period",
        labels,
        CapacityPeriod::ALL
          .iter()
          .position(|other| *other == period)
          .unwrap_or_default(),
        cx.listener(|this, index: &usize, _, cx| {
          if let Some(period) = CapacityPeriod::ALL.get(*index) {
            this.select(*period, cx);
          }
        }),
      ))
  }

  fn charts(
    &self,
    capacity: &VolumeCapacity,
    width: f32,
    hover: Option<usize>,
    cx: &mut Context<Self>,
  ) -> AnyElement {
    let columns = if width >= TWO_COLUMNS { 2 } else { 1 };
    div()
      .id("volume-charts")
      .grid()
      .grid_cols(columns)
      .flex_none()
      .gap_3()
      .on_hover(cx.listener(|this, inside: &bool, _, cx| {
        if !inside {
          this.hover = None;
          cx.notify();
        }
      }))
      .children(
        capacity
          .volumes
          .iter()
          .map(|volume| self.volume(volume, capacity, hover, cx))
          .collect::<Vec<_>>(),
      )
      .into_any_element()
  }

  fn volume(
    &self,
    volume: &Volume,
    capacity: &VolumeCapacity,
    hover: Option<usize>,
    cx: &mut Context<Self>,
  ) -> Div {
    let palette = Palette::get(cx);
    let language = Settings::get(cx).language();
    let has_projection = !volume.projected.is_empty();
    let count = if has_projection {
      volume.projected.len()
    } else {
      capacity.recorded
    };
    // A chart without a projection ends today.
    let hover = hover.filter(|index| *index < count);

    let used = |bytes: f64| {
      let percent = bytes / volume.total.max(1) as f64 * 100.;
      message::volume_used(
        cx,
        format::drive_size(bytes),
        format::drive_size(volume.total as f64),
        format!("{percent:.0}"),
      )
    };
    let readout = match hover {
      Some(index) => {
        let time = moment(capacity.times, index, language);
        let recorded = volume.recorded.get(index).copied().flatten();
        let projected = volume.projected.get(index).copied().flatten();
        let value = match (recorded, projected) {
          (Some(bytes), _) => used(bytes),
          (None, Some(bytes)) => format!("≈ {}", used(bytes)),
          (None, None) => format::MISSING.into(),
        };
        format!("{time}   {value}")
      }
      None => volume
        .used
        .map(|bytes| used(bytes as f64))
        .unwrap_or_default(),
    };
    let last_recorded = volume.last_recorded.map(|last| {
      let date = match last {
        LastRecorded::At(time) => time
          .format(&format!("{} %H:%M", language.date_pattern()))
          .to_string(),
        LastRecorded::On(date) => date.format(language.date_pattern()).to_string(),
      };
      note(message::volume_last_recorded(cx, date), cx)
    });

    let points = |values: &[Option<f64>]| {
      let mut points: Vec<_> = values
        .iter()
        .map(|value| value.map(|bytes| bytes as f32))
        .collect();
      points.resize(count, None);
      points
    };
    let mut series = vec![Series::line(palette.storage, points(&volume.recorded))];
    if has_projection {
      series.push(Series::projection(
        palette.muted_foreground,
        points(&volume.projected),
        volume.fills_up,
      ));
    }
    let last = count.saturating_sub(1);
    let times = [0, last / 4, last / 2, last * 3 / 4, last]
      .map(|index| {
        let label = short_moment(capacity, index, language);
        (index, SharedString::from(label))
      })
      .to_vec();
    let axis = Axis::from_zero(volume.total as f32, |bytes| {
      format::drive_size(f64::from(bytes))
    });
    let chart = Chart::new(series, axis)
      .times(times)
      .hover(hover)
      .on_event({
        let this = cx.weak_entity();
        move |event, _, cx| {
          let ChartEvent::Hover(index) = event else {
            return;
          };
          let _ = this.update(cx, |this, cx| {
            if this.hover != Some(index) {
              this.hover = Some(index);
              cx.notify();
            }
          });
        }
      });

    let limit = volume.fills_up.then_some(Text::VolumeFull);
    let legend = has_projection.then(|| projection_legend(limit, cx));

    card(cx)
      .min_w_0()
      .child(
        div()
          .flex()
          .justify_between()
          .gap_2()
          .child(
            div()
              .flex()
              .min_w_0()
              .gap_2()
              .child(heading(
                Icon::HardDrives,
                palette.storage,
                volume.mount_point.clone(),
                cx,
              ))
              .children(last_recorded),
          )
          .child(
            numeric(readout)
              .truncate()
              .text_size(px(12.))
              .line_height(px(18.)),
          ),
      )
      .child(
        div()
          .id(SharedString::from(format!("volume-{}", volume.id)))
          .role(Role::Image)
          .aria_label(format!(
            "{} {}",
            t(cx, Text::VolumeCapacity),
            volume.mount_point
          ))
          .flex_none()
          .h(px(CHART_HEIGHT - 50.))
          .mt_2()
          .child(chart),
      )
      .children(legend)
  }

  fn parts(
    &self,
    width: f32,
    hover: Option<usize>,
    cx: &mut Context<Self>,
  ) -> Vec<AnyElement> {
    if !Backend::get(cx).has_archive() {
      return vec![
        placeholder(t(cx, Text::ArchiveUnavailable), cx)
          .text_color(Palette::get(cx).danger)
          .into_any_element(),
      ];
    }
    let body = match &self.capacity {
      Loadable::Ready(capacity) if capacity.volumes.is_empty() => {
        placeholder(t(cx, Text::VolumeCapacityNone), cx).into_any_element()
      }
      Loadable::Ready(capacity) => self.charts(capacity, width, hover, cx),
      Loadable::Loading => skeleton(CHART_HEIGHT),
      Loadable::Failed => load_failure(
        "retry-capacity",
        Text::LoadFailed,
        cx.listener(|this, _, _, cx| {
          this.capacity = Loadable::Loading;
          this.read(cx);
          cx.notify();
        }),
        cx,
      )
      .into_any_element(),
    };
    vec![
      self.drives.clone().into_any_element(),
      self.header(cx).mt_3().into_any_element(),
      body,
    ]
  }
}

/// What the dotted line is, and the dot at its end if there is one.
pub(super) fn projection_legend(limit: Option<Text>, cx: &App) -> Div {
  let color = Palette::get(cx).muted_foreground;
  let dot = |size: f32| div().flex_none().size(px(size)).rounded_full().bg(color);
  let entry = |symbol: Div, text: Text| {
    div()
      .flex()
      .items_center()
      .gap_1p5()
      .child(symbol)
      .child(note(t(cx, text), cx))
  };
  let dots = div().flex().gap(px(3.)).children((0..3).map(|_| dot(2.)));
  div()
    .flex()
    .flex_wrap()
    .gap_x_4()
    .mt_1()
    .child(entry(dots, Text::Projection))
    .children(limit.map(|text| entry(dot(7.), text)))
}

/// A day of records has no time of its own.
fn moment(times: Times, index: usize, language: Language) -> String {
  let date = language.date_pattern();
  let pattern = match times {
    Times::Every { .. } => format!("{date} %H:%M"),
    Times::Daily { .. } => date.to_owned(),
  };
  times.at(index).format(&pattern).to_string()
}

/// As much of the time as the labels under a chart need.
fn short_moment(capacity: &VolumeCapacity, index: usize, language: Language) -> String {
  let at = |index| capacity.times.at(index);
  let span: chrono::TimeDelta = {
    let last: NaiveDateTime = at(capacity.recorded.saturating_sub(1));
    last - at(0)
  };
  let pattern = match span.num_days() {
    0..=1 => "%H:%M",
    2..=300 => language.short_date_pattern(),
    _ => language.date_pattern(),
  };
  at(index).format(pattern).to_string()
}

impl Render for StorageView {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let width = content_width(window, cx);
    // Windows does not report the pointer leaving the window as a move.
    let hover = self.hover.filter(|_| window.is_window_hovered());
    column(self.parts(width, hover, cx))
  }
}
