//! What the user sees when something cannot be read, and the way out of it.

use gpui::TestAppContext;

use super::*;
use crate::backend::OldCopy;

/// Core names files in its errors, which belong in the log and not on the screen.
const ERROR: &str = "IO Error: could not read /home/someone/hv-database.duckdb";
const COPY: OldCopy = OldCopy {
  bytes: 3 * 1024 * 1024,
  last_used: None,
};

fn fail(app: &mut Interface, error: Option<&'static str>) {
  let backend = app.window.read(Backend::get);
  backend.staged.lock().unwrap().error = error;
}

fn says(app: &mut Interface, text: &str) -> bool {
  let mut nodes = app.nodes().into_iter();
  nodes.any(|node| node.name.contains(text) || node.description().contains(text))
}

fn try_again(app: &mut Interface) {
  // Some pages have a part that is read on its own.
  for _ in 0..4 {
    if app.find("Button", "Try again").is_none() {
      return;
    }
    app.activate("Button", "Try again");
  }
  app.settle();
  assert_eq!(app.find("Button", "Try again"), None);
}

/// An empty period or a baseline that is being established would be a false answer.
#[gpui::test]
fn insights_that_cannot_be_read_claim_nothing_and_can_be_tried_again(
  cx: &mut TestAppContext,
) {
  const DATA: &str = "Could not load the data.";
  const COOLING: &str = "Failed to load the baseline comparison.";

  let mut app = Interface::open(cx);
  app.press("secondary-3");
  for (tab, failure, recovered) in [
    ("Cooling", COOLING, "Room temperature"),
    ("Activity", DATA, "Apps that kept using"),
    ("Storage", DATA, "Volume capacity C:"),
    ("History", DATA, "CPU Usage"),
  ] {
    fail(&mut app, Some(ERROR));
    app.activate("Tab", tab);
    app.pause(Duration::from_secs(1));
    assert!(says(&mut app, failure), "{tab}");
    for claim in ["someone", "No data", "Establishing", recovered] {
      assert!(!says(&mut app, claim), "{tab}: {claim}");
    }

    // Trying again while it still fails keeps the way out.
    app.activate("Button", "Try again");
    assert!(says(&mut app, failure), "{tab}");

    fail(&mut app, None);
    try_again(&mut app);
    assert!(!says(&mut app, failure), "{tab}");
    assert!(says(&mut app, recovered), "{tab}");
  }
}

#[gpui::test]
fn the_old_copy_is_removed_only_after_a_question(cx: &mut TestAppContext) {
  const REMOVE: &str = "Remove Old Copy…";

  let mut app = Interface::open(cx);
  let backend = app.window.read(Backend::get);
  backend.staged.lock().unwrap().old_copy = Some(Some(COPY));
  app.press("secondary-,");
  assert!(says(&mut app, "Size: 3 MB"));

  app.activate("Button", REMOVE);
  assert!(says(&mut app, "This permanently deletes the 3 MB copy"));
  app.activate("Button", "Cancel");
  let removals = |backend: &Backend| {
    let reads = backend.reads.lock().unwrap();
    let removals = reads.iter().filter(|read| read.contains("remove_old_copy"));
    removals.count()
  };
  assert_eq!(removals(&backend), 0);

  // Another program can hold the file.
  app.activate("Button", REMOVE);
  fail(&mut app, Some(ERROR));
  app.activate("Button", "Remove");
  assert_eq!(removals(&backend), 1);
  assert!(says(&mut app, "Could not check for an old database copy."));
  assert!(!says(&mut app, "someone"));
  fail(&mut app, None);
  app.activate("Button", "Try again");
  assert!(says(
    &mut app,
    "The old copy could not be removed completely."
  ));

  app.activate("Button", REMOVE);
  backend.staged.lock().unwrap().old_copy = None;
  app.activate("Button", "Remove");
  assert_eq!(removals(&backend), 2);
  assert!(!says(&mut app, "Old Database Copy"));
}

#[gpui::test]
fn the_hardware_that_cannot_be_read_can_be_tried_again(cx: &mut TestAppContext) {
  const FAILURE: &str = "Could not load the hardware information.";

  let mut app = Interface::open(cx);
  fail(&mut app, Some(ERROR));
  app.press("secondary-2");
  assert!(says(&mut app, FAILURE));
  assert!(!says(&mut app, "someone"));
  fail(&mut app, None);
  try_again(&mut app);
  assert!(!says(&mut app, FAILURE));
  assert!(says(&mut app, "Ryzen"));
}
