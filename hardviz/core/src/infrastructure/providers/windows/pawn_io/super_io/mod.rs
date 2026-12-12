//! Super I/O sensor access through PawnIO's `LpcIO` module.
//!
//! The pure, spec-encoded facts live next to the provider that uses them:
//! [`access`] holds the configuration-access facts shared by every vendor,
//! [`nuvoton`], [`nuvoton_smiovt`], [`fintek`], [`winbond`] and [`ite`] hold
//! the vendor hardware-monitor decode facts, and [`diagnostics`] /
//! [`motherboard`] perform the actual port I/O. This mirrors the
//! `pawn_io/cpu/*_decode.rs` placement for the PawnIO CPU paths.
//!
//! Implemented from:
//! - `docs/specs/sensors/superio-access.md` revision 3 (revision 4 for the
//!   slot-1 ITE exit withhold, revision 5 for the sampling-path rediscovery
//!   cadence)
//! - `docs/specs/sensors/superio-nuvoton-nct67xx.md` revision 10
//! - `docs/specs/sensors/superio-nuvoton-nct6796d-supply-voltages.md`
//!   revision 2
//! - `docs/specs/sensors/superio-nuvoton-nct6793d-supply-voltages.md`
//!   revision 1
//! - `docs/specs/sensors/superio-nuvoton-nct6775-nct6776-nct610x.md`
//!   revision 2
//! - `docs/specs/sensors/superio-ite-it86xx-it87xx.md` revision 3
//! - `docs/specs/sensors/superio-ite-primary-lpc-expansion.md` revision 7
//!   for the profiles, revision 8 for the IT8718F profile, and revision 9
//!   for its rediscovery eligibility
//! - `docs/specs/sensors/superio-ite-it8728f-ex-ga-b75m-d3h-fans.md` revision 3
//! - `docs/specs/sensors/superio-fintek-f71882-f71889.md` revision 2
//!   (revision 1 facts, plus "Rediscovery eligibility")
//! - `docs/specs/sensors/superio-winbond-w83627dhg.md` revision 1
//!
//! No other external sensor source was used.

pub(super) mod access;
pub mod diagnostics;
pub(super) mod fintek;
pub(super) mod ite;
pub mod motherboard;
pub(super) mod nuvoton;
pub(super) mod nuvoton_smiovt;
pub(super) mod nuvoton_supply_voltage;
pub(super) mod winbond;

/// Inclusive plausibility bounds shared by every Super I/O byte temperature:
/// the ITE revision 2 policy and the Nuvoton revision 9 filter (S1 Table 8-1,
/// +125 down to -55 degrees C) use the same window.
const SUPER_IO_MIN_PLAUSIBLE_TEMPERATURE: f32 = -55.0;
const SUPER_IO_MAX_PLAUSIBLE_TEMPERATURE: f32 = 125.0;

/// Whether a decoded Super I/O byte temperature lies inside the shared
/// plausibility window (-55 to +125 degrees C inclusive). Zero is a valid
/// reading; an implausible value is omitted, never clamped or zeroed.
pub(super) const fn is_plausible_super_io_temperature(temperature: f32) -> bool {
  temperature >= SUPER_IO_MIN_PLAUSIBLE_TEMPERATURE
    && temperature <= SUPER_IO_MAX_PLAUSIBLE_TEMPERATURE
}

/// The source label that readings of a profile with `identification` carry.
/// Each vendor module checks every profile against it, so the report names
/// the chip that the readings name.
#[cfg(test)]
fn identified_source_label(
  identification: &crate::models::SuperIoIdentification,
) -> String {
  match identification {
    crate::models::SuperIoIdentification::Chip(chip) => format!("{chip} / Super I/O"),
    crate::models::SuperIoIdentification::NuvotonFamily => {
      nuvoton::NUVOTON_GENERIC_SOURCE_LABEL.to_owned()
    }
  }
}
