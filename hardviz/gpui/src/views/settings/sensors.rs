//! The sensor service and PawnIO as one thing with one next step, and where to
//! read about the components the app does not contain.

use gpui::{
  App, Context, Entity, EventEmitter, IntoElement, ParentElement, Render, Styled, Window,
  div,
};
use gpui_component::{
  Disableable,
  button::{Button, ButtonVariants},
};
use hardviz_core::{
  external_component_setup::{
    ExternalComponentSetupStatus, RuntimeInstallState, SetupFailureStage,
  },
  models::{MetricsSnapshot, MotherboardNotAnswered, ProviderAttemptOutcome},
  platform::traits::ElevationAvailability,
};

use super::row;
use crate::{
  backend::{Backend, Sensors, SetupEnd},
  monitoring::{
    live::{Live, Loadable},
    sensor_setup::{self, Run, SensorSetup, Step},
  },
  text::i18n::{Language, Text, language, message, t},
  ui::parts::{failure_note, load_failure, note},
  window::main_window,
};

pub struct SensorSettings {
  live: Entity<Live>,
}

/// The user wants to tell which chip is not recognized.
pub struct ReportWanted;

impl EventEmitter<ReportWanted> for SensorSettings {}

impl SensorSettings {
  pub fn new(live: Entity<Live>, cx: &mut Context<Self>) -> Self {
    cx.observe_global::<SensorSetup>(|_, cx| cx.notify())
      .detach();
    Self { live }
  }

  /// Both can be changed outside of the app in the meantime.
  pub fn check(&self, cx: &mut Context<Self>) {
    if is_offered(cx) {
      sensor_setup::check(cx);
    }
  }
}

/// Only Windows has the service. The demo shows it everywhere.
fn is_offered(cx: &App) -> bool {
  cfg!(windows) || Backend::get(cx).is_demo()
}

#[derive(Clone, Copy)]
pub enum Guide {
  Components,
  Service,
  Pawnio,
  Smartctl,
}

/// The guide is written in English and Japanese.
fn guide(part: Guide, language: Language) -> String {
  let is_japanese = language.code() == "ja";
  let file = if is_japanese {
    "external-components.ja.md"
  } else {
    "external-components.md"
  };
  let heading = match part {
    Guide::Components => "",
    Guide::Service if is_japanese => "#windowsセンサーサービス",
    Guide::Service => "#windows-sensor-service",
    Guide::Pawnio => "#pawnio",
    Guide::Smartctl => "#smartctl",
  };
  format!(
    "https://github.com/shm11C3/HardwareVisualizer/blob/main/docs/user/{file}{heading}"
  )
}

pub fn guide_button(id: &'static str, label: Text, part: Guide, cx: &App) -> Button {
  let url = guide(part, language(cx));
  Button::new(id)
    .secondary()
    .label(t(cx, label))
    .icon(gpui_component::Icon::default().path("icons/external-link.svg"))
    .on_click(move |_, _, cx| cx.open_url(&url))
}

/// The outcomes of the last try that the next step does not explain.
fn problem(run: Run) -> Option<Text> {
  Some(match run {
    Run::NotStarted | Run::Running => return None,
    Run::Lost => Text::SetupFailed,
    Run::Ended(end) => match end {
      SetupEnd::Installed | SetupEnd::NeedsReboot | SetupEnd::AlreadyInstalled => {
        return None;
      }
      SetupEnd::Declined => Text::SetupDeclined,
      SetupEnd::TimedOut => Text::SetupTimedOut,
      SetupEnd::StillRunning => Text::SetupStillRunning,
      SetupEnd::Failed(stage) => failure(stage),
    },
  })
}

fn failure(stage: SetupFailureStage) -> Text {
  match stage {
    SetupFailureStage::StateUnknown => Text::SetupStateUnknown,
    SetupFailureStage::StagingDirectory => Text::SetupNoStagingFolder,
    SetupFailureStage::DownloadRuntime => Text::SetupRuntimeNotDownloaded,
    SetupFailureStage::VerifyRuntime => Text::SetupRuntimeNotVerified,
    SetupFailureStage::StartInstaller => Text::SetupInstallerNotStarted,
    SetupFailureStage::InstallerExit => Text::SetupInstallerFailed,
    SetupFailureStage::DownloadModules => Text::SetupModulesNotDownloaded,
    SetupFailureStage::VerifyModules => Text::SetupModulesNotVerified,
    SetupFailureStage::ArchiveContents => Text::SetupModulesIncomplete,
    SetupFailureStage::PlaceModules => Text::SetupModulesNotPlaced,
    SetupFailureStage::Incomplete => Text::SetupIncomplete,
    SetupFailureStage::UnsupportedPlatform => Text::SetupUnsupported,
    SetupFailureStage::Panicked => Text::SetupPanicked,
    SetupFailureStage::InstallerTimedOut => Text::SetupInstallerTimedOut,
    SetupFailureStage::InstallerStillRunning => Text::SetupStillRunning,
    SetupFailureStage::Other => Text::SetupFailed,
  }
}

fn facts(sensors: &Sensors, cx: &App) -> String {
  let service = t(
    cx,
    if sensors.has_service {
      Text::ServiceConnected
    } else {
      Text::ServiceUnavailable
    },
  );
  let pawnio = &sensors.pawnio;
  let runtime = match &pawnio.runtime {
    RuntimeInstallState::Installed {
      version: Some(version),
      ..
    } => message::pawnio_version(cx, version),
    RuntimeInstallState::Installed { version: None, .. } => {
      t(cx, Text::PawnioInstalled).to_owned()
    }
    RuntimeInstallState::NotInstalled => t(cx, Text::PawnioNotInstalled).to_owned(),
    RuntimeInstallState::Unknown { .. } => t(cx, Text::PawnioUnknown).to_owned(),
  };
  if pawnio.runtime == RuntimeInstallState::NotInstalled {
    return format!("{service}  ·  {runtime}");
  }
  let total = pawnio.module_files.len();
  let present = total - pawnio.missing_module_files().len();
  let modules = message::pawnio_modules(cx, present, total);
  format!("{service}  ·  {runtime}  ·  {modules}")
}

/// What setup would bring, by file. Without PawnIO that is everything.
fn changes(pawnio: &ExternalComponentSetupStatus, cx: &App) -> Vec<String> {
  if pawnio.runtime == RuntimeInstallState::NotInstalled {
    return Vec::new();
  }
  let missing = pawnio.missing_module_files();
  let outdated = pawnio.outdated_module_files();
  let mut changes = Vec::new();
  if !missing.is_empty() {
    changes.push(message::pawnio_modules_missing(cx, missing.join(", ")));
  }
  if !outdated.is_empty() {
    changes.push(message::pawnio_modules_outdated(
      cx,
      outdated.join(", "),
      &pawnio.pinned_modules_version,
    ));
  }
  changes
}

fn install_label(pawnio: &ExternalComponentSetupStatus) -> Text {
  if !matches!(pawnio.runtime, RuntimeInstallState::Installed { .. }) {
    Text::InstallPawnio
  } else if sensor_setup::is_update(pawnio) {
    Text::UpdateModules
  } else if pawnio.outdated_module_files().is_empty() {
    Text::InstallModules
  } else {
    Text::InstallAndUpdateModules
  }
}

/// A chip answered, but the app does not know how to read it.
fn has_unrecognized_chip(snapshot: &MetricsSnapshot) -> bool {
  matches!(
    snapshot.optional_sensor_providers.motherboard_sensors,
    Some(ProviderAttemptOutcome::NotAnswered(
      MotherboardNotAnswered::UnrecognizedChip(_)
    ))
  )
}

impl Render for SensorSettings {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let components = row(
      Text::ExternalComponents,
      Some(Text::ExternalComponentsHint),
      guide_button(
        "external-components",
        Text::OpenGuide,
        Guide::Components,
        cx,
      ),
      cx,
    );
    let setup = is_offered(cx).then(|| self.setup(cx));
    div().children(setup).child(components)
  }
}

impl SensorSettings {
  fn setup(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
    let setup = cx.try_global::<SensorSetup>();
    let title = Text::SensorSetup;
    let hint = Some(Text::SensorSetupHint);
    let sensors = match setup.map(|setup| &setup.sensors) {
      Some(Loadable::Ready(sensors)) => sensors,
      Some(Loadable::Failed) => {
        return row(title, hint, gpui::Empty, cx).child(load_failure(
          "retry-sensors",
          Text::SensorSetupUnknown,
          |_, _, cx| sensor_setup::check_again(cx),
          cx,
        ));
      }
      Some(Loadable::Loading) | None => {
        return row(title, hint, note(t(cx, Text::SensorSetupChecking), cx), cx);
      }
    };
    let (Some(setup), Some(step)) = (setup, setup.and_then(SensorSetup::step)) else {
      return row(title, hint, gpui::Empty, cx);
    };
    let is_checking = setup.is_checking();
    let pawnio = &sensors.pawnio;

    let button = match step {
      Step::Wait => Some(
        Button::new("installing-pawnio")
          .primary()
          .label(t(cx, Text::InstallingPawnio))
          .loading(true),
      ),
      Step::Install => Some(
        Button::new("install-pawnio")
          .primary()
          .label(t(cx, install_label(pawnio)))
          .disabled(is_checking)
          .on_click(|_, _, cx| sensor_setup::install(cx)),
      ),
      Step::RestartApp => Some(
        Button::new("restart-app")
          .primary()
          .label(t(cx, Text::RestartApp))
          .on_click(|_, window, cx| main_window::restart(window, cx)),
      ),
      Step::RepairService => Some(guide_button(
        "repair-service",
        Text::OpenServiceGuide,
        Guide::Service,
        cx,
      )),
      Step::InstallByHand => Some(guide_button(
        "install-by-hand",
        Text::OpenGuide,
        Guide::Pawnio,
        cx,
      )),
      Step::RestartWindows | Step::FindInstaller | Step::CheckAgain | Step::Done => None,
    };
    let check_again = (step != Step::Wait).then(|| {
      Button::new("check-sensors")
        .secondary()
        .label(t(
          cx,
          if is_checking {
            Text::SensorSetupChecking
          } else {
            Text::CheckAgain
          },
        ))
        .disabled(is_checking)
        .on_click(|_, _, cx| sensor_setup::check_again(cx))
    });
    let buttons = div()
      .flex()
      .flex_wrap()
      .gap_2()
      .children(check_again)
      .children(button);

    let mut advice: Vec<String> = Vec::new();
    let mut report = None;
    match step {
      Step::Wait => advice.push(t(cx, Text::SetupRunning).to_owned()),
      Step::RepairService => advice.push(t(cx, Text::RepairServiceHint).to_owned()),
      Step::CheckAgain => {
        let reason = pawnio.setup_blocker().unwrap_or_default();
        advice.push(message::setup_blocked(cx, reason));
      }
      Step::Install => {
        advice.extend(changes(pawnio, cx));
        advice.push(message::install_hint(cx, &pawnio.pinned_runtime_version));
      }
      Step::InstallByHand => {
        advice.extend(changes(pawnio, cx));
        let reason = if sensors.elevation == ElevationAvailability::UnprotectedLocation {
          Text::SetupRefused
        } else {
          Text::SetupElevationUnknown
        };
        advice.push(t(cx, reason).to_owned());
      }
      Step::RestartApp => {
        let done = if setup.was_update {
          Text::ModulesUpdated
        } else {
          Text::SetupDone
        };
        advice.push(t(cx, done).to_owned());
      }
      Step::RestartWindows => advice.push(t(cx, Text::SetupNeedsReboot).to_owned()),
      Step::FindInstaller => {}
      Step::Done => {
        let latest = &self.live.read(cx).latest;
        if latest.as_deref().is_some_and(has_unrecognized_chip) {
          advice.push(t(cx, Text::ChipUnrecognized).to_owned());
          report = Some(
            Button::new("report-chip")
              .secondary()
              .label(t(cx, Text::CompatibilityReport))
              .on_click(cx.listener(|_, _, _, cx| cx.emit(ReportWanted))),
          );
        }
      }
    }

    row(title, hint, buttons, cx).child(
      div()
        .w_full()
        .child(note(facts(sensors, cx), cx))
        .children(
          problem(setup.run)
            .map(|problem| failure_note("setup-failure", t(cx, problem), cx)),
        )
        .children(advice.into_iter().map(|line| note(line, cx)))
        .children(report.map(|button| div().flex().pt_2().child(button))),
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::backend::demo_sensors;

  #[test]
  fn the_guide_opens_at_headings_it_has() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/user/");
    for language in Language::ALL {
      for part in [
        Guide::Components,
        Guide::Service,
        Guide::Pawnio,
        Guide::Smartctl,
      ] {
        let url = guide(part, *language);
        let (_, page) = url.rsplit_once('/').unwrap();
        let (file, heading) = page.split_once('#').unwrap_or((page, ""));
        let text = std::fs::read_to_string(format!("{folder}{file}")).unwrap();
        let anchors = text
          .lines()
          .filter_map(|line| line.strip_prefix("## "))
          .map(|title| title.to_lowercase().replace(' ', "-"));
        assert!(heading.is_empty() || anchors.into_iter().any(|a| a == heading));
      }
    }
  }

  #[test]
  fn the_button_names_what_setup_does() {
    use hardviz_core::external_component_setup::ModuleFileCondition::{
      Current, Missing, Outdated,
    };
    let mut pawnio = demo_sensors(false).pawnio;
    assert_eq!(install_label(&pawnio), Text::InstallPawnio);
    pawnio = demo_sensors(true).pawnio;
    for (conditions, label) in [
      ([Missing, Current], Text::InstallModules),
      ([Outdated, Current], Text::UpdateModules),
      ([Outdated, Missing], Text::InstallAndUpdateModules),
    ] {
      for (file, condition) in pawnio.module_files.iter_mut().zip(conditions) {
        file.condition = condition;
      }
      assert_eq!(install_label(&pawnio), label);
    }
  }
}
