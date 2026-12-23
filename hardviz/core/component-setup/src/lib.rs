//! External Component Setup execution (ADR 0024): read the installed state of
//! a component and run its setup plan.
//!
//! The plan, the status and result types and the module-file classification
//! live in `hardviz_core::external_component_setup`, because the PawnIO
//! provider checks module files against the same catalog. This crate holds
//! what only a setup run needs: the download client, archive extraction and
//! the Windows installation steps. Only the App depends on it, so the sensor
//! service and every other binary that uses the Platform Layer leave the
//! download stack out (`docs/adr/0033-split-core-into-base-and-feature-crates.md`).
//!
//! `run` and `refresh` must be called from an already elevated process: the
//! App's setup command-line mode or an installer custom action.

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![cfg_attr(not(test), warn(clippy::disallowed_methods, clippy::string_slice))]

use hardviz_core::external_component_setup::{
  ExternalComponentSetupPlan, ExternalComponentSetupResult, ExternalComponentSetupStatus,
};

// Only the Windows setup calls the step functions; their tests run everywhere.
#[cfg(any(target_os = "windows", test))]
mod steps;
#[cfg(target_os = "windows")]
mod windows;

/// Report the installed state of the component the plan describes.
pub fn status(plan: &ExternalComponentSetupPlan) -> ExternalComponentSetupStatus {
  #[cfg(target_os = "windows")]
  {
    windows::status(plan)
  }
  #[cfg(not(target_os = "windows"))]
  {
    ExternalComponentSetupStatus::unsupported_platform(plan)
  }
}

/// Run the plan in the current process. The caller must already be elevated.
pub fn run(plan: &ExternalComponentSetupPlan) -> ExternalComponentSetupResult {
  #[cfg(target_os = "windows")]
  {
    windows::run(plan)
  }
  #[cfg(not(target_os = "windows"))]
  {
    unsupported_platform(plan)
  }
}

/// Replace the component's outdated files with the pinned release in the
/// current process, and change nothing else (ADR 0026). The caller must
/// already be elevated.
pub fn refresh(plan: &ExternalComponentSetupPlan) -> ExternalComponentSetupResult {
  #[cfg(target_os = "windows")]
  {
    windows::refresh(plan)
  }
  #[cfg(not(target_os = "windows"))]
  {
    unsupported_platform(plan)
  }
}

#[cfg(not(target_os = "windows"))]
fn unsupported_platform(
  plan: &ExternalComponentSetupPlan,
) -> ExternalComponentSetupResult {
  ExternalComponentSetupResult::failed(
    plan.component,
    hardviz_core::external_component_setup::SetupFailureStage::UnsupportedPlatform,
    "External Component Setup is available on Windows only.",
  )
}

#[cfg(all(test, not(target_os = "windows")))]
mod tests {
  use super::*;
  use hardviz_core::external_component_setup::{
    ExternalComponentSetupOutcome, ExternalComponentSetupSupport, SetupFailureStage,
    setup_plan,
  };
  use hardviz_core::models::ExternalComponent;

  #[test]
  fn setup_reports_an_unsupported_platform_off_windows() {
    let plan = setup_plan(ExternalComponent::Pawnio).unwrap();

    assert_eq!(
      status(plan).support,
      ExternalComponentSetupSupport::UnsupportedPlatform
    );
    for result in [run(plan), refresh(plan)] {
      assert!(matches!(
        result.outcome,
        ExternalComponentSetupOutcome::Failed {
          stage: SetupFailureStage::UnsupportedPlatform,
          ..
        }
      ));
    }
  }
}
