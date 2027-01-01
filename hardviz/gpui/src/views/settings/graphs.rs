//! How the lines of the graphs look.

use std::time::Duration;

use gpui::{
  Anchor, Context, Entity, IntoElement, ParentElement, Render, Role, Styled, Task,
  Window, div, prelude::*, px,
};
use gpui_component::{
  Disableable, Sizable,
  button::Button,
  color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
  switch::Switch,
};

use super::{position, row};
use crate::{
  appearance::theme::{Palette, opaque},
  saved::settings::{GraphColors, LineStyle, Load, Settings},
  text::i18n::{Text, t},
  ui::{
    chart::{Axis, Chart, Series},
    parts::segmented,
  },
};

/// A color dragged on a slider changes many times a second.
const SAVE_DELAY: Duration = Duration::from_millis(150);

pub struct GraphSettings {
  pickers: [(Load, Entity<ColorPickerState>); 3],
  /// One for each picker, so that a quick change of another does not cancel it.
  saving: [Option<Task<()>>; 3],
}

impl GraphSettings {
  pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
    let pickers = Load::ALL.map(|load| {
      let color = Palette::get(cx).load(load);
      let picker = cx.new(|cx| ColorPickerState::new(window, cx).default_value(color));
      cx.subscribe(&picker, move |view, _, event: &ColorPickerEvent, cx| {
        let ColorPickerEvent::Change(Some(color)) = event else {
          return;
        };
        view.save(load, opaque(*color), cx);
      })
      .detach();
      (load, picker)
    });
    // The theme brings its own colors, and a reset brings them back.
    cx.observe_global_in::<Palette>(window, |view, window, cx| {
      for (load, picker) in &view.pickers {
        let color = Palette::get(cx).load(*load);
        picker.update(cx, |picker, cx| {
          if picker.value().map(opaque) != Some(opaque(color)) {
            picker.set_value(color, window, cx);
          }
        });
      }
    })
    .detach();
    Self {
      pickers,
      saving: Default::default(),
    }
  }

  fn save(&mut self, load: Load, color: [u8; 3], cx: &mut Context<Self>) {
    self.saving[load as usize] = Some(cx.spawn(async move |_, cx| {
      cx.background_executor().timer(SAVE_DELAY).await;
      cx.update(|cx| {
        Settings::update(cx, |values| values.line_graph_color.set(load, color));
      });
    }));
  }
}

impl Render for GraphSettings {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let values = Settings::get(cx).values();
    let is_filled = values.line_graph_fill;
    let is_default = values.line_graph_color == GraphColors::default();
    let palette = Palette::get(cx);

    let colors = div()
      .flex()
      .flex_wrap()
      .items_center()
      .gap_4()
      .children(self.pickers.iter().map(|(load, picker)| {
        div()
          .flex()
          .items_center()
          .gap_2()
          .text_size(px(14.))
          .child(load.name())
          .child(
            ColorPicker::new(picker)
              .small()
              .anchor(Anchor::TopRight)
              .accessibility_label(format!(
                "{}: {}",
                t(cx, Text::LineColor),
                load.name()
              )),
          )
      }))
      .child(
        Button::new("reset-colors")
          .small()
          .label(t(cx, Text::Reset))
          .accessibility_label(format!(
            "{}: {}",
            t(cx, Text::LineColor),
            t(cx, Text::Reset)
          ))
          .disabled(is_default)
          .on_click(cx.listener(|view, _, _, cx| {
            view.saving = Default::default();
            Settings::update(cx, |values| {
              values.line_graph_color = GraphColors::default();
            });
          })),
      );
    let fill = Switch::new("graph-fill")
      .accessibility_label(t(cx, Text::GraphFill))
      .checked(is_filled)
      .on_click(|enabled, _, cx| {
        let enabled = *enabled;
        Settings::update(cx, |values| values.line_graph_fill = enabled);
      });
    let style = segmented(
      "line-style",
      LineStyle::ALL.map(|style| t(cx, style.label()).into()),
      position(&LineStyle::ALL, &values.line_graph_type),
      |index, _, cx| {
        if let Some(style) = LineStyle::ALL.get(*index) {
          Settings::update(cx, |values| values.line_graph_type = *style);
        }
      },
    );
    let mix = Switch::new("graph-mix")
      .accessibility_label(t(cx, Text::GraphMix))
      .checked(values.line_graph_mix)
      .on_click(|enabled, _, cx| {
        let enabled = *enabled;
        Settings::update(cx, |values| values.line_graph_mix = enabled);
      });
    let series = Load::ALL
      .map(|load| Series::line(palette.load(load), example(load)).filled(is_filled))
      .into();
    let preview = div()
      .id("graph-preview")
      .role(Role::Image)
      .aria_label(t(cx, Text::GraphPreview))
      .w(px(360.))
      .h(px(110.))
      .p_2()
      .rounded(px(12.))
      .bg(palette.card)
      .child(Chart::new(series, Axis::percent()).plain());

    div()
      .child(row(Text::LineColor, Some(Text::LineColorHint), colors, cx))
      .child(row(Text::GraphFill, None, fill, cx))
      .child(row(Text::LineStyle, None, style, cx))
      .child(row(Text::GraphPreview, None, preview, cx))
      .child(row(Text::GraphMix, Some(Text::GraphMixHint), mix, cx))
  }
}

/// Made up, so that every line has a place of its own.
fn example(load: Load) -> Vec<Option<f32>> {
  let values: [f32; 12] = match load {
    Load::Cpu => [22., 30., 26., 48., 71., 64., 42., 35., 52., 40., 28., 33.],
    Load::Memory => [55., 55., 56., 58., 61., 63., 63., 62., 63., 64., 64., 64.],
    Load::Gpu => [8., 10., 9., 14., 30., 44., 47., 45., 38., 18., 11., 9.],
  };
  values.map(Some).into()
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;

  use super::*;

  #[gpui::test]
  fn a_quick_change_of_another_color_loses_none(cx: &mut TestAppContext) {
    cx.update(|cx| crate::prepare(Settings::in_memory(), cx));
    let (view, cx) = cx.add_window_view(GraphSettings::new);
    view.update(cx, |view, cx| {
      view.save(Load::Cpu, [9, 9, 9], cx);
      view.save(Load::Cpu, [1, 2, 3], cx);
      view.save(Load::Gpu, [4, 5, 6], cx);
    });
    cx.run_until_parked();
    cx.executor().advance_clock(SAVE_DELAY);
    cx.run_until_parked();
    let colors = cx.read(|cx| Settings::get(cx).values().line_graph_color);
    let chosen = Load::ALL.map(|load| colors.chosen(load));
    assert_eq!(chosen, [Some([1, 2, 3]), None, Some([4, 5, 6])]);
  }
}
