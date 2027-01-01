//! What Windows and macOS let assistive technology do with the controls. It asks for
//! a press or a choice instead of moving the focus, so a control that works with the
//! keyboard can still be out of its reach.

use gpui::TestAppContext;
use gpui_component::WindowExt;

use super::{drawn::recorded, *};
use crate::{notices::consent, text::i18n::Text, tray, ui::parts::load_failure, update};

/// The colour picker of gpui-component answers the keyboard and the mouse only.
const KEYBOARD_ONLY: [&str; 3] = [
  "Graph Colors: CPU",
  "Graph Colors: GPU",
  "Graph Colors: RAM",
];

/// Of the license. The list lays it out for its width, and further down also draws it.
const WIDEST_LINE: &str =
  "    This program comes with ABSOLUTELY NO WARRANTY; for details type `show w'.";

/// Whether assistive technology can use this control. GPUI offers it what an element
/// handles, and `accesskit_windows` makes a press, a choice or a switch of that,
/// depending on the role and the states.
fn is_usable(node: &Node) -> bool {
  let has = |state: &str| !node.aria[state].is_null();
  let offers = |name: &str| node.actions().any(|action| action == name);
  if offers("SetValue") {
    return true;
  }
  if has("expanded") {
    return offers("Expand") && offers("Collapse");
  }
  let has_its_state = match node.role.as_str() {
    "RadioButton" | "MenuItemRadio" => has("toggled"),
    "ListBoxOption" | "ListItem" | "MenuListOption" | "Tab" | "TreeItem" => {
      has("selected")
    }
    _ => has("toggled") || !has("selected"),
  };
  // Choosing again what is chosen does nothing.
  let is_chosen = node.role == "RadioButton" && node.is("toggled");
  has_its_state && (offers("Click") || is_chosen)
}

fn check(app: &mut Interface, place: &str) {
  let nodes = app.nodes().into_iter();
  let unusable: Vec<_> = nodes
    // A disabled control offers nothing at all.
    .filter(|node| node.actions().next().is_some())
    // These only take the focus for what is in them.
    .filter(|node| {
      !["AlertDialog", "Dialog", "Group", "Menu"].contains(&node.role.as_str())
    })
    .filter(|node| !is_usable(node) && !KEYBOARD_ONLY.contains(&node.name.as_str()))
    .map(|node| node.aria.to_string())
    .collect();
  assert!(unusable.is_empty(), "{place}:\n{}", unusable.join("\n"));
  for role in ["Row", "Cell"] {
    let names = app.names(role);
    assert!(!names.contains(&String::new()), "{place}: {role} {names:?}");
  }
  let outside = rows_outside_tables(&app.tree());
  assert!(outside.is_empty(), "{place}: {outside:#?}");
  let nodes = app.nodes();
  let titles = nodes
    .iter()
    .filter(|node| node.role == "Heading" && node.aria["level"] == 1);
  assert_eq!(titles.count(), 1, "{place}");
  check_texts(app, place);
}

/// The rows that nothing tells to be a part of a table.
fn rows_outside_tables(tree: &Value) -> Vec<String> {
  let nodes = tree["nodes"].as_object().unwrap();
  let role = |node: &Value| node["aria"]["role"].as_str().map(str::to_owned);
  let mut open: Vec<_> = nodes.values().collect();
  open.retain(|node| role(node).as_deref() == Some("Table"));
  let mut inside = Vec::new();
  while let Some(node) = open.pop() {
    for child in node["children"].as_array().into_iter().flatten() {
      let child = child.as_str().unwrap();
      inside.push(child);
      open.push(&nodes[child]);
    }
  }
  let rows = nodes.iter().filter(|(id, node)| {
    role(node).as_deref() == Some("Row") && !inside.contains(&id.as_str())
  });
  rows
    .map(|(_, node)| node["aria"]["label"].to_string())
    .collect()
}

/// Every text on screen is read, and once.
fn check_texts(app: &mut Interface, place: &str) {
  let repeated = repeated(&app.tree());
  assert!(repeated.is_empty(), "{place}:\n{}", repeated.join("\n"));
  let mut unread = app.unread();
  unread.retain(|text| text != WIDEST_LINE);
  assert!(unread.is_empty(), "{place}: {unread:#?}");
}

/// The texts that are read a second time as a part of the name of what holds them.
fn repeated(tree: &Value) -> Vec<String> {
  let nodes = tree["nodes"].as_object().unwrap();
  let mut repeated = Vec::new();
  let mut open: Vec<_> = nodes
    .values()
    // A part of the screen has the name of its own heading.
    .filter(|node| node["aria"]["role"] != "Window" && node["aria"]["role"] != "Group")
    .map(|node| {
      let said = ["label", "description"].map(|said| node["aria"][said].as_str());
      (
        said.into_iter().flatten().collect::<Vec<_>>().join("\n"),
        node,
      )
    })
    .filter(|(name, _)| !name.is_empty())
    .collect();
  while let Some((name, node)) = open.pop() {
    for child in node["children"].as_array().into_iter().flatten() {
      let child = &nodes[child.as_str().unwrap()];
      let aria = &child["aria"];
      let text = match aria["role"].as_str() {
        Some("Label") => aria["value"].as_str(),
        Some("Heading") => aria["label"].as_str(),
        _ => None,
      };
      if let Some(text) = text.filter(|text| name.contains(text)) {
        repeated.push(format!("{text} in {name}"));
      }
      open.push((name.clone(), child));
    }
  }
  repeated
}

#[gpui::test]
fn performance_and_specifications_can_be_used(cx: &mut TestAppContext) {
  let mut app = Interface::open(&mut recorded(cx));
  app.resize(size(px(1_400.), px(2_000.)));
  app.press("secondary-2");
  check(&mut app, "System Specifications");
  app.activate("Button", "Copy options");
  check(&mut app, "Copy options");
  app.press("escape");
  app.press("secondary-1");
  for tab in ["Apps", "Graphs", "Monitor", "Panels"] {
    app.activate("Tab", tab);
    check(&mut app, tab);
  }
  app.activate("Button", "Edit panels");
  app.activate("Button", "Hide Network");
  check(&mut app, "the edit mode of the panels");
}

/// They have no control of their own, so only their text can tell them.
#[gpui::test]
fn readings_and_hints_can_be_read(cx: &mut TestAppContext) {
  let mut app = Interface::open(&mut recorded(cx));
  app.resize(size(px(1_400.), px(2_000.)));
  app.press("secondary-1");
  app.get("Label", "8C/16T");
  app.get("Label", "Last 60 seconds");
  app.press("secondary-3");
  app.activate("Tab", "Activity");
  app.activate("Tab", "7d");
  app.wait(Duration::from_millis(300));
  // Only the newest day is open, and what it has depends on the time of the day.
  if app.find("Heading", "python.exe").is_none() {
    let mut nodes = app.nodes().into_iter();
    nodes.find(|node| node.name.contains("python.exe")).unwrap();
    let day = nodes.find(|node| node.role == "Button").unwrap();
    app.activate("Button", &day.name);
    app.wait(Duration::from_millis(300));
  }
  app.get("Label", "Generic runtime: may combine several programs");
  app.get("Heading", "python.exe");
  app.press("secondary-,");
  app.get("Label", "Color Mode");
  app.press("secondary-2");
  app.get("Label", "AMD Ryzen 7 9700X 8-Core Processor");
  app.get("Heading", "Memory");
}

#[gpui::test]
fn insights_can_be_used(cx: &mut TestAppContext) {
  let mut app = Interface::open(&mut recorded(cx));
  app.resize(size(px(1_400.), px(2_000.)));
  app.press("secondary-3");
  for tab in ["Storage", "Cooling", "Activity", "Compare apps", "History"] {
    app.activate("Tab", tab);
    app.pause(Duration::from_secs(1));
    app.wait(Duration::from_millis(300));
    check(&mut app, tab);
    let (opener, place) = match tab {
      "Cooling" => ("Record hardware change", "the form for a hardware change"),
      "Compare apps" => ("PC reading: CPU Temperature", "the menu of readings"),
      _ => continue,
    };
    app.activate("Button", opener);
    check(&mut app, place);
    app.press("escape");
    if tab == "Compare apps" {
      let apps = app.names("Row");
      app.activate("Row", &apps[1]);
      assert!(app.names("Row").len() > apps.len());
      check(&mut app, "the activities of an app");
    }
  }
  let hint = "Drag across a chart to narrow the period.";
  assert!(app.find("Label", hint).is_none());
  for opener in ["Chart controls", "Save as CSV", "Enlarge CPU Usage"] {
    app.activate("Button", opener);
    if opener == "Chart controls" {
      app.get("Label", hint);
    }
    check(&mut app, opener);
    app.press("escape");
    app.wait(Duration::from_secs(1));
  }
}

#[gpui::test]
fn the_mini_monitor_can_be_read(cx: &mut TestAppContext) {
  let mut app = Interface::open(&mut recorded(cx));
  app
    .window
    .update(|window, cx| main_window::set_mini(true, window, cx));
  app.settle();
  app.follow();
  check_texts(&mut app, "the mini monitor");
}

/// What someone agrees to or is told to do must not be on the screen only.
#[gpui::test]
fn dialogs_can_be_read(cx: &mut TestAppContext) {
  let mut app = Interface::open(&mut recorded(cx));
  app.resize(size(px(1_400.), px(2_000.)));
  app.window.update(consent::ask);
  app.settle();
  app.get("Heading", "What is sent");
  check_texts(&mut app, "the question about usage statistics");
  app.press("escape");
  TestAppContext::update(&app.window, |cx| update::found(Some("9.1.0"), true, cx));
  app.settle();
  app.get("Label", "New version: v9.1.0");
  check_texts(&mut app, "the dialog about a new version");
  for step in [
    update::Step::Downloading(Some(40)),
    update::Step::Installing,
    update::Step::Failed("no network".into()),
  ] {
    TestAppContext::update(&app.window, |cx| update::reached(step, cx));
    app.settle();
    check_texts(&mut app, "a step of the update");
  }
  app.press("escape");
  check(&mut app, "the entry about a new version");
  app.press("secondary-3");
  for tab in ["Storage", "Cooling", "Activity", "History"] {
    app.activate("Tab", tab);
    app.activate("Button", "Help");
    check_texts(&mut app, &format!("the help of {tab}"));
    app.press("escape");
    app.wait(Duration::from_secs(1));
  }
  app.window.update(|_, cx| cx.set_global(tray::OnDesktop));
  assert!(!app.window.simulate_close());
  app.settle();
  check_texts(&mut app, "the question when the window closes");
}

#[gpui::test]
fn settings_can_be_used(cx: &mut TestAppContext) {
  let mut app = Interface::open(&mut recorded(cx));
  app.resize(size(px(1_400.), px(2_000.)));
  app.press("secondary-,");
  check(&mut app, "Settings");
  app.activate("Button", "Restore…");
  let chosen = |_: &_| Some(vec!["chosen.hvbackup".into()]);
  app.window.simulate_path_prompt_response(chosen);
  app.settle();
  check(&mut app, "the question before a restore");
  app.press("escape");
  app.activate("Switch", "MCP");
  app.get("Heading", "Who can read it");
  check_texts(&mut app, "the question about MCP");
  app.press("escape");
  app.activate("Button", "What MCP allows");
  app.get("Heading", "Who can read it");
  check_texts(&mut app, "what MCP allows");
  app.press("escape");
  app.activate("Button", "Color Mode: System Default");
  check(&mut app, "the menu of the color modes");
  app.press("escape");
  app.activate("Button", "Language: English");
  check(&mut app, "the menu of the languages");
  app.press("escape");
  for page in ["License", "Hardware Compatibility Report"] {
    app.activate("Button", page);
    app.wait(Duration::from_millis(300));
    check(&mut app, page);
    app.activate("Button", "Back");
  }
}

/// The user looks for the result of a press where the press was, but a screen reader
/// is still at the button.
#[gpui::test]
fn failures_are_announced(cx: &mut TestAppContext) {
  let mut app = Interface::open(&mut recorded(cx));
  app.window.update(|window, cx| {
    window.open_dialog(cx, |dialog, _, cx| {
      let failure = load_failure("retry-test", Text::LoadFailed, |_, _, _| {}, cx);
      dialog.title("Test").child(failure)
    });
  });
  app.settle();
  app.get("Status", "Could not load the data.");
  app.get("Button", "Try again");
  check_texts(&mut app, "a failed read");
  app.press("escape");

  app.press("secondary-3");
  app.focus("TextInput", "From");
  app.press("secondary-a");
  app.type_text("tomorrow");
  app.press("enter");
  let failures = app.names("Status");
  let is_told = |name: &String| name.starts_with("Enter a date and a time such as");
  assert!(failures.iter().any(is_told), "{failures:?}");
}
