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

/// A finished attempt, as the sensor service reports it. It has no pending
/// state: only the client, which has not heard from the service yet, is
/// pending.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttemptResult<R> {
  Answered,
  NotAnswered(R),
}

impl<R> From<AttemptResult<R>> for ProviderAttemptOutcome<R> {
  fn from(result: AttemptResult<R>) -> Self {
    match result {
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
  /// A path was discarded while the session had no failure, and the next
  /// discovery attempt is not due yet. No failure was retained to classify.
  RediscoveryPending,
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
  /// A path applied, but a gate query or a register read failed.
  AccessFailed,
}
