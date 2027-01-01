//! Outcome of an optional sensor provider's latest attempt, with the reason
//! an attempt did not answer.
//!
//! Each provider has its own reason enum, so a reason that cannot occur for
//! one provider cannot be expressed for it. A reason is computed where the
//! fact is known; nothing here is derived from message text.

use serde::{Deserialize, Serialize};

/// Outcome of an optional sensor provider's latest attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderAttemptOutcome<R> {
  /// No attempt has finished yet, for example while the service connects.
  Pending,
  /// The attempt returned readings.
  Answered,
  /// The attempt finished without readings, for the stated reason.
  NotAnswered(R),
}

/// An attempt as the sensor service reports it. `Pending` means no attempt
/// has run since the sampler or its path was recreated, for example a path
/// discarded without a failure while the next discovery is not due yet. The
/// client is also pending before it has heard from the service at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttemptResult<R> {
  Pending,
  Answered,
  NotAnswered(R),
}

impl<R> From<AttemptResult<R>> for ProviderAttemptOutcome<R> {
  fn from(result: AttemptResult<R>) -> Self {
    match result {
      AttemptResult::Pending => Self::Pending,
      AttemptResult::Answered => Self::Answered,
      AttemptResult::NotAnswered(reason) => Self::NotAnswered(reason),
    }
  }
}

/// The key sequence that puts a Super I/O chip into configuration mode. It
/// names the lineage a chip answered to, never a vendor or a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConfigurationSequence {
  /// Winbond/Nuvoton lineage: `0x87`, `0x87` to enter, `0xAA` to exit.
  NuvotonLineage,
  /// ITE MB PnP: the slot's four entry keys, then register `0x02` = `0x02`.
  Ite,
}

/// Why the Super I/O motherboard sensor attempt did not answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MotherboardNotAnswered {
  /// The client never got a sample from the sensor service: not installed,
  /// unreachable, a protocol mismatch or a poisoned client.
  ServiceUnavailable,
  /// The PawnIO driver or the `LpcIO` module is missing, cannot be opened,
  /// or access is denied.
  PawnIoUnavailable,
  /// Every probed slot returned an absent chip ID.
  NoChip,
  /// A chip answered the configuration sequence, but no profile matched. When
  /// both lineages answered, this is the first responder in probe order.
  UnrecognizedChip(ConfigurationSequence),
  /// A profile matched, but firmware or hardware state that PawnIO read
  /// successfully refused it.
  Refused,
  /// A profile matched or a chip answered, but PawnIO port access, the ISA
  /// mutex, a chip-ID read or a configuration exit failed.
  AccessFailed,
}

/// Another program holds the lock the motherboard sensors need in a way that
/// lets nobody else wait on it. The readings return after it exits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MotherboardSensorBlocker {
  /// `None` when the program runs with more rights than this one.
  pub program: Option<String>,
}

/// Why the PawnIO CPU package temperature attempt did not answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CpuTemperatureNotAnswered {
  /// The client never got a sample from the sensor service.
  ServiceUnavailable,
  /// The PawnIO driver or the CPU module is missing, cannot be opened, or
  /// access is denied.
  PawnIoUnavailable,
  /// No PawnIO CPU temperature path applies to this CPU.
  UnsupportedCpu,
  /// A path applied or could not be ruled out, but a gate query or a register
  /// read failed.
  AccessFailed,
}
