//! Command-line modes of the application binary that run without the Tauri
//! runtime.
//!
//! External Component Setup (ADR 0024): the Settings action launches the
//! executable elevated in this mode and the Windows installer's custom action
//! invokes it from its elevated context, so one Core code path serves both
//! entry points. The mode reports through its exit code only; it never writes
//! a result anywhere the caller could have redirected.
//!
//! External Component Refresh (ADR 0026): MSI upgrades invoke the refresh-only
//! mode after a successful install. It replaces outdated files through Core
//! without installing the runtime or adding missing files.
//!
//! External component uninstall notice (#2119): both Windows uninstallers run
//! the executable in this mode, unelevated, before removing it. It tells the
//! user which installed components the uninstall keeps, using the same Core
//! detection as Settings, and always exits 0 so it can never block removal.
//!
//! Elevated relaunch handoff (follow-up to #2216): "restart as administrator"
//! and Elevated Startup Mode launch the elevated child while the current
//! process is still fully running, so a declined UAC prompt leaves it
//! untouched. The child is told the parent's identity (process id and
//! creation time) and waits for that process to exit before the Tauri
//! runtime starts: until then the parent holds the single-instance lock and
//! the database, so a child that ran ahead would exit as a second instance
//! or race the writers the parent is still draining. A child that cannot
//! verify the parent has exited does not start at all: two live database
//! owners is the one outcome the handoff exists to rule out.

use hardviz_core::enums::error::PlatformError;
use hardviz_core::external_component_setup::{
  ExternalComponentSetupOutcome, ExternalComponentSetupResult, RuntimeInstallState,
  SetupFailureStage, setup_plan,
};
use hardviz_core::models::ExternalComponent;
use hardviz_core::platform::factory::PlatformFactory;
use hardviz_core::platform::traits::{ProcessExitWait, ProcessIdentity};

pub const EXTERNAL_COMPONENT_SETUP_FLAG: &str = "--external-component-setup";
pub const EXTERNAL_COMPONENT_REFRESH_FLAG: &str = "--external-component-refresh";
pub const EXTERNAL_COMPONENT_NOTICE_FLAG: &str = "--external-component-notice";
/// `--wait-for-parent <pid>:<creation-time>`; see [`ProcessIdentity`].
pub const WAIT_FOR_PARENT_FLAG: &str = "--wait-for-parent";
const UNINSTALL_NOTICE: &str = "uninstall";
/// Exit code of a launch that was refused. `2` is an invalid command line;
/// External Component Setup owns `1`, `10`-`21` and `3010`.
pub const HANDOFF_FAILED_EXIT_CODE: i32 = 3;
/// Components External Component Setup can install, in notice order.
const SETUP_COMPONENTS: [ExternalComponent; 2] =
  [ExternalComponent::Pawnio, ExternalComponent::Smartctl];

/// Stable command-line identifiers for components with a setup plan.
pub fn component_cli_id(component: ExternalComponent) -> &'static str {
  match component {
    ExternalComponent::Pawnio => "pawnio",
    ExternalComponent::Smartctl => "smartctl",
  }
}

fn component_from_cli_id(id: &str) -> Option<ExternalComponent> {
  match id {
    "pawnio" => Some(ExternalComponent::Pawnio),
    "smartctl" => Some(ExternalComponent::Smartctl),
    _ => None,
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliMode {
  ExternalComponentSetup { component: ExternalComponent },
  ExternalComponentRefresh { component: ExternalComponent },
  ExternalComponentUninstallNotice,
}

/// What the process was started with, as far as the App itself decides.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CliArgs {
  /// A mode that runs instead of the app, or `None` for a normal launch.
  pub mode: Option<CliMode>,
  /// The process that launched this one elevated and that must exit before
  /// the app starts (see [`WAIT_FOR_PARENT_FLAG`]).
  pub wait_for_parent: Option<ProcessIdentity>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliParseError {
  UnknownComponent(String),
  UnknownNotice(String),
  MissingValue(&'static str),
  InvalidParentIdentity(String),
}

/// What the process does once its command line has been handled.
#[derive(Debug, PartialEq, Eq)]
pub enum Launch {
  /// Start the app. `note` is worth a log line once the logger exists.
  App { note: Option<String> },
  /// Terminate with this exit code.
  Exit(i32),
}

/// The arguments of this process, including the program name, converted
/// lossily. `std::env::args()` panics while iterating over an argument that
/// is not valid Unicode (an unpaired UTF-16 surrogate on Windows), and a
/// stray argument from a shell association or a third-party launcher must
/// not crash the app before a window exists. The App's own flags and their
/// values are ASCII, so the lossy conversion changes nothing for them.
pub fn process_args() -> impl Iterator<Item = String> {
  std::env::args_os().map(|arg| arg.to_string_lossy().into_owned())
}

/// Recognize the App's own command-line arguments; anything else is left to
/// Tauri.
pub fn parse_cli_args<I, S>(args: I) -> Result<CliArgs, CliParseError>
where
  I: IntoIterator<Item = S>,
  S: AsRef<str>,
{
  let mut args = args.into_iter().map(|arg| arg.as_ref().to_string());
  let mut parsed = CliArgs::default();

  while let Some(arg) = args.next() {
    if arg == EXTERNAL_COMPONENT_SETUP_FLAG || arg == EXTERNAL_COMPONENT_REFRESH_FLAG {
      let refresh_only = arg == EXTERNAL_COMPONENT_REFRESH_FLAG;
      let flag = if refresh_only {
        EXTERNAL_COMPONENT_REFRESH_FLAG
      } else {
        EXTERNAL_COMPONENT_SETUP_FLAG
      };
      let id = args.next().ok_or(CliParseError::MissingValue(flag))?;
      let component =
        component_from_cli_id(&id).ok_or(CliParseError::UnknownComponent(id))?;
      parsed.mode = Some(if refresh_only {
        CliMode::ExternalComponentRefresh { component }
      } else {
        CliMode::ExternalComponentSetup { component }
      });
    } else if arg == EXTERNAL_COMPONENT_NOTICE_FLAG {
      let notice = args
        .next()
        .ok_or(CliParseError::MissingValue(EXTERNAL_COMPONENT_NOTICE_FLAG))?;
      if notice != UNINSTALL_NOTICE {
        return Err(CliParseError::UnknownNotice(notice));
      }
      parsed.mode = Some(CliMode::ExternalComponentUninstallNotice);
    } else if arg == WAIT_FOR_PARENT_FLAG {
      let value = args
        .next()
        .ok_or(CliParseError::MissingValue(WAIT_FOR_PARENT_FLAG))?;
      parsed.wait_for_parent = Some(
        parse_process_identity(&value)
          .ok_or(CliParseError::InvalidParentIdentity(value))?,
      );
    }
  }

  Ok(parsed)
}

fn format_process_identity(identity: &ProcessIdentity) -> String {
  format!("{}:{}", identity.pid, identity.creation_time)
}

fn parse_process_identity(value: &str) -> Option<ProcessIdentity> {
  let (pid, creation_time) = value.split_once(':')?;
  Some(ProcessIdentity {
    pid: pid.parse().ok()?,
    creation_time: creation_time.parse().ok()?,
  })
}

/// The arguments for a relaunch of this process: its own arguments without
/// the program name and without a handoff flag from its own launch, so a
/// relaunch never waits on the parent of this process.
pub fn relaunch_args() -> Vec<String> {
  without_wait_for_parent(process_args().skip(1))
}

/// The arguments for the elevated child of this process: [`relaunch_args`]
/// plus the handoff flag naming this process.
pub fn elevated_handoff_args(this_process: &ProcessIdentity) -> Vec<String> {
  with_wait_for_parent(relaunch_args(), this_process)
}

/// Starts `executable` as the same-privilege restart of this process. The
/// restarted process has the same reasons to wait as the elevated child: this
/// process still holds the single-instance lock and the database while it
/// drains.
#[cfg(windows)]
pub fn start_again(executable: &std::path::Path) -> std::io::Result<()> {
  std::process::Command::new(executable)
    .args(restart_args())
    .spawn()
    .map(drop)
}

/// The same for Linux and macOS, where a shell does the waiting. After an
/// update `executable` is another version, and 2.x neither knows
/// [`WAIT_FOR_PARENT_FLAG`] nor waits by itself: it starts faster than this
/// process ends, takes it for a running instance and exits.
#[cfg(unix)]
pub fn start_again(executable: &std::path::Path) -> std::io::Result<()> {
  // The shell would only find out after this process has ended.
  std::fs::metadata(executable)?;
  start_after(std::process::id(), executable, &restart_args())
    .spawn()
    .map(drop)
}

/// Starts `executable` when the process `pid` has ended, or after 30 seconds
/// if it never does.
#[cfg(unix)]
fn start_after(
  pid: u32,
  executable: &std::path::Path,
  args: &[String],
) -> std::process::Command {
  const WAIT_THEN_START: &str = r#"
    pid=$1
    shift
    tries=0
    while [ "$tries" -lt 300 ] && kill -0 "$pid" 2>/dev/null; do
      sleep 0.1
      tries=$((tries + 1))
    done
    exec "$@"
  "#;
  let mut command = std::process::Command::new("/bin/sh");
  command
    .args(["-c", WAIT_THEN_START, "sh", &pid.to_string()])
    .arg(executable)
    .args(args);
  command
}

fn restart_args() -> Vec<String> {
  let this_process =
    PlatformFactory::shared().and_then(|platform| platform.current_process_identity());
  restart_args_from(relaunch_args(), this_process)
}

fn restart_args_from(
  args: Vec<String>,
  this_process: Result<ProcessIdentity, PlatformError>,
) -> Vec<String> {
  match this_process {
    Ok(this_process) => with_wait_for_parent(args, &this_process),
    Err(_) => args,
  }
}

/// Decide what the process does after its command line was parsed, waiting
/// for the parent of an elevated relaunch through `wait`. The wait cannot
/// be bounded by a timeout: a parent that is still running still owns the
/// single-instance lock and the database, and starting beside it would
/// either exit as a second instance, leaving no app, or open the database
/// twice. So a wait that fails refuses the launch instead of guessing.
pub fn decide_launch(
  args: CliArgs,
  wait: impl FnOnce(&ProcessIdentity) -> Result<ProcessExitWait, PlatformError>,
) -> Launch {
  if let Some(mode) = args.mode {
    return Launch::Exit(run_cli_mode(mode));
  }
  let Some(parent) = args.wait_for_parent else {
    return Launch::App { note: None };
  };
  match wait(&parent) {
    Ok(ProcessExitWait::Exited) => Launch::App { note: None },
    Ok(ProcessExitWait::AlreadyExited) => Launch::App {
      note: Some(format!(
        "Elevated relaunch handoff: the parent process {} had already exited",
        parent.pid
      )),
    },
    Err(e) => {
      eprintln!(
        "Elevated relaunch handoff: the parent process {} could not be observed, so this \
         process will not start beside it. Start HardwareVisualizer again manually once \
         the previous process has exited. Cause: {e}",
        parent.pid
      );
      Launch::Exit(HANDOFF_FAILED_EXIT_CODE)
    }
  }
}

/// Wait for a parent process through the platform.
pub fn wait_for_parent_exit(
  parent: &ProcessIdentity,
) -> Result<ProcessExitWait, PlatformError> {
  PlatformFactory::shared().and_then(|platform| platform.wait_for_process_exit(parent))
}

fn without_wait_for_parent<I: IntoIterator<Item = String>>(args: I) -> Vec<String> {
  let mut args = args.into_iter();
  let mut kept = Vec::new();
  while let Some(arg) = args.next() {
    if arg == WAIT_FOR_PARENT_FLAG {
      args.next();
      continue;
    }
    kept.push(arg);
  }
  kept
}

fn with_wait_for_parent(mut args: Vec<String>, parent: &ProcessIdentity) -> Vec<String> {
  args.push(WAIT_FOR_PARENT_FLAG.to_string());
  args.push(format_process_identity(parent));
  args
}

/// Run a command-line mode to completion and return the process exit code.
pub fn run_cli_mode(mode: CliMode) -> i32 {
  match mode {
    CliMode::ExternalComponentSetup { component }
    | CliMode::ExternalComponentRefresh { component } => {
      let refresh_only = matches!(mode, CliMode::ExternalComponentRefresh { .. });
      // A panic must still become a meaningful exit code: the elevated child
      // has no console, so the default exit status 101 would be the only
      // trace. The default hook still prints the message to stderr for a
      // caller that redirected it.
      let outcome = match std::panic::catch_unwind(|| {
        run_external_component_setup(component, refresh_only)
      }) {
        Ok(result) => result.outcome,
        Err(payload) => ExternalComponentSetupOutcome::failed(
          SetupFailureStage::Panicked,
          panic_message(payload.as_ref()),
        ),
      };
      if let ExternalComponentSetupOutcome::Failed { stage, detail } = &outcome {
        eprintln!("external component setup failed at {stage:?}: {detail}");
      }
      outcome.exit_code()
    }
    CliMode::ExternalComponentUninstallNotice => {
      // Detection or UI trouble must never fail an uninstall.
      let kept = std::panic::catch_unwind(installed_setup_components).unwrap_or_default();
      if let Some(text) = uninstall_notice_text(&kept) {
        show_notice(&text);
      }
      0
    }
  }
}

fn component_display_name(component: ExternalComponent) -> &'static str {
  match component {
    ExternalComponent::Pawnio => "PawnIO",
    ExternalComponent::Smartctl => "smartctl",
  }
}

/// Components with a setup plan whose runtime is reported as installed.
/// Unknown state is not reported as installed.
fn installed_setup_components() -> Vec<ExternalComponent> {
  SETUP_COMPONENTS
    .into_iter()
    .filter(|component| {
      setup_plan(*component).is_some_and(|plan| {
        matches!(
          hardviz_component_setup::status(plan).runtime,
          RuntimeInstallState::Installed { .. }
        )
      })
    })
    .collect()
}

fn uninstall_notice_text(kept: &[ExternalComponent]) -> Option<String> {
  if kept.is_empty() {
    return None;
  }
  let names = kept
    .iter()
    .map(|component| component_display_name(*component))
    .collect::<Vec<_>>()
    .join(", ");
  Some(format!(
    "{names} will stay installed.\n\n\
     Uninstalling HardwareVisualizer does not remove {names}, because other \
     applications can use it. To remove it, uninstall {names} from Settings > \
     Apps > Installed apps."
  ))
}

#[cfg(windows)]
fn show_notice(text: &str) {
  use windows::Win32::UI::WindowsAndMessaging::{
    MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW,
  };
  use windows::core::PCWSTR;

  let text = text.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
  let caption = "HardwareVisualizer"
    .encode_utf16()
    .chain(Some(0))
    .collect::<Vec<_>>();
  unsafe {
    MessageBoxW(
      None,
      PCWSTR(text.as_ptr()),
      PCWSTR(caption.as_ptr()),
      MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND | MB_TOPMOST,
    );
  }
}

#[cfg(not(windows))]
fn show_notice(_text: &str) {}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
  payload
    .downcast_ref::<&str>()
    .map(|message| (*message).to_string())
    .or_else(|| payload.downcast_ref::<String>().cloned())
    .unwrap_or_else(|| "panic without a message".to_string())
}

fn run_external_component_setup(
  component: ExternalComponent,
  refresh_only: bool,
) -> ExternalComponentSetupResult {
  let Some(plan) = setup_plan(component) else {
    return ExternalComponentSetupResult::failed(
      component,
      SetupFailureStage::Other,
      "this component has no External Component Setup plan",
    );
  };
  if refresh_only {
    hardviz_component_setup::refresh(plan)
  } else {
    hardviz_component_setup::run(plan)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn parse_cli_mode<const N: usize>(
    args: [&str; N],
  ) -> Result<Option<CliMode>, CliParseError> {
    parse_cli_args(args).map(|parsed| parsed.mode)
  }

  #[test]
  fn plain_launch_is_not_a_cli_mode() {
    assert_eq!(parse_cli_mode(["hardware-visualizer.exe"]), Ok(None));
    assert_eq!(
      parse_cli_mode(["hardware-visualizer.exe", "--some-tauri-flag"]),
      Ok(None)
    );
  }

  /// An argument that is not valid Unicode, as `std::env::args_os()` would
  /// yield it: an unpaired UTF-16 surrogate on Windows, an invalid UTF-8 byte
  /// elsewhere.
  fn non_unicode_arg() -> std::ffi::OsString {
    #[cfg(windows)]
    {
      use std::os::windows::ffi::OsStringExt;
      std::ffi::OsString::from_wide(&[0x0061, 0xD800, 0x0062])
    }
    #[cfg(not(windows))]
    {
      use std::os::unix::ffi::OsStringExt;
      std::ffi::OsString::from_vec(vec![0x61, 0xFF, 0x62])
    }
  }

  #[test]
  fn accepts_lossily_converted_non_unicode_arguments() {
    let raw = non_unicode_arg();
    assert!(
      raw.to_str().is_none(),
      "the fixture must not be valid Unicode"
    );

    let args = ["hardware-visualizer.exe".into(), raw]
      .into_iter()
      .map(|arg| arg.to_string_lossy().into_owned())
      .collect::<Vec<String>>();

    assert_eq!(parse_cli_args(args), Ok(CliArgs::default()));
  }

  #[test]
  fn parses_external_component_setup() {
    let mode = parse_cli_mode([
      "hardware-visualizer.exe",
      "--external-component-setup",
      "pawnio",
    ])
    .unwrap();

    assert_eq!(
      mode,
      Some(CliMode::ExternalComponentSetup {
        component: ExternalComponent::Pawnio,
      })
    );
  }

  #[test]
  fn rejects_unknown_components_and_missing_values() {
    assert_eq!(
      parse_cli_mode(["exe", "--external-component-setup", "winring0"]),
      Err(CliParseError::UnknownComponent("winring0".to_string()))
    );
    assert_eq!(
      parse_cli_mode(["exe", "--external-component-setup"]),
      Err(CliParseError::MissingValue(EXTERNAL_COMPONENT_SETUP_FLAG))
    );
  }

  #[test]
  fn parses_refresh_as_a_separate_mode_and_validates_its_component() {
    assert_eq!(
      parse_cli_mode(["exe", "--external-component-refresh", "pawnio"]),
      Ok(Some(CliMode::ExternalComponentRefresh {
        component: ExternalComponent::Pawnio,
      }))
    );
    assert_eq!(
      parse_cli_mode(["exe", "--external-component-refresh", "winring0"]),
      Err(CliParseError::UnknownComponent("winring0".to_string()))
    );
    assert_eq!(
      parse_cli_mode(["exe", "--external-component-refresh"]),
      Err(CliParseError::MissingValue(EXTERNAL_COMPONENT_REFRESH_FLAG))
    );
  }

  #[test]
  fn refresh_exits_without_starting_the_app_or_waiting_for_a_parent() {
    let launch = decide_launch(
      CliArgs {
        mode: Some(CliMode::ExternalComponentRefresh {
          component: ExternalComponent::Smartctl,
        }),
        wait_for_parent: Some(PARENT),
      },
      |_| panic!("a refresh must not wait for an app process"),
    );
    assert_eq!(launch, Launch::Exit(SetupFailureStage::Other.exit_code()));
  }

  #[test]
  fn parses_the_uninstall_notice() {
    assert_eq!(
      parse_cli_mode(["exe", "--external-component-notice", "uninstall"]),
      Ok(Some(CliMode::ExternalComponentUninstallNotice))
    );
    assert_eq!(
      parse_cli_mode(["exe", "--external-component-notice", "install"]),
      Err(CliParseError::UnknownNotice("install".to_string()))
    );
    assert_eq!(
      parse_cli_mode(["exe", "--external-component-notice"]),
      Err(CliParseError::MissingValue(EXTERNAL_COMPONENT_NOTICE_FLAG))
    );
  }

  const PARENT: ProcessIdentity = ProcessIdentity {
    pid: 4242,
    creation_time: 133_800_000_000_000_000,
  };

  #[test]
  fn parses_the_parent_to_wait_for_beside_a_normal_launch() {
    assert_eq!(
      parse_cli_args(["exe", "--wait-for-parent", "4242:133800000000000000"]),
      Ok(CliArgs {
        mode: None,
        wait_for_parent: Some(PARENT),
      })
    );
    assert_eq!(
      parse_cli_args(["exe", "--some-tauri-flag", "--wait-for-parent", "7:0"]),
      Ok(CliArgs {
        mode: None,
        wait_for_parent: Some(ProcessIdentity {
          pid: 7,
          creation_time: 0,
        }),
      })
    );
  }

  #[test]
  fn rejects_a_missing_or_invalid_parent_identity() {
    assert_eq!(
      parse_cli_args(["exe", "--wait-for-parent"]),
      Err(CliParseError::MissingValue(WAIT_FOR_PARENT_FLAG))
    );
    for invalid in [
      "4242",
      "parent:1",
      "4242:time",
      "-1:1",
      "4242:-1",
      "4242:1:2",
    ] {
      assert_eq!(
        parse_cli_args(["exe", "--wait-for-parent", invalid]),
        Err(CliParseError::InvalidParentIdentity(invalid.to_string())),
        "{invalid}"
      );
    }
  }

  #[test]
  fn handoff_args_replace_the_parent_of_the_current_launch() {
    let launched_with = vec![
      "--some-tauri-flag".to_string(),
      "--wait-for-parent".to_string(),
      "100:1".to_string(),
    ];

    let relaunch = without_wait_for_parent(launched_with.clone());
    assert_eq!(relaunch, vec!["--some-tauri-flag".to_string()]);

    assert_eq!(
      with_wait_for_parent(relaunch, &PARENT),
      vec![
        "--some-tauri-flag".to_string(),
        "--wait-for-parent".to_string(),
        "4242:133800000000000000".to_string(),
      ]
    );
    assert_eq!(
      without_wait_for_parent(vec!["--wait-for-parent".to_string()]),
      Vec::<String>::new()
    );
  }

  #[test]
  fn a_restart_waits_for_this_process_only_where_it_can_be_named() {
    let args = vec!["--some-tauri-flag".to_string()];

    assert_eq!(
      restart_args_from(args.clone(), Ok(PARENT)),
      vec![
        "--some-tauri-flag".to_string(),
        "--wait-for-parent".to_string(),
        "4242:133800000000000000".to_string(),
      ]
    );
    assert_eq!(
      restart_args_from(args.clone(), Err(PlatformError::unsupported("no identity"))),
      args
    );
  }

  #[cfg(unix)]
  #[test]
  fn the_restarted_app_starts_only_after_this_process_has_ended() {
    let folder = tempfile::tempdir().unwrap();
    // A path with a space, as "Application Support" has one.
    let started = folder.path().join("started again");
    let mut running = std::process::Command::new("sleep")
      .arg("60")
      .spawn()
      .unwrap();
    let mut restarted = start_after(
      running.id(),
      std::path::Path::new("touch"),
      &[started.to_str().unwrap().to_string()],
    )
    .spawn()
    .unwrap();

    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(!started.exists());

    running.kill().unwrap();
    running.wait().unwrap();
    assert!(restarted.wait().unwrap().success());
    assert!(started.exists());
  }

  fn handoff_args() -> CliArgs {
    CliArgs {
      mode: None,
      wait_for_parent: Some(PARENT),
    }
  }

  #[test]
  fn a_launch_without_a_parent_does_not_wait() {
    let launch = decide_launch(CliArgs::default(), |_| {
      panic!("nothing to wait for");
    });
    assert_eq!(launch, Launch::App { note: None });
  }

  #[test]
  fn a_parent_that_exited_lets_the_app_start() {
    assert_eq!(
      decide_launch(handoff_args(), |parent| {
        assert_eq!(*parent, PARENT);
        Ok(ProcessExitWait::Exited)
      }),
      Launch::App { note: None }
    );
    assert!(matches!(
      decide_launch(handoff_args(), |_| Ok(ProcessExitWait::AlreadyExited)),
      Launch::App { note: Some(_) }
    ));
  }

  #[test]
  fn an_unconfirmed_parent_exit_refuses_the_launch() {
    assert_eq!(
      decide_launch(handoff_args(), |_| Err(PlatformError::fault(
        "access denied"
      ))),
      Launch::Exit(HANDOFF_FAILED_EXIT_CODE)
    );
  }

  #[test]
  fn uninstall_notice_names_only_installed_components() {
    assert_eq!(uninstall_notice_text(&[]), None);

    let text = uninstall_notice_text(&[ExternalComponent::Pawnio])
      .expect("an installed component produces a notice");
    assert!(text.starts_with("PawnIO will stay installed."));
    assert!(text.contains("uninstall PawnIO from Settings"));
  }

  #[test]
  fn cli_ids_round_trip() {
    for component in [ExternalComponent::Pawnio, ExternalComponent::Smartctl] {
      assert_eq!(
        component_from_cli_id(component_cli_id(component)),
        Some(component)
      );
    }
  }

  #[test]
  fn panic_messages_are_extracted_from_str_and_string_payloads() {
    let str_payload: Box<dyn std::any::Any + Send> = Box::new("boom");
    assert_eq!(panic_message(str_payload.as_ref()), "boom");
    let string_payload: Box<dyn std::any::Any + Send> = Box::new("bang".to_string());
    assert_eq!(panic_message(string_payload.as_ref()), "bang");
    let other: Box<dyn std::any::Any + Send> = Box::new(7u8);
    assert_eq!(panic_message(other.as_ref()), "panic without a message");
  }

  #[test]
  fn a_component_without_a_plan_exits_with_the_generic_failure_code() {
    assert_eq!(
      run_cli_mode(CliMode::ExternalComponentSetup {
        component: ExternalComponent::Smartctl,
      }),
      SetupFailureStage::Other.exit_code()
    );
  }
}
