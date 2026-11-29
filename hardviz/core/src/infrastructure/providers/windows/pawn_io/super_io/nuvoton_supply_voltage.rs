//! Pure facts, decode and freshness rule for the internally divided supply-pin
//! voltages of the Nuvoton NCT6796D / NCT6796D-E (exact raw chip ID `0xD421`).
//!
//! Implemented from:
//! - `docs/specs/sensors/superio-nuvoton-nct6796d-supply-voltages.md`
//!   revision 2
//! - `docs/specs/sensors/superio-access.md` revision 5, for the sampler
//!   lifetime terms of the freshness rule
//!
//! No other external sensor source was used.

use std::time::{Duration, Instant};

/// Bank select data for bank 0, with `HBACS` (bit 7) left at `0` as the
/// bank 4 selection does.
pub(super) const NUVOTON_BANK_0: u8 = 0x00;
/// Bank 0 Configuration Register (`START`, `INT_Clear`). Read only; never
/// written, because bit 7 restores defaults and bits 0 and 3 stop monitoring.
pub(super) const NUVOTON_CONFIGURATION_REGISTER: u8 = 0x40;
/// Bank 0 VBAT Monitor Control Register (`EN_VBAT_MNT`). Read only; never
/// written.
pub(super) const NUVOTON_VBAT_MONITOR_CONTROL_REGISTER: u8 = 0x5D;

const START_BIT: u8 = 1 << 0;
const INT_CLEAR_BIT: u8 = 1 << 3;
const EN_VBAT_MNT_BIT: u8 = 1 << 0;

/// 8 mV per ADC code times the factor 2 that reverses the integrated
/// one-half divider (two equal 34 kOhm resistors).
const SUPPLY_PIN_MILLIVOLTS_PER_CODE: u32 = 16;

/// Twice the about-352 ms monitor cycle: the time a run of satisfied gate
/// reads must have lasted before its inputs publish. Scope policy, not a chip
/// fact.
pub(super) const SUPPLY_VOLTAGE_FRESHNESS_INTERVAL: Duration = Duration::from_millis(704);
/// Gate reads of two consecutive samples further apart than this end the run.
pub(super) const SUPPLY_VOLTAGE_MAX_SAMPLE_GAP: Duration = Duration::from_secs(5);

/// Which gate run decides whether an input's byte is fresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SupplyVoltageGate {
  /// `START` = 1 and `INT_Clear` = 0 (bank 0 `0x40`).
  Monitor,
  /// The monitor gate plus `EN_VBAT_MNT` = 1 (bank 0 `0x5D`).
  Battery,
}

/// One internally divided supply pin read by this scope.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct SupplyVoltageInput {
  /// The vendor pin mnemonic: the stable channel identity, bound to one
  /// register. Never replaced by a motherboard rail name.
  pub(super) label: &'static str,
  /// The bank 4 Value RAM register.
  pub(super) register: u8,
  pub(super) gate: SupplyVoltageGate,
}

/// The four supply pins in register order, which is also the output order.
/// `AVSB` is the analog +3.3 V supply pin, `3VCC` the +3.3 V host-interface
/// supply pin, `3VSB` the +3.3 V standby supply pin and `VBAT` the battery
/// supply pin of the chip.
pub(super) const NCT6796D_SUPPLY_VOLTAGE_INPUTS: [SupplyVoltageInput; 4] = [
  SupplyVoltageInput {
    label: "AVSB",
    register: 0x82,
    gate: SupplyVoltageGate::Monitor,
  },
  SupplyVoltageInput {
    label: "3VCC",
    register: 0x83,
    gate: SupplyVoltageGate::Monitor,
  },
  SupplyVoltageInput {
    label: "3VSB",
    register: 0x87,
    gate: SupplyVoltageGate::Monitor,
  },
  SupplyVoltageInput {
    label: "VBAT",
    register: 0x88,
    gate: SupplyVoltageGate::Battery,
  },
];

/// Decode one supply-pin Value RAM byte as millivolts at the chip pin.
///
/// `0x00` and `0xFF` are unavailable (`None`): `0xFF` is the top code, so the
/// pin may be at or above full scale, and the bottom code is not published as
/// a measurement. Every other code is an exact `raw × 16` mV, from 16 mV to
/// 4064 mV, with no further scaling, nominal comparison or tolerance check.
pub(super) const fn decode_nct6796d_supply_pin_millivolts(raw: u8) -> Option<u32> {
  match raw {
    0x00 | 0xFF => None,
    code => Some(code as u32 * SUPPLY_PIN_MILLIVOLTS_PER_CODE),
  }
}

/// Whether bank 0 `0x40` shows the hardware monitor converting: `START`
/// (bit 0) set and `INT_Clear` (bit 3) clear. Other bits are not interpreted.
pub(super) const fn is_hardware_monitor_running(configuration: u8) -> bool {
  configuration & START_BIT != 0 && configuration & INT_CLEAR_BIT == 0
}

/// Whether bank 0 `0x5D` shows the battery-voltage monitor enabled
/// (`EN_VBAT_MNT`, bit 0). Bits 7:1 select temperature sensor types and are
/// not interpreted.
pub(super) const fn is_battery_monitor_enabled(control: u8) -> bool {
  control & EN_VBAT_MNT_BIT != 0
}

/// One run of consecutive samples on a cached path whose gate reads were
/// satisfied. The owner ends it on every sample that does not extend it;
/// dropping it with the cached path or the sampler ends it too.
#[derive(Debug, Default)]
pub(super) struct GateRun {
  /// The gate-read time of the sample that started the run.
  started_at: Option<Instant>,
  /// The gate-read time of the latest sample that extended the run.
  last_gate_read_at: Option<Instant>,
}

impl GateRun {
  /// Extend the run with a satisfied gate read at `gate_read_at`, starting a
  /// new run when none is open or when the previous gate read is more than
  /// 5 s earlier. Returns whether the run has lasted at least 704 ms, so that
  /// this sample's bytes may be decoded.
  pub(super) fn extend(&mut self, gate_read_at: Instant) -> bool {
    let continues = self.continues_at(gate_read_at);
    let started_at = match self.started_at {
      Some(started_at) if continues => started_at,
      _ => gate_read_at,
    };
    self.started_at = Some(started_at);
    self.last_gate_read_at = Some(gate_read_at);
    gate_read_at.saturating_duration_since(started_at)
      >= SUPPLY_VOLTAGE_FRESHNESS_INTERVAL
  }

  /// Whether a satisfied gate read at `gate_read_at` would extend the open
  /// run rather than start a new one.
  fn continues_at(&self, gate_read_at: Instant) -> bool {
    self.last_gate_read_at.is_some_and(|last| {
      gate_read_at.saturating_duration_since(last) <= SUPPLY_VOLTAGE_MAX_SAMPLE_GAP
    })
  }

  /// End the run. The next satisfied gate read starts a new one.
  pub(super) fn end(&mut self) {
    *self = Self::default();
  }

  #[cfg(test)]
  pub(super) const fn is_open(&self) -> bool {
    self.started_at.is_some()
  }
}

/// The monitor run and the battery run of one cached path.
#[derive(Debug, Default)]
pub(super) struct SupplyVoltageRuns {
  pub(super) monitor: GateRun,
  pub(super) battery: GateRun,
}

impl SupplyVoltageRuns {
  /// Extend the monitor run with a satisfied `0x40` read. When that read
  /// starts a new monitor run, the battery run ends too: a gap above 5 s
  /// between gate reads ends both runs, so `VBAT` waits for a new battery
  /// run. Returns whether the monitor run has lasted at least 704 ms.
  pub(super) fn extend_monitor(&mut self, monitor_read_at: Instant) -> bool {
    if !self.monitor.continues_at(monitor_read_at) {
      self.battery.end();
    }
    self.monitor.extend(monitor_read_at)
  }

  pub(super) fn end_both(&mut self) {
    self.monitor.end();
    self.battery.end();
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn at(origin: Instant, ms: u64) -> Instant {
    origin + Duration::from_millis(ms)
  }

  // Synthetic cases for implementation review, "Nominal".
  #[test]
  fn nominal_bytes_decode_to_the_pin_voltage() {
    assert_eq!(decode_nct6796d_supply_pin_millivolts(0xCE), Some(3296));
    assert_eq!(decode_nct6796d_supply_pin_millivolts(0xCF), Some(3312));
    assert_eq!(decode_nct6796d_supply_pin_millivolts(0xD0), Some(3328));
    assert_eq!(decode_nct6796d_supply_pin_millivolts(0xBC), Some(3008));
  }

  // Synthetic cases, "Range ends".
  #[test]
  fn range_ends_decode_to_16_and_4064_millivolts() {
    assert_eq!(decode_nct6796d_supply_pin_millivolts(0x01), Some(16));
    assert_eq!(decode_nct6796d_supply_pin_millivolts(0xFE), Some(4064));
  }

  // Synthetic cases, "Invalid codes".
  #[test]
  fn bottom_and_top_codes_are_unavailable() {
    assert_eq!(decode_nct6796d_supply_pin_millivolts(0x00), None);
    assert_eq!(decode_nct6796d_supply_pin_millivolts(0xFF), None);
  }

  #[test]
  fn inputs_are_the_four_supply_pins_in_register_order() {
    let inputs: Vec<_> = NCT6796D_SUPPLY_VOLTAGE_INPUTS
      .iter()
      .map(|input| (input.label, input.register, input.gate))
      .collect();
    assert_eq!(
      inputs,
      [
        ("AVSB", 0x82, SupplyVoltageGate::Monitor),
        ("3VCC", 0x83, SupplyVoltageGate::Monitor),
        ("3VSB", 0x87, SupplyVoltageGate::Monitor),
        ("VBAT", 0x88, SupplyVoltageGate::Battery),
      ]
    );
  }

  #[test]
  fn monitor_gate_needs_start_set_and_int_clear_clear() {
    assert!(is_hardware_monitor_running(0x03));
    assert!(is_hardware_monitor_running(0x01));
    assert!(!is_hardware_monitor_running(0x02));
    assert!(!is_hardware_monitor_running(0x0B));
    assert!(!is_hardware_monitor_running(0x00));
    // Bits other than 0 and 3 are not interpreted.
    assert!(is_hardware_monitor_running(0xF7));
  }

  #[test]
  fn battery_gate_reads_bit_zero_only() {
    assert!(is_battery_monitor_enabled(0x05));
    assert!(!is_battery_monitor_enabled(0x04));
    assert!(!is_battery_monitor_enabled(0xFE));
  }

  // Freshness rule, "Run start" and synthetic case "Short interval".
  #[test]
  fn a_run_publishes_from_704_ms_after_its_start() {
    let origin = Instant::now();
    let mut run = GateRun::default();
    assert!(!run.extend(at(origin, 0)));
    assert!(!run.extend(at(origin, 300)));
    assert!(!run.extend(at(origin, 600)));
    assert!(!run.extend(at(origin, 703)));
    assert!(run.extend(at(origin, 704)));
    assert!(run.extend(at(origin, 900)));
  }

  // Freshness rule, "Other run ends": the gap must exceed 5 s.
  #[test]
  fn a_gap_of_more_than_five_seconds_starts_a_new_run() {
    let origin = Instant::now();
    let mut run = GateRun::default();
    run.extend(at(origin, 0));
    assert!(run.extend(at(origin, 1_600)));
    assert!(run.extend(at(origin, 6_600)), "exactly 5 s keeps the run");
    assert!(
      !run.extend(at(origin, 11_601)),
      "above 5 s starts a new run"
    );
    assert!(run.extend(at(origin, 12_305)));
  }

  // Freshness rule, "Other run ends": a gap above 5 s between gate reads ends
  // both runs, even when the battery gate reads of the same samples are
  // exactly 5 s apart.
  #[test]
  fn a_monitor_run_restart_also_ends_the_battery_run() {
    let origin = Instant::now();
    let mut runs = SupplyVoltageRuns::default();
    runs.extend_monitor(at(origin, 1));
    runs.battery.extend(at(origin, 2));

    assert!(
      !runs.extend_monitor(at(origin, 5_002)),
      "a 5001 ms monitor gap starts a new monitor run"
    );
    assert!(
      !runs.battery.extend(at(origin, 5_002)),
      "VBAT stays withheld at 5002 ms"
    );
    assert!(!runs.battery.extend(at(origin, 5_705)));
    assert!(runs.extend_monitor(at(origin, 5_706)));
    assert!(runs.battery.extend(at(origin, 5_706)));
  }

  #[test]
  fn an_ended_run_restarts_at_the_next_satisfied_read() {
    let origin = Instant::now();
    let mut runs = SupplyVoltageRuns::default();
    runs.monitor.extend(at(origin, 0));
    runs.battery.extend(at(origin, 0));
    assert!(runs.monitor.extend(at(origin, 1_600)));

    runs.end_both();

    assert!(!runs.monitor.is_open() && !runs.battery.is_open());
    assert!(!runs.monitor.extend(at(origin, 3_200)));
    assert!(runs.monitor.extend(at(origin, 4_800)));
  }
}
