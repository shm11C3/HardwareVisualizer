//! Which updates this installation is offered, and how 2.x is installed on
//! Linux.
//!
//! The last 1.x release leads to 2.x (ADR 0025). 2.x cannot read a SQLite
//! history and needs a newer system than 1.x, so it is offered only where both
//! are fine. Everyone else stays with the 1.x updates.

use tauri::Url;

#[cfg(feature = "duckdb-archive")]
use crate::app::native_lifecycle::DatabaseLifecycleState;

/// The updates of 1.x. After v2.0.0 it still names the last 1.x release.
const V1_ENDPOINT: &str =
  "https://github.com/shm11C3/HardwareVisualizer/releases/latest/download/latest.json";

/// The updates of 2.x. Missing until v2.0.0 is published. A test build can name
/// a trial release instead; the update still has to be signed with our key.
const V2_ENDPOINT: &str = match option_env!("HARDVIZ_V2_UPDATE_ENDPOINT") {
  Some(url) => url,
  None => {
    "https://github.com/shm11C3/HardwareVisualizer/releases/latest/download/latest-v2.json"
  }
};

/// Where to look for an update, in this order. The updater goes on to the next
/// address when one is missing or cannot be reached.
pub fn update_endpoints(app: &tauri::AppHandle) -> Vec<Url> {
  endpoints(nothing_left_to_convert(app) && system_supports_v2())
}

fn endpoints(offers_v2: bool) -> Vec<Url> {
  let endpoints: &[&str] = if offers_v2 {
    &[V2_ENDPOINT, V1_ENDPOINT]
  } else {
    &[V1_ENDPOINT]
  };
  endpoints
    .iter()
    .map(|url| Url::parse(url).expect("the update addresses are constants"))
    .collect()
}

#[cfg(feature = "duckdb-archive")]
fn nothing_left_to_convert(app: &tauri::AppHandle) -> bool {
  use tauri::Manager;

  is_converted(
    &app
      .state::<crate::app::native_lifecycle::NativeLifecycleOwner>()
      .state(),
  )
}

/// A build without the native database keeps its history in SQLite.
#[cfg(not(feature = "duckdb-archive"))]
fn nothing_left_to_convert(_app: &tauri::AppHandle) -> bool {
  false
}

/// A new installation starts with the native database, so it counts as
/// converted. Every state that needs attention stays on 1.x, which can still
/// repair it.
#[cfg(feature = "duckdb-archive")]
fn is_converted(database: &DatabaseLifecycleState) -> bool {
  *database == DatabaseLifecycleState::NativeAuthoritative
}

/// Whether 2.x runs on this system. Where it does not, 1.x is the last version.
pub fn system_supports_v2() -> bool {
  supports_v2(
    std::env::consts::OS,
    std::env::consts::ARCH,
    sysinfo::System::kernel_version().ok().as_deref(),
  )
}

/// The minimum systems of 2.x (#3303, D8): Windows 10 1903, and macOS 12 on
/// Apple Silicon. The Linux packages are built on the same system as those of
/// 1.x. An unknown version counts as too old, because a 2.x that does not start
/// is worse than staying on 1.x.
fn supports_v2(os: &str, arch: &str, kernel_version: Option<&str>) -> bool {
  // On Windows this is the build number, such as "19045", and on macOS the
  // version of Darwin, such as "21.6.0".
  let kernel_major = kernel_version
    .and_then(|version| version.split('.').next())
    .and_then(|major| major.parse::<u32>().ok());
  match os {
    "windows" => kernel_major.is_some_and(|build| build >= 18362),
    "macos" => arch == "aarch64" && kernel_major.is_some_and(|darwin| darwin >= 21),
    _ => true,
  }
}

/// The package manager that has to install 2.x here. `None` leaves it to the
/// updater plugin.
///
/// 2.x needs libraries that 1.x did not. The plugin runs `dpkg -i`, which
/// unpacks the new version, stops at a missing library and leaves neither
/// version working. A package manager installs the library too, or changes
/// nothing.
#[cfg(any(target_os = "linux", test))]
fn package_manager(
  bundle: Option<tauri::utils::config::BundleType>,
  version: &str,
  distribution: &[String],
) -> Option<&'static PackageManager> {
  use tauri::utils::config::BundleType;

  if version.starts_with("1.") {
    return None;
  }
  match bundle {
    Some(BundleType::Deb) => Some(&APT),
    Some(BundleType::Rpm) if is_suse(distribution) => Some(&ZYPPER),
    Some(BundleType::Rpm) => Some(&DNF),
    _ => None,
  }
}

/// openSUSE has no `dnf` unless someone installs it. Its ids are
/// "opensuse-leap" and "opensuse-tumbleweed", and SUSE's own begin with "sle".
#[cfg(any(target_os = "linux", test))]
fn is_suse(distribution: &[String]) -> bool {
  distribution
    .iter()
    .any(|id| id == "suse" || id.starts_with("opensuse") || id.starts_with("sle"))
}

#[cfg(any(target_os = "linux", test))]
#[cfg_attr(
  not(target_os = "linux"),
  expect(
    dead_code,
    reason = "only Linux installs with it, tests elsewhere choose it"
  )
)]
struct PackageManager {
  program: &'static str,
  /// What comes before the path of the package.
  arguments: &'static [&'static str],
  extension: &'static str,
  /// Exit codes besides 0 that also mean "installed".
  installed_codes: &'static [i32],
  /// Whether it explains a missing library on its normal output.
  explains_on_stdout: bool,
}

/// The updater before 1.15 ran `dpkg -i`, which leaves this package without a
/// library it needs (1.14 replaced one of them). `apt-get` then refuses to
/// install anything until that is fixed, even the version that fixes it.
/// `--no-remove` keeps that repair from removing other packages.
#[cfg(any(target_os = "linux", test))]
static APT: PackageManager = PackageManager {
  program: "apt-get",
  arguments: &["install", "-y", "--fix-broken", "--no-remove"],
  extension: "deb",
  installed_codes: &[],
  explains_on_stdout: false,
};

#[cfg(any(target_os = "linux", test))]
static DNF: PackageManager = PackageManager {
  program: "dnf",
  arguments: &["install", "-y"],
  extension: "rpm",
  installed_codes: &[],
  explains_on_stdout: false,
};

/// `zypper` refuses a package without a GPG signature. The updater has verified
/// our own signature by then. The codes add a note to a finished installation:
/// restart the system (102) or zypper (103), a repository could not be reached
/// (106), or a script of some package failed (107).
#[cfg(any(target_os = "linux", test))]
static ZYPPER: PackageManager = PackageManager {
  program: "zypper",
  arguments: &["--non-interactive", "install", "--allow-unsigned-rpm"],
  extension: "rpm",
  installed_codes: &[102, 103, 106, 107],
  explains_on_stdout: true,
};

/// Install a downloaded update whose signature was verified.
pub fn install_update(
  update: &tauri_plugin_updater::Update,
  bytes: &[u8],
) -> Result<(), String> {
  #[cfg(target_os = "linux")]
  if let Some(manager) = package_manager(
    tauri::utils::platform::bundle_type(),
    &update.version,
    &distribution(),
  ) {
    return install_package(manager, bytes, |arguments| {
      std::process::Command::new("pkexec")
        .args(arguments)
        .output()
    });
  }
  update.install(bytes).map_err(|error| error.to_string())
}

/// The id of this distribution, and those of the ones it is based on.
#[cfg(target_os = "linux")]
fn distribution() -> Vec<String> {
  let mut ids = sysinfo::System::distribution_id_like();
  ids.push(sysinfo::System::distribution_id());
  ids
}

#[cfg(target_os = "linux")]
fn install_package(
  manager: &PackageManager,
  bytes: &[u8],
  run: impl FnOnce(&[&std::ffi::OsStr]) -> std::io::Result<std::process::Output>,
) -> Result<(), String> {
  // Only this user can write to the folder, so the file cannot be exchanged
  // between the signature check and the installation.
  let folder = tempfile::Builder::new()
    .prefix("hardviz-update-")
    .tempdir()
    .map_err(|error| error.to_string())?;
  let package = folder.path().join(format!("update.{}", manager.extension));
  std::fs::write(&package, bytes).map_err(|error| error.to_string())?;

  let mut command: Vec<&std::ffi::OsStr> = vec![manager.program.as_ref()];
  command.extend(manager.arguments.iter().map(std::ffi::OsStr::new));
  command.push(package.as_os_str());
  let output =
    run(&command).map_err(|error| format!("could not start pkexec: {error}"))?;
  if output.status.success()
    || output
      .status
      .code()
      .is_some_and(|code| manager.installed_codes.contains(&code))
  {
    return Ok(());
  }
  let mut errors = String::from_utf8_lossy(&output.stderr).trim().to_owned();
  if manager.explains_on_stdout {
    errors = format!(
      "{}\n{errors}",
      String::from_utf8_lossy(&output.stdout).trim()
    );
  }
  Err(format!(
    "{} {}: {}",
    manager.program,
    output.status,
    errors.trim()
  ))
}

#[cfg(test)]
mod tests {
  use super::*;
  use tauri::utils::config::BundleType;

  #[cfg(feature = "duckdb-archive")]
  #[test]
  fn only_the_native_database_leaves_nothing_to_convert() {
    use crate::app::native_lifecycle::{ConversionProgress, LifecycleIssue};

    assert!(is_converted(&DatabaseLifecycleState::NativeAuthoritative));
    for state in [
      DatabaseLifecycleState::SqliteAuthoritative,
      DatabaseLifecycleState::ConversionRecoverable { resumable: true },
      DatabaseLifecycleState::Converting(ConversionProgress::Selecting),
      DatabaseLifecycleState::ActionRequired(LifecycleIssue::FreshCreationFailed {
        message: "disk full".into(),
      }),
    ] {
      assert!(!is_converted(&state), "{state:?}");
    }
  }

  #[test]
  fn the_address_of_v2_is_asked_first_and_only_where_v2_is_offered() {
    let files = |offers_v2| {
      endpoints(offers_v2)
        .iter()
        .map(|url| url.path().rsplit('/').next().unwrap().to_owned())
        .collect::<Vec<_>>()
    };
    assert_eq!(files(true), ["latest-v2.json", "latest.json"]);
    assert_eq!(files(false), ["latest.json"]);
  }

  /// Everything that does not choose its addresses stays on 1.x.
  #[test]
  fn the_configured_endpoint_is_that_of_1x() {
    let config: serde_json::Value =
      serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
    assert_eq!(
      config["plugins"]["updater"]["endpoints"],
      serde_json::json!([V1_ENDPOINT])
    );
  }

  #[test]
  fn minimum_systems_of_v2() {
    for (os, arch, kernel, supported) in [
      ("windows", "x86_64", Some("18362"), true),
      ("windows", "x86_64", Some("26100"), true),
      ("windows", "x86_64", Some("17763"), false),
      ("windows", "x86_64", None, false),
      ("macos", "aarch64", Some("21.0.1"), true),
      ("macos", "aarch64", Some("20.6.0"), false),
      ("macos", "x86_64", Some("24.5.0"), false),
      ("linux", "x86_64", Some("5.15.0-91-generic"), true),
    ] {
      assert_eq!(
        supports_v2(os, arch, kernel),
        supported,
        "{os} {arch} {kernel:?}"
      );
    }
  }

  #[test]
  fn only_a_deb_or_rpm_of_v2_goes_through_the_package_manager() {
    let program = |bundle, version| {
      package_manager(Some(bundle), version, &[]).map(|manager| manager.program)
    };
    assert_eq!(program(BundleType::Deb, "2.0.0"), Some("apt-get"));
    assert_eq!(program(BundleType::Rpm, "2.0.0-10001"), Some("dnf"));
    assert_eq!(program(BundleType::AppImage, "2.0.0"), None);
    assert_eq!(program(BundleType::Deb, "1.15.1"), None);
  }

  #[test]
  fn an_rpm_goes_to_the_package_manager_of_the_distribution() {
    // `ID_LIKE` and then `ID` of /etc/os-release.
    for (ids, expected) in [
      (&["suse", "opensuse", "opensuse-leap"][..], "zypper"),
      (&["opensuse", "suse", "opensuse-tumbleweed"], "zypper"),
      (&["sles"], "zypper"),
      (&["fedora"], "dnf"),
      (&["rhel", "centos", "fedora", "rocky"], "dnf"),
      (&[], "dnf"),
    ] {
      let ids = ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
      let manager = package_manager(Some(BundleType::Rpm), "2.0.0", &ids).unwrap();
      assert_eq!(manager.program, expected, "{ids:?}");
    }
  }

  #[cfg(target_os = "linux")]
  #[test]
  fn the_package_manager_gets_the_verified_file_and_its_failure_is_reported() {
    use std::os::unix::process::ExitStatusExt;
    let output = |code: i32, stdout: &str, stderr: &str| std::process::Output {
      status: std::process::ExitStatus::from_raw(code << 8),
      stdout: stdout.as_bytes().to_vec(),
      stderr: stderr.as_bytes().to_vec(),
    };

    let installed = install_package(&APT, b"package", |arguments| {
      let package = std::path::Path::new(arguments[5]);
      assert_eq!(
        arguments[..5],
        ["apt-get", "install", "-y", "--fix-broken", "--no-remove"]
      );
      assert!(package.is_absolute());
      assert_eq!(package.extension().unwrap(), "deb");
      assert_eq!(std::fs::read(package).unwrap(), b"package");
      Ok(output(0, "", ""))
    });
    assert_eq!(installed, Ok(()));

    let refused = install_package(&APT, b"package", |_| {
      Ok(output(
        100,
        "Reading package lists",
        "E: Unable to correct problems\n",
      ))
    });
    assert_eq!(
      refused,
      Err("apt-get exit status: 100: E: Unable to correct problems".into())
    );

    let explained_on_stdout = install_package(&ZYPPER, b"package", |arguments| {
      assert_eq!(
        arguments[..4],
        [
          "zypper",
          "--non-interactive",
          "install",
          "--allow-unsigned-rpm"
        ]
      );
      Ok(output(
        4,
        "Problem: nothing provides 'dmidecode'\n",
        "Some of the repositories have not been refreshed\n",
      ))
    });
    assert_eq!(
      explained_on_stdout,
      Err(
        "zypper exit status: 4: Problem: nothing provides 'dmidecode'\n\
         Some of the repositories have not been refreshed"
          .into()
      )
    );
  }

  #[cfg(target_os = "linux")]
  #[test]
  fn a_note_of_zypper_on_a_finished_installation_is_no_failure() {
    use std::os::unix::process::ExitStatusExt;
    let install = |manager, code: i32| {
      install_package(manager, b"package", |_| {
        Ok(std::process::Output {
          status: std::process::ExitStatus::from_raw(code << 8),
          stdout: Vec::new(),
          stderr: b"Some of the repositories have not been refreshed".to_vec(),
        })
      })
    };
    assert_eq!(install(&ZYPPER, 106), Ok(()));
    // 104 is "package not found", and 126 is a refused password dialog.
    for code in [4, 8, 104, 126] {
      assert!(install(&ZYPPER, code).is_err(), "{code}");
    }
    assert!(install(&DNF, 106).is_err());
  }
}
