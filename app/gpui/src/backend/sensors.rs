//! What temperature, power and fan readings on Windows depend on: the sensor
//! service and PawnIO, an optional driver that the app can set up (ADR 0024).
//!
//! Nothing is installed in this process. It starts itself again as administrator
//! in the mode that `installer` handles, and learns the result from the exit code
//! only, because another program of the user could forge a file.

use hardviz_core::{
  enums::error::PlatformError,
  external_component_setup::{
    ExternalComponentSetupOutcome, ExternalComponentSetupPlan,
    ExternalComponentSetupStatus, SetupFailureStage, setup_plan,
  },
  models::ExternalComponent,
  platform::{
    factory::PlatformFactory,
    traits::{ElevatedProcessRun, ElevationAvailability},
  },
};

#[derive(Debug, Clone, PartialEq)]
pub struct Sensors {
  pub has_service: bool,
  pub pawnio: ExternalComponentSetupStatus,
  /// Whether the app may start itself as administrator, which setup needs.
  pub elevation: ElevationAvailability,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupEnd {
  /// Usable after the app starts again.
  Installed,
  /// Usable after Windows starts again.
  NeedsReboot,
  AlreadyInstalled,
  /// The user said no when Windows asked.
  Declined,
  Failed(SetupFailureStage),
  TimedOut,
  /// It took too long and could not be stopped for certain.
  StillRunning,
}

impl SetupEnd {
  /// A second installer must not start beside one that may still run.
  pub fn may_still_run(self) -> bool {
    matches!(
      self,
      Self::StillRunning | Self::Failed(SetupFailureStage::InstallerStillRunning)
    )
  }
}

fn plan() -> Result<&'static ExternalComponentSetupPlan, String> {
  setup_plan(ExternalComponent::Pawnio).ok_or_else(|| "PawnIO has no setup".to_owned())
}

#[cfg(windows)]
fn status(plan: &ExternalComponentSetupPlan) -> ExternalComponentSetupStatus {
  hardviz_component_setup::status(plan)
}

#[cfg(not(windows))]
fn status(plan: &ExternalComponentSetupPlan) -> ExternalComponentSetupStatus {
  ExternalComponentSetupStatus::unsupported_platform(plan)
}

pub async fn read() -> Result<Sensors, String> {
  let platform = PlatformFactory::shared().map_err(|e| e.to_string())?;
  let has_service = platform.sensor_service_status().await;
  super::machine::blocking(move || {
    Ok(Sensors {
      has_service,
      pawnio: status(plan()?),
      elevation: platform.elevation_availability(),
    })
  })
  .await
}

/// Ends when the installer does, which can take minutes.
pub async fn set_up() -> Result<SetupEnd, String> {
  let platform = PlatformFactory::shared().map_err(|e| e.to_string())?;
  super::machine::blocking(move || {
    set_up_with(status(plan()?), |arguments| {
      platform.run_current_executable_elevated(arguments)
    })
  })
  .await
}

fn set_up_with(
  before: ExternalComponentSetupStatus,
  run_elevated: impl FnOnce(&[String]) -> Result<ElevatedProcessRun, PlatformError>,
) -> Result<SetupEnd, String> {
  if let Some(blocker) = before.setup_blocker() {
    tracing::warn!(blocker, "PawnIO was not set up");
    return Ok(SetupEnd::Failed(SetupFailureStage::StateUnknown));
  }
  if before.is_complete() {
    return Ok(SetupEnd::AlreadyInstalled);
  }
  let arguments = ["--external-component-setup", "pawnio"].map(str::to_owned);
  let run = run_elevated(&arguments).map_err(|e| e.to_string())?;
  let end = match run {
    ElevatedProcessRun::Declined => SetupEnd::Declined,
    ElevatedProcessRun::TimedOut => SetupEnd::TimedOut,
    ElevatedProcessRun::StillRunning => SetupEnd::StillRunning,
    ElevatedProcessRun::Exited { exit_code } => {
      match ExternalComponentSetupOutcome::from_exit_code(exit_code) {
        ExternalComponentSetupOutcome::Installed => SetupEnd::Installed,
        ExternalComponentSetupOutcome::RebootRequired => SetupEnd::NeedsReboot,
        ExternalComponentSetupOutcome::AlreadyInstalled => SetupEnd::AlreadyInstalled,
        ExternalComponentSetupOutcome::Failed { stage, .. } => SetupEnd::Failed(stage),
      }
    }
  };
  tracing::info!(?end, ?run, "the setup of PawnIO ended");
  Ok(end)
}

#[cfg(test)]
mod tests {
  use hardviz_core::external_component_setup::{
    ExternalComponentSetupSupport, ModuleFileCondition, RuntimeInstallState,
  };

  use super::*;

  fn missing() -> ExternalComponentSetupStatus {
    let mut status = ExternalComponentSetupStatus::unsupported_platform(plan().unwrap());
    status.support = ExternalComponentSetupSupport::Supported;
    status
  }

  fn end_of(run: ElevatedProcessRun) -> SetupEnd {
    set_up_with(missing(), |arguments| {
      assert_eq!(arguments, ["--external-component-setup", "pawnio"]);
      Ok(run)
    })
    .unwrap()
  }

  fn exited(exit_code: i32) -> SetupEnd {
    end_of(ElevatedProcessRun::Exited {
      exit_code: Some(exit_code),
    })
  }

  #[test]
  fn the_exit_code_tells_how_the_setup_ended() {
    assert_eq!(exited(0), SetupEnd::Installed);
    assert_eq!(exited(3010), SetupEnd::NeedsReboot);
    let stage = SetupFailureStage::VerifyRuntime;
    assert_eq!(exited(stage.exit_code()), SetupEnd::Failed(stage));
    let crashed = ElevatedProcessRun::Exited { exit_code: None };
    assert_eq!(end_of(crashed), SetupEnd::Failed(SetupFailureStage::Other));
    assert_eq!(end_of(ElevatedProcessRun::Declined), SetupEnd::Declined);
  }

  #[test]
  fn only_an_installer_that_may_still_run_rules_out_another_try() {
    let installer = SetupFailureStage::InstallerStillRunning.exit_code();
    assert!(exited(installer).may_still_run());
    assert!(end_of(ElevatedProcessRun::StillRunning).may_still_run());
    assert!(!end_of(ElevatedProcessRun::TimedOut).may_still_run());
    assert!(!exited(SetupFailureStage::InstallerTimedOut.exit_code()).may_still_run());
  }

  #[test]
  fn nothing_starts_when_it_is_complete_or_unreadable() {
    let mut complete = missing();
    complete.runtime = RuntimeInstallState::Installed {
      version: None,
      install_location: None,
    };
    for file in &mut complete.module_files {
      file.condition = ModuleFileCondition::Current;
    }
    let mut unreadable = missing();
    unreadable.enumeration_error = Some("access denied".to_owned());
    for (status, end) in [
      (complete, SetupEnd::AlreadyInstalled),
      (
        unreadable,
        SetupEnd::Failed(SetupFailureStage::StateUnknown),
      ),
    ] {
      let ended = set_up_with(status, |_| panic!("nothing should start"));
      assert_eq!(ended, Ok(end));
    }
  }
}
