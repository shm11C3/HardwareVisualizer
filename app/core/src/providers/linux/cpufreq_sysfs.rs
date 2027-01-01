//! Live CPU clocks from the kernel's CPUFreq policies.
//!
//! Neither `/proc/cpuinfo` nor sysinfo stands in when no policy exists, as in
//! most virtual machines and WSL: both can report a value that never changes.

use std::fs;
use std::path::Path;

use crate::providers::cpu_clock::fastest_core_mhz;

/// The clock of the fastest core in MHz.
///
/// Kernels before 5.19 can hold each read for about 10 ms, so this stays off
/// the async runtime.
pub(crate) fn sample_fastest_core_clock_mhz() -> Option<u32> {
  sample_at(Path::new("/sys"))
}

fn sample_at(sysfs: &Path) -> Option<u32> {
  let policies = fs::read_dir(sysfs.join("devices/system/cpu/cpufreq")).ok()?;
  fastest_core_mhz(policies.flatten().filter_map(|policy| {
    // A policy whose CPUs are all offline fails to read, and governor
    // directories hold no `scaling_cur_freq`.
    let khz = fs::read_to_string(policy.path().join("scaling_cur_freq")).ok()?;
    Some(khz.trim().parse::<f64>().ok()? / 1_000.0)
  }))
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Synthetic policies: the bundled machine capture holds no cpufreq files.
  /// The layout and the kHz unit follow the kernel's
  /// `Documentation/admin-guide/pm/cpufreq.rst`.
  fn sysfs(policies: &[(&str, &str)]) -> tempfile::TempDir {
    let sysfs = tempfile::tempdir().unwrap();
    for (policy, current) in policies {
      let directory = sysfs.path().join("devices/system/cpu/cpufreq").join(policy);
      fs::create_dir_all(&directory).unwrap();
      fs::write(directory.join("scaling_cur_freq"), current).unwrap();
    }
    sysfs
  }

  #[test]
  fn the_fastest_policy_is_reported_in_mhz() {
    let sysfs = sysfs(&[
      ("policy0", "1400000\n"),
      ("policy1", "4859712\n"),
      ("policy10", "3600000\n"),
    ]);
    assert_eq!(sample_at(sysfs.path()), Some(4_860));
  }

  #[test]
  fn a_policy_without_a_readable_clock_does_not_hide_the_others() {
    let sysfs = sysfs(&[
      ("policy0", "<unknown>\n"),
      ("policy1", "0\n"),
      ("policy2", "2100000\n"),
    ]);
    // A governor's tunables directory beside the policies.
    fs::create_dir(sysfs.path().join("devices/system/cpu/cpufreq/ondemand")).unwrap();
    assert_eq!(sample_at(sysfs.path()), Some(2_100));
  }

  #[test]
  fn a_machine_without_policies_has_no_clock() {
    assert_eq!(sample_at(tempfile::tempdir().unwrap().path()), None);
  }
}
