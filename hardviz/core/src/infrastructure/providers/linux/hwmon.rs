///
/// sysfs provider for AMD GPU temperatures and clocks on Linux
///
/// AMD GPUs with the `amdgpu` kernel driver expose temperature sensors
/// under `/sys/class/drm/card{id}/device/hwmon/hwmon*/temp*_input`.
///
/// Each sensor file reports millidegrees Celsius.  An optional
/// `temp*_label` file beside it contains a human-readable label such as
/// "edge", "junction", "mem" etc.
///
/// The same directory holds the current clocks in hertz: `freq1_input`
/// (graphics) and `freq2_input` (memory).
///
use crate::models::GpuClocks;
use crate::models::hardware::NameValue;
use std::fs;
use std::io;
use std::path::Path;

/// Read GPU temperatures from the hwmon sysfs interface for a given DRM
/// card identified by its sysfs card index (e.g. `0` for `card0` in
/// `drm_class`, which is `/sys/class/drm` on a running system).
///
/// Returns one `NameValue` per sensor where `name` is
/// `"card{id} {label}"` and `value` is in °C (integer).
pub(crate) fn read_hwmon_temperatures_at(
  drm_class: &Path,
  card_id: u8,
) -> Result<Vec<NameValue>, String> {
  let hwmon_dir = find_hwmon_dir(drm_class, card_id)?;
  let mut temps = Vec::new();

  // Scan for temp*_input files (temp1_input, temp2_input, …) and sort by
  // numeric channel index so output order does not depend on `read_dir`.
  let entries = fs::read_dir(&hwmon_dir)
    .map_err(|e| format!("Failed to read hwmon dir {hwmon_dir}: {e}"))?;

  let mut input_entries: Vec<(u32, String, std::path::PathBuf)> = Vec::new();
  for entry in entries.flatten() {
    let fname = entry.file_name();
    let fname_str = fname.to_string_lossy();
    let Some(index) = parse_temp_input_index(&fname_str) else {
      continue;
    };
    input_entries.push((index, fname_str.into_owned(), entry.path()));
  }
  input_entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

  for (_index, fname_str, input_path) in input_entries {
    // Read millidegrees value
    let raw = match fs::read_to_string(&input_path) {
      Ok(v) => v,
      Err(_) => continue,
    };
    let millideg: i64 = match raw.trim().parse() {
      Ok(v) => v,
      Err(_) => continue,
    };
    let celsius = (millideg / 1000) as i32;

    // Basic sanity check – reject clearly out-of-range values
    if !(-40..=256).contains(&celsius) {
      continue;
    }

    // Try to read the label (e.g. "edge", "junction", "mem")
    let label_path = input_path.to_string_lossy().replace("_input", "_label");
    let label = fs::read_to_string(&label_path)
      .map(|s| capitalise_label(s.trim()))
      .unwrap_or_else(|_| fname_str.replace("_input", ""));

    temps.push(NameValue {
      name: format!("card{card_id} {label}"),
      value: celsius,
    });
  }

  if temps.is_empty() {
    Err(format!(
      "No temperature sensors found for card{card_id} in {hwmon_dir}"
    ))
  } else {
    Ok(temps)
  }
}

/// Read the current core and memory clocks of an amdgpu card.
///
/// The driver leaves `freq2_input` out on an APU, so the memory clock then
/// comes from the level marked active in `pp_dpm_mclk`.
pub(crate) fn read_amdgpu_clocks_at(drm_class: &Path, card_id: u8) -> GpuClocks {
  let hwmon_mhz = |file: &str| -> io::Result<Option<u32>> {
    let dir = find_hwmon_dir(drm_class, card_id)
      .map_err(|e| io::Error::new(io::ErrorKind::NotFound, e))?;
    let hertz = fs::read_to_string(Path::new(&dir).join(file))?;
    Ok(hertz.trim().parse::<u64>().ok().and_then(hertz_to_mhz))
  };
  let missing =
    |read: &io::Result<_>| matches!(read, Err(e) if e.kind() == io::ErrorKind::NotFound);

  let core = hwmon_mhz("freq1_input");
  let mut memory = hwmon_mhz("freq2_input");
  if missing(&memory) {
    let levels = drm_class.join(format!("card{card_id}/device/pp_dpm_mclk"));
    memory = fs::read_to_string(levels).map(|levels| active_dpm_level_mhz(&levels));
  }

  // No clock file at all, as with the older `radeon` driver. A file that
  // exists but cannot be read now, such as on a suspended GPU, is unknown.
  if missing(&core) && missing(&memory) {
    return GpuClocks::UNSUPPORTED;
  }
  GpuClocks::from_driver_mhz(core.ok().flatten(), memory.ok().flatten())
}

fn hertz_to_mhz(hertz: u64) -> Option<u32> {
  u32::try_from((hertz + 500_000) / 1_000_000).ok()
}

/// The clock of the level `pp_dpm_*` marks active, as in `2: 1200Mhz *`.
fn active_dpm_level_mhz(levels: &str) -> Option<u32> {
  let active = levels
    .lines()
    .find_map(|line| line.trim_end().strip_suffix('*'))?;
  let (_, clock) = active.split_once(':')?;
  clock.trim().strip_suffix("Mhz")?.parse().ok()
}

fn parse_temp_input_index(file_name: &str) -> Option<u32> {
  let middle = file_name.strip_prefix("temp")?.strip_suffix("_input")?;
  middle.parse::<u32>().ok()
}

/// Find the first `hwmon*` subdirectory under
/// `<drm_class>/card{id}/device/hwmon/`, ordered deterministically.
fn find_hwmon_dir(drm_class: &Path, card_id: u8) -> Result<String, String> {
  let base_path = drm_class.join(format!("card{card_id}/device/hwmon"));
  let base = base_path.display();

  if !base_path.exists() {
    return Err(format!("hwmon base path does not exist: {base}"));
  }

  let entries =
    fs::read_dir(&base_path).map_err(|e| format!("Failed to read {base}: {e}"))?;

  let mut hwmon_dirs: Vec<String> = entries
    .flatten()
    .filter_map(|entry| {
      let name = entry.file_name();
      name
        .to_string_lossy()
        .starts_with("hwmon")
        .then(|| entry.path().to_string_lossy().to_string())
    })
    .collect();
  hwmon_dirs.sort();

  hwmon_dirs
    .into_iter()
    .next()
    .ok_or_else(|| format!("No hwmon* directory found under {base}"))
}

/// Capitalise first letter of a label string (e.g. "edge" → "Edge").
fn capitalise_label(s: &str) -> String {
  let mut chars = s.chars();
  match chars.next() {
    None => String::new(),
    Some(c) => c.to_uppercase().to_string() + chars.as_str(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn card(drm_class: &Path, files: &[(&str, &str)]) {
    let hwmon = drm_class.join("card1/device/hwmon/hwmon7");
    fs::create_dir_all(&hwmon).unwrap();
    for (name, value) in files {
      fs::write(hwmon.join(name), value).unwrap();
    }
  }

  /// `card1/device/hwmon/hwmon7` of an AMD Renoir APU (amdgpu), Linux
  /// 7.3.8-arch1-1: `name` amdgpu, one `edge` channel.
  #[test]
  fn reads_a_captured_amdgpu_channel() {
    let drm = tempfile::tempdir().unwrap();
    card(
      drm.path(),
      &[
        ("name", "amdgpu\n"),
        ("temp1_input", "59000\n"),
        ("temp1_label", "edge\n"),
      ],
    );

    let temps = read_hwmon_temperatures_at(drm.path(), 1).unwrap();
    assert_eq!(temps.len(), 1);
    assert_eq!(temps[0].name, "card1 Edge");
    assert_eq!(temps[0].value, 59);
  }

  #[test]
  fn channels_follow_their_index_and_skip_unusable_values() {
    let drm = tempfile::tempdir().unwrap();
    card(
      drm.path(),
      &[
        ("temp10_input", "40000\n"),
        ("temp2_input", "61000\n"),
        ("temp2_label", "junction\n"),
        ("temp3_input", "not a number\n"),
        ("temp4_input", "300000\n"),
        // An idle GPU below 40 °C is in range.
        ("temp5_input", "35000\n"),
      ],
    );

    let names: Vec<_> = read_hwmon_temperatures_at(drm.path(), 1)
      .unwrap()
      .into_iter()
      .map(|temp| temp.name)
      .collect();
    assert_eq!(names, ["card1 Junction", "card1 temp5", "card1 temp10"]);
  }

  /// The values a discrete card reports: `freqN_input` in hertz, as the
  /// amdgpu `hwmon` documentation in `amdgpu_pm.c` describes. Synthetic.
  #[test]
  fn clocks_of_a_discrete_card_come_from_hwmon() {
    let drm = tempfile::tempdir().unwrap();
    card(
      drm.path(),
      &[
        ("freq1_input", "2482000000\n"),
        ("freq2_input", "1249000000\n"),
      ],
    );
    // hwmon wins over the DPM table.
    fs::write(
      drm.path().join("card1/device/pp_dpm_mclk"),
      "0: 96Mhz *\n1: 1249Mhz \n",
    )
    .unwrap();

    assert_eq!(
      read_amdgpu_clocks_at(drm.path(), 1),
      GpuClocks::from_driver_mhz(Some(2482), Some(1249))
    );
  }

  #[test]
  fn a_missing_clock_domain_leaves_the_other_one() {
    let drm = tempfile::tempdir().unwrap();
    card(drm.path(), &[("freq1_input", "400000000\n")]);

    assert_eq!(
      read_amdgpu_clocks_at(drm.path(), 1),
      GpuClocks::from_driver_mhz(Some(400), None)
    );
  }

  #[test]
  fn clocks_are_unsupported_without_files_and_unknown_without_a_value() {
    let drm = tempfile::tempdir().unwrap();
    assert_eq!(read_amdgpu_clocks_at(drm.path(), 0), GpuClocks::UNSUPPORTED);

    card(drm.path(), &[("temp1_input", "59000\n")]);
    assert_eq!(read_amdgpu_clocks_at(drm.path(), 1), GpuClocks::UNSUPPORTED);

    // A directory stands in for a file the driver refuses to read.
    fs::create_dir(drm.path().join("card1/device/hwmon/hwmon7/freq1_input")).unwrap();
    assert_eq!(read_amdgpu_clocks_at(drm.path(), 1), GpuClocks::default());
  }

  #[test]
  fn active_dpm_level_is_the_marked_one() {
    // The deep sleep level, from the `pp_dpm_*` kernel documentation.
    assert_eq!(active_dpm_level_mhz("S: 19Mhz *\n0: 615Mhz\n"), Some(19));
    assert_eq!(active_dpm_level_mhz("0: 400Mhz \n1: 800Mhz \n"), None);
    assert_eq!(active_dpm_level_mhz(""), None);
  }

  #[test]
  fn a_card_without_hwmon_has_no_temperatures() {
    let drm = tempfile::tempdir().unwrap();
    assert!(read_hwmon_temperatures_at(drm.path(), 0).is_err());
  }

  #[test]
  fn test_capitalise_label() {
    assert_eq!(capitalise_label("edge"), "Edge");
    assert_eq!(capitalise_label("junction"), "Junction");
    assert_eq!(capitalise_label("mem"), "Mem");
    assert_eq!(capitalise_label(""), "");
  }
}
