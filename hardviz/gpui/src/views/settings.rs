//! The settings that change something the app shows or records.

use gpui::{
  App, Context, Div, FontWeight, IntoElement, ParentElement, Render, SharedString,
  Styled, Window, div, px,
};
use gpui_component::{
  Disableable, Sizable,
  button::{Button, ButtonVariants},
  checkbox::Checkbox,
  scroll::ScrollableElement,
  switch::Switch,
};

use crate::{
  backend::Backend,
  i18n::{Language, Text, message, t},
  settings::{Settings, TemperatureUnit, ThemeChoice, retention_choices},
  theme::Palette,
  tray::{self, widget::WidgetSettings},
  ui::{
    icon::Icon,
    parts::{note, screen_title, segmented},
  },
};

pub struct SettingsView {
  /// Made once, so that the period from 1.x can be chosen again after another.
  retention_choices: Vec<Option<u32>>,
  /// Whether closing to the tray is possible on this desktop.
  has_tray: bool,
}

impl SettingsView {
  pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
    cx.observe_global::<Settings>(|_, cx| cx.notify()).detach();
    Self::check_tray(cx);
    // The user may have turned on tray icons in the meantime.
    cx.observe_window_activation(window, |_, window, cx| {
      if window.is_window_active() {
        Self::check_tray(cx);
      }
    })
    .detach();
    Self {
      retention_choices: retention_choices(Settings::get(cx).values().retention()),
      has_tray: true,
    }
  }

  fn check_tray(cx: &mut Context<Self>) {
    let is_reachable = tray::is_reachable(cx);
    cx.spawn(async move |view, cx| {
      let has_tray = is_reachable.await;
      let _ = view.update(cx, |view, cx| {
        view.has_tray = has_tray;
        cx.notify();
      });
    })
    .detach();
  }
}

fn section(title: Text, cx: &App) -> Div {
  div().flex().flex_col().flex_none().child(
    div()
      .pt_6()
      .pb_1()
      .text_size(px(20.))
      .font_weight(FontWeight::BOLD)
      .child(t(cx, title)),
  )
}

fn row(label: Text, hint: Option<Text>, control: impl IntoElement, cx: &App) -> Div {
  div()
    .flex()
    .flex_wrap()
    .items_center()
    .justify_between()
    .gap_4()
    .py_4()
    .border_b_1()
    .border_color(Palette::get(cx).muted_foreground.opacity(0.2))
    .child(
      div()
        .flex()
        .flex_col()
        .child(div().text_size(px(15.)).child(t(cx, label)))
        .children(hint.map(|hint| note(t(cx, hint), cx))),
    )
    .child(control)
}

/// Which readings the tray shows, their order and how often they change.
fn tray_widget_rows(widget: &WidgetSettings, cx: &App) -> Div {
  let order = widget.order();
  let visible = widget.visible();
  let last = order.len() - 1;
  let metrics = order.into_iter().enumerate().map(|(index, metric)| {
    let name = t(cx, metric.label());
    let is_visible = visible.contains(&metric);
    let step = |id, label, icon: Icon, target: Option<usize>| {
      // The focus stays on the reading when it moves.
      Button::new((id, metric as usize))
        .ghost()
        .small()
        .icon(gpui_component::Icon::default().path(icon.path()))
        .tooltip(t(cx, label))
        .accessibility_label(format!("{}: {name}", t(cx, label)))
        .disabled(target.is_none())
        .on_click(move |_, _, cx| {
          if let Some(target) = target {
            Settings::update(cx, |values| values.tray_widget.swap(index, target));
          }
        })
    };
    div()
      .flex()
      .items_center()
      .gap_2()
      .child(step(
        "up",
        Text::MoveUp,
        Icon::CaretUp,
        index.checked_sub(1),
      ))
      .child(step(
        "down",
        Text::MoveDown,
        Icon::CaretDown,
        (index < last).then_some(index + 1),
      ))
      .child(
        Checkbox::new(("tray-metric", metric as usize))
          .accessibility_label(name)
          // Its own label cuts off the lower part of a "g".
          .child(div().mt(px(-1.)).line_height(px(20.)).child(name))
          .checked(is_visible)
          .disabled(is_visible && visible.len() == 1)
          .on_click(move |checked, _, cx| {
            let checked = *checked;
            Settings::update(cx, |values| {
              values.tray_widget.set_visible(metric, checked);
            });
          }),
      )
  });
  let interval = segmented(
    "tray-interval",
    WidgetSettings::INTERVALS.map(|seconds| message::seconds(cx, seconds).into()),
    position(&WidgetSettings::INTERVALS, &widget.interval()),
    |index, _, cx| {
      if let Some(seconds) = WidgetSettings::INTERVALS.get(*index) {
        Settings::update(cx, |values| {
          values.tray_widget.update_interval_secs = *seconds;
        });
      }
    },
  );
  div()
    .flex()
    .flex_col()
    .child(row(
      Text::TrayMetrics,
      None,
      div().flex().flex_col().gap_1().children(metrics),
      cx,
    ))
    .child(row(Text::UpdateInterval, None, interval, cx))
}

impl Render for SettingsView {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let settings = Settings::get(cx);
    let values = settings.values().clone();
    let problem = settings.problem;

    let languages = std::iter::once(t(cx, Text::FollowSystem))
      .chain(Language::ALL.iter().map(|language| language.native_name()))
      .map(SharedString::from)
      .collect::<Vec<_>>();
    let language = values
      .language
      .and_then(|chosen| Language::ALL.iter().position(|l| *l == chosen))
      .map_or(0, |index| index + 1);
    let language = segmented("language", languages, language, |index, _, cx| {
      let chosen = index
        .checked_sub(1)
        .and_then(|i| Language::ALL.get(i))
        .copied();
      Settings::update(cx, |values| values.language = chosen);
      gpui_component::set_locale(Settings::get(cx).language().code());
    });

    let theme = segmented(
      "theme",
      ThemeChoice::ALL.map(|choice| t(cx, choice.label()).into()),
      position(&ThemeChoice::ALL, &values.theme),
      |index, _, cx| {
        if let Some(choice) = ThemeChoice::ALL.get(*index) {
          Settings::update(cx, |values| values.theme = *choice);
          crate::theme::apply(cx);
        }
      },
    );

    let unit = segmented(
      "temperature-unit",
      TemperatureUnit::ALL.map(|unit| t(cx, unit.label()).into()),
      position(&TemperatureUnit::ALL, &values.temperature_unit),
      |index, _, cx| {
        if let Some(unit) = TemperatureUnit::ALL.get(*index) {
          Settings::update(cx, |values| values.temperature_unit = *unit);
        }
      },
    );

    let close_to_tray = Switch::new("close-to-tray")
      .accessibility_label(t(cx, Text::CloseToTray))
      .checked(self.has_tray && values.close_to_tray)
      .disabled(!self.has_tray)
      .on_click(|enabled, _, cx| {
        let enabled = *enabled;
        Settings::update(cx, |values| values.set_close_to_tray(enabled));
      });
    let close_to_tray_hint = if self.has_tray {
      Text::CloseToTrayHint
    } else {
      Text::CloseToTrayUnavailable
    };

    let has_tray_widget = self.has_tray && values.tray_widget.enabled;
    let tray_widget = Switch::new("tray-widget")
      .accessibility_label(t(cx, Text::TrayWidget))
      .checked(has_tray_widget)
      .disabled(!self.has_tray)
      .on_click(|enabled, _, cx| {
        let enabled = *enabled;
        Settings::update(cx, |values| values.tray_widget.enabled = enabled);
      });

    let record = Switch::new("record-history")
      .accessibility_label(t(cx, Text::RecordHistory))
      .checked(values.core.hardware_archive.enabled)
      .on_click(|enabled, _, cx| {
        let enabled = *enabled;
        Settings::update(cx, |values| {
          values.core.hardware_archive.enabled = enabled;
        });
        // What was saved, which is the old value when saving failed.
        let saved = Settings::get(cx).values().core.hardware_archive.enabled;
        Backend::get(cx).set_recording(saved);
      });

    let choices = self.retention_choices.clone();
    let labels = choices
      .iter()
      .map(|choice| {
        choice.map_or_else(
          || t(cx, Text::Forever).into(),
          |days| message::days(cx, days).into(),
        )
      })
      .collect::<Vec<SharedString>>();
    let retention = segmented(
      "retention",
      labels,
      position(&choices, &values.retention()),
      move |index, _, cx| {
        if let Some(choice) = choices.get(*index) {
          Settings::update(cx, |values| values.set_retention(*choice));
        }
      },
    );

    div()
      .flex()
      .flex_col()
      .size_full()
      .px_8()
      .py_6()
      .child(screen_title(Icon::Gear, Text::Settings, cx).flex_none())
      .children(problem.map(|problem| {
        note(t(cx, problem), cx)
          .flex_none()
          .mt_2()
          .text_color(Palette::get(cx).danger)
      }))
      .child(
        section(Text::General, cx)
          .child(row(Text::LanguageLabel, None, language, cx))
          .child(row(Text::ColorMode, None, theme, cx))
          .child(row(Text::TemperatureUnit, None, unit, cx))
          .child(row(
            Text::CloseToTray,
            Some(close_to_tray_hint),
            close_to_tray,
            cx,
          ))
          .child(row(
            Text::TrayWidget,
            Some(Text::TrayWidgetHint),
            tray_widget,
            cx,
          ))
          .children(has_tray_widget.then(|| tray_widget_rows(&values.tray_widget, cx))),
      )
      .child(
        section(Text::Insights, cx)
          .child(row(
            Text::RecordHistory,
            Some(Text::RecordHistoryHint),
            record,
            cx,
          ))
          .child(row(
            Text::Retention,
            Some(Text::RetentionHint),
            retention,
            cx,
          )),
      )
      .child(
        section(Text::About, cx)
          .child(note(t(cx, Text::AboutUnfinished), cx).py_2())
          .child(note(
            format!(
              "{}: {}  ·  GPL-3.0-or-later",
              t(cx, Text::Version),
              env!("CARGO_PKG_VERSION")
            ),
            cx,
          )),
      )
      .overflow_y_scrollbar()
  }
}

/// Index of the current value, or one past the end so that no option looks
/// chosen when it is not offered.
fn position<T: PartialEq>(choices: &[T], current: &T) -> usize {
  choices
    .iter()
    .position(|choice| choice == current)
    .unwrap_or(choices.len())
}
