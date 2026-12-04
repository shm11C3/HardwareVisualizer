use std::time::Duration;

use super::super::client::{
  ACCESS_ISABUS_MUTEX, NamedMutex, PawnIoClient, PawnIoDiscovery, PawnIoModule,
};
use super::access::{chip_id, is_absent_id, should_withhold_ite_exit, slot_ports};
use super::motherboard::{
  ConfigurationSequence, LpcIoOps, OwedCleanup, process_rediscovery, run_owed_cleanup,
};
use crate::models::hardware::{
  PawnIoRuntimeDiagnostics, SuperIoChipIdAttempt, SuperIoChipIdDiagnostics,
  SuperIoChipIdSlotProbe, SuperIoVendor,
};

const ISABUS_MUTEX_TIMEOUT: Duration = Duration::from_millis(50);
const CHIP_ID_HIGH_REGISTER: u8 = 0x20;
const CHIP_ID_LOW_REGISTER: u8 = 0x21;

/// Read raw Super I/O chip-id registers through PawnIO's `LpcIO` module.
///
/// This diagnostic intentionally stops at chip-id discovery. It does not read
/// hardware-monitor registers, fan counters, voltages, or temperature sensors.
/// Writes are limited to configuration-mode enter/exit key sequences and the
/// ITE documented exit register, matching `docs/specs/sensors/superio-access.md`
/// revision 4. On slot 1 the ITE exit is withheld for the chip IDs of that
/// spec's "Slot-1 ITE exit withhold rule" and reported as skipped.
pub fn read_super_io_chip_id_diagnostics() -> SuperIoChipIdDiagnostics {
  let (client, discovery) = match PawnIoClient::open(PawnIoModule::LpcIo) {
    Ok((client, discovery)) => (client, discovery),
    Err(error) => {
      return SuperIoChipIdDiagnostics {
        platform_supported: true,
        pawnio: Some(map_pawnio_discovery(&error.discovery)),
        slots: Vec::new(),
        error: Some(error.reason),
      };
    }
  };

  let pawnio = map_pawnio_discovery(&discovery);
  let _mutex = match NamedMutex::acquire(ACCESS_ISABUS_MUTEX, ISABUS_MUTEX_TIMEOUT) {
    Ok(mutex) => mutex,
    Err(reason) => {
      return SuperIoChipIdDiagnostics {
        platform_supported: true,
        pawnio: Some(pawnio),
        slots: Vec::new(),
        error: Some(reason.to_string()),
      };
    }
  };

  let rediscovery = process_rediscovery();
  let mut owed = rediscovery.lock_owed_cleanup();
  let (slots, error) = probe_slots_with_owed(&client, &mut owed);

  SuperIoChipIdDiagnostics {
    platform_supported: true,
    pawnio: Some(pawnio),
    slots,
    error,
  }
}

/// Drain any owed configuration-mode cleanup before probing both slots, and
/// record new owed cleanup if an entry or exit write fails. This coordinates
/// with the motherboard sampler's `OwedCleanup` without touching its
/// rediscovery cadence (`superio-access.md` rev 5).
fn probe_slots_with_owed(
  client: &impl LpcIoOps,
  owed: &mut OwedCleanup,
) -> (Vec<SuperIoChipIdSlotProbe>, Option<String>) {
  if let Err(error) = run_owed_cleanup(client, owed) {
    return (Vec::new(), Some(error.to_string()));
  }
  (
    vec![
      probe_slot_with_owed(client, 0, owed),
      probe_slot_with_owed(client, 1, owed),
    ],
    None,
  )
}

#[cfg(test)]
fn probe_slot(client: &impl LpcIoOps, slot: u8) -> SuperIoChipIdSlotProbe {
  probe_slot_with_owed(client, slot, &mut OwedCleanup::default())
}

fn probe_slot_with_owed(
  client: &impl LpcIoOps,
  slot: u8,
  owed: &mut OwedCleanup,
) -> SuperIoChipIdSlotProbe {
  let Some((index_port, data_port)) = slot_ports(slot) else {
    return SuperIoChipIdSlotProbe {
      slot,
      index_port: 0,
      data_port: 0,
      attempts: Vec::new(),
      error: Some(format!("unsupported Super I/O LpcIO slot {slot}")),
    };
  };
  let mut probe = SuperIoChipIdSlotProbe {
    slot,
    index_port,
    data_port,
    attempts: Vec::new(),
    error: None,
  };

  if let Err(reason) = client.select_lpc_slot(slot as u64) {
    probe.error = Some(reason);
    return probe;
  }

  probe
    .attempts
    .push(probe_nuvoton(client, slot, index_port, owed));
  // Do not start an ITE probe on the same slot while a Nuvoton entry or exit
  // left configuration-mode cleanup unresolved (`superio-access.md` rev 5).
  if owed.owed(slot).is_none() {
    probe
      .attempts
      .push(probe_ite(client, slot, index_port, owed));
  }
  probe
}

fn probe_nuvoton(
  client: &impl LpcIoOps,
  slot: u8,
  index_port: u16,
  owed: &mut OwedCleanup,
) -> SuperIoChipIdAttempt {
  let entered = enter_nuvoton(client, index_port);
  let result = match entered {
    Ok(()) => read_chip_id(client),
    Err(error) => {
      owed.record(slot, ConfigurationSequence::NuvotonLineage);
      // Without a chip ID on slot 1, avoid writing 0xAA blindly; owed cleanup
      // will read 0x20/0x21 first before deciding whether to exit.
      let exit_error = if slot == 1 {
        None
      } else {
        exit_nuvoton(client, index_port).err()
      };
      return attempt_from_result(SuperIoVendor::Nuvoton, Err(error), exit_error, false);
    }
  };
  let exit_error = exit_nuvoton(client, index_port).err();
  if exit_error.is_some() {
    owed.record(slot, ConfigurationSequence::NuvotonLineage);
  }
  attempt_from_result(SuperIoVendor::Nuvoton, result, exit_error, false)
}

fn probe_ite(
  client: &impl LpcIoOps,
  slot: u8,
  index_port: u16,
  owed: &mut OwedCleanup,
) -> SuperIoChipIdAttempt {
  let entered = enter_ite(client, slot, index_port);
  let result = match entered {
    Ok(()) => read_chip_id(client),
    Err(error) => {
      owed.record(slot, ConfigurationSequence::Ite);
      // Without a chip ID on slot 1, do not issue CR02=0x02 blindly.
      let exit_error = if slot == 1 {
        None
      } else {
        exit_ite(client).err()
      };
      return attempt_from_result(SuperIoVendor::Ite, Err(error), exit_error, false);
    }
  };
  let exit_skipped = matches!(
    result,
    Ok((id_high, id_low)) if should_withhold_ite_exit(slot, chip_id(id_high, id_low))
  );
  let exit_error = if exit_skipped {
    None
  } else {
    let err = exit_ite(client).err();
    if err.is_some() {
      owed.record(slot, ConfigurationSequence::Ite);
    }
    err
  };
  attempt_from_result(SuperIoVendor::Ite, result, exit_error, exit_skipped)
}

fn enter_nuvoton(client: &impl LpcIoOps, index_port: u16) -> Result<(), String> {
  client.pio_outb(index_port, 0x87)?;
  client.pio_outb(index_port, 0x87)
}

fn exit_nuvoton(client: &impl LpcIoOps, index_port: u16) -> Result<(), String> {
  client.pio_outb(index_port, 0xAA)
}

fn enter_ite(client: &impl LpcIoOps, slot: u8, index_port: u16) -> Result<(), String> {
  let fourth_key = if slot == 0 { 0x55 } else { 0xAA };
  for key in [0x87, 0x01, 0x55, fourth_key] {
    client.pio_outb(index_port, key)?;
  }
  Ok(())
}

fn exit_ite(client: &impl LpcIoOps) -> Result<(), String> {
  client.superio_outb(0x02, 0x02)
}

fn read_chip_id(client: &impl LpcIoOps) -> Result<(u8, u8), String> {
  let high = client.superio_inb(CHIP_ID_HIGH_REGISTER)?;
  let low = client.superio_inb(CHIP_ID_LOW_REGISTER)?;
  Ok((high, low))
}

fn attempt_from_result(
  vendor: SuperIoVendor,
  result: Result<(u8, u8), String>,
  exit_error: Option<String>,
  exit_skipped: bool,
) -> SuperIoChipIdAttempt {
  match result {
    Ok((id_high, id_low)) => {
      let absent = is_absent_id(id_high, id_low);
      SuperIoChipIdAttempt {
        vendor,
        id_high: Some(id_high),
        id_low: Some(id_low),
        chip_id: (!absent).then_some(chip_id(id_high, id_low)),
        absent,
        error: None,
        exit_error,
        exit_skipped,
      }
    }
    Err(error) => SuperIoChipIdAttempt {
      vendor,
      id_high: None,
      id_low: None,
      chip_id: None,
      absent: false,
      error: Some(error),
      exit_error,
      exit_skipped,
    },
  }
}

fn map_pawnio_discovery(discovery: &PawnIoDiscovery) -> PawnIoRuntimeDiagnostics {
  PawnIoRuntimeDiagnostics {
    install_location: discovery
      .install_location
      .as_ref()
      .map(|p| p.display().to_string()),
    dll_path: discovery.dll_path.as_ref().map(|p| p.display().to_string()),
    module_path: discovery
      .module_path
      .as_ref()
      .map(|p| p.display().to_string()),
    pawnio_available: discovery.pawnio_available,
    library_loadable: discovery.library_loadable,
    driver_openable: discovery.driver_openable,
    module_loadable: discovery.module_loadable,
    version: discovery.version,
    fallback_reason: discovery.fallback_reason.clone(),
  }
}

#[cfg(test)]
mod tests {
  use std::cell::{Cell, RefCell};

  use super::*;

  /// Chip-id fake: every slot answers with the same raw bytes, and every
  /// configuration-register write is recorded.
  struct FakeChipIdLpcIo {
    chip_id: u16,
    superio_writes: RefCell<Vec<(u8, u8)>>,
    pio_writes: RefCell<Vec<(u16, u8)>>,
    selected_slots: RefCell<Vec<u64>>,
    selected_slot: Cell<Option<u64>>,
    fail_nuvoton_exit: Cell<bool>,
    fail_ite_exit: Cell<bool>,
  }

  impl FakeChipIdLpcIo {
    fn with_chip_id(chip_id: u16) -> Self {
      Self {
        chip_id,
        superio_writes: RefCell::new(Vec::new()),
        pio_writes: RefCell::new(Vec::new()),
        selected_slots: RefCell::new(Vec::new()),
        selected_slot: Cell::new(None),
        fail_nuvoton_exit: Cell::new(false),
        fail_ite_exit: Cell::new(false),
      }
    }

    fn exit_writes(&self) -> usize {
      self
        .superio_writes
        .borrow()
        .iter()
        .filter(|(register, _)| *register == 0x02)
        .count()
    }
  }

  impl LpcIoOps for FakeChipIdLpcIo {
    fn select_lpc_slot(&self, slot: u64) -> Result<(), String> {
      self.selected_slot.set(Some(slot));
      self.selected_slots.borrow_mut().push(slot);
      Ok(())
    }

    fn find_lpc_bars(&self) -> Result<(), String> {
      Err("chip-id diagnostic must not discover BARs".to_string())
    }

    fn pio_inb(&self, port: u16) -> Result<u8, String> {
      Err(format!(
        "chip-id diagnostic must not read port 0x{port:04X}"
      ))
    }

    fn pio_outb(&self, port: u16, value: u8) -> Result<(), String> {
      let expected = match self.selected_slot.get() {
        Some(0) => 0x2E,
        Some(1) => 0x4E,
        _ => return Err("no slot selected".to_string()),
      };
      if port != expected {
        return Err(format!("unexpected index port 0x{port:04X}"));
      }
      self.pio_writes.borrow_mut().push((port, value));
      if value == 0xAA && self.fail_nuvoton_exit.get() {
        return Err("simulated nuvoton exit failure".to_string());
      }
      Ok(())
    }

    fn superio_inb(&self, register: u8) -> Result<u8, String> {
      match register {
        0x20 => Ok((self.chip_id >> 8) as u8),
        0x21 => Ok(self.chip_id as u8),
        _ => Err(format!("unexpected config read 0x{register:02X}")),
      }
    }

    fn superio_outb(&self, register: u8, value: u8) -> Result<(), String> {
      self.superio_writes.borrow_mut().push((register, value));
      if (register, value) == (0x02, 0x02) && self.fail_ite_exit.get() {
        return Err("simulated ITE exit failure".to_string());
      }
      Ok(())
    }
  }

  fn ite_attempt(probe: &SuperIoChipIdSlotProbe) -> &SuperIoChipIdAttempt {
    probe
      .attempts
      .iter()
      .find(|attempt| attempt.vendor == SuperIoVendor::Ite)
      .expect("ITE attempt")
  }

  #[test]
  fn slot_one_hazard_id_withholds_the_ite_exit_and_reports_it_skipped() {
    for id in [0x8733, 0x8790, 0x8695, 0x8883] {
      let client = FakeChipIdLpcIo::with_chip_id(id);

      let probe = probe_slot(&client, 1);

      assert_eq!(client.exit_writes(), 0, "id 0x{id:04X}");
      let attempt = ite_attempt(&probe);
      assert!(attempt.exit_skipped);
      assert_eq!(attempt.exit_error, None);
      assert_eq!(attempt.error, None);
      assert_eq!(attempt.id_high, Some((id >> 8) as u8));
      assert_eq!(attempt.id_low, Some(id as u8));
      assert_eq!(attempt.chip_id, Some(id));
      assert!(!attempt.absent);
    }
  }

  #[test]
  fn slot_one_non_hazard_ite_id_still_issues_the_exit() {
    let client = FakeChipIdLpcIo::with_chip_id(0x8728);

    let probe = probe_slot(&client, 1);

    assert_eq!(*client.superio_writes.borrow(), vec![(0x02, 0x02)]);
    let attempt = ite_attempt(&probe);
    assert!(!attempt.exit_skipped);
    assert_eq!(attempt.exit_error, None);
  }

  #[test]
  fn slot_zero_hazard_id_still_issues_the_exit() {
    let client = FakeChipIdLpcIo::with_chip_id(0x8733);

    let probe = probe_slot(&client, 0);

    assert_eq!(*client.superio_writes.borrow(), vec![(0x02, 0x02)]);
    assert!(!ite_attempt(&probe).exit_skipped);
  }

  #[test]
  fn nuvoton_attempt_never_reports_a_skipped_exit() {
    let client = FakeChipIdLpcIo::with_chip_id(0x8733);

    let probe = probe_slot(&client, 1);

    let nuvoton = probe
      .attempts
      .iter()
      .find(|attempt| attempt.vendor == SuperIoVendor::Nuvoton)
      .expect("Nuvoton attempt");
    assert!(!nuvoton.exit_skipped);
    assert_eq!(nuvoton.exit_error, None);
  }

  /// `superio-access.md` rev 5 Fixtures: "A Phase 2 diagnostic runs between
  /// two sampling requests while a failure is cached". Its runs are not
  /// discovery attempts: they change neither `n` nor the due time.
  #[test]
  fn diagnostic_runs_leave_the_rediscovery_cadence_unchanged() {
    use super::super::super::client::{ACCESS_ISABUS_MUTEX, MutexError};
    use super::super::motherboard::{
      MotherboardSensorError, process_rediscovery_fingerprint,
      record_process_rediscovery_failure,
    };

    record_process_rediscovery_failure(
      std::time::Instant::now(),
      MotherboardSensorError::from(MutexError::Timeout {
        name: ACCESS_ISABUS_MUTEX,
      }),
    );
    let before = process_rediscovery_fingerprint();

    for slot in [0, 1] {
      let _ = probe_slot(&FakeChipIdLpcIo::with_chip_id(0x8728), slot);
    }

    assert_eq!(process_rediscovery_fingerprint(), before);
  }

  #[test]
  fn diagnostics_drains_owed_cleanup_before_probing_slots() {
    let client = FakeChipIdLpcIo::with_chip_id(0x8728);
    let mut owed = OwedCleanup::default();
    owed.record(1, ConfigurationSequence::NuvotonLineage);

    let (slots, error) = probe_slots_with_owed(&client, &mut owed);

    assert_eq!(error, None);
    assert_eq!(slots.len(), 2);
    assert_eq!(owed.owed(1), None);
    // Cleanup ran on slot 1 before probing slot 0 and slot 1.
    assert_eq!(*client.selected_slots.borrow(), vec![1, 0, 1]);
  }

  #[test]
  fn diagnostics_stops_and_keeps_debt_when_owed_cleanup_fails() {
    let client = FakeChipIdLpcIo::with_chip_id(0x8728);
    client.fail_nuvoton_exit.set(true);
    let mut owed = OwedCleanup::default();
    owed.record(1, ConfigurationSequence::NuvotonLineage);

    let (slots, error) = probe_slots_with_owed(&client, &mut owed);

    assert!(slots.is_empty());
    assert!(
      error
        .as_deref()
        .is_some_and(|text| text.contains("slot 1 configuration cleanup failed"))
    );
    assert_eq!(owed.owed(1), Some(ConfigurationSequence::NuvotonLineage));
    // Slot 0 was never probed while slot 1 cleanup failed.
    assert_eq!(*client.selected_slots.borrow(), vec![1]);
  }

  #[test]
  fn diagnostics_records_owed_cleanup_when_exits_fail() {
    let nuvoton_client = FakeChipIdLpcIo::with_chip_id(0x1234);
    nuvoton_client.fail_nuvoton_exit.set(true);
    let mut nuvoton_owed = OwedCleanup::default();
    let probe = probe_slot_with_owed(&nuvoton_client, 0, &mut nuvoton_owed);
    assert!(probe.attempts[0].exit_error.is_some());
    assert_eq!(
      nuvoton_owed.owed(0),
      Some(ConfigurationSequence::NuvotonLineage)
    );

    let ite_client = FakeChipIdLpcIo::with_chip_id(0x8728);
    ite_client.fail_ite_exit.set(true);
    let mut ite_owed = OwedCleanup::default();
    let probe = probe_slot_with_owed(&ite_client, 0, &mut ite_owed);
    assert!(probe.attempts[1].exit_error.is_some());
    assert_eq!(ite_owed.owed(0), Some(ConfigurationSequence::Ite));
  }

  #[test]
  fn nuvoton_exit_failure_skips_ite_probe_and_preserves_nuvoton_debt() {
    let client = FakeChipIdLpcIo::with_chip_id(0x8728);
    client.fail_nuvoton_exit.set(true);
    client.fail_ite_exit.set(true);
    let mut owed = OwedCleanup::default();

    let probe = probe_slot_with_owed(&client, 0, &mut owed);

    assert_eq!(probe.attempts.len(), 1);
    assert_eq!(probe.attempts[0].vendor, SuperIoVendor::Nuvoton);
    assert!(probe.attempts[0].exit_error.is_some());
    assert_eq!(owed.owed(0), Some(ConfigurationSequence::NuvotonLineage));
    // Direct second record on the same slot must also keep the original debt.
    owed.record(0, ConfigurationSequence::Ite);
    assert_eq!(owed.owed(0), Some(ConfigurationSequence::NuvotonLineage));
  }
}
