//! What the MSI and `setup.exe` start the app for: setting up PawnIO (ADR 0024),
//! replacing its outdated files after an upgrade (ADR 0026), and naming what
//! an uninstall keeps. The arguments and the exit codes are those of 1.x.
//!
//! The first two run as LocalSystem, where nobody can see a window. They report
//! by exit code only, because a file that a caller could redirect would let it
//! direct an elevated write.

use hardviz_component_setup::{refresh, run, status};
use hardviz_core::{
  external_component_setup::{
    ExternalComponentSetupOutcome, ExternalComponentSetupPlan,
    ExternalComponentSetupResult, RuntimeInstallState, SetupFailureStage, setup_plan,
  },
  models::ExternalComponent,
};
use windows::{
  Win32::UI::WindowsAndMessaging::{
    MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW,
  },
  core::HSTRING,
};

use crate::i18n::{Language, Text};

/// The setup itself owns 1, 10 to 21 and 3010.
const INVALID_COMMAND_LINE: i32 = 2;

/// Runs what an installer asked for and returns the exit code. `None` when the
/// user started the app.
pub fn handle(arguments: &[String]) -> Option<i32> {
  let (mode, value) = arguments.split_first()?;
  let mode = mode.strip_prefix("--external-component-")?;
  let [value] = value else {
    return Some(INVALID_COMMAND_LINE);
  };
  Some(match (mode, value.as_str()) {
    ("setup", "pawnio") => set_up(run),
    ("refresh", "pawnio") => set_up(refresh),
    ("notice", "uninstall") => {
      // Nothing here may keep an uninstall from going on.
      if std::panic::catch_unwind(is_pawnio_installed).unwrap_or(false) {
        tell(Text::ComponentsKept.in_language(Language::from_os()));
      }
      0
    }
    _ => INVALID_COMMAND_LINE,
  })
}

fn pawnio() -> Option<&'static ExternalComponentSetupPlan> {
  setup_plan(ExternalComponent::Pawnio)
}

fn set_up(step: fn(&ExternalComponentSetupPlan) -> ExternalComponentSetupResult) -> i32 {
  // The exit status of a panic says nothing about the setup.
  let outcome = std::panic::catch_unwind(|| pawnio().map(|plan| step(plan).outcome));
  let outcome = outcome.ok().flatten().unwrap_or_else(|| {
    ExternalComponentSetupOutcome::failed(
      SetupFailureStage::Panicked,
      "the panic is above",
    )
  });
  if let ExternalComponentSetupOutcome::Failed { stage, detail } = &outcome {
    eprintln!("setting up PawnIO failed at {stage:?}: {detail}");
  }
  outcome.exit_code()
}

fn is_pawnio_installed() -> bool {
  pawnio().is_some_and(|plan| {
    matches!(status(plan).runtime, RuntimeInstallState::Installed { .. })
  })
}

fn tell(text: &str) {
  // SAFETY: both strings live until the box is closed.
  unsafe {
    MessageBoxW(
      None,
      &HSTRING::from(text),
      &HSTRING::from("HardwareVisualizer"),
      MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND | MB_TOPMOST,
    );
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn exit_code(arguments: &[&str]) -> Option<i32> {
    let arguments: Vec<String> = arguments.iter().map(|a| (*a).to_owned()).collect();
    handle(&arguments)
  }

  #[test]
  fn only_an_installer_ends_the_app_here() {
    assert_eq!(exit_code(&[]), None);
    assert_eq!(exit_code(&["--demo"]), None);
  }

  #[test]
  fn an_incomplete_call_opens_no_window() {
    for arguments in [
      &["--external-component-setup"] as &[_],
      &["--external-component-setup", "other"],
      &["--external-component-notice", "install"],
      &["--external-component-unknown", "pawnio"],
      &["--external-component-setup", "pawnio", "extra"],
    ] {
      assert_eq!(
        exit_code(arguments),
        Some(INVALID_COMMAND_LINE),
        "{arguments:?}"
      );
    }
  }
}
