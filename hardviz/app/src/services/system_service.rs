use crate::cli;
use crate::workers::WorkersState;
use hardviz_core::enums::error::PlatformError;
use hardviz_core::platform::factory::PlatformFactory;
use hardviz_core::platform::traits::{ElevationAvailability, ProcessElevationPlatform};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::Manager;

pub async fn restart_app(app_handle: &tauri::AppHandle) -> Result<(), String> {
  let exe_path = restart_executable(app_handle)
    .map_err(|e| format!("Failed to obtain executable file path: {e}"))?;
  let state = app_handle.state::<WorkersState>();
  hand_off_to_restarted_process(&state, || spawn_restarted_child(exe_path)).await?;
  app_handle.exit(0);
  Ok(())
}

/// The executable the restarted process runs.
///
/// On Linux an update replaces the installed file while this process runs:
/// `/proc/self/exe` then names the old, deleted inode (`... (deleted)`), and
/// in an AppImage it names the binary inside the old image's mount, which
/// goes away when this process exits. Tauri's `current_binary` returns the
/// `$APPIMAGE` file, or else the path recorded when this process started.
/// Other platforms keep `std::env::current_exe`, whose behaviour they rely on
/// (Tauri's resolution refuses a symlinked path on macOS).
#[cfg(target_os = "linux")]
fn restart_executable(app_handle: &tauri::AppHandle) -> std::io::Result<PathBuf> {
  linux_restart_executable(&app_handle.env())
}

#[cfg(target_os = "linux")]
fn linux_restart_executable(env: &tauri::Env) -> std::io::Result<PathBuf> {
  tauri::process::current_binary(env)
}

#[cfg(not(target_os = "linux"))]
fn restart_executable(_app_handle: &tauri::AppHandle) -> std::io::Result<PathBuf> {
  std::env::current_exe()
}

fn spawn_restarted_child(exe_path: PathBuf) -> Result<(), String> {
  // Spawn new process. It waits for this one to exit (`cli::restart_args`)
  // so it neither opens the database beside this process's live owner nor
  // exits as a second instance while this process is still draining.
  #[allow(clippy::zombie_processes)]
  std::process::Command::new(exe_path)
    .args(cli::restart_args())
    .spawn()
    .map_err(|e| format!("Failed to restart process: {e}"))?;
  Ok(())
}

async fn hand_off_to_restarted_process(
  workers: &WorkersState,
  spawn: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
  spawn()?;
  shut_down_before_handoff(workers).await;
  Ok(())
}

/// Stop every worker and close the native database owner before this
/// process exits for a handoff. A shutdown error is logged rather than
/// returned: the child is already started and waits for this exit, so
/// stopping here would strand it (#3067).
async fn shut_down_before_handoff(workers: &WorkersState) {
  if let Err(error) = workers.terminate_all().await {
    crate::log_warn!(
      "shutdown reported an error before handing off to the new process",
      "services::system_service::shut_down_before_handoff",
      Some(error)
    );
  }
}

pub async fn restart_app_elevated(
  app_handle: &tauri::AppHandle,
) -> Result<(), PlatformError> {
  let platform = PlatformFactory::shared()?;
  let workers = app_handle.state::<WorkersState>();
  hand_off_to_elevated_process(platform, &workers).await?;
  app_handle.exit(0);
  Ok(())
}

/// Launch the elevated child before anything stops, so a declined UAC prompt
/// or a failed launch returns the error with every worker still running
/// (#2216 follow-up). The launch can go first only because the child waits
/// for this process to exit (`cli::WAIT_FOR_PARENT_FLAG`) before it takes the
/// single-instance lock or opens the database; the elevated launch itself
/// refuses an executable outside Program Files before it prompts. The launch
/// blocks until the prompt is answered, and the workers are still producing
/// updates meanwhile, so it runs on the blocking pool rather than on a
/// runtime worker thread.
async fn hand_off_to_elevated_process<P>(
  platform: Arc<P>,
  workers: &WorkersState,
) -> Result<(), PlatformError>
where
  P: ProcessElevationPlatform + ?Sized + 'static,
{
  let this_process = platform.current_process_identity()?;
  let args = cli::elevated_handoff_args(&this_process);
  tauri::async_runtime::spawn_blocking(move || {
    platform.relaunch_current_process_elevated(&args)
  })
  .await
  .map_err(|e| {
    PlatformError::fault(format!("The elevated launch did not complete: {e}"))
  })??;
  shut_down_before_handoff(workers).await;
  Ok(())
}

/// What startup does after checking Elevated Startup Mode.
#[derive(Debug, PartialEq)]
pub enum ElevatedStartup {
  /// This process is already elevated: start as usual.
  Continue,
  /// An elevated child was launched and waits for this process to exit:
  /// return without starting anything.
  Relaunched,
  /// The relaunch was not possible: start unelevated and log the reason.
  ContinueUnelevated(PlatformError),
}

/// The same handoff at startup. `run()` calls this before it opens or
/// upgrades the native database and before Tauri starts, so a relaunching
/// process exits holding only the Windows activation claim, which the child
/// waits for (`cli::WAIT_FOR_PARENT_FLAG`) before it starts (#3067).
pub fn relaunch_for_elevated_startup_if_needed() -> ElevatedStartup {
  match PlatformFactory::shared() {
    Ok(platform) => relaunch_for_elevated_startup(platform.as_ref()),
    Err(error) => ElevatedStartup::ContinueUnelevated(error),
  }
}

fn relaunch_for_elevated_startup<P>(platform: &P) -> ElevatedStartup
where
  P: ProcessElevationPlatform + ?Sized,
{
  match platform.is_process_elevated() {
    Ok(true) => return ElevatedStartup::Continue,
    Ok(false) => {}
    Err(error) => return ElevatedStartup::ContinueUnelevated(error),
  }
  let launched = platform
    .current_process_identity()
    .and_then(|this_process| {
      platform
        .relaunch_current_process_elevated(&cli::elevated_handoff_args(&this_process))
    });
  match launched {
    Ok(()) => ElevatedStartup::Relaunched,
    Err(error) => ElevatedStartup::ContinueUnelevated(error),
  }
}

pub fn is_process_elevated() -> Result<bool, PlatformError> {
  let platform = PlatformFactory::shared()?;
  platform.is_process_elevated()
}

/// Whether this installation can be launched elevated. A platform that
/// cannot be resolved cannot elevate either.
pub fn elevation_availability() -> ElevationAvailability {
  PlatformFactory::shared()
    .map(|platform| platform.elevation_availability())
    .unwrap_or(ElevationAvailability::Unsupported)
}

#[cfg(test)]
mod tests {
  use super::*;
  use hardviz_core::platform::traits::{
    ElevatedProcessRun, ProcessExitWait, ProcessIdentity,
  };
  use std::sync::Mutex;
  use std::sync::atomic::Ordering;

  const CREATION_TIME: u64 = 133_800_000_000_000_000;

  /// A platform whose elevated launch succeeds or fails as configured and
  /// records the arguments it was asked to launch.
  struct FakeElevation {
    elevated: bool,
    launch: Result<(), PlatformError>,
    launched_with: Mutex<Option<Vec<String>>>,
  }

  impl FakeElevation {
    fn new(launch: Result<(), PlatformError>) -> Arc<Self> {
      Arc::new(Self {
        elevated: false,
        launch,
        launched_with: Mutex::new(None),
      })
    }

    fn already_elevated() -> Arc<Self> {
      Arc::new(Self {
        elevated: true,
        launch: Ok(()),
        launched_with: Mutex::new(None),
      })
    }
  }

  impl ProcessElevationPlatform for FakeElevation {
    fn is_process_elevated(&self) -> Result<bool, PlatformError> {
      Ok(self.elevated)
    }

    fn relaunch_current_process_elevated(
      &self,
      args: &[String],
    ) -> Result<(), PlatformError> {
      *self.launched_with.lock().unwrap() = Some(args.to_vec());
      self.launch.clone()
    }

    fn elevation_availability(&self) -> ElevationAvailability {
      ElevationAvailability::Available
    }

    fn current_process_identity(&self) -> Result<ProcessIdentity, PlatformError> {
      Ok(ProcessIdentity {
        pid: std::process::id(),
        creation_time: CREATION_TIME,
      })
    }

    fn wait_for_process_exit(
      &self,
      _identity: &ProcessIdentity,
    ) -> Result<ProcessExitWait, PlatformError> {
      Ok(ProcessExitWait::Exited)
    }

    fn run_current_executable_elevated(
      &self,
      _args: &[String],
    ) -> Result<ElevatedProcessRun, PlatformError> {
      unreachable!("the elevated startup handoff never waits for its child")
    }
  }

  #[tokio::test]
  async fn a_declined_or_failed_launch_leaves_the_workers_running() {
    let platform = FakeElevation::new(Err(PlatformError::fault(
      "the elevation prompt was declined",
    )));
    let workers = WorkersState::default();

    let result = hand_off_to_elevated_process(Arc::clone(&platform), &workers).await;

    assert!(result.is_err());
    assert!(!workers.shutting_down.load(Ordering::SeqCst));
  }

  #[tokio::test]
  async fn a_successful_launch_stops_the_workers_and_names_this_process() {
    let platform = FakeElevation::new(Ok(()));
    let workers = WorkersState::default();

    let result = hand_off_to_elevated_process(Arc::clone(&platform), &workers).await;

    assert_eq!(result, Ok(()));
    assert!(workers.shutting_down.load(Ordering::SeqCst));
    let launched_with = platform.launched_with.lock().unwrap().clone();
    let launched_with = launched_with.expect("the launch received arguments");
    assert_eq!(
      &launched_with[launched_with.len() - 2..],
      [
        cli::WAIT_FOR_PARENT_FLAG.to_string(),
        format!("{}:{CREATION_TIME}", std::process::id()),
      ]
    );
  }

  #[test]
  fn an_elevated_process_starts_without_relaunching() {
    let platform = FakeElevation::already_elevated();

    let outcome = relaunch_for_elevated_startup(platform.as_ref());

    assert_eq!(outcome, ElevatedStartup::Continue);
    assert!(platform.launched_with.lock().unwrap().is_none());
  }

  #[test]
  fn an_unelevated_process_hands_off_to_an_elevated_child_that_waits_for_it() {
    let platform = FakeElevation::new(Ok(()));

    let outcome = relaunch_for_elevated_startup(platform.as_ref());

    assert_eq!(outcome, ElevatedStartup::Relaunched);
    let launched_with = platform.launched_with.lock().unwrap().clone();
    let launched_with = launched_with.expect("the launch received arguments");
    assert_eq!(
      &launched_with[launched_with.len() - 2..],
      [
        cli::WAIT_FOR_PARENT_FLAG.to_string(),
        format!("{}:{CREATION_TIME}", std::process::id()),
      ]
    );
  }

  #[test]
  fn a_declined_startup_relaunch_continues_unelevated_with_the_reason() {
    let declined = PlatformError::fault("the elevation prompt was declined");
    let platform = FakeElevation::new(Err(declined.clone()));

    let outcome = relaunch_for_elevated_startup(platform.as_ref());

    assert_eq!(outcome, ElevatedStartup::ContinueUnelevated(declined));
  }

  #[tokio::test]
  async fn failed_restart_spawn_returns_error_and_leaves_workers_running() {
    let workers = WorkersState::default();
    let result =
      hand_off_to_restarted_process(&workers, || Err("spawn failed".to_owned())).await;

    assert_eq!(result, Err("spawn failed".to_owned()));
    assert!(!workers.shutting_down.load(Ordering::SeqCst));
  }

  #[cfg(target_os = "linux")]
  #[test]
  fn linux_restart_runs_the_appimage_file_not_the_mounted_binary() {
    let mut env = tauri::Env::default();
    env.appimage = Some("/home/user/Apps/HardwareVisualizer.AppImage".into());

    assert_eq!(
      linux_restart_executable(&env).unwrap(),
      PathBuf::from("/home/user/Apps/HardwareVisualizer.AppImage")
    );
  }

  #[cfg(target_os = "linux")]
  #[test]
  fn linux_restart_runs_the_path_this_process_started_from() {
    let mut env = tauri::Env::default();
    env.appimage = None;

    let path = linux_restart_executable(&env).unwrap();
    assert!(!path.to_string_lossy().ends_with(" (deleted)"));
    assert_eq!(
      path,
      std::env::current_exe().unwrap().canonicalize().unwrap()
    );
  }
}
