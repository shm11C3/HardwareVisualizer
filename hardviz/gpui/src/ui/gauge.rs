//! The doughnut gauge of the existing dashboard: a ring that starts at three
//! o'clock and fills anticlockwise, with the value in the middle.

use std::f32::consts::TAU;

use gpui::{
  App, Bounds, Hsla, IntoElement, ParentElement, PathBuilder, PathStyle, Pixels,
  RenderOnce, Role, SharedString, StatefulInteractiveElement, StrokeOptions, Styled,
  Window, canvas, div, point, prelude::*, px,
};

use super::icon::{Icon, icon};
use crate::appearance::theme::Palette;

/// Proportions of the existing SVG, relative to the outer disc's radius of 70.
const RING_RADIUS: f32 = 55. / 70.;
const RING_WIDTH: f32 = 10. / 70.;
const FACE_RADIUS: f32 = 60. / 70.;

#[derive(IntoElement)]
pub struct Gauge {
  pub id: &'static str,
  pub diameter: f32,
  /// Part of the ring that is filled, `0..=1`. `None` when there is no reading.
  pub fraction: Option<f32>,
  pub text: SharedString,
  pub label: SharedString,
  pub icon: Icon,
  pub color: Hsla,
}

impl RenderOnce for Gauge {
  fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
    let palette = Palette::get(cx);
    let size = px(self.diameter);
    let face = self.diameter * FACE_RADIUS;
    let inset = px((self.diameter - face) / 2.);
    let (fraction, color) = (self.fraction, self.color);
    let has_value = fraction.is_some();

    div()
      .id(self.id)
      .role(Role::Meter)
      .aria_label(format!("{} {}", self.label, self.text))
      .relative()
      .flex_none()
      .size(size)
      .rounded_full()
      .bg(palette.gauge_rim)
      .child(
        div()
          .absolute()
          .top(inset)
          .left(inset)
          .size(px(face))
          .rounded_full()
          .bg(palette.gauge_face),
      )
      .child(
        canvas(
          |_, _, _| (),
          move |bounds, _, window, _| {
            if let Some(fraction) = fraction {
              paint_ring(bounds, fraction, color, window);
            }
          },
        )
        .absolute()
        .size_full(),
      )
      .child(
        div()
          .absolute()
          .size_full()
          .flex()
          .flex_col()
          .items_center()
          .justify_center()
          .child(
            div()
              .text_size(px(self.diameter * 0.18))
              .line_height(px(self.diameter * 0.23))
              .font_weight(gpui::FontWeight::BOLD)
              .text_color(if has_value {
                palette.foreground
              } else {
                palette.muted_foreground
              })
              .child(self.text),
          )
          .child(
            div()
              .flex()
              .items_center()
              .gap(px(2.))
              .text_size(px(11.))
              .line_height(px(14.))
              .text_color(palette.muted_foreground)
              .child(icon(self.icon, px(12.), color))
              .child(self.label),
          ),
      )
  }
}

fn paint_ring(bounds: Bounds<Pixels>, fraction: f32, color: Hsla, window: &mut Window) {
  let fraction = fraction.clamp(0., 1.);
  if fraction <= 0. {
    return;
  }
  let outer = bounds.size.width / 2.;
  let radius = outer * RING_RADIUS;
  let center = bounds.center();
  // Screen y grows downwards, so subtracting the sine goes anticlockwise.
  let at = |turn: f32| {
    let angle = turn * TAU;
    point(
      center.x + radius * angle.cos(),
      center.y - radius * angle.sin(),
    )
  };
  let stroke = StrokeOptions {
    line_width: (outer * RING_WIDTH).as_f32(),
    line_cap: gpui::LineCap::Round,
    ..Default::default()
  };
  let mut path = PathBuilder::stroke(px(1.)).with_style(PathStyle::Stroke(stroke));
  path.move_to(at(0.));
  // Two arcs, because one arc cannot describe a full circle.
  for turn in [fraction / 2., fraction] {
    path.arc_to(point(radius, radius), px(0.), false, false, at(turn));
  }
  if let Ok(path) = path.build() {
    window.paint_path(path, color);
  }
}
