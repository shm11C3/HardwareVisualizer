use crate::models::hardware::SmartDiskInfo;
use crate::models::{SmartInfoCollectionOutcome, UnreadDrive};
use crate::providers::smartctl::{self, SmartctlDevice};
use std::fs;
use std::path::Path;
use std::process::Output;

pub fn get_smart_info() -> Result<Vec<SmartDiskInfo>, String> {
  get_smart_info_with_guidance().disks
}

pub fn get_smart_info_with_guidance() -> SmartInfoCollectionOutcome {
  let mut outcome =
    get_smart_info_with_guidance_at(Path::new("/dev"), &smartctl::run_smartctl);
  for drive in &mut outcome.unread_drives {
    identify(drive, Path::new("/sys"));
  }
  outcome
}

/// Fills in what smartctl would have said about a drive that it could not read,
/// from what Linux tells every user. Drives behind a USB adapter stay unknown: the
/// adapter answers with a serial number of its own.
fn identify(drive: &mut UnreadDrive, sys: &Path) {
  let Some(name) = Path::new(&drive.name).file_name() else {
    return;
  };
  let block = sys.join("block").join(name).join("device");
  // smartctl names the controller (`nvme0`), `/dev` has the namespace (`nvme0n1`).
  let nvme = [block.clone(), sys.join("class/nvme").join(name)];
  let (protocol, serial) = if name.as_encoded_bytes().starts_with(b"nvme") {
    let serials = nvme.iter().map(|device| device.join("serial"));
    ("NVMe", serials.flat_map(fs::read_to_string).next())
  } else if fs::read_to_string(block.join("vendor")).is_ok_and(|v| v.trim() == "ATA") {
    // A SCSI page: a header of four bytes, then the number.
    let page = fs::read(block.join("vpd_pg80")).ok();
    let serial = page.and_then(|page| String::from_utf8(page.get(4..)?.to_vec()).ok());
    ("ATA", serial)
  } else {
    return;
  };
  let serial = serial.map(|serial| serial.trim().to_owned());
  drive.serial_number = serial.filter(|serial| !serial.is_empty());
  drive.protocol = Some(protocol.to_owned());
}

/// Asks `run_smartctl` (`smartctl <args>`) to scan for disks and, when the
/// scan finds none it can read, tries the whole disks named under `dev`.
fn get_smart_info_with_guidance_at(
  dev: &Path,
  run_smartctl: &impl Fn(&[&str]) -> Result<Output, String>,
) -> SmartInfoCollectionOutcome {
  let scan_error = match smartctl::collect_smart_info_from_scan_with(run_smartctl) {
    Ok(reading) => return reading.into_outcome(),
    Err(error) => error,
  };
  let devices = linux_device_candidates(dev);
  if devices.is_empty() {
    return smartctl::failed_outcome(scan_error, devices);
  }
  match smartctl::collect_smart_info_from_devices_with(&devices, run_smartctl) {
    Ok(reading) => reading.into_outcome(),
    Err(fallback_error) => {
      let detail = format!(
        "Failed to collect SMART info from smartctl scan ({scan_error}) and Linux device candidates ({fallback_error})"
      );
      smartctl::failed_outcome(detail, devices)
    }
  }
}

fn linux_device_candidates(dev: &Path) -> Vec<SmartctlDevice> {
  let mut devices = fs::read_dir(dev)
    .map(|entries| {
      entries
        .flatten()
        .filter_map(|entry| {
          let name = entry.file_name();
          let name = name.to_string_lossy();
          let device_type = linux_smartctl_device_type(&name)?;
          Some(SmartctlDevice::new(
            dev.join(name.as_ref()).to_string_lossy(),
            device_type.map(ToOwned::to_owned),
          ))
        })
        .collect::<Vec<_>>()
    })
    .unwrap_or_default();

  devices.sort_by(|a, b| a.name.cmp(&b.name));
  devices.dedup_by(|a, b| a.name == b.name);
  devices
}

fn linux_smartctl_device_type(device_name: &str) -> Option<Option<&'static str>> {
  if is_ata_block_device(device_name) {
    Some(None)
  } else if is_nvme_namespace(device_name) {
    Some(Some("nvme"))
  } else {
    None
  }
}

/// A whole SCSI/SATA disk (`sda`, `sdz`, `sdaa`), legacy IDE disk (`hda`)
/// or MMC device (`mmcblk0`, `mmcblk12`), never one of its partitions.
fn is_ata_block_device(device_name: &str) -> bool {
  let suffix_is = |prefix: &str, valid: fn(&u8) -> bool| {
    device_name
      .strip_prefix(prefix)
      .is_some_and(|suffix| !suffix.is_empty() && suffix.as_bytes().iter().all(valid))
  };
  suffix_is("sd", u8::is_ascii_lowercase)
    || (device_name.len() == 3 && suffix_is("hd", u8::is_ascii_lowercase))
    || suffix_is("mmcblk", u8::is_ascii_digit)
}

fn is_nvme_namespace(device_name: &str) -> bool {
  let Some(rest) = device_name.strip_prefix("nvme") else {
    return false;
  };
  let Some((controller, namespace)) = rest.split_once('n') else {
    return false;
  };

  !controller.is_empty()
    && !namespace.is_empty()
    && controller.chars().all(|c| c.is_ascii_digit())
    && namespace.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::models::ExternalComponentReasonKind;
  use crate::settings::StorageHealthIdentitySettings;
  use crate::storage_health::{storage_device_id, unread_drive_ids};
  use std::cell::RefCell;
  use std::os::unix::process::ExitStatusExt;
  use std::process::ExitStatus;

  // Real `smartctl -j` output of smartctl 7.5 r5714, Windows build
  // x86_64-w64-mingw32-w11-b26300, captured on 2026-12-12 on a desktop with
  // a Kingston NV2 2 TB and a Samsung 980 1 TB NVMe SSD. Serial numbers and
  // EUI-64 extension ids are zeroed; nothing else is edited. The JSON layout
  // is the one smartctl prints on Linux; the Windows build names the disks
  // `/dev/sda` and `/dev/sdb`.
  /// `--scan-open -j`
  const SCAN_OPEN: &str = include_str!("testdata/smartctl-7.5-win-scan-open.json");
  /// `--scan-open -j -d sat`: the machine has no SATA disk, so no devices.
  const SCAN_OPEN_NONE: &str =
    include_str!("testdata/smartctl-7.5-win-scan-open-sat-none.json");
  /// `-a -j -d nvme /dev/sda`
  const KINGSTON_NV2: &str =
    include_str!("testdata/smartctl-7.5-win-nvme-kingston-snv2s2000g.json");
  /// `-a -j -d nvme /dev/sdb`
  const SAMSUNG_980: &str =
    include_str!("testdata/smartctl-7.5-win-nvme-samsung-980.json");
  /// `-a -j /dev/sdz`, a disk the machine does not have.
  const UNABLE_TO_DETECT: &str =
    include_str!("testdata/smartctl-7.5-win-unable-to-detect-type.json");
  /// Not a capture: how smartctl answers a user who may not open the disk.
  const OPEN_DENIED: &str = r#"{"smartctl":{"exit_status":2,"messages":[{"string":
    "Smartctl open device: /dev/sdb failed: Permission denied","severity":"error"}]}}"#;

  /// The process result smartctl gave with `json`: its exit status is the
  /// `smartctl.exit_status` the JSON records.
  fn smartctl_output(json: &str) -> Output {
    let value: serde_json::Value = serde_json::from_str(json).unwrap();
    let exit_status = value["smartctl"]["exit_status"].as_i64().unwrap();
    Output {
      status: ExitStatus::from_raw(i32::try_from(exit_status).unwrap() << 8),
      stdout: json.as_bytes().to_vec(),
      stderr: Vec::new(),
    }
  }

  /// A `smartctl` that answers each argument line with `answer` and records
  /// the lines it was asked.
  fn fake_smartctl<'a>(
    calls: &'a RefCell<Vec<String>>,
    answer: impl Fn(&str) -> &'static str + 'a,
  ) -> impl Fn(&[&str]) -> Result<Output, String> + 'a {
    move |args| {
      let line = args.join(" ");
      let json = answer(&line);
      calls.borrow_mut().push(line);
      Ok(smartctl_output(json))
    }
  }

  /// A `/dev` holding an entry for each of `names`.
  fn dev_with(names: &[&str]) -> tempfile::TempDir {
    let dev = tempfile::tempdir().unwrap();
    for name in names {
      fs::write(dev.path().join(name), "").unwrap();
    }
    dev
  }

  fn read_line(dev: &Path, name: &str) -> String {
    format!("-a -j {}", dev.join(name).display())
  }

  fn model_names(outcome: &SmartInfoCollectionOutcome) -> Vec<&str> {
    outcome
      .disks
      .as_ref()
      .unwrap()
      .iter()
      .map(|disk| disk.model_name.as_deref().unwrap())
      .collect()
  }

  #[test]
  fn the_scan_finds_the_disks_without_reading_dev() {
    let dev = dev_with(&["sda", "nvme0n1"]);
    let calls = RefCell::new(Vec::new());
    let smartctl = fake_smartctl(&calls, |line| match line {
      "--scan-open -j" => SCAN_OPEN,
      "-a -j -d nvme /dev/sda" => KINGSTON_NV2,
      "-a -j -d nvme /dev/sdb" => SAMSUNG_980,
      other => panic!("unexpected `smartctl {other}`"),
    });

    let outcome = get_smart_info_with_guidance_at(dev.path(), &smartctl);

    assert_eq!(
      model_names(&outcome),
      ["KINGSTON SNV2S2000G", "Samsung SSD 980 1TB"]
    );
    assert!(outcome.guidance_candidates.is_empty());
    assert_eq!(calls.borrow().len(), 3);
  }

  // #3019: `sdaa` and `mmcblk10` are whole disks; partitions, loop devices,
  // optical drives and RAID arrays are not.
  #[test]
  fn without_scan_results_only_the_whole_disks_under_dev_are_read() {
    let dev = dev_with(&[
      "sda",
      "sda1",
      "sdz",
      "sdaa",
      "sdaa1",
      "hda",
      "nvme0",
      "nvme0n1",
      "nvme0n1p1",
      "mmcblk0",
      "mmcblk0p1",
      "mmcblk0boot0",
      "mmcblk10",
      "loop0",
      "sr0",
      "md0",
    ]);
    let nvme_line = format!("-a -j -d nvme {}", dev.path().join("nvme0n1").display());
    let calls = RefCell::new(Vec::new());
    let smartctl = fake_smartctl(&calls, |line| {
      if line == "--scan-open -j" {
        SCAN_OPEN_NONE
      } else if line == nvme_line {
        KINGSTON_NV2
      } else {
        UNABLE_TO_DETECT
      }
    });

    let outcome = get_smart_info_with_guidance_at(dev.path(), &smartctl);

    assert_eq!(
      *calls.borrow(),
      [
        "--scan-open -j".to_string(),
        read_line(dev.path(), "hda"),
        read_line(dev.path(), "mmcblk0"),
        read_line(dev.path(), "mmcblk10"),
        nvme_line.clone(),
        read_line(dev.path(), "sda"),
        read_line(dev.path(), "sdaa"),
        read_line(dev.path(), "sdz"),
      ]
    );
    // A disk behind a RAID controller has no name of its own under `/dev`.
    assert!(outcome.is_partial);
    // smartctl answers with JSON for a disk that it cannot read too.
    assert_eq!(model_names(&outcome), ["KINGSTON SNV2S2000G"]);
    let unread = ["hda", "mmcblk0", "mmcblk10", "sda", "sdaa", "sdz"]
      .map(|name| UnreadDrive::named(dev.path().join(name).display().to_string()));
    assert_eq!(outcome.unread_drives, unread);
    let [candidate] = outcome.guidance_candidates.as_slice() else {
      panic!("expected one guidance candidate");
    };
    assert_eq!(candidate.affected_device_count, Some(6));
  }

  #[test]
  fn without_scan_results_or_disks_under_dev_the_scan_error_is_reported() {
    let dev = dev_with(&["sda1", "loop0"]);
    let calls = RefCell::new(Vec::new());
    let smartctl = fake_smartctl(&calls, |_| SCAN_OPEN_NONE);

    let outcome = get_smart_info_with_guidance_at(dev.path(), &smartctl);

    let detail = "Failed to collect SMART info: no devices found";
    assert_eq!(outcome.disks, Err(detail.to_string()));
    let [candidate] = outcome.guidance_candidates.as_slice() else {
      panic!("expected one guidance candidate");
    };
    assert_eq!(candidate.diagnostic_detail.as_deref(), Some(detail));
    assert_eq!(candidate.reason_kind, ExternalComponentReasonKind::Failed);
    assert_eq!(*calls.borrow(), ["--scan-open -j"]);
  }

  #[test]
  fn a_missing_smartctl_is_reported_as_missing() {
    let dev = dev_with(&["sda"]);
    let smartctl = |_: &[&str]| -> Result<Output, String> {
      Err(
        "Failed to execute smartctl: No such file or directory (os error 2)".to_string(),
      )
    };

    let outcome = get_smart_info_with_guidance_at(dev.path(), &smartctl);

    let missing = "Failed to execute smartctl: No such file or directory (os error 2)";
    let error = format!(
      "Failed to collect SMART info from smartctl scan ({missing}) and Linux device candidates (Failed to collect SMART info: {}: {missing})",
      dev.path().join("sda").display()
    );
    assert_eq!(outcome.disks, Err(error.clone()));
    let [candidate] = outcome.guidance_candidates.as_slice() else {
      panic!("expected one guidance candidate");
    };
    assert_eq!(candidate.reason_kind, ExternalComponentReasonKind::Missing);
    assert_eq!(candidate.diagnostic_detail, Some(error));
    let disk = dev.path().join("sda").display().to_string();
    assert_eq!(outcome.unread_drives, [UnreadDrive::named(disk)]);
  }

  #[test]
  fn an_unread_disk_is_the_one_that_smartctl_read_before() {
    let sys = tempfile::tempdir().unwrap();
    for (path, content) in [
      ("block/sda/device/vendor", "ATA     \n"),
      (
        "block/sda/device/vpd_pg80",
        "\0\u{1}\0\u{14}      S3Z9NB0K123456",
      ),
      ("block/sdb/device/vendor", "Adapter \n"),
      ("block/sdb/device/vpd_pg80", "\0\u{1}\0\u{4}ABCD"),
      ("block/nvme0n1/device/serial", "S64DNF0R000001      \n"),
      ("class/nvme/nvme0/serial", "S64DNF0R000001      \n"),
    ] {
      let path = sys.path().join(path);
      fs::create_dir_all(path.parent().unwrap()).unwrap();
      fs::write(path, content).unwrap();
    }
    let mut identity = StorageHealthIdentitySettings::default();
    identity.ensure_hash_key().unwrap();
    let key = identity.hash_key_bytes().unwrap();
    let ids = |name: &str| {
      let mut drive = UnreadDrive::named(name);
      identify(&mut drive, sys.path());
      unread_drive_ids(&drive, &key)
    };
    let recorded = |protocol: &str, serial: &str| {
      let mut disk = get_smart_info_with_guidance_at(sys.path(), &|args| {
        Ok(smartctl_output(match args {
          ["--scan-open", "-j"] => SCAN_OPEN,
          _ => KINGSTON_NV2,
        }))
      })
      .disks
      .unwrap()
      .remove(0);
      disk.protocol = Some(protocol.to_owned());
      disk.serial_number = Some(serial.to_owned());
      storage_device_id(&disk, &key)
    };

    assert_eq!(ids("/dev/sda")[0], recorded("ATA", "S3Z9NB0K123456"));
    assert_eq!(ids("/dev/nvme0")[0], recorded("NVMe", "S64DNF0R000001"));
    assert_eq!(ids("/dev/nvme0n1"), ids("/dev/nvme0"));
    assert!(ids("/dev/sdb").is_empty());
    assert!(ids("/dev/sdc").is_empty());
  }

  #[test]
  fn a_disk_that_smartctl_may_not_read_is_named_beside_the_others() {
    let dev = dev_with(&[]);
    let smartctl = |args: &[&str]| match args.join(" ").as_str() {
      "--scan-open -j" => Ok(smartctl_output(SCAN_OPEN)),
      "-a -j -d nvme /dev/sda" => Ok(smartctl_output(KINGSTON_NV2)),
      _ => Ok(smartctl_output(OPEN_DENIED)),
    };

    let outcome = get_smart_info_with_guidance_at(dev.path(), &smartctl);

    assert_eq!(model_names(&outcome), ["KINGSTON SNV2S2000G"]);
    assert_eq!(outcome.unread_drives, [UnreadDrive::named("/dev/sdb")]);
    let [candidate] = outcome.guidance_candidates.as_slice() else {
      panic!("expected one guidance candidate");
    };
    assert_eq!(
      candidate.reason_kind,
      ExternalComponentReasonKind::Permission
    );
    assert_eq!(candidate.affected_device_count, Some(1));
  }

  #[test]
  fn a_scan_that_reports_an_error_beside_its_disks_is_partial() {
    let dev = dev_with(&[]);
    for exit_status in [0, 1] {
      let smartctl = |args: &[&str]| {
        let mut output = smartctl_output(KINGSTON_NV2);
        if args == ["--scan-open", "-j"] {
          output = smartctl_output(SCAN_OPEN);
          output.status = ExitStatus::from_raw(exit_status << 8);
        }
        Ok(output)
      };
      let outcome = get_smart_info_with_guidance_at(dev.path(), &smartctl);
      assert!(!model_names(&outcome).is_empty());
      assert_eq!(outcome.is_partial, exit_status != 0);
    }
  }

  #[test]
  fn when_no_disk_may_be_read_the_check_fails_for_want_of_permission() {
    let dev = dev_with(&["sda"]);
    let calls = RefCell::new(Vec::new());
    let smartctl = fake_smartctl(&calls, |line| match line {
      "--scan-open -j" => SCAN_OPEN,
      _ => OPEN_DENIED,
    });

    let outcome = get_smart_info_with_guidance_at(dev.path(), &smartctl);

    assert!(outcome.disks.is_err());
    let disk = dev.path().join("sda").display().to_string();
    assert_eq!(outcome.unread_drives, [UnreadDrive::named(disk)]);
    let [candidate] = outcome.guidance_candidates.as_slice() else {
      panic!("expected one guidance candidate");
    };
    assert_eq!(
      candidate.reason_kind,
      ExternalComponentReasonKind::Permission
    );
  }

  #[test]
  fn detects_linux_block_devices() {
    assert!(is_ata_block_device("sda"));
    assert!(is_ata_block_device("hdb"));
    assert!(is_ata_block_device("mmcblk0"));
    assert!(!is_ata_block_device("sda1"));
    assert!(!is_ata_block_device("loop0"));
    assert!(is_ata_block_device("sdaa"));
    assert!(is_ata_block_device("mmcblk10"));
    assert!(!is_ata_block_device("sdaa1"));
    assert!(!is_ata_block_device("mmcblk0p1"));
    assert!(!is_ata_block_device("mmcblk0boot0"));
    assert!(!is_ata_block_device("sd"));
    // Three-letter names that are not IDE disks: an optical drive and a
    // software RAID array.
    assert!(!is_ata_block_device("sr0"));
    assert!(!is_ata_block_device("md0"));
  }

  #[test]
  fn smartctl_device_type_follows_the_device_kind() {
    // Without `-d`, smartctl detects the ATA or SCSI type itself; an NVMe
    // namespace gets `-d nvme`.
    assert_eq!(linux_smartctl_device_type("sda"), Some(None));
    assert_eq!(linux_smartctl_device_type("nvme0n1"), Some(Some("nvme")));
    assert_eq!(linux_smartctl_device_type("sda1"), None);
    assert_eq!(linux_smartctl_device_type("nvme0"), None);
  }

  #[test]
  fn detects_nvme_namespaces() {
    assert!(is_nvme_namespace("nvme0n1"));
    assert!(is_nvme_namespace("nvme12n3"));
    assert!(!is_nvme_namespace("nvme0"));
    assert!(!is_nvme_namespace("nvme0n1p1"));
  }

  // ── the Dell Inspiron 5405 capture: one NVMe disk ──

  #[test]
  fn a_captured_laptop_reports_its_nvme_disk_from_the_scan() {
    use crate::providers::linux::captured::{Capture, DELL_INSPIRON_5405};

    let capture = Capture::load(DELL_INSPIRON_5405);
    let calls = RefCell::new(Vec::new());
    let smartctl = |args: &[&str]| {
      calls.borrow_mut().push(args.join(" "));
      let argv: Vec<&str> = std::iter::once("smartctl")
        .chain(args.iter().copied())
        .collect();
      capture
        .stdout(&argv)
        .map(|json| smartctl_output(&json))
        .ok_or_else(|| format!("no captured `{}`", argv.join(" ")))
    };

    let outcome = get_smart_info_with_guidance_at(&capture.dev(), &smartctl);

    assert_eq!(model_names(&outcome), ["BC511 NVMe SK hynix 256GB"]);
    assert!(outcome.guidance_candidates.is_empty());
    assert_eq!(
      *calls.borrow(),
      ["--scan-open -j", "-a -j -d nvme /dev/nvme0"]
    );
  }

  #[test]
  fn the_captured_dev_names_yield_the_nvme_namespace_alone() {
    use crate::providers::linux::captured::{Capture, DELL_INSPIRON_5405};

    let capture = Capture::load(DELL_INSPIRON_5405);
    let dev = capture.dev();

    let candidates: Vec<_> = linux_device_candidates(&dev)
      .into_iter()
      .map(|device| (device.name, device.device_type))
      .collect();

    assert_eq!(
      candidates,
      [(read_name(&dev, "nvme0n1"), Some("nvme".to_string()))]
    );
  }

  fn read_name(dev: &Path, name: &str) -> String {
    dev.join(name).to_string_lossy().into_owned()
  }
}
