//! The settings that change something the app shows or records.

pub mod about;
mod analytics;
mod background;
mod backups;
pub mod external_access;
mod graphs;
mod kept_histories;
mod license;
mod mcp_setup;
mod old_copy;
mod percent_slider;
pub mod report;
mod retention;
mod room_sensor;
mod sensors;
mod transparency;

use gpui::{
  Anchor, AnyView, App, Bounds, ClickEvent, Context, DismissEvent, DispatchPhase, Div,
  DragMoveEvent, Entity, EventEmitter, FocusHandle, FontWeight, IntoElement,
  ParentElement, Pixels, Render, Role, ScrollEvent, ScrollHandle, SharedString, Styled,
  Svg, Window, canvas, div, prelude::*, px,
};
use gpui_base::ScrollBounce;
use gpui_component::{
  Disableable, InteractiveElementExt, Sizable,
  button::{Button, ButtonVariants},
  checkbox::Checkbox,
  scroll::ScrollableElement,
};
pub use sensors::{Guide, guide_button};

use background::BackgroundSettings;
use backups::BackupSettings;
use external_access::ExternalAccessSetting;
use graphs::GraphSettings;
use kept_histories::KeptHistories;
use license::LicensePage;
use old_copy::OldCopySetting;
use percent_slider::percent;
use report::ReportPage;
use retention::{Kept, Retention};
use room_sensor::RoomSensor;
use sensors::{ReportWanted, SensorSettings};
use transparency::TransparencySettings;

use crate::{
  appearance::{burn_in::Strength, theme::Palette},
  backend::Backend,
  monitoring::live::{Inventory, Live},
  saved::{
    settings::{Settings, TemperatureUnit, ThemeChoice, Values, shows_screen_titles},
    view_state::ViewState,
  },
  startup::autostart,
  text::i18n::{Language, Text, message, t},
  tray::{
    self,
    widget::{Metric, WidgetSettings},
  },
  ui::{
    icon::{Icon, icon},
    label::{heading_label, label},
    parts::{choice_menu, failure_note, note, screen_title, segmented},
    switch::switch,
  },
};

pub struct SettingsView {
  retention: Entity<Retention>,
  storage_health_retention: Entity<Retention>,
  /// Whether closing to the tray is possible on this desktop.
  has_tray: bool,
  /// Where a dragged reading would land. Saved only when it is dropped.
  landing: Option<(Metric, usize)>,
  /// Whether the system starts the app. `None` when that cannot be read.
  autostart: Option<bool>,
  autostart_failed: bool,
  /// Whether changing it takes administrator rights.
  autostart_locked: bool,
  /// Only for who has it on already. Read once, so that it can be turned on
  /// again.
  #[cfg(windows)]
  offers_elevation: bool,
  /// Core listens for it on Windows only.
  room_sensor: Option<Entity<RoomSensor>>,
  backups: Entity<BackupSettings>,
  kept_histories: Entity<KeptHistories>,
  old_copy: Entity<OldCopySetting>,
  sensors: Entity<SensorSettings>,
  background: Entity<BackgroundSettings>,
  transparency: Entity<TransparencySettings>,
  graphs: Entity<GraphSettings>,
  external_access: Entity<ExternalAccessSetting>,
  /// Shown in place of the settings.
  page: Option<AnyView>,
  scroll: ScrollHandle,
  /// On a section when something outside this screen leads there.
  history_focus: FocusHandle,
  sensors_focus: FocusHandle,
  about_focus: FocusHandle,
  /// The place of that section, which stays at the top until the user does
  /// something: what loads later above it would push it away.
  scrolls_to: Option<usize>,
  live: Entity<Live>,
  inventory: Entity<Inventory>,
  is_visible: bool,
}

/// Below the title, General and Appearance.
const HISTORY_PLACE: usize = 3;
/// Below those and History.
const SENSORS_PLACE: usize = 4;
/// Below those, Sensors, Privacy and External Access.
const ABOUT_PLACE: usize = 7;

impl SettingsView {
  pub fn new(
    live: Entity<Live>,
    inventory: Entity<Inventory>,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) -> Self {
    cx.observe_global::<Settings>(|_, cx| cx.notify()).detach();
    Self::check_tray(cx);
    // Both can be changed in the system in the meantime.
    cx.observe_window_activation(window, |view, window, cx| {
      if window.is_window_active() {
        Self::check_tray(cx);
        view.read_autostart(cx);
      }
    })
    .detach();
    let sensors = cx.new(|cx| SensorSettings::new(live.clone(), cx));
    cx.subscribe(&sensors, |view, _, _: &ReportWanted, cx| {
      view.show_report(cx)
    })
    .detach();
    let backups = BackupSettings::shared(cx);
    let mut view = Self {
      retention: cx.new(|cx| Retention::new(Kept::History, window, cx)),
      storage_health_retention: cx
        .new(|cx| Retention::new(Kept::StorageHealth, window, cx)),
      has_tray: true,
      landing: None,
      autostart: Some(false),
      autostart_failed: false,
      autostart_locked: false,
      #[cfg(windows)]
      offers_elevation: Settings::get(cx).values().elevated_startup_mode,
      room_sensor: cfg!(windows).then(|| cx.new(RoomSensor::new)),
      kept_histories: cx.new(|cx| KeptHistories::new(backups.clone(), cx)),
      backups,
      old_copy: cx.new(|_| OldCopySetting::new()),
      sensors,
      background: cx.new(BackgroundSettings::new),
      transparency: cx.new(TransparencySettings::new),
      graphs: cx.new(|cx| GraphSettings::new(window, cx)),
      external_access: cx.new(ExternalAccessSetting::new),
      page: None,
      scroll: ScrollHandle::new(),
      history_focus: cx.focus_handle(),
      sensors_focus: cx.focus_handle(),
      about_focus: cx.focus_handle(),
      scrolls_to: None,
      live,
      inventory,
      is_visible: false,
    };
    view.read_autostart(cx);
    view
  }

  pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
    if self.is_visible == visible {
      return;
    }
    self.is_visible = visible;
    if visible {
      self.old_copy.update(cx, |view, cx| view.read(cx));
      self.sensors.update(cx, |view, cx| view.check(cx));
      crate::appearance::pictures::list(cx);
    } else {
      // The slider does not notice a release while it is not shown.
      crate::appearance::pictures::preview_opacity(None, cx);
      crate::appearance::transparency::preview(None, cx);
    }
    if let Some(room_sensor) = &self.room_sensor {
      room_sensor.update(cx, |view, cx| view.set_visible(visible, cx));
    }
  }

  /// Settings opens on its own page again, but only after another screen was
  /// shown. A window that was hidden comes back as it was.
  pub fn leave(&mut self) {
    self.page = None;
    self.scrolls_to = None;
  }

  /// Goes to where backups are restored.
  pub fn show_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    self.go_to(HISTORY_PLACE, &self.history_focus.clone(), window, cx);
  }

  /// Goes to where the sensor service and PawnIO are set up.
  pub fn show_sensors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    self.go_to(SENSORS_PLACE, &self.sensors_focus.clone(), window, cx);
  }

  pub fn show_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    self.go_to(ABOUT_PLACE, &self.about_focus.clone(), window, cx);
  }

  fn go_to(
    &mut self,
    place: usize,
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) {
    self.page = None;
    self.scrolls_to = Some(place);
    focus.focus(window, cx);
    cx.notify();
  }

  /// The page takes the wheel before an element around it could.
  fn wheel_listener(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
    let view = cx.weak_entity();
    let listen = move |_: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
      window.on_mouse_event(move |_: &ScrollEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture {
          let _ = view.update(cx, |view, _| view.scrolls_to = None);
        }
      });
    };
    canvas(|_, _, _| (), listen).absolute().size_0()
  }

  fn show_license(&mut self, cx: &mut Context<Self>) {
    let page = cx.new(LicensePage::new);
    self.show_page(page, cx);
  }

  fn show_report(&mut self, cx: &mut Context<Self>) {
    let page = ReportPage::new(&self.live, &self.inventory, cx);
    let page = cx.new(|_| page);
    self.show_page(page, cx);
  }

  fn show_page<P>(&mut self, page: Entity<P>, cx: &mut Context<Self>)
  where
    P: Render + EventEmitter<DismissEvent>,
  {
    cx.subscribe(&page, |view, _, _: &DismissEvent, cx| {
      view.page = None;
      cx.notify();
    })
    .detach();
    self.page = Some(page.into());
    cx.notify();
  }

  /// A demo leaves the system alone.
  fn read_autostart(&mut self, cx: &mut Context<Self>) {
    if Backend::get(cx).is_demo() {
      return;
    }
    let read = autostart::is_enabled();
    if let Err(error) = &read {
      tracing::warn!(%error, "could not read whether the system starts the app");
    }
    let read = read.ok();
    let is_locked = autostart::is_locked();
    if self.autostart != read || self.autostart_locked != is_locked {
      self.autostart_locked = is_locked;
      self.autostart = read;
      self.autostart_failed = read.is_none();
      cx.notify();
    }
  }

  fn set_autostart(&mut self, enabled: bool, cx: &mut Context<Self>) {
    if Backend::get(cx).is_demo() {
      self.autostart = Some(enabled);
    } else {
      let changed = autostart::set(enabled);
      if let Err(error) = &changed {
        tracing::error!(%error, "could not change whether the system starts the app");
      }
      self.read_autostart(cx);
      self.autostart_failed = changed.is_err() || self.autostart.is_none();
    }
    cx.notify();
  }

  /// Which readings the tray shows, their order and how often they change.
  fn tray_widget_rows(&mut self, widget: &WidgetSettings, cx: &mut Context<Self>) -> Div {
    // A drag that ended elsewhere changes nothing.
    self.landing = self.landing.filter(|_| cx.has_active_drag());
    let landing = self.landing;
    let mut shown = widget.clone();
    if let Some((metric, place)) = landing {
      shown.move_to(metric, place);
    }
    let order = shown.order();
    let visible = shown.visible();
    let count = order.len();
    let palette = Palette::get(cx);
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
              Settings::update(cx, |values| values.tray_widget.move_to(metric, target));
            }
          })
      };
      div()
        .flex()
        .items_center()
        .gap_2()
        // Not a gap between the rows, where a drop would be lost.
        .py(px(2.))
        .when(
          landing.is_some_and(|(dragged, _)| dragged == metric),
          |row| row.opacity(0.4),
        )
        // A quick drag can end before `on_drag_move` has run.
        .on_drop(cx.listener(move |this, dragged: &Metric, _, cx| {
          this.landing = None;
          Settings::update(cx, |values| values.tray_widget.move_to(*dragged, index));
        }))
        // The buttons beside it do the same with the keyboard.
        .child(
          div()
            .id(("grip", metric as usize))
            .flex()
            .items_center()
            .justify_center()
            .size(px(28.))
            .rounded(px(8.))
            .cursor_grab()
            .hover(|style| style.bg(palette.muted))
            .child(icon(Icon::Grip, px(16.), palette.muted_foreground))
            .on_drag(metric, move |_, _, _, cx| cx.new(|_| Dragged(name.into()))),
        )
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
          (index + 1 < count).then_some(index + 1),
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
    let list = div()
      .flex()
      .flex_col()
      .children(metrics)
      .on_drag_move(
        cx.listener(move |this, event: &DragMoveEvent<Metric>, _, cx| {
          let bounds = event.bounds;
          let position = event.event.position;
          let landing = bounds.contains(&position).then(|| {
            let part = (position.y - bounds.top()) / bounds.size.height;
            (*event.drag(cx), (part * count as f32) as usize)
          });
          if this.landing != landing {
            this.landing = landing;
            cx.notify();
          }
        }),
      );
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
      .child(row(Text::TrayMetrics, None, list, cx))
      .child(row(Text::UpdateInterval, None, interval, cx))
  }

  #[cfg(windows)]
  fn elevation_row(&self, cx: &App) -> Option<Div> {
    use crate::startup::elevation;

    if !self.offers_elevation {
      return None;
    }
    let is_on = Settings::get(cx).values().elevated_startup_mode;
    let hint = if elevation::is_not_applied(cx) {
      Text::ElevatedStartupRefused
    } else if !is_on && elevation::is_elevated() {
      Text::ElevatedUntilRestart
    } else {
      Text::ElevatedStartupHint
    };
    let switch = switch("elevated-startup", Text::ElevatedStartup, is_on, cx).on_click(
      |enabled, _, cx| {
        let enabled = *enabled;
        Settings::update(cx, |values| values.elevated_startup_mode = enabled);
      },
    );
    Some(row(Text::ElevatedStartup, Some(hint), switch, cx))
  }

  #[cfg(not(windows))]
  fn elevation_row(&self, _: &App) -> Option<Div> {
    None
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

/// The icon beside a setting. Settings that belong to the one above have none.
fn row_icon(name: Text, cx: &App) -> Option<Svg> {
  let palette = Palette::get(cx);
  let symbol = match name {
    Text::ElevatedStartup => Icon::Shield,
    Text::RoomSensor => Icon::ThermometerLine,
    Text::ProductAnalytics => Icon::ChartBar,
    Text::RecordHistory => {
      let is_on = Settings::get(cx).values().core.hardware_archive.enabled;
      return Some(if is_on {
        icon(Icon::Good, px(20.), palette.usage)
      } else {
        icon(Icon::Off, px(20.), palette.muted_foreground)
      });
    }
    Text::LanguageLabel => Icon::Translate,
    Text::TemperatureUnit => Icon::ThermometerSimple,
    Text::Autostart => Icon::Power,
    Text::CloseToTray => Icon::Tray,
    Text::TrayWidget => Icon::AppWindow,
    Text::ColorMode => Icon::CircleHalf,
    Text::ShowScreenTitles => Icon::TextT,
    Text::BackgroundPicture => Icon::Image,
    Text::TransparentUi => Icon::DropHalf,
    Text::LineColor => Icon::Eyedropper,
    Text::GraphFill => Icon::PaintBucket,
    Text::LineStyle => Icon::Wave,
    Text::GraphPreview => Icon::Eye,
    Text::GraphMix => Icon::Stack,
    Text::BurnIn => Icon::Monitor,
    Text::Retention => Icon::Clock,
    Text::StorageHealthRetention => Icon::HardDrives,
    Text::Backup => Icon::Archive,
    Text::KeptHistories => Icon::Folder,
    Text::OldCopy => Icon::Copy,
    Text::SensorSetup => Icon::Cpu,
    Text::ExternalComponents => Icon::Puzzle,
    Text::ExternalAccess => Icon::Eye,
    Text::ShowGpuUsageSource => Icon::GraphicsCard,
    _ => return None,
  };
  Some(icon(symbol, px(20.), palette.muted_foreground))
}

fn section(symbol: Icon, title: Text, cx: &App) -> Div {
  div().flex().flex_col().flex_none().child(
    div()
      .flex()
      .items_center()
      .gap_2()
      .pt_6()
      .pb_1()
      .text_size(px(20.))
      .font_weight(FontWeight::BOLD)
      .child(icon(symbol, px(22.), Palette::get(cx).foreground))
      .child(heading_label(t(cx, title), 2)),
  )
}

/// The title of a page that covers the settings, and the way back.
fn page_title(
  title: Text,
  back: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
  cx: &App,
) -> Div {
  div()
    .flex()
    .items_center()
    .gap_3()
    .child(
      Button::new("close-page")
        .ghost()
        .icon(gpui_component::Icon::default().path("icons/arrow-left.svg"))
        .tooltip(t(cx, Text::Back))
        .accessibility_label(t(cx, Text::Back))
        .on_click(back),
    )
    .child(
      div()
        .text_size(px(26.))
        .line_height(px(34.))
        .font_weight(FontWeight::BOLD)
        .child(heading_label(t(cx, title), 1)),
    )
}

fn burn_in_rows(values: &Values, cx: &App) -> Div {
  let strength = segmented(
    "burn-in-strength",
    Strength::ALL.map(|strength| t(cx, strength.label()).into()),
    position(&Strength::ALL, &values.burn_in_shift_preset),
    |index, _, cx| {
      if let Some(strength) = Strength::ALL.get(*index) {
        Settings::update(cx, |values| values.burn_in_shift_preset = *strength);
      }
    },
  );
  let idle_only = switch(
    "burn-in-idle-only",
    Text::BurnInIdleOnly,
    values.burn_in_shift_idle_only,
    cx,
  )
  .on_click(|enabled, _, cx| {
    let enabled = *enabled;
    Settings::update(cx, |values| values.burn_in_shift_idle_only = enabled);
  });
  div()
    .pl_6()
    .child(row(
      Text::BurnInStrength,
      Some(Text::BurnInStrengthHint),
      strength,
      cx,
    ))
    .child(row(
      Text::BurnInIdleOnly,
      Some(Text::BurnInIdleOnlyHint),
      idle_only,
      cx,
    ))
}

/// The button of a menu of choices that looks like the select box it stands for.
fn select_box(id: &'static str, cx: &App) -> Button {
  Button::new(id)
    .secondary()
    .border_1()
    .border_color(Palette::get(cx).muted_foreground.opacity(0.3))
}

fn row(label: Text, hint: Option<Text>, control: impl IntoElement, cx: &App) -> Div {
  explained_row(label, hint.map(|hint| t(cx, hint).into()), control, cx)
}

fn explained_row(
  name: Text,
  hint: Option<SharedString>,
  control: impl IntoElement,
  cx: &App,
) -> Div {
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
        .flex_1()
        .min_w(px(240.))
        .gap_3()
        .children(row_icon(name, cx).map(|icon| icon.mt(px(2.))))
        .child(
          div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(div().text_size(px(15.)).child(label(t(cx, name))))
            .children(hint.map(|hint| note(hint, cx))),
        ),
    )
    .child(div().flex_none().child(control))
}

impl Render for SettingsView {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    if let Some(page) = &self.page {
      return page.clone().into_any_element();
    }
    let settings = Settings::get(cx);
    let values = settings.values().clone();

    let current = settings.language();
    let language = select_box("language", cx)
      .label(current.native_name())
      .accessibility_label(format!(
        "{}: {}",
        t(cx, Text::LanguageLabel),
        current.native_name()
      ));
    let languages = Language::ALL
      .iter()
      .map(|language| (language.native_name().into(), *language == current))
      .collect();
    let language = choice_menu(language, Anchor::TopRight, languages, |index, _, cx| {
      if let Some(chosen) = Language::ALL.get(index) {
        Settings::update(cx, |values| values.language = Some(*chosen));
      }
    });

    let theme = select_box("theme", cx)
      .label(t(cx, values.theme.label()))
      .accessibility_label(format!(
        "{}: {}",
        t(cx, Text::ColorMode),
        t(cx, values.theme.label())
      ));
    let themes = ThemeChoice::ALL
      .map(|choice| (t(cx, choice.label()).into(), choice == values.theme))
      .to_vec();
    let theme = choice_menu(theme, Anchor::TopRight, themes, |index, _, cx| {
      if let Some(choice) = ThemeChoice::ALL.get(index) {
        Settings::update(cx, |values| values.theme = *choice);
      }
    });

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

    let autostart = switch(
      "autostart",
      Text::Autostart,
      self.autostart == Some(true),
      cx,
    )
    .disabled(self.autostart.is_none() || self.autostart_locked)
    .on_click(cx.listener(|view, enabled, _, cx| view.set_autostart(*enabled, cx)));
    let autostart_hint = if self.autostart_locked {
      Text::AutostartForAllUsers
    } else if self.has_tray {
      Text::AutostartHint
    } else {
      Text::AutostartWithoutTray
    };
    let autostart_problem = self.autostart_failed.then(|| {
      failure_note("autostart-failure", t(cx, Text::AutostartFailed), cx).pb_4()
    });

    let close_to_tray = switch(
      "close-to-tray",
      Text::CloseToTray,
      self.has_tray && values.close_to_tray,
      cx,
    )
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

    let gpu_source = switch(
      "gpu-usage-source",
      Text::ShowGpuUsageSource,
      ViewState::get(cx).gpu_source,
      cx,
    )
    .on_click(|enabled, _, cx| {
      let enabled = *enabled;
      ViewState::update(cx, |state| state.gpu_source = enabled);
    });

    let has_tray_widget = self.has_tray && values.tray_widget.enabled;
    let tray_widget = switch("tray-widget", Text::TrayWidget, has_tray_widget, cx)
      .disabled(!self.has_tray)
      .on_click(|enabled, _, cx| {
        let enabled = *enabled;
        Settings::update(cx, |values| values.tray_widget.enabled = enabled);
      });

    let titles = switch(
      "screen-titles",
      Text::ShowScreenTitles,
      shows_screen_titles(cx),
      cx,
    )
    .on_click(|enabled, _, cx| {
      let enabled = *enabled;
      Settings::update(cx, |values| values.show_screen_titles = Some(enabled));
    });

    let burn_in = switch("burn-in", Text::BurnIn, values.burn_in_shift, cx).on_click(
      |enabled, _, cx| {
        let enabled = *enabled;
        Settings::update(cx, |values| values.burn_in_shift = enabled);
      },
    );
    let burn_in_rows = values.burn_in_shift.then(|| burn_in_rows(&values, cx));

    let record = switch(
      "record-history",
      Text::RecordHistory,
      values.core.hardware_archive.enabled,
      cx,
    )
    .on_click(|enabled, _, cx| {
      let enabled = *enabled;
      Settings::update(cx, |values| {
        values.core.hardware_archive.enabled = enabled;
      });
    });

    let tray_widget_rows =
      has_tray_widget.then(|| self.tray_widget_rows(&values.tray_widget, cx));

    if let Some(place) = self.scrolls_to {
      self.scroll.scroll_to_top_of_item(place);
    }
    let settings = div()
      .id("settings")
      .flex()
      .flex_col()
      .size_full()
      .px_8()
      .py_6()
      .track_scroll(&self.scroll)
      .overflow_y_scroll()
      .lock_scroll_axis()
      .child(screen_title(Icon::Gear, Text::Settings, cx).flex_none())
      .child(
        section(Icon::Sliders, Text::General, cx)
          .child(row(Text::LanguageLabel, None, language, cx))
          .child(row(Text::TemperatureUnit, None, unit, cx))
          .child(row(Text::Autostart, Some(autostart_hint), autostart, cx))
          .children(autostart_problem)
          .children(self.elevation_row(cx))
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
          .children(tray_widget_rows),
      )
      .child(
        section(Icon::Palette, Text::Appearance, cx)
          .child(row(Text::ColorMode, None, theme, cx))
          .child(row(Text::ShowScreenTitles, None, titles, cx))
          .child(self.background.clone())
          .child(self.transparency.clone())
          .child(self.graphs.clone())
          .child(row(Text::BurnIn, Some(Text::BurnInHint), burn_in, cx))
          .children(burn_in_rows),
      )
      .child(
        section(Icon::ClockBack, Text::History, cx)
          .id("history-settings")
          .debug_selector(|| "history-settings".to_owned())
          .role(Role::Group)
          .aria_label(t(cx, Text::History))
          .track_focus(&self.history_focus)
          .child(row(
            Text::RecordHistory,
            Some(Text::RecordHistoryHint),
            record,
            cx,
          ))
          .child(self.retention.clone())
          .child(self.storage_health_retention.clone())
          .child(self.backups.clone())
          .child(self.kept_histories.clone())
          .child(self.old_copy.clone()),
      )
      .child(
        section(Icon::ThermometerSimple, Text::Sensors, cx)
          .id("sensor-settings")
          .debug_selector(|| "sensor-settings".to_owned())
          .role(Role::Group)
          .aria_label(t(cx, Text::Sensors))
          .track_focus(&self.sensors_focus)
          .child(self.sensors.clone())
          .children(self.room_sensor.clone())
          .child(row(
            Text::ShowGpuUsageSource,
            Some(Text::ShowGpuUsageSourceHint),
            gpu_source,
            cx,
          )),
      )
      .child(section(Icon::Lock, Text::Privacy, cx).child(analytics::rows(cx)))
      .child(self.external_access.clone())
      .child(
        section(Icon::Info, Text::About, cx)
          .id("about")
          .debug_selector(|| "about".to_owned())
          .role(Role::Group)
          .aria_label(t(cx, Text::About))
          .track_focus(&self.about_focus)
          .child(about::facts(cx))
          .child(about::links(
            cx.listener(|view, _, _, cx| view.show_license(cx)),
            cx.listener(|view, _, _, cx| view.show_report(cx)),
            cx,
          )),
      );
    div()
      .relative()
      .flex()
      .flex_col()
      .size_full()
      .overflow_hidden()
      .capture_any_mouse_down(cx.listener(|view, _, _, _| view.scrolls_to = None))
      .capture_key_down(cx.listener(|view, _, _, _| view.scrolls_to = None))
      .child(self.wheel_listener(cx))
      .child(ScrollBounce::new("settings-bounce", &self.scroll, settings))
      .vertical_scrollbar(&self.scroll)
      .into_any_element()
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

/// The name of what is under the pointer while it is dragged.
struct Dragged(SharedString);

impl Render for Dragged {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let palette = Palette::get(cx);
    div()
      .flex()
      .items_center()
      .gap_2()
      .h(px(28.))
      .pl(px(6.))
      .pr_3()
      .rounded(px(8.))
      .bg(palette.accent)
      .text_color(palette.foreground)
      .text_size(px(14.))
      .shadow_md()
      .child(icon(Icon::Grip, px(16.), palette.muted_foreground))
      .child(self.0.clone())
  }
}
