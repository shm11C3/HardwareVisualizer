//! "Run as administrator on startup" of 1.x (ADR 0007), for users who have it on.
//! The sensor service provides the readings that once needed it (ADR 0029).

use gpui::{App, Global};
use hardviz_core::platform::{
  factory::PlatformFactory,
  traits::{ElevationAvailability, ProcessIdentity},
};

use crate::saved::settings::Settings;

/// Followed by `<process id>:<creation time>` of the process that starts this
/// one. It keeps the history until it ends.
const WAIT_FOR_PARENT: &str = "--wait-for-parent";

/// Takes the process to wait for out of the arguments, so that no later start
/// gets it.
pub fn take_parent(
  arguments: &mut Vec<String>,
) -> Result<Option<ProcessIdentity>, String> {
  let Some(at) = arguments.iter().position(|a| a == WAIT_FOR_PARENT) else {
    return Ok(None);
  };
  let end = arguments.len().min(at + 2);
  let value = arguments.drain(at..end).nth(1).unwrap_or_default();
  let parent = value.split_once(':').and_then(|(pid, creation_time)| {
    Some(ProcessIdentity {
      pid: pid.parse().ok()?,
      creation_time: creation_time.parse().ok()?,
    })
  });
  match parent {
    Some(parent) => Ok(Some(parent)),
    None => Err(format!("{WAIT_FOR_PARENT}: no process in {value:?}")),
  }
}

/// There is no time limit: a process that still runs still owns the history.
pub fn wait_for(parent: &ProcessIdentity) -> Result<(), String> {
  PlatformFactory::shared()
    .and_then(|platform| platform.wait_for_process_exit(parent))
    .map(|_| ())
    .map_err(|error| format!("could not wait for the previous process: {error}"))
}

/// Starts the app again as administrator, where Windows asks the user. When it
/// returns `true`, this process has to end, because the new one waits for that.
pub fn relaunch(arguments: &[String]) -> bool {
  if is_elevated() {
    return false;
  }
  let launched = PlatformFactory::shared().and_then(|platform| {
    let this = platform.current_process_identity()?;
    let mut arguments = arguments.to_vec();
    arguments.push(WAIT_FOR_PARENT.to_owned());
    arguments.push(format!("{}:{}", this.pid, this.creation_time));
    platform.relaunch_current_process_elevated(&arguments)
  });
  if let Err(error) = &launched {
    tracing::warn!(%error, "running without administrator rights");
  }
  launched.is_ok()
}

pub fn is_elevated() -> bool {
  let is_elevated =
    PlatformFactory::shared().and_then(|platform| platform.is_process_elevated());
  is_elevated.unwrap_or(false)
}

/// Only an executable under Program Files is started as administrator, because
/// any program of the user could replace one elsewhere.
fn is_refused() -> bool {
  !is_elevated()
    && PlatformFactory::shared().is_ok_and(|platform| {
      platform.elevation_availability() == ElevationAvailability::UnprotectedLocation
    })
}

/// Whether this start could not follow the setting, which the user may not know.
struct NotApplied {
  is_dismissed: bool,
}

impl Global for NotApplied {}

/// Once per start, because the answer stays the same.
pub fn check(cx: &mut App) {
  if Settings::get(cx).values().elevated_startup_mode && is_refused() {
    cx.set_global(NotApplied {
      is_dismissed: false,
    });
  }
}

pub fn is_not_applied(cx: &App) -> bool {
  cx.has_global::<NotApplied>() && Settings::get(cx).values().elevated_startup_mode
}

pub fn has_notice(cx: &App) -> bool {
  is_not_applied(cx) && !cx.global::<NotApplied>().is_dismissed
}

pub fn dismiss_notice(cx: &mut App) {
  cx.global_mut::<NotApplied>().is_dismissed = true;
  cx.refresh_windows();
}

#[cfg(test)]
mod tests {
  use super::*;

  fn taken(list: &[&str]) -> (Result<Option<u32>, String>, Vec<String>) {
    let mut arguments: Vec<String> = list.iter().map(|a| (*a).to_owned()).collect();
    let parent = take_parent(&mut arguments);
    (parent.map(|parent| parent.map(|p| p.pid)), arguments)
  }

  #[test]
  fn the_parent_is_taken_out_of_the_arguments() {
    let (parent, left) = taken(&["--autostart", WAIT_FOR_PARENT, "12:34", "--demo"]);
    assert_eq!(parent, Ok(Some(12)));
    assert_eq!(left, ["--autostart", "--demo"]);
    assert_eq!(taken(&["--demo"]).0, Ok(None));
  }

  #[test]
  fn a_start_without_a_known_parent_is_a_mistake() {
    for value in [&[WAIT_FOR_PARENT] as &[_], &[WAIT_FOR_PARENT, "12"]] {
      let (parent, left) = taken(value);
      assert!(parent.is_err());
      assert!(left.is_empty());
    }
  }

  #[test]
  fn a_process_that_ended_is_not_waited_for() {
    let this = PlatformFactory::shared()
      .and_then(|platform| platform.current_process_identity())
      .unwrap();
    let earlier = ProcessIdentity {
      creation_time: this.creation_time - 1,
      ..this
    };
    assert_eq!(wait_for(&earlier), Ok(()));
  }
}
