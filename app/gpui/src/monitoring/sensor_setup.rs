//! Which step is left until Windows shows all the readings this hardware has.
//!
//! It belongs to the app and not to the screen: setup goes on while the window is
//! closed, and the app has to start again afterwards.

use gpui::{App, Global, Task};
use hardviz_core::{
  external_component_setup::{ExternalComponentSetupStatus, RuntimeInstallState},
  platform::traits::ElevationAvailability,
};
use hardviz_product_analytics::{Capability, ProductEvent};

use crate::{
  backend::{Backend, Sensors, SetupEnd},
  monitoring::live::Loadable,
};

#[derive(Default)]
pub struct SensorSetup {
  pub sensors: Loadable<Sensors>,
  pub run: Run,
  /// Whether the last run had only outdated files to replace.
  pub was_update: bool,
  checking: Option<Task<()>>,
}

impl Global for SensorSetup {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Run {
  #[default]
  NotStarted,
  Running,
  Ended(SetupEnd),
  /// Nothing is known about how it ended.
  Lost,
}

/// The one thing the user can do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
  Wait,
  RestartApp,
  RestartWindows,
  /// The installer may still run. Only the user can look.
  FindInstaller,
  /// PawnIO is of no use without the service.
  RepairService,
  /// The state of PawnIO is unknown, so setup would refuse.
  CheckAgain,
  Install,
  /// The app may not start itself as administrator.
  InstallByHand,
  Done,
}

fn step(sensors: &Sensors, run: Run) -> Step {
  match run {
    Run::Running => return Step::Wait,
    Run::Ended(SetupEnd::Installed) => return Step::RestartApp,
    Run::Ended(SetupEnd::NeedsReboot) => return Step::RestartWindows,
    Run::Ended(end) if end.may_still_run() => return Step::FindInstaller,
    Run::Ended(_) | Run::NotStarted | Run::Lost => {}
  }
  if !sensors.has_service {
    Step::RepairService
  } else if sensors.pawnio.setup_blocker().is_some() {
    Step::CheckAgain
  } else if sensors.pawnio.is_complete() {
    Step::Done
  } else if sensors.elevation != ElevationAvailability::Available {
    Step::InstallByHand
  } else {
    Step::Install
  }
}

/// Whether setup would only replace outdated files.
pub fn is_update(pawnio: &ExternalComponentSetupStatus) -> bool {
  matches!(pawnio.runtime, RuntimeInstallState::Installed { .. })
    && pawnio.missing_module_files().is_empty()
    && !pawnio.outdated_module_files().is_empty()
}

impl SensorSetup {
  pub fn is_checking(&self) -> bool {
    self.checking.is_some()
  }

  pub fn step(&self) -> Option<Step> {
    self.sensors.ready().map(|sensors| step(sensors, self.run))
  }
}

/// Changes nothing about a setup that is running or has ended.
pub fn check(cx: &mut App) {
  if cx.default_global::<SensorSetup>().run == Run::Running {
    return;
  }
  let fetch = Backend::get(cx).sensors();
  let checking = cx.spawn(async move |cx| {
    let sensors = fetch.settle().await;
    cx.update(|cx| {
      let setup = cx.default_global::<SensorSetup>();
      setup.checking = None;
      setup.sensors.settle(sensors, "sensor service and PawnIO");
    });
  });
  cx.default_global::<SensorSetup>().checking = Some(checking);
}

/// For the user, who is done with what the last try said.
pub fn check_again(cx: &mut App) {
  let setup = cx.default_global::<SensorSetup>();
  match setup.run {
    Run::Lost => setup.run = Run::NotStarted,
    Run::Ended(_) if !is_final(setup.run) => setup.run = Run::NotStarted,
    Run::Ended(_) | Run::NotStarted | Run::Running => {}
  }
  check(cx);
}

/// Whether only a new start changes something.
fn is_final(run: Run) -> bool {
  match run {
    Run::Ended(SetupEnd::Installed | SetupEnd::NeedsReboot) => true,
    Run::Ended(end) => end.may_still_run(),
    Run::NotStarted | Run::Running | Run::Lost => false,
  }
}

/// Only after the user asked for it.
pub fn install(cx: &mut App) {
  let setup = cx.default_global::<SensorSetup>();
  if setup.step() != Some(Step::Install) || setup.is_checking() {
    return;
  }
  setup.was_update = setup
    .sensors
    .ready()
    .is_some_and(|sensors| is_update(&sensors.pawnio));
  setup.run = Run::Running;
  let backend = Backend::get(cx);
  let started = Capability::ExternalComponentSetupStarted;
  backend.record(ProductEvent::Capability(started));
  let fetch = backend.set_up_pawnio();
  cx.spawn(async move |cx| {
    let end = fetch.settle().await;
    cx.update(|cx| {
      cx.default_global::<SensorSetup>().run = end.map_or_else(
        |error| {
          tracing::error!(%error, "PawnIO was not set up");
          Run::Lost
        },
        Run::Ended,
      );
      check(cx);
    });
  })
  .detach();
}

#[cfg(test)]
mod tests {
  use hardviz_core::external_component_setup::SetupFailureStage;

  use super::*;
  use crate::backend::demo_sensors;

  #[test]
  fn the_service_comes_before_pawnio() {
    let mut sensors = demo_sensors(false);
    assert_eq!(step(&sensors, Run::NotStarted), Step::Install);
    sensors.has_service = false;
    assert_eq!(step(&sensors, Run::NotStarted), Step::RepairService);
    let mut complete = demo_sensors(true);
    assert_eq!(step(&complete, Run::NotStarted), Step::Done);
    complete.has_service = false;
    assert_eq!(step(&complete, Run::NotStarted), Step::RepairService);
  }

  #[test]
  fn setup_is_offered_only_where_it_can_run() {
    let mut sensors = demo_sensors(false);
    sensors.elevation = ElevationAvailability::UnprotectedLocation;
    assert_eq!(step(&sensors, Run::NotStarted), Step::InstallByHand);
    sensors.pawnio.enumeration_error = Some("access denied".to_owned());
    assert_eq!(step(&sensors, Run::NotStarted), Step::CheckAgain);
  }

  #[test]
  fn a_failed_setup_can_be_tried_again_unless_it_may_still_run() {
    let sensors = demo_sensors(false);
    let after = |end| step(&sensors, Run::Ended(end));
    assert_eq!(after(SetupEnd::Declined), Step::Install);
    assert_eq!(after(SetupEnd::TimedOut), Step::Install);
    let failed = SetupEnd::Failed(SetupFailureStage::DownloadRuntime);
    assert_eq!(after(failed), Step::Install);
    assert_eq!(after(SetupEnd::StillRunning), Step::FindInstaller);
  }

  #[test]
  fn an_installation_waits_for_a_new_start() {
    let complete = demo_sensors(true);
    for (end, expected) in [
      (SetupEnd::Installed, Step::RestartApp),
      (SetupEnd::NeedsReboot, Step::RestartWindows),
      (SetupEnd::AlreadyInstalled, Step::Done),
    ] {
      assert_eq!(step(&complete, Run::Ended(end)), expected);
      assert_eq!(is_final(Run::Ended(end)), expected != Step::Done);
    }
  }
}
