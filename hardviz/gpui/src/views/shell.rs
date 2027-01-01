//! Window frame: the side menu and the screen it selects.

use gpui::{
  AnyElement, App, Context, Div, Entity, FocusHandle, FontWeight, Global, IntoElement,
  KeyBinding, KeyDownEvent, MouseButton, ParentElement, Render, Role, SharedString,
  Stateful, Styled, Window, WindowVisibility, actions, canvas, div, prelude::*, px,
  relative,
};
use gpui_component::{
  Sizable,
  button::{Button, ButtonVariants},
  live_region::LiveRegion,
  tooltip::Tooltip,
};
use hardviz_product_analytics::{self as product, ProductEvent};
use serde::{Deserialize, Serialize};

use super::{
  banners, insights::Insights, performance::Performance, settings::SettingsView,
  specifications::Specifications,
};
use crate::{
  appearance::{
    burn_in::{self, BurnInShift},
    motion,
    playback::Background,
    theme::{self, Palette},
    transparency,
  },
  backend::Backend,
  monitoring::live::{Inventory, Live},
  saved::{settings::Settings, view_state::ViewState},
  text::i18n::{Text, message, t},
  ui::{
    icon::{Icon, icon},
    layout::{
      SCREEN_PADDING, is_compact, is_menu_hidden, is_menu_open, menu_may_open, menu_width,
    },
    parts::expander,
  },
  update,
  window::{app_menu, main_window},
};

actions!(
  hardviz,
  [
    ShowPerformance,
    ShowSpecifications,
    ShowCompatibilityReport,
    ShowInsights,
    ShowSettings,
    ShowHistorySettings,
    ShowSensorSettings,
    ShowAbout,
    ShowUpdate,
    ToggleFullScreen
  ]
);

/// Saved under the names 1.x uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Screen {
  #[default]
  Performance,
  #[serde(rename = "systemSpecifications")]
  Specifications,
  Insights,
  Settings,
}

impl Screen {
  /// Settings is pinned to the bottom of the menu, so it is not listed here.
  const TOP: [Self; 3] = [Self::Performance, Self::Specifications, Self::Insights];

  fn symbol(self) -> Icon {
    match self {
      Self::Performance => Icon::Gauge,
      Self::Specifications => Icon::ComputerTower,
      Self::Insights => Icon::ChartLine,
      Self::Settings => Icon::Gear,
    }
  }

  /// Counts that it was shown, and which part of Insights.
  fn record(self, cx: &App) {
    let screen = match self {
      Self::Performance => product::Screen::Performance,
      Self::Specifications => product::Screen::SystemSpecifications,
      Self::Insights => product::Screen::Insights,
      Self::Settings => product::Screen::Settings,
    };
    Backend::get(cx).record(ProductEvent::ScreenView(screen));
    if self == Self::Insights {
      ViewState::get(cx).insights_tab.record(cx);
    }
  }

  fn label(self) -> Text {
    match self {
      Self::Performance => Text::Performance,
      Self::Specifications => Text::SystemSpecifications,
      Self::Insights => Text::Insights,
      Self::Settings => Text::Settings,
    }
  }
}

/// The first screen of this start of the app.
struct Counted;

impl Global for Counted {}

pub struct Shell {
  live: Entity<Live>,
  /// Whether this is the window of the mini monitor.
  is_mini: bool,
  screen: Screen,
  focus: FocusHandle,
  inventory: Entity<Inventory>,
  performance: Entity<Performance>,
  specifications: Entity<Specifications>,
  insights: Entity<Insights>,
  settings: Entity<SettingsView>,
  burn_in: Entity<BurnInShift>,
  background: Entity<Background>,
}

pub fn bind_keys(cx: &mut App) {
  cx.bind_keys(key_bindings());
  cx.on_action(|_: &ToggleFullScreen, cx| main_window::toggle_full_screen(cx));
  // The shell handles these itself. Without a window they come from the menu bar.
  cx.on_action(|_: &ShowPerformance, cx| main_window::show_with(ShowPerformance, cx));
  cx.on_action(|_: &ShowSpecifications, cx| {
    main_window::show_with(ShowSpecifications, cx);
  });
  cx.on_action(|_: &ShowInsights, cx| main_window::show_with(ShowInsights, cx));
  cx.on_action(|_: &ShowSettings, cx| main_window::show_with(ShowSettings, cx));
  cx.on_action(|_: &ShowAbout, cx| main_window::show_with(ShowAbout, cx));
}

fn key_bindings() -> Vec<KeyBinding> {
  let keys = if cfg!(target_os = "macos") {
    ["cmd-1", "cmd-2", "cmd-3", "cmd-,"]
  } else {
    ["ctrl-1", "ctrl-2", "ctrl-3", "ctrl-,"]
  };
  let mut bindings = vec![
    KeyBinding::new(keys[0], ShowPerformance, None),
    KeyBinding::new(keys[1], ShowSpecifications, None),
    KeyBinding::new(keys[2], ShowInsights, None),
    KeyBinding::new(keys[3], ShowSettings, None),
  ];
  // macOS keeps F11 for itself unless the user turns that off. The menu bar shows the
  // first one.
  if cfg!(target_os = "macos") {
    bindings.push(KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None));
  }
  bindings.push(KeyBinding::new("f11", ToggleFullScreen, None));
  bindings
}

impl Shell {
  pub fn new(live: Entity<Live>, window: &mut Window, cx: &mut Context<Self>) -> Self {
    let inventory = cx.new(Inventory::new);
    let is_mini = ViewState::get(cx).is_mini();
    let performance =
      cx.new(|cx| Performance::new(live.clone(), inventory.clone(), is_mini, window, cx));
    let specifications = cx.new(|cx| Specifications::new(&live, inventory.clone(), cx));
    let insights =
      cx.new(|cx| Insights::new(live.clone(), inventory.clone(), window, cx));
    let settings =
      cx.new(|cx| SettingsView::new(live.clone(), inventory.clone(), window, cx));
    let burn_in = BurnInShift::new(cx);
    cx.observe(&burn_in, |_, _, cx| cx.notify()).detach();
    let background = cx.new(|cx| Background::new(window, cx));
    let focus = cx.focus_handle();
    focus.focus(window, cx);

    cx.observe_window_visibility(window, |this, _, window, cx| {
      this.sync_visibility(window, cx);
    })
    .detach();
    cx.observe_window_activation(window, |_, window, cx| {
      if window.is_window_active() {
        motion::read_again(cx);
      }
    })
    .detach();
    cx.observe_window_appearance(window, |_, _, cx| crate::appearance::theme::apply(cx))
      .detach();
    cx.observe_window_bounds(window, |this, window, cx| {
      main_window::follow_placement(window, cx);
      app_menu::follow_full_screen(window, cx);
      this.sync_visibility(window, cx);
    })
    .detach();

    cx.observe_global_in::<Settings>(window, |_, window, cx| {
      transparency::apply(window, cx);
    })
    .detach();
    transparency::apply(window, cx);
    app_menu::follow_full_screen(window, cx);

    // A focused control that goes away would take the shortcuts with it.
    cx.on_focus_lost(window, |this, window, cx| this.focus.focus(window, cx))
      .detach();

    let shell = Self {
      live,
      is_mini,
      screen: ViewState::get(cx).screen,
      focus,
      inventory,
      performance,
      specifications,
      insights,
      settings,
      burn_in,
      background,
    };
    shell.sync_visibility(window, cx);
    // A window that opens again shows what was already counted.
    if cx.try_global::<Counted>().is_none() {
      cx.set_global(Counted);
      shell.screen.record(cx);
    }
    shell
  }

  fn show(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) {
    let is_shown = self.screen == screen;
    if self.is_mini {
      if !is_shown {
        screen.record(cx);
      }
      main_window::reopen(window, cx, |state| {
        state.set_mini(false);
        state.screen = screen;
      });
      return;
    }
    if is_shown {
      return;
    }
    self.screen = screen;
    self.performance.update(cx, |view, cx| view.leave(cx));
    self.specifications.update(cx, |view, _| view.leave());
    self.settings.update(cx, |view, _| view.leave());
    ViewState::update(cx, |state| {
      state.screen = screen;
      // A mini monitor that was left open on another screen does not come back.
      state.set_mini(false);
    });
    screen.record(cx);
    self.sync_visibility(window, cx);
    cx.notify();
  }

  fn show_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    self.show(Screen::Specifications, window, cx);
    self
      .specifications
      .update(cx, |view, cx| view.show_report(cx));
  }

  fn show_history_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    self.show(Screen::Settings, window, cx);
    self
      .settings
      .update(cx, |view, cx| view.show_history(window, cx));
  }

  fn show_sensor_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    self.show(Screen::Settings, window, cx);
    self
      .settings
      .update(cx, |view, cx| view.show_sensors(window, cx));
  }

  fn show_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    self.show(Screen::Settings, window, cx);
    // The mini monitor gives way to another window, which has settings of its own.
    if self.is_mini {
      main_window::then(ShowAbout, cx);
      return;
    }
    self
      .settings
      .update(cx, |view, cx| view.show_about(window, cx));
  }

  fn show_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    if self.is_mini {
      main_window::set_mini(false, window, cx);
      main_window::then(ShowUpdate, cx);
    } else {
      update::show(window, cx);
    }
  }

  /// Expensive reads run only for what is on screen.
  fn sync_visibility(&self, window: &Window, cx: &mut Context<Self>) {
    let is_visible = window.visibility() == WindowVisibility::Visible;
    let performance = is_visible && self.screen == Screen::Performance;
    let compact = is_compact(window);
    let insights = is_visible && self.screen == Screen::Insights;
    let specifications = is_visible && self.screen == Screen::Specifications;
    let settings = is_visible && self.screen == Screen::Settings;
    self
      .performance
      .update(cx, |view, cx| view.set_visible(performance, compact, cx));
    self
      .insights
      .update(cx, |view, cx| view.set_visible(insights, cx));
    self
      .settings
      .update(cx, |view, cx| view.set_visible(settings, cx));
    self.inventory.update(cx, |inventory, cx| {
      inventory.set_visible(specifications, cx)
    });
  }

  fn item(
    &self,
    screen: Screen,
    is_open: bool,
    cx: &mut Context<Self>,
  ) -> impl IntoElement + use<> {
    let is_active = self.screen == screen;
    entry(
      t(cx, screen.label()),
      screen.symbol(),
      is_active,
      is_open,
      cx,
    )
    .role(Role::Tab)
    .aria_selected(is_active)
    .on_click(cx.listener(move |this, _, window, cx| this.show(screen, window, cx)))
  }

  /// One at a time, so that the screen keeps its place.
  fn banner(&self, cx: &App) -> Option<AnyElement> {
    banners::elevation(cx).or_else(|| {
      (self.screen == Screen::Performance)
        .then(|| banners::sensors(self.live.read(cx), cx))
        .flatten()
    })
  }

  fn menu(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
    let palette = Palette::get(cx);
    let is_open = is_menu_open(window, cx);
    let width = menu_width(window, cx);
    let toggle = menu_toggle(is_open, cx);
    let (symbol, label) = full_screen_toggle(window);
    // The name changes with every use, and a new id would lose the focus.
    let full_screen = entry(t(cx, label), symbol, false, is_open, cx)
      .id("toggle-full-screen")
      .role(Role::Button)
      .on_click(|_, window, _| window.toggle_fullscreen());

    let items =
      Screen::TOP.map(|screen| self.item(screen, is_open, cx).into_any_element());
    let settings = self.item(Screen::Settings, is_open, cx);
    let update = update::available(cx).map(|release| {
      let label = message::update_to(cx, release.tag());
      entry(label, Icon::Download, true, is_open, cx)
        .id("show-update")
        // Only an open screen has one.
        .bg(gpui::transparent_black())
        .role(Role::Button)
        .on_click(|_, window, cx| update::show(window, cx))
    });
    div()
      .id("menu")
      .role(Role::Navigation)
      .aria_label("HardwareVisualizer")
      .flex()
      .flex_col()
      .flex_none()
      .h_full()
      .w(width)
      .p_3()
      .gap_2()
      .bg(palette.menu)
      .when(menu_may_open(window), |menu| {
        menu.child(
          div()
            .flex()
            .items_center()
            .h(px(36.))
            .map(|row| {
              if is_open {
                row.justify_between().child(
                  div()
                    .pl_2()
                    .text_size(px(16.))
                    .font_weight(FontWeight::BOLD)
                    .child("HardwareVisualizer"),
                )
              } else {
                row.justify_center()
              }
            })
            .child(toggle),
        )
      })
      .children(items)
      .child(div().flex_1())
      .children(update)
      .child(full_screen)
      .child(settings)
  }
}

/// An icon with its name, or the icon alone while the menu is closed.
fn entry(
  label: impl Into<SharedString>,
  symbol: Icon,
  stands_out: bool,
  is_open: bool,
  cx: &App,
) -> Stateful<Div> {
  let label = label.into();
  let tooltip = label.clone();
  let palette = Palette::get(cx);
  let hue = if stands_out {
    palette.foreground
  } else {
    palette.muted_foreground
  };
  div()
    .id(label.clone())
    .aria_label(label.clone())
    .tab_index(0)
    .flex()
    .items_center()
    .gap_3()
    .h(px(40.))
    .px(px(8.))
    .rounded(px(12.))
    .cursor_pointer()
    .text_color(hue)
    .text_size(px(15.))
    .when(stands_out, |item| {
      item
        .font_weight(FontWeight::BOLD)
        .bg(palette.foreground.opacity(0.1))
    })
    .hover(|style| style.bg(palette.foreground.opacity(0.14)))
    .focus_visible(|style| style.border_1().border_color(palette.foreground))
    .when(!is_open, |item| {
      item
        .justify_center()
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
    })
    .child(icon(symbol, px(22.), hue))
    .when(is_open, |item| item.child(div().truncate().child(label)))
}

fn menu_toggle(is_open: bool, cx: &App) -> Stateful<Div> {
  let (symbol, label) = if is_open {
    (Icon::CaretDoubleLeft, Text::CollapseMenu)
  } else {
    (Icon::CaretDoubleRight, Text::ExpandMenu)
  };
  let toggle = icon_button("toggle-menu", symbol, label, cx);
  expander(toggle, is_open, |_, cx| {
    ViewState::update(cx, |state| state.menu_open = !state.menu_open);
  })
}

fn full_screen_toggle(window: &Window) -> (Icon, Text) {
  if window.is_fullscreen() {
    (Icon::LeaveFullScreen, Text::LeaveFullScreen)
  } else {
    (Icon::EnterFullScreen, Text::EnterFullScreen)
  }
}

fn icon_button(id: &'static str, symbol: Icon, label: Text, cx: &App) -> Stateful<Div> {
  let palette = Palette::get(cx);
  let label = t(cx, label);
  div()
    .id(id)
    .debug_selector(|| id.to_owned())
    .role(Role::Button)
    .aria_label(label)
    .tab_index(0)
    .flex()
    .items_center()
    .justify_center()
    .size(px(32.))
    .rounded(px(12.))
    .cursor_pointer()
    .hover(|style| style.bg(palette.foreground.opacity(0.14)))
    .focus_visible(|style| style.border_1().border_color(palette.foreground))
    .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
    .child(icon(symbol, px(16.), palette.foreground))
}

/// In place of a menu that full screen hides: a button at the left edge that opens it
/// and one at the top that leaves full screen. They show when the pointer comes near
/// or the keyboard reaches them, in places where no screen has a control.
fn full_screen_controls(cx: &App) -> [Stateful<Div>; 2] {
  let palette = Palette::get(cx);
  let near = |zone: Stateful<Div>, name: &'static str, button: Stateful<Div>| {
    let button = button
      .bg(palette.menu)
      .opacity(0.)
      .group_hover(name, |style| style.opacity(1.))
      // This replaces the style that `icon_button` has set.
      .focus_visible(|style| {
        style
          .opacity(1.)
          .border_1()
          .border_color(palette.foreground)
      });
    // The screen can have a control of its own behind it. With `occlude` the zone would
    // not feel the pointer on the button and hide it.
    let button =
      button.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    zone.absolute().top_0().group(name).child(button)
  };
  let (symbol, label) = (Icon::LeaveFullScreen, Text::LeaveFullScreen);
  let leave = icon_button("leave-full-screen", symbol, label, cx)
    .on_click(|_, window, _| window.toggle_fullscreen());
  let edge = div()
    .id("menu-edge")
    .left_0()
    .w(px(SCREEN_PADDING))
    .h_full()
    .pt_6();
  let top = div()
    .id("full-screen-edge")
    .left(relative(0.375))
    .w(relative(0.25))
    .h(px(64.))
    .pt_2()
    .flex()
    .justify_center();
  [
    near(edge, "menu-edge", menu_toggle(false, cx)),
    near(top, "full-screen-edge", leave),
  ]
}

/// Settings can change on every screen, and what could not be read concerns them all.
fn settings_notice(cx: &App) -> Option<impl IntoElement> {
  let problem = t(cx, Settings::get(cx).problem?);
  let palette = Palette::get(cx);
  Some(
    div()
      .flex()
      .flex_none()
      .items_center()
      .gap_3()
      .px_4()
      .py_2()
      .bg(palette.muted)
      .child(icon(Icon::Warning, px(20.), palette.danger))
      .child(div().flex_1().min_w_0().text_size(px(14.)).child(
        // The switch or the choice is back where it was, which is easy to miss.
        LiveRegion::new("settings-problem", problem).assertive(),
      ))
      .child(
        Button::new("dismiss-settings-problem")
          .ghost()
          .small()
          .icon(gpui_component::Icon::default().path("icons/close.svg"))
          .tooltip(t(cx, Text::Close))
          .accessibility_label(t(cx, Text::Close))
          .on_click(|_, _, cx| Settings::dismiss_problem(cx)),
      ),
  )
}

impl Render for Shell {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let palette = Palette::get(cx);
    // The small layout is only the readings; making the window larger brings the
    // menu back.
    let is_bare =
      self.is_mini || self.screen == Screen::Performance && is_compact(window);
    let has_menu = !is_bare && !is_menu_hidden(window, cx);
    let screen = match self.screen {
      Screen::Performance => self.performance.clone().into_any_element(),
      Screen::Specifications => self.specifications.clone().into_any_element(),
      Screen::Insights => self.insights.clone().into_any_element(),
      Screen::Settings => self.settings.clone().into_any_element(),
    };
    let margin = burn_in::margin(Settings::get(cx).values(), window.viewport_size());
    let shift = self.burn_in.read(cx).offset(margin, window, cx);
    let margin = px(margin);
    let burn_in = self.burn_in.clone();
    let content = div()
      .absolute()
      .left(margin + shift.x)
      .right(margin - shift.x)
      .top(margin + shift.y)
      .bottom(margin - shift.y)
      .flex()
      .when(has_menu, |shell| shell.child(self.menu(window, cx)))
      .child(
        div()
          .flex()
          .flex_col()
          .flex_1()
          .min_w_0()
          .h_full()
          .children(if is_bare { None } else { self.banner(cx) })
          .children((!is_bare).then(|| settings_notice(cx)).flatten())
          .child(div().flex_1().min_h_0().child(screen)),
      )
      .when(!is_bare && !has_menu, |shell| {
        shell.children(full_screen_controls(cx))
      });
    div()
      .id("shell")
      .track_focus(&self.focus)
      .on_action(cx.listener(|this, _: &ShowPerformance, window, cx| {
        this.show(Screen::Performance, window, cx)
      }))
      .on_action(cx.listener(|this, _: &ShowSpecifications, window, cx| {
        this.show(Screen::Specifications, window, cx)
      }))
      .on_action(
        cx.listener(|this, _: &ShowCompatibilityReport, window, cx| {
          this.show_report(window, cx)
        }),
      )
      .on_action(cx.listener(|this, _: &ShowInsights, window, cx| {
        this.show(Screen::Insights, window, cx)
      }))
      .on_action(cx.listener(|this, _: &ShowSettings, window, cx| {
        this.show(Screen::Settings, window, cx)
      }))
      .on_action(cx.listener(|this, _: &ShowHistorySettings, window, cx| {
        this.show_history_settings(window, cx)
      }))
      .on_action(cx.listener(|this, _: &ShowSensorSettings, window, cx| {
        this.show_sensor_settings(window, cx)
      }))
      .on_action(
        cx.listener(|this, _: &ShowAbout, window, cx| this.show_about(window, cx)),
      )
      .on_action(
        cx.listener(|this, _: &ShowUpdate, window, cx| this.show_update(window, cx)),
      )
      .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
        if event.keystroke.key != "escape" {
          return;
        }
        if this.is_mini {
          main_window::set_mini(false, window, cx);
        } else {
          this
            .performance
            .update(cx, |view, cx| view.leave_enlarged(window, cx));
        }
      }))
      .relative()
      .size_full()
      .overflow_hidden()
      .text_color(palette.foreground)
      .child(theme::backdrop(cx))
      .child(self.background.clone())
      .child(
        canvas(
          |_, _, _| (),
          move |_, (), window, _| BurnInShift::watch_pointer(&burn_in, window),
        )
        .absolute()
        .size_full(),
      )
      .child(content)
  }
}

#[cfg(test)]
mod tests {
  /// GPUI panics at startup on a shortcut it cannot parse.
  #[test]
  fn the_shortcuts_can_be_parsed() {
    assert!(!super::key_bindings().is_empty());
  }
}
