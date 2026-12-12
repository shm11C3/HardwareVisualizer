//! `LpcIO` discovery and sampling for the legacy Winbond W83627DHG and the
//! shared W83627DHG-P / W83527HG hardware monitors.
//!
//! Implemented from:
//! - `docs/specs/sensors/superio-winbond-w83627dhg.md` revision 1
//! - `docs/specs/sensors/superio-access.md` revision 5 (configuration keys,
//!   slot mapping, chip-ID reads, absent-ID classification, the slot-1 exit
//!   withhold, owed cleanup, the ISA mutex and the sampling-path rediscovery
//!   cadence)
//! - `docs/specs/sensors/pawnio-interface.md` revision 9 (`LpcIO` contract,
//!   port authorization and mutex conventions)
//! - `docs/specs/sensors/superio-fintek-f71882-f71889.md` revision 2 and
//!   `docs/specs/sensors/superio-nuvoton-nct6775-nct6776-nct610x.md`
//!   revision 2 (the shared procedure: stop at the first passing slot, cache
//!   before releasing the mutex, the unavailable-input rule for label-keyed
//!   consumers)
//!
//! No other external sensor source was used.

use super::super::access::{chip_id, is_absent_id};
#[cfg(test)]
use super::super::access::{should_withhold_ite_exit, slot_ports};
use super::super::nuvoton::fan_speed_status_from_rpm;
use super::super::winbond::{
  HM_BANK_SELECT_REGISTER, HM_BANKED_TEMPERATURE_CONFIGURATION_REGISTER,
  HM_BANKED_TEMPERATURE_HIGH_REGISTER, HM_BANKED_TEMPERATURE_LOW_REGISTER,
  HM_CONFIGURATION_REGISTER, HM_FAN_DIVISOR_SELECTION, HM_OVT_CONFIGURATION_REGISTER,
  HM_SYSTIN_REGISTER, HM_TEMPERATURE_SELECTION_REGISTER,
  HM_TEMPERATURE_SOURCE_SELECT_REGISTER, HM_VBAT_MONITOR_CONTROL, HM_VENDOR_ID_REGISTER,
  WINBOND_BANK_0, WINBOND_CR22_REGISTER, WINBOND_CR23_REGISTER, WINBOND_CR24_REGISTER,
  WINBOND_CR26_REGISTER, WINBOND_CR29_REGISTER, WINBOND_HARDWARE_MONITOR_LDN,
  WINBOND_SYSTIN_LABEL, WinbondBankedTemperature, WinbondConfigurationRouting,
  WinbondFanReading, WinbondFanRegisters, WinbondHmPorts, WinbondHmRegister,
  WinbondOwedBankRestore, WinbondProfile, decode_winbond_9bit_temperature,
  decode_winbond_fan, decode_winbond_systin, is_winbond_banked_temperature_readable,
  is_winbond_fan_routed, is_winbond_hardware_monitor_active,
  is_winbond_hardware_monitor_powered, is_winbond_lockreg_set,
  is_winbond_monitoring_running, is_winbond_systin_interrupt_mode,
  is_winbond_systin_selected, is_winbond_temperature_selected,
  is_winbond_thermal_input_source, is_winbond_vendor_id, winbond_bank_select_value,
  winbond_fan_divisor, winbond_hm_ports, winbond_original_bank_select, winbond_profile,
  winbond_vendor_select_values,
};
#[cfg(test)]
use super::rediscovery::OwedCleanup;
use super::rediscovery::SharedRediscovery;
#[cfg(test)]
use super::{
  CHIP_ID_HIGH_REGISTER, CHIP_ID_LOW_REGISTER, SlotProbe, enter_nuvoton, exit_nuvoton,
};
use super::{
  ChipFailure, HM_BASE_HIGH_REGISTER, HM_BASE_LOW_REGISTER, LDN_ACTIVATION_REGISTER,
  LOGICAL_DEVICE_SELECT_REGISTER, LpcIoOps, MotherboardSensorError, SuperIoBackend,
  SuperIoVendor,
};
#[cfg(test)]
use crate::log_debug;
use crate::log_warn;
use crate::models::{
  FanSpeedStatus, MotherboardFanSpeed, MotherboardSensorSample, MotherboardTemperature,
  SensorSupport,
};

const WINBOND_CONFIGURATION_EXIT_FAILURE_CONTEXT: &str = "Winbond config exit failed";

/// A Winbond chip found on one `LpcIO` slot, cached while the ISA mutex is
/// still held ("Detection" step 8).
#[derive(Debug)]
pub(super) struct DetectedWinbondSlot {
  slot: u8,
  raw_chip_id: u16,
  /// HM base B as read from `CR60`/`CR61`.
  hm_base: u16,
  ports: WinbondHmPorts,
  profile: &'static WinbondProfile,
  /// `CR29` and (DHG) `CR24`; a failed read leaves its fan unavailable.
  routing: WinbondConfigurationRouting,
}

/// Why detection on a matched chip stopped.
enum DiscoveryFailure {
  /// A PawnIO/transport failure; install or permission guidance may apply.
  Transport(String),
  /// A failed HM port access after BAR discovery, including the bank-select
  /// restore. Port authorization can recover, so the sampler retries
  /// detection.
  PortAccess(String),
  /// A gate read successfully through PawnIO failed; no guidance applies.
  HardwareState(String),
}

/// Route a transport failure of one detection step.
fn transport(context: &'static str) -> impl Fn(String) -> DiscoveryFailure {
  move |reason| DiscoveryFailure::Transport(format!("{context}: {reason}"))
}

impl ChipFailure {
  /// Every Winbond row is Experimental.
  fn winbond(profile: &WinbondProfile, detail: impl Into<String>) -> Self {
    Self {
      vendor: SuperIoVendor::Winbond,
      chip_label: profile.chip_label,
      experimental: profile.is_experimental(),
      hardware_state: false,
      requires_rediscovery: false,
      detail: detail.into(),
    }
  }
}

/// Read one HM register: an index-port write followed by one data-port read.
fn read_hm_index(
  client: &impl LpcIoOps,
  ports: WinbondHmPorts,
  index: u8,
) -> Result<u8, String> {
  client.pio_outb(ports.index, index)?;
  client.pio_inb(ports.data)
}

/// Write `0x4E`, the only HM register this module ever writes.
fn write_bank_select(
  client: &impl LpcIoOps,
  ports: WinbondHmPorts,
  value: u8,
) -> Result<(), String> {
  client.pio_outb(ports.index, HM_BANK_SELECT_REGISTER)?;
  client.pio_outb(ports.data, value)
}

/// The owed restore bits for the path at `slot` / `hm_base`, if any.
fn owed_bits(owed: Option<WinbondOwedBankRestore>, slot: u8, hm_base: u16) -> Option<u8> {
  owed
    .filter(|record| record.applies_to(slot, hm_base))
    .map(|record| record.bits)
}

/// The final `0x4E` = O write of a detection or sample transaction. Success
/// clears an owed record of the same slot and base; failure records one.
fn restore_bank_select(
  client: &impl LpcIoOps,
  ports: WinbondHmPorts,
  slot: u8,
  hm_base: u16,
  original: u8,
  owed: &mut Option<WinbondOwedBankRestore>,
) -> Result<(), String> {
  match write_bank_select(client, ports, original) {
    Ok(()) => {
      if owed.is_some_and(|record| record.applies_to(slot, hm_base)) {
        *owed = None;
      }
      Ok(())
    }
    Err(reason) => {
      *owed = Some(WinbondOwedBankRestore::new(slot, hm_base, original));
      Err(format!(
        "bank-select restore of HM 0x4E=0x{original:02X} failed: {reason}"
      ))
    }
  }
}

/// Detection step 6: the vendor ID through the HM ports, with the `0x4E`
/// restore on every path once the first `0x4E` write was issued. The verdict
/// is decided only after the restore.
fn verify_vendor_id(
  client: &impl LpcIoOps,
  slot: u8,
  hm_base: u16,
  ports: WinbondHmPorts,
  owed: &mut Option<WinbondOwedBankRestore>,
) -> Result<(), DiscoveryFailure> {
  let current =
    read_hm_index(client, ports, HM_BANK_SELECT_REGISTER).map_err(|reason| {
      DiscoveryFailure::PortAccess(format!("HM 0x4E read failed: {reason}"))
    })?;
  let original = winbond_original_bank_select(current, owed_bits(*owed, slot, hm_base));
  let (with_hbacs, without_hbacs) = winbond_vendor_select_values(original);
  let vendor = write_bank_select(client, ports, with_hbacs)
    .and_then(|()| read_hm_index(client, ports, HM_VENDOR_ID_REGISTER))
    .and_then(|high| {
      write_bank_select(client, ports, without_hbacs)?;
      Ok((high, read_hm_index(client, ports, HM_VENDOR_ID_REGISTER)?))
    });
  let restore = restore_bank_select(client, ports, slot, hm_base, original, owed);

  match (vendor, restore) {
    (Ok((high, low)), Ok(())) if is_winbond_vendor_id(high, low) => Ok(()),
    (Ok((high, low)), Ok(())) => Err(DiscoveryFailure::HardwareState(format!(
      "unexpected hardware-monitor vendor ID 0x{high:02X}/0x{low:02X} (HM 0x4F)"
    ))),
    (Ok(_), Err(restore)) => Err(DiscoveryFailure::PortAccess(restore)),
    (Err(reason), Ok(())) => Err(DiscoveryFailure::PortAccess(format!(
      "HM vendor ID read failed: {reason}"
    ))),
    (Err(reason), Err(restore)) => Err(DiscoveryFailure::PortAccess(format!(
      "HM vendor ID read failed: {reason}; {restore}"
    ))),
  }
}

/// Detection steps 3-6 for a matched chip, in configuration mode.
fn discover_matched_chip(
  client: &impl LpcIoOps,
  slot: u8,
  raw_chip_id: u16,
  profile: &'static WinbondProfile,
  owed: &mut Option<WinbondOwedBankRestore>,
) -> Result<DetectedWinbondSlot, DiscoveryFailure> {
  let read_global =
    |register, context| client.superio_inb(register).map_err(transport(context));

  // Step 3: LOCKREG, the power gates, then the routing registers. None of
  // them is ever written.
  let cr26 = read_global(WINBOND_CR26_REGISTER, "CR26 read failed")?;
  if is_winbond_lockreg_set(cr26) {
    return Err(DiscoveryFailure::HardwareState(format!(
      "configuration registers are locked (CR26=0x{cr26:02X}, bit 5 LOCKREG set)"
    )));
  }
  let cr22 = read_global(WINBOND_CR22_REGISTER, "CR22 read failed")?;
  let cr23 = read_global(WINBOND_CR23_REGISTER, "CR23 read failed")?;
  if !is_winbond_hardware_monitor_powered(cr22, cr23) {
    return Err(DiscoveryFailure::HardwareState(format!(
      "hardware monitor is powered down (CR22=0x{cr22:02X}, CR23=0x{cr23:02X})"
    )));
  }
  // A failed routing read leaves its fan unavailable while the path stays
  // cached; it does not stop detection.
  let routing = WinbondConfigurationRouting {
    cr29: client.superio_inb(WINBOND_CR29_REGISTER).ok(),
    cr24: if profile.reads_cr24() {
      client.superio_inb(WINBOND_CR24_REGISTER).ok()
    } else {
      None
    },
  };

  // Step 4: LDN B active and the base gate. CR30 and CR60/61 are never
  // written.
  client
    .superio_outb(LOGICAL_DEVICE_SELECT_REGISTER, WINBOND_HARDWARE_MONITOR_LDN)
    .map_err(transport("LDN B selection failed"))?;
  let cr30 = read_global(LDN_ACTIVATION_REGISTER, "CR30 read failed")?;
  if !is_winbond_hardware_monitor_active(cr30) {
    return Err(DiscoveryFailure::HardwareState(format!(
      "hardware monitor logical device is inactive (CR30=0x{cr30:02X})"
    )));
  }
  let base_high = read_global(HM_BASE_HIGH_REGISTER, "CR60 read failed")?;
  let base_low = read_global(HM_BASE_LOW_REGISTER, "CR61 read failed")?;
  let hm_base = u16::from_be_bytes([base_high, base_low]);
  let ports = winbond_hm_ports(hm_base).ok_or_else(|| {
    DiscoveryFailure::HardwareState(format!(
      "unusable hardware-monitor base 0x{hm_base:04X}"
    ))
  })?;

  // Step 5: the last module-state change of the sequence. No slot selection
  // follows it once this slot passes.
  client
    .find_lpc_bars()
    .map_err(transport("LpcIO BAR discovery failed"))?;

  // Step 6.
  verify_vendor_id(client, slot, hm_base, ports, owed)?;

  Ok(DetectedWinbondSlot {
    slot,
    raw_chip_id,
    hm_base,
    ports,
    profile,
    routing,
  })
}

impl DetectedWinbondSlot {
  pub(super) fn exit_failure_error(&self, exit_error: String) -> MotherboardSensorError {
    // The raw ID is always recorded in diagnostics.
    ChipFailure::winbond(
      self.profile,
      format!(
        "{WINBOND_CONFIGURATION_EXIT_FAILURE_CONTEXT}: {exit_error} (raw chip ID 0x{:04X})",
        self.raw_chip_id
      ),
    )
    .into()
  }
}

/// Match the chip ID read in step 2 and run steps 3-6 on a match.
pub(super) fn discover_identified_chip(
  client: &impl LpcIoOps,
  slot: u8,
  id_high: u8,
  id_low: u8,
  owed: &mut Option<WinbondOwedBankRestore>,
) -> Result<Option<DetectedWinbondSlot>, MotherboardSensorError> {
  if is_absent_id(id_high, id_low) {
    return Ok(None);
  }
  let raw_chip_id = chip_id(id_high, id_low);
  let Some(profile) = winbond_profile(raw_chip_id) else {
    return Ok(None);
  };

  discover_matched_chip(client, slot, raw_chip_id, profile, owed)
    .map(Some)
    .map_err(|failure| {
      // The raw ID is always recorded in diagnostics.
      let with_id =
        |reason: String| format!("{reason} (raw chip ID 0x{raw_chip_id:04X})");
      match failure {
        DiscoveryFailure::Transport(reason) => {
          ChipFailure::winbond(profile, with_id(reason)).into()
        }
        DiscoveryFailure::PortAccess(reason) => {
          ChipFailure::winbond(profile, with_id(reason))
            .requiring_rediscovery()
            .into()
        }
        DiscoveryFailure::HardwareState(reason) => {
          ChipFailure::winbond(profile, with_id(reason))
            .hardware_state()
            .into()
        }
      }
    })
}

/// The HM reads and `0x4E` writes of one sample transaction. Every read is
/// checked against the profile's allow-list before any port I/O, and a
/// banked read is refused unless its own bank was written successfully in
/// this transaction.
struct HmTransaction<'a, C: LpcIoOps> {
  client: &'a C,
  ports: WinbondHmPorts,
  profile: &'static WinbondProfile,
  /// O: the `0x4E` value the transaction restores.
  original: u8,
  /// The bank whose select write last succeeded in this transaction.
  selected_bank: Option<u8>,
  /// Whether any `0x4E` write was issued, successful or not.
  wrote_bank_select: bool,
}

impl<'a, C: LpcIoOps> HmTransaction<'a, C> {
  fn read(&self, register: WinbondHmRegister) -> Result<u8, String> {
    if !self.profile.is_allowed_hm_read(register) {
      return Err(format!("refused read of HM register {register:?}"));
    }
    if let WinbondHmRegister::Banked { bank, .. } = register
      && self.selected_bank != Some(bank)
    {
      return Err(format!("bank {bank} is not selected"));
    }
    read_hm_index(self.client, self.ports, register.index())
  }

  fn read_unbanked(&self, index: u8) -> Result<u8, String> {
    self.read(WinbondHmRegister::Unbanked(index))
  }

  /// Write `0x4E` = (O AND `0xF8`) OR bank. A failed write leaves no bank
  /// selected, so no read of that bank follows it.
  fn select_bank(&mut self, bank: u8) -> Result<(), String> {
    if !self.profile.selects_bank(bank) {
      return Err(format!("refused bank-select write for bank {bank}"));
    }
    self.wrote_bank_select = true;
    self.selected_bank = None;
    write_bank_select(
      self.client,
      self.ports,
      winbond_bank_select_value(self.original, bank),
    )?;
    self.selected_bank = Some(bank);
    Ok(())
  }
}

/// Readings and diagnostics of one sample. An unavailable input is omitted
/// and noted; consumers of motherboard readings key them by label, so the
/// others keep their identities.
#[derive(Default)]
struct SampleReadings {
  sample: MotherboardSensorSample,
  partial_failures: Vec<String>,
  had_io_failure: bool,
}

impl SampleReadings {
  fn unavailable(&mut self, reason: String) {
    self.partial_failures.push(reason);
  }

  fn io_failure(&mut self, reason: String) {
    self.had_io_failure = true;
    self.partial_failures.push(reason);
  }

  fn temperature(&mut self, profile: &WinbondProfile, label: &str, temperature: f32) {
    self.sample.temperatures.push(MotherboardTemperature {
      name: label.to_string(),
      temperature,
      source: profile.source_label.to_string(),
    });
  }
}

/// What step 6 of a sample transaction did with `0x4E`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum RestoreOutcome {
  /// Nothing wrote `0x4E` and no restore was owed, so no write was issued.
  NotNeeded,
  Restored,
  /// The restore failed and is owed; the text names the failure.
  Failed(String),
}

/// One sample transaction: its result and its bank-select restore outcome,
/// which the caller reports on both the success and the failure path.
struct SampleTransaction {
  result: Result<(MotherboardSensorSample, Vec<String>), MotherboardSensorError>,
  restore: RestoreOutcome,
}

pub(super) struct ActiveWinbondSensors<C: LpcIoOps> {
  client: C,
  detected: DetectedWinbondSlot,
  /// Whether the current run of partial samples was already logged.
  partial_failure_logged: bool,
  /// Whether the current run of failed bank-select restores was already
  /// logged. Tracked apart from the partial-sample run, so a restore that
  /// starts failing while an input is already missing is still reported.
  restore_failure_logged: bool,
}

impl<C: LpcIoOps> ActiveWinbondSensors<C> {
  pub(super) fn new(client: C, detected: DetectedWinbondSlot) -> Self {
    Self {
      client,
      detected,
      partial_failure_logged: false,
      restore_failure_logged: false,
    }
  }

  #[cfg(test)]
  fn discover_slot(
    client: &C,
    slot: u8,
    owed: &mut OwedCleanup,
  ) -> Result<Option<DetectedWinbondSlot>, MotherboardSensorError> {
    Self::probe_slot(client, slot, owed).into_result()
  }

  /// "Detection" for one slot. The caller holds the ISA mutex across every
  /// slot attempt and caches a returned path before releasing it. Once the
  /// slot is selected, configuration mode is exited with `0xAA` on every
  /// path, including a failed entry key write, except after a slot-1 chip ID
  /// in the withhold set (step 2). A failed entry-key or exit write leaves
  /// the exit unconfirmed, matched or not ("Rediscovery eligibility").
  #[cfg(test)]
  pub(super) fn probe_slot(
    client: &C,
    slot: u8,
    owed: &mut OwedCleanup,
  ) -> SlotProbe<DetectedWinbondSlot> {
    let Some((index_port, _data_port)) = slot_ports(slot) else {
      return SlotProbe::exited(Ok(None));
    };

    if let Err(reason) = client.select_lpc_slot(slot as u64) {
      // Nothing was written to the configuration ports.
      return SlotProbe::exited(Err(reason.into()));
    }
    if let Err(entry_error) = enter_nuvoton(client, index_port) {
      // Best-effort exit; the entry failure stays the primary error.
      let error = MotherboardSensorError::from(entry_error);
      return SlotProbe::unconfirmed(match exit_nuvoton(client, index_port) {
        Ok(()) => error,
        Err(exit_error) => {
          error.with_exit_failure(format!("; exit failed: {exit_error}"))
        }
      });
    }

    let id_bytes = client
      .superio_inb(CHIP_ID_HIGH_REGISTER)
      .and_then(|high| Ok((high, client.superio_inb(CHIP_ID_LOW_REGISTER)?)));
    if let Ok((id_high, id_low)) = id_bytes
      && should_withhold_ite_exit(slot, chip_id(id_high, id_low))
    {
      // Step 2 exception: no exit write of any kind on this slot, and no ID
      // in the set is in this document's table. The withhold is intentional,
      // so it is neither a failure nor owed cleanup.
      log_debug!(
        "winbond_super_io_slot1_exit_withheld",
        "windows::super_io_motherboard::ActiveWinbondSensors::probe_slot",
        Some(format!(
          "configuration exit intentionally skipped on slot {slot} for raw chip ID \
           0x{id_high:02X}{id_low:02X}"
        ))
      );
      return SlotProbe::ExitWithheld;
    }
    let result =
      id_bytes
        .map_err(MotherboardSensorError::from)
        .and_then(|(id_high, id_low)| {
          discover_identified_chip(
            client,
            slot,
            id_high,
            id_low,
            owed.winbond_bank_restore_mut(),
          )
        });
    // Step 7: the exit follows the step 6 restore on every path.
    let exit_result = exit_nuvoton(client, index_port);

    match (result, exit_result) {
      (result, Ok(())) => SlotProbe::exited(result),
      (Ok(Some(detected)), Err(exit_error)) => SlotProbe::unconfirmed(
        // The raw ID is always recorded in diagnostics.
        ChipFailure::winbond(
          detected.profile,
          format!(
            "{WINBOND_CONFIGURATION_EXIT_FAILURE_CONTEXT}: {exit_error} (raw chip ID 0x{:04X})",
            detected.raw_chip_id
          ),
        )
        .into(),
      ),
      (Ok(None), Err(exit_error)) => SlotProbe::unconfirmed(
        format!("{WINBOND_CONFIGURATION_EXIT_FAILURE_CONTEXT}: {exit_error}").into(),
      ),
      (Err(reason), Err(exit_error)) => SlotProbe::unconfirmed(
        reason.with_exit_failure(format!("; exit failed: {exit_error}")),
      ),
    }
  }

  /// How far the detected row identifies its chip.
  pub(super) fn identification(&self) -> crate::models::SuperIoIdentification {
    self.detected.profile.identification()
  }

  /// Both rows read fan inputs.
  pub(super) fn fan_support(&self) -> SensorSupport {
    if self.detected.profile.fans.is_empty() {
      SensorSupport::Unsupported
    } else {
      SensorSupport::Supported
    }
  }

  pub(super) fn diagnostic_summary(&self) -> String {
    let detected = &self.detected;
    let register = |value: Option<u8>| {
      value.map_or_else(|| "unread".to_string(), |value| format!("0x{value:02X}"))
    };
    let mut summary = format!(
      "active chip={} raw_id=0x{:04X} slot={} hm_base=0x{:04X} hm_ports=0x{:04X}/0x{:04X} cr29={}",
      detected.profile.chip_label,
      detected.raw_chip_id,
      detected.slot,
      detected.hm_base,
      detected.ports.index,
      detected.ports.data,
      register(detected.routing.cr29)
    );
    if detected.profile.reads_cr24() {
      summary.push_str(&format!(" cr24={}", register(detected.routing.cr24)));
    }
    summary
  }

  /// One sample under the ISA mutex. A failed acquisition skips the sample
  /// before any port I/O. `rediscovery` carries the owed bank-select restore,
  /// locked only while the ISA mutex is held so the cadence lock is never held
  /// across hardware I/O.
  pub(super) fn sample(
    &mut self,
    backend: &impl SuperIoBackend,
    rediscovery: &SharedRediscovery,
  ) -> Result<MotherboardSensorSample, MotherboardSensorError> {
    let _mutex = backend.acquire_isa_bus()?;
    let transaction = {
      let mut owed = rediscovery.lock_owed_cleanup();
      self.collect_sample_unlocked(owed.winbond_bank_restore_mut())
    };
    self.report_restore(&transaction.restore);
    let (sample, partial_failures) = transaction.result?;
    if partial_failures.is_empty() {
      self.partial_failure_logged = false;
    } else if !self.partial_failure_logged {
      self.partial_failure_logged = true;
      log_warn!(
        "winbond_motherboard_sensor_partial_sample",
        "windows::super_io_motherboard::ActiveWinbondSensors::sample",
        Some(format!(
          "{}: {}",
          self.detected.profile.chip_label,
          partial_failures.join("; ")
        ))
      );
    }
    Ok(sample)
  }

  /// Log the first failed restore of a run; a successful restore ends the
  /// run. A sample that needed no restore leaves the run unchanged.
  fn report_restore(&mut self, restore: &RestoreOutcome) {
    match restore {
      RestoreOutcome::NotNeeded => {}
      RestoreOutcome::Restored => self.restore_failure_logged = false,
      RestoreOutcome::Failed(reason) => {
        if !self.restore_failure_logged {
          self.restore_failure_logged = true;
          log_warn!(
            "winbond_motherboard_sensor_bank_select_restore_failed",
            "windows::super_io_motherboard::ActiveWinbondSensors::sample",
            Some(format!("{}: {reason}", self.detected.profile.chip_label))
          );
        }
      }
    }
  }

  /// "Sampling" through the HM ports only: no configuration entry and no
  /// slot selection. A failed sample keeps the cached path and starts no
  /// detection. The `Vec<String>` carries inputs that are unavailable
  /// without failing the sample, and a failed restore.
  fn collect_sample_unlocked(
    &self,
    owed: &mut Option<WinbondOwedBankRestore>,
  ) -> SampleTransaction {
    let detected = &self.detected;
    let profile = detected.profile;

    // Step 1. A failure leaves any owed restore owed.
    let current =
      match read_hm_index(&self.client, detected.ports, HM_BANK_SELECT_REGISTER) {
        Ok(current) => current,
        Err(reason) => {
          return SampleTransaction {
            result: Err(
              ChipFailure::winbond(profile, format!("HM 0x4E read failed: {reason}"))
                .into(),
            ),
            restore: RestoreOutcome::NotNeeded,
          };
        }
      };
    let owed_bits = owed_bits(*owed, detected.slot, detected.hm_base);
    let mut transaction = HmTransaction {
      client: &self.client,
      ports: detected.ports,
      profile,
      original: winbond_original_bank_select(current, owed_bits),
      selected_bank: None,
      wrote_bank_select: false,
    };

    let result = self.read_inputs(&mut transaction);

    // Step 6: restore O when this transaction wrote 0x4E or a restore was
    // owed. A failed restore keeps the values already read.
    let restore = if transaction.wrote_bank_select || owed_bits.is_some() {
      match restore_bank_select(
        &self.client,
        detected.ports,
        detected.slot,
        detected.hm_base,
        transaction.original,
        owed,
      ) {
        Ok(()) => RestoreOutcome::Restored,
        Err(reason) => RestoreOutcome::Failed(reason),
      }
    } else {
      RestoreOutcome::NotNeeded
    };
    let restore_failure = match &restore {
      RestoreOutcome::Failed(reason) => Some(reason.clone()),
      RestoreOutcome::NotNeeded | RestoreOutcome::Restored => None,
    };

    let result = match result {
      Ok(mut readings) => {
        if let Some(reason) = restore_failure {
          readings.io_failure(reason);
        }
        let SampleReadings {
          sample,
          partial_failures,
          had_io_failure,
        } = readings;
        if sample.temperatures.is_empty() && sample.fan_speeds.is_empty() {
          let failure = ChipFailure::winbond(
            profile,
            format!("no usable sensor readings: {}", partial_failures.join("; ")),
          );
          Err(
            if had_io_failure {
              failure
            } else {
              failure.hardware_state()
            }
            .into(),
          )
        } else {
          Ok((sample, partial_failures))
        }
      }
      Err(mut failure) => {
        if let Some(reason) = restore_failure {
          failure.detail.push_str(&format!("; {reason}"));
        }
        Err(failure.into())
      }
    };
    SampleTransaction { result, restore }
  }

  /// Sampling steps 2-5.
  fn read_inputs(
    &self,
    transaction: &mut HmTransaction<'_, C>,
  ) -> Result<SampleReadings, ChipFailure> {
    let profile = self.detected.profile;

    // Step 2: every input is unavailable unless monitoring runs. `0x40` is
    // never written.
    let hm40 = transaction
      .read_unbanked(HM_CONFIGURATION_REGISTER)
      .map_err(|reason| {
        ChipFailure::winbond(profile, format!("HM 0x40 read failed: {reason}"))
      })?;
    if !is_winbond_monitoring_running(hm40) {
      return Err(
        ChipFailure::winbond(
          profile,
          format!("hardware monitoring is not running (HM 0x40=0x{hm40:02X})"),
        )
        .hardware_state(),
      );
    }

    let mut readings = SampleReadings::default();
    // Step 3.
    let hm18 = transaction.read_unbanked(HM_OVT_CONFIGURATION_REGISTER);
    let hm7c = profile
      .reads_temperature_selection()
      .then(|| transaction.read_unbanked(HM_TEMPERATURE_SELECTION_REGISTER));
    self.read_systin(transaction, &hm18, hm7c.as_ref(), &mut readings);
    // Step 4.
    let hm49 = transaction.read_unbanked(HM_TEMPERATURE_SOURCE_SELECT_REGISTER);
    for input in profile.banked_temperatures {
      self.read_banked_temperature(
        transaction,
        input,
        &hm49,
        hm7c.as_ref(),
        &mut readings,
      );
    }
    // Step 5.
    self.read_fans(transaction, &mut readings);
    Ok(readings)
  }

  /// Step 3: `0x27` only when OVT1_MODE is clear and (B07) MNTEMP1_SEL is
  /// clear.
  fn read_systin(
    &self,
    transaction: &HmTransaction<'_, C>,
    hm18: &Result<u8, String>,
    hm7c: Option<&Result<u8, String>>,
    readings: &mut SampleReadings,
  ) {
    let label = WINBOND_SYSTIN_LABEL;
    match hm18 {
      Err(reason) => {
        readings.io_failure(format!(
          "{label} is unavailable: HM 0x18 read failed: {reason}"
        ));
        return;
      }
      Ok(hm18) if is_winbond_systin_interrupt_mode(*hm18) => {
        readings.unavailable(format!(
          "{label} is in OVT# interrupt mode (HM 0x18=0x{hm18:02X}) and is not read"
        ));
        return;
      }
      Ok(_) => {}
    }
    match hm7c {
      Some(Err(reason)) => {
        readings.io_failure(format!(
          "{label} is unavailable: HM 0x7C read failed: {reason}"
        ));
        return;
      }
      Some(Ok(hm7c)) if !is_winbond_systin_selected(*hm7c) => {
        readings.unavailable(format!(
          "{label} is not selected as a thermal input (HM 0x7C=0x{hm7c:02X})"
        ));
        return;
      }
      Some(Ok(_)) | None => {}
    }
    match transaction.read_unbanked(HM_SYSTIN_REGISTER) {
      Ok(raw) => match decode_winbond_systin(raw) {
        Some(temperature) => {
          readings.temperature(self.detected.profile, label, temperature)
        }
        None => readings.unavailable(format!(
          "{label} returned an out-of-range raw value 0x{raw:02X} and is unavailable"
        )),
      },
      Err(reason) => readings.io_failure(format!("{label} read failed: {reason}")),
    }
  }

  /// Step 4 for one 9-bit input: its source and selection gates, its bank,
  /// its `0x52` gates, then the high byte and the low bit.
  fn read_banked_temperature(
    &self,
    transaction: &mut HmTransaction<'_, C>,
    input: &WinbondBankedTemperature,
    hm49: &Result<u8, String>,
    hm7c: Option<&Result<u8, String>>,
    readings: &mut SampleReadings,
  ) {
    let label = input.label;
    let bank = input.bank;
    match hm49 {
      Err(reason) => {
        readings.io_failure(format!(
          "{label} is unavailable: HM 0x49 read failed: {reason}"
        ));
        return;
      }
      Ok(hm49) if !is_winbond_thermal_input_source(input, *hm49) => {
        readings.unavailable(format!(
          "{label} reads a PECI agent value (HM 0x49=0x{hm49:02X}) and is not read"
        ));
        return;
      }
      Ok(_) => {}
    }
    if input.temperature_selection_bit.is_some() {
      match hm7c {
        Some(Err(reason)) => {
          readings.io_failure(format!(
            "{label} is unavailable: HM 0x7C read failed: {reason}"
          ));
          return;
        }
        Some(Ok(hm7c)) if !is_winbond_temperature_selected(input, *hm7c) => {
          readings.unavailable(format!(
            "{label} is not selected as a thermal input (HM 0x7C=0x{hm7c:02X})"
          ));
          return;
        }
        Some(Ok(_)) | None => {}
      }
    }
    if let Err(reason) = transaction.select_bank(bank) {
      readings.io_failure(format!(
        "{label} is unavailable: bank {bank} select failed: {reason}"
      ));
      return;
    }
    let banked = |index| WinbondHmRegister::Banked { bank, index };
    let configuration =
      match transaction.read(banked(HM_BANKED_TEMPERATURE_CONFIGURATION_REGISTER)) {
        Ok(value) => value,
        Err(reason) => {
          readings.io_failure(format!(
            "{label} is unavailable: bank {bank} 0x52 read failed: {reason}"
          ));
          return;
        }
      };
    if !is_winbond_banked_temperature_readable(configuration) {
      readings.unavailable(format!(
        "{label} is stopped or in OVT# interrupt mode (bank {bank} 0x52=0x{configuration:02X}) and is not read"
      ));
      return;
    }
    let bytes = transaction
      .read(banked(HM_BANKED_TEMPERATURE_HIGH_REGISTER))
      .and_then(|high| {
        Ok((
          high,
          transaction.read(banked(HM_BANKED_TEMPERATURE_LOW_REGISTER))?,
        ))
      });
    match bytes {
      Ok((high, low)) => match decode_winbond_9bit_temperature(high, low) {
        Some(temperature) => readings.temperature(self.detected.profile, label, temperature),
        None => readings.unavailable(format!(
          "{label} returned an out-of-range raw value 0x{high:02X}/0x{low:02X} and is unavailable"
        )),
      },
      Err(reason) => readings.io_failure(format!("{label} read failed: {reason}")),
    }
  }

  /// Step 5: the unbanked fan control registers, then bank 0 and its divisor
  /// registers, then the count of every routed input whose divisor is known.
  fn read_fans(
    &self,
    transaction: &mut HmTransaction<'_, C>,
    readings: &mut SampleReadings,
  ) {
    let profile = self.detected.profile;
    let mut registers = WinbondFanRegisters::default();
    for &index in profile.fan_control_registers {
      match transaction.read_unbanked(index) {
        Ok(value) => registers.insert(WinbondHmRegister::Unbanked(index), value),
        Err(reason) => readings.io_failure(format!(
          "HM 0x{index:02X} read failed: {reason}; the fans that use it are unavailable"
        )),
      }
    }
    // 0x5D and 0x59 are banked, so they are read only after a successful
    // bank 0 write in this transaction, never under bank 1 or bank 2.
    match transaction.select_bank(WINBOND_BANK_0) {
      Ok(()) => {
        for register in [HM_VBAT_MONITOR_CONTROL, HM_FAN_DIVISOR_SELECTION] {
          match transaction.read(register) {
            Ok(value) => registers.insert(register, value),
            Err(reason) => readings.io_failure(format!(
              "bank 0 0x{:02X} read failed: {reason}; the fans that use it are unavailable",
              register.index()
            )),
          }
        }
      }
      Err(reason) => readings.io_failure(format!(
        "every fan is unavailable: bank 0 select failed: {reason}"
      )),
    }

    for fan in profile.fans {
      let label = fan.label;
      match is_winbond_fan_routed(fan.route, &registers, self.detected.routing) {
        Some(true) => {}
        // Not routed to its tachometer: never read and omitted.
        Some(false) => continue,
        None => {
          readings.unavailable(format!("{label} is unavailable: its routing is unknown"));
          continue;
        }
      }
      let Some(divisor) = winbond_fan_divisor(fan, &registers) else {
        readings.unavailable(format!("{label} is unavailable: its divisor is unknown"));
        continue;
      };
      if let WinbondHmRegister::Banked { bank, .. } = fan.count
        && transaction.selected_bank != Some(bank)
        && let Err(reason) = transaction.select_bank(bank)
      {
        readings.io_failure(format!(
          "{label} is unavailable: bank {bank} select failed: {reason}"
        ));
        continue;
      }
      match transaction.read(fan.count) {
        Ok(count) => match decode_winbond_fan(count, divisor) {
          WinbondFanReading::Rpm(rpm) => {
            readings.sample.fan_speeds.push(MotherboardFanSpeed {
              name: label.to_string(),
              rpm: Some(rpm),
              status: fan_speed_status_from_rpm(rpm),
              source: profile.source_label.to_string(),
            })
          }
          WinbondFanReading::Invalid => {
            readings.sample.fan_speeds.push(MotherboardFanSpeed {
              name: label.to_string(),
              rpm: None,
              status: FanSpeedStatus::Invalid,
              source: profile.source_label.to_string(),
            })
          }
          WinbondFanReading::Saturated => readings.unavailable(format!(
            "{label} count is saturated (0xFF) at divisor {divisor} and is unavailable"
          )),
        },
        Err(reason) => readings.io_failure(format!("{label} read failed: {reason}")),
      }
    }
  }
}

#[cfg(test)]
mod tests;
