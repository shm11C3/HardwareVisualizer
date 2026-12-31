//! The menu bar of macOS, with the shortcuts that belong to it. Without one even ⌘Q
//! does nothing there. The other systems have no menu bar for an app.

use gpui::{
  App, Global, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, Window, actions,
};
use gpui_component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};

use crate::{
  text::i18n::{Language, Text, language, t},
  views::{
    settings::about::REPOSITORY,
    shell::{
      ShowAbout, ShowInsights, ShowPerformance, ShowSettings, ShowSpecifications,
      ToggleFullScreen,
    },
  },
  window::main_window,
};

actions!(
  hardviz,
  [
    Quit,
    Hide,
    HideOthers,
    ShowAll,
    CloseWindow,
    MinimizeWindow,
    ZoomWindow,
    OpenRepository
  ]
);

/// The tests look at the menu on every system.
const HAS_MENU_BAR: bool = cfg!(any(target_os = "macos", test));

/// What the menu that is on show depends on.
#[derive(Clone, Copy, PartialEq)]
struct Shown {
  /// Not in the small window that stands in for the app when it cannot start.
  has_screens: bool,
  language: Language,
  is_full_screen: bool,
}

impl Global for Shown {}

/// Comes after the other shortcuts, because the menu shows those as well.
pub fn start(has_screens: bool, cx: &mut App) {
  if !HAS_MENU_BAR {
    return;
  }
  cx.bind_keys([
    KeyBinding::new("cmd-q", Quit, None),
    KeyBinding::new("cmd-h", Hide, None),
    KeyBinding::new("alt-cmd-h", HideOthers, None),
    KeyBinding::new("cmd-w", CloseWindow, None),
    KeyBinding::new("cmd-m", MinimizeWindow, None),
  ]);
  // For the whole app, so that they work without a window and while a dialog is open.
  // Deferred, because the window is still busy with the key.
  cx.on_action(|_: &Quit, cx| cx.defer(main_window::quit));
  cx.on_action(|_: &Hide, cx| cx.hide());
  cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
  cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
  cx.on_action(move |_: &CloseWindow, cx| {
    if has_screens {
      in_window(main_window::close, cx);
    } else {
      in_window(|window, _| window.remove_window(), cx);
    }
  });
  cx.on_action(|_: &MinimizeWindow, cx| {
    in_window(|window, _| window.minimize_window(), cx);
  });
  cx.on_action(|_: &ZoomWindow, cx| in_window(|window, _| window.zoom_window(), cx));
  cx.on_action(|_: &OpenRepository, cx| cx.open_url(REPOSITORY));
  show(
    Shown {
      has_screens,
      language: language(cx),
      is_full_screen: false,
    },
    cx,
  );
}

fn in_window(act: impl FnOnce(&mut Window, &mut App) + 'static, cx: &mut App) {
  cx.defer(|cx| {
    // On macOS there is never a second one.
    if let Some(window) = cx.windows().first() {
      let _ = window.update(cx, |_, window, cx| act(window, cx));
    }
  });
}

pub fn follow_language(cx: &mut App) {
  let language = language(cx);
  change(|shown| shown.language = language, cx);
}

pub fn follow_full_screen(window: &Window, cx: &mut App) {
  let is_full_screen = window.is_fullscreen();
  change(|shown| shown.is_full_screen = is_full_screen, cx);
}

fn change(change: impl FnOnce(&mut Shown), cx: &mut App) {
  let Some(before) = cx.try_global::<Shown>().copied() else {
    return;
  };
  let mut shown = before;
  change(&mut shown);
  if shown != before {
    show(shown, cx);
  }
}

fn show(shown: Shown, cx: &mut App) {
  cx.set_global(shown);
  cx.set_menus(menus(shown, cx));
  #[cfg(all(target_os = "macos", not(test)))]
  name_system_menus();
}

fn menus(shown: Shown, cx: &App) -> Vec<Menu> {
  let Shown {
    has_screens,
    is_full_screen,
    ..
  } = shown;
  let mut app = Vec::new();
  if has_screens {
    app.extend([
      MenuItem::action(t(cx, Text::MenuAbout), ShowAbout),
      MenuItem::separator(),
      MenuItem::action(t(cx, Text::MenuSettings), ShowSettings),
      MenuItem::separator(),
    ]);
  }
  app.extend([
    MenuItem::os_submenu(t(cx, Text::MenuServices), SystemMenuType::Services),
    MenuItem::separator(),
    MenuItem::action(t(cx, Text::MenuHide), Hide),
    MenuItem::action(t(cx, Text::MenuHideOthers), HideOthers),
    MenuItem::action(t(cx, Text::MenuShowAll), ShowAll),
    MenuItem::separator(),
    MenuItem::action(t(cx, Text::MenuQuit), Quit),
  ]);
  let edit = [
    MenuItem::os_action(t(cx, Text::MenuUndo), Undo, OsAction::Undo),
    MenuItem::os_action(t(cx, Text::MenuRedo), Redo, OsAction::Redo),
    MenuItem::separator(),
    MenuItem::os_action(t(cx, Text::MenuCut), Cut, OsAction::Cut),
    MenuItem::os_action(t(cx, Text::MenuCopy), Copy, OsAction::Copy),
    MenuItem::os_action(t(cx, Text::MenuPaste), Paste, OsAction::Paste),
    MenuItem::os_action(t(cx, Text::MenuSelectAll), SelectAll, OsAction::SelectAll),
  ];
  let full_screen = if is_full_screen {
    Text::LeaveFullScreen
  } else {
    Text::EnterFullScreen
  };
  let view = [
    MenuItem::action(t(cx, Text::Performance), ShowPerformance),
    MenuItem::action(t(cx, Text::SystemSpecifications), ShowSpecifications),
    MenuItem::action(t(cx, Text::Insights), ShowInsights),
    MenuItem::separator(),
    MenuItem::action(t(cx, full_screen), ToggleFullScreen),
  ];

  let mut menus = vec![
    Menu::new("HardwareVisualizer").items(app),
    Menu::new(t(cx, Text::MenuFile))
      .items([MenuItem::action(t(cx, Text::MenuCloseWindow), CloseWindow)]),
    Menu::new(t(cx, Text::MenuEdit)).items(edit),
  ];
  if has_screens {
    menus.push(Menu::new(t(cx, Text::MenuView)).items(view));
  }
  // `name_system_menus` counts on these two being the last.
  menus.extend([
    Menu::new(t(cx, Text::MenuWindow)).items([
      MenuItem::action(t(cx, Text::MenuMinimize), MinimizeWindow),
      MenuItem::action(t(cx, Text::MenuZoom), ZoomWindow),
    ]),
    Menu::new(t(cx, Text::MenuHelp))
      .items([MenuItem::action(t(cx, Text::ViewOnGitHub), OpenRepository)]),
  ]);
  menus
}

/// Tells macOS which menus it adds the list of windows and the search field to. GPUI
/// does so only for a menu with the English name "Window".
#[cfg(all(target_os = "macos", not(test)))]
fn name_system_menus() {
  use objc2::MainThreadMarker;
  use objc2_app_kit::NSApplication;

  let Some(main_thread) = MainThreadMarker::new() else {
    return;
  };
  let app = NSApplication::sharedApplication(main_thread);
  let Some(bar) = app.mainMenu() else {
    return;
  };
  let from_the_end = |place| {
    let index = bar.numberOfItems() - place;
    bar.itemAtIndex(index)?.submenu()
  };
  // Once more for the same menu adds a second line above the windows.
  let windows = from_the_end(2);
  if app.windowsMenu() != windows {
    app.setWindowsMenu(windows.as_deref());
  }
  app.setHelpMenu(from_the_end(1).as_deref());
}
