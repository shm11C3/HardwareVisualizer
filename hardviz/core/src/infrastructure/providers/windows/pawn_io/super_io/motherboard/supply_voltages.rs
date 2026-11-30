//! The `0xD421` supply-pin voltage steps of the cached-path sample
//! transaction.
//!
//! Implemented from:
//! - `docs/specs/sensors/superio-nuvoton-nct6796d-supply-voltages.md`
//!   revision 2 ("Read procedure and decode")
//! - `docs/specs/sensors/superio-nuvoton-nct67xx.md` revision 10, for the
//!   `0xD421` sample transaction these steps extend
//! - `docs/specs/sensors/superio-access.md` revision 5, for the sampler
//!   lifetime terms of the freshness rule
//!
//! No other external sensor source was used.

use std::time::Instant;

use super::super::nuvoton_supply_voltage::{
  NUVOTON_BANK_0, NUVOTON_CONFIGURATION_REGISTER, NUVOTON_VBAT_MONITOR_CONTROL_REGISTER,
  NuvotonSupplyVoltageProfile, SupplyVoltageGate, SupplyVoltageInput,
  decode_nuvoton_supply_pin_millivolts, is_battery_monitor_enabled,
  is_hardware_monitor_running,
};
use super::{
  ActiveNuvotonMotherboardSensors, ChipFailure, HM_BANK_SELECT_REGISTER, LpcIoOps,
  NUVOTON_BANK_4,
};
use crate::models::MotherboardVoltage;

const SUPPLY_VOLTAGE_FAILURE_CONTEXT: &str = "experimental supply-voltage read failed";
const UPDATE_PENDING_REASON: &str =
  "Supply-pin voltage update pending: the monitor gates have not held for 704 ms";
const MONITOR_STOPPED_REASON: &str =
  "Hardware monitoring is stopped (bank 0 0x40 START clear or INT_Clear set)";
const BATTERY_MONITOR_DISABLED_REASON: &str =
  "Battery-voltage monitor is disabled (bank 0 0x5D EN_VBAT_MNT clear)";
const INVALID_CODE_REASON: &str = "Raw code 0x00 or 0xFF is not a supply-pin measurement";

/// A failed index write or data read in voltage steps 2–6.
struct VoltageStepFailure {
  detail: String,
  /// Whether the failure rule still attempts the step 6 bank 4 selection:
  /// every failure except one of that selection itself.
  reselect_bank_4: bool,
}

impl VoltageStepFailure {
  fn of(operation: &str, reason: String) -> Self {
    Self {
      detail: format!("{operation} failed: {reason}"),
      reselect_bank_4: true,
    }
  }
}

impl<C: LpcIoOps> ActiveNuvotonMotherboardSensors<C> {
  /// Voltage steps 2–6 after the S2 temperature and fan reads of the same
  /// sample transaction, under the caller's ISA mutex. Returns the four
  /// inputs in register order, each published or unavailable with a reason,
  /// and diagnostics for failed reads and invalid codes. A voltage failure
  /// never fails the sample, the device or the other inputs.
  pub(super) fn sample_supply_voltages(
    &mut self,
    supply: &NuvotonSupplyVoltageProfile,
    now: &dyn Fn() -> Instant,
  ) -> (Vec<MotherboardVoltage>, Vec<String>) {
    let mut voltages = Vec::with_capacity(supply.inputs.len());
    let mut diagnostics = Vec::new();

    if let Err(failure) =
      self.run_supply_voltage_steps(supply, now, &mut voltages, &mut diagnostics)
    {
      // Failure rule: bytes already read keep their decode; every input whose
      // byte was not read is unavailable, identified as experimental.
      let reason = self.experimental_failure(&failure.detail);
      for input in &supply.inputs[voltages.len()..] {
        voltages.push(self.unavailable_voltage(input, &reason));
      }
      diagnostics.push(reason);

      if failure.reselect_bank_4
        && let Err(reason) = self.select_bank_4_after_voltages()
      {
        diagnostics.push(self.experimental_failure(&reason.detail));
      }
    }

    (voltages, diagnostics)
  }

  fn run_supply_voltage_steps(
    &mut self,
    supply: &NuvotonSupplyVoltageProfile,
    now: &dyn Fn() -> Instant,
    voltages: &mut Vec<MotherboardVoltage>,
    diagnostics: &mut Vec<String>,
  ) -> Result<(), VoltageStepFailure> {
    // Step 2: select bank 0.
    if let Err(reason) = self.write_hm_byte(HM_BANK_SELECT_REGISTER, NUVOTON_BANK_0) {
      self.supply_voltage_runs.end_both();
      return Err(VoltageStepFailure::of("bank 0 selection", reason));
    }

    // Step 3: the monitor gate.
    let configuration = match self.read_hm_byte(NUVOTON_CONFIGURATION_REGISTER) {
      Ok(configuration) => configuration,
      Err(reason) => {
        self.supply_voltage_runs.end_both();
        return Err(VoltageStepFailure::of("bank 0 0x40 read", reason));
      }
    };
    let monitor_read_at = now();
    if !is_hardware_monitor_running(configuration) {
      self.supply_voltage_runs.end_both();
      for input in supply.inputs {
        voltages.push(self.unavailable_voltage(input, MONITOR_STOPPED_REASON));
      }
      // Step 6: end in the bank state of the S2 sample.
      return self.select_bank_4_after_voltages();
    }
    self.supply_voltage_runs.extend_monitor(monitor_read_at);

    // Step 4: the battery gate. A failed read ends only the battery run: the
    // monitor gate of this sample was observed. A gap above 5 s since the
    // previous battery gate read ends both runs.
    let control = match self.read_hm_byte(NUVOTON_VBAT_MONITOR_CONTROL_REGISTER) {
      Ok(control) => control,
      Err(reason) => {
        self.supply_voltage_runs.battery.end();
        return Err(VoltageStepFailure::of("bank 0 0x5D read", reason));
      }
    };
    let battery_read_at = now();
    let battery_enabled = is_battery_monitor_enabled(control);
    let freshness = self.supply_voltage_runs.extend_battery(
      monitor_read_at,
      battery_read_at,
      battery_enabled,
    );

    // Step 5: the value reads. A failed value read ends no run.
    self
      .write_hm_byte(HM_BANK_SELECT_REGISTER, NUVOTON_BANK_4)
      .map_err(|reason| VoltageStepFailure::of("bank 4 selection", reason))?;
    for input in supply.inputs {
      let fresh = match input.gate {
        SupplyVoltageGate::Monitor => freshness.monitor,
        SupplyVoltageGate::Battery if battery_enabled => freshness.battery,
        SupplyVoltageGate::Battery => {
          voltages.push(self.unavailable_voltage(input, BATTERY_MONITOR_DISABLED_REASON));
          continue;
        }
      };
      let raw = self.read_hm_byte(input.register).map_err(|reason| {
        VoltageStepFailure::of(&format!("{} read", input.label), reason)
      })?;
      voltages.push(self.supply_voltage(input, raw, fresh, diagnostics));
    }
    Ok(())
  }

  /// Apply the freshness rule and the decode to one byte read in step 5. A
  /// byte read before its run is 704 ms old is not decoded.
  fn supply_voltage(
    &self,
    input: &SupplyVoltageInput,
    raw: u8,
    fresh: bool,
    diagnostics: &mut Vec<String>,
  ) -> MotherboardVoltage {
    if !fresh {
      return self.unavailable_voltage(input, UPDATE_PENDING_REASON);
    }
    match decode_nuvoton_supply_pin_millivolts(raw) {
      Some(millivolts) => {
        MotherboardVoltage::measured(input.label, millivolts, self.profile.chip_label)
      }
      None => {
        diagnostics.push(format!(
          "{} returned raw code 0x{raw:02X} and is unavailable",
          input.label
        ));
        self.unavailable_voltage(input, INVALID_CODE_REASON)
      }
    }
  }

  /// Step 6, or the failure rule's single bank 4 selection.
  fn select_bank_4_after_voltages(&self) -> Result<(), VoltageStepFailure> {
    self
      .write_hm_byte(HM_BANK_SELECT_REGISTER, NUVOTON_BANK_4)
      .map_err(|reason| VoltageStepFailure {
        reselect_bank_4: false,
        ..VoltageStepFailure::of("bank 4 reselection", reason)
      })
  }

  /// The voltage source is the chip label of the `0xD421` row.
  fn unavailable_voltage(
    &self,
    input: &SupplyVoltageInput,
    reason: &str,
  ) -> MotherboardVoltage {
    MotherboardVoltage::unavailable(input.label, reason, self.profile.chip_label)
  }

  fn experimental_failure(&self, detail: &str) -> String {
    ChipFailure {
      experimental: true,
      ..ChipFailure::nuvoton(
        self.profile,
        format!("{SUPPLY_VOLTAGE_FAILURE_CONTEXT}: {detail}"),
      )
    }
    .to_string()
  }
}

#[cfg(test)]
mod tests;
