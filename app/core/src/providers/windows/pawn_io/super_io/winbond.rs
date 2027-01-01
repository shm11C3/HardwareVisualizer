//! Pure helpers and the scoped chip-profile table for the legacy Winbond
//! W836xx hardware monitor (logical device B) of the W83627DHG and the
//! W83627DHG-P / W83527HG pair.
//!
//! Enabled rows, both Experimental: raw chip IDs `0xA020`-`0xA02F`
//! (W83627DHG: SYSTIN, CPUTIN, AUXTIN and Fan 1-5) and `0xB070`-`0xB07F`
//! (shared by W83627DHG-P and W83527HG: SYSTIN, CPUTIN, Fan 1, Fan 2 and
//! Fan 4). AUXTIN, Fan 3 and Fan 5 stay disabled on `0xB07x`, because the
//! W83527HG reports the same ID and has no such inputs. Every other W836xx
//! ID, voltages, PECI values, the bank 6 speed registers, limits, alarms and
//! fan control stay unsupported.
//!
//! Implemented from:
//! - `docs/specs/sensors/superio-winbond-w83627dhg.md` revision 1
//!
//! No other external sensor source was used.

use super::is_plausible_super_io_temperature;

/// Global `CR22` bit 6: `1` = hardware monitor not powered down. Never written.
pub const WINBOND_CR22_REGISTER: u8 = 0x22;
/// Global `CR23` bit 0 (IPD): `1` = whole chip powered down. Never written.
pub const WINBOND_CR23_REGISTER: u8 = 0x23;
/// Global `CR24` bit 1 (ENROM strap): `0` = pin 58 is AUXFANIN1 (DHG only).
pub const WINBOND_CR24_REGISTER: u8 = 0x24;
/// Global `CR26` bit 5 (LOCKREG): `1` = configuration registers disabled.
pub const WINBOND_CR26_REGISTER: u8 = 0x26;
/// Global `CR29` bits 2:1: `00` = CPUFANIN1 / CPUFANOUT1.
pub const WINBOND_CR29_REGISTER: u8 = 0x29;
const CR22_HM_NOT_POWERED_DOWN_BIT: u8 = 1 << 6;
const CR23_IPD_BIT: u8 = 1 << 0;
const CR24_ENROM_BIT: u8 = 1 << 1;
const CR26_LOCKREG_BIT: u8 = 1 << 5;
const CR29_CPUFANIN1_FUNCTION_MASK: u8 = 0b0000_0110;

/// Logical device B is the hardware monitor; `CR07` = `0x0B` is the only
/// configuration register write besides the register indexes.
pub const WINBOND_HARDWARE_MONITOR_LDN: u8 = 0x0B;
/// LDN B `CR30` bit 0: logical device active. Never written.
const CR30_ACTIVE_BIT: u8 = 1 << 0;

/// Base gate: `0x0100`-`0x0FF8` with the low three bits clear, so base + 5
/// and base + 6 sit in the one 8-byte window `LpcIO` authorizes.
const WINBOND_MIN_HM_BASE: u16 = 0x0100;
const WINBOND_MAX_HM_BASE: u16 = 0x0FF8;
const WINBOND_HM_BASE_ALIGNMENT_MASK: u16 = 0x0007;
const WINBOND_HM_INDEX_OFFSET: u16 = 0x05;
const WINBOND_HM_DATA_OFFSET: u16 = 0x06;

/// Unbanked HM registers ("HM registers read").
pub const HM_OVT_CONFIGURATION_REGISTER: u8 = 0x18;
pub const HM_SYSTIN_REGISTER: u8 = 0x27;
pub const HM_CONFIGURATION_REGISTER: u8 = 0x40;
pub const HM_FAN_DIVISOR_I_REGISTER: u8 = 0x47;
pub const HM_TEMPERATURE_SOURCE_SELECT_REGISTER: u8 = 0x49;
pub const HM_FAN_DIVISOR_II_REGISTER: u8 = 0x4B;
pub const HM_SMI_OVT_CONTROL_REGISTER: u8 = 0x4C;
pub const HM_FAN_IN_OUT_CONTROL_REGISTER: u8 = 0x4D;
/// Bank select: bits 2:0 bank, bit 7 HBACS, bits 6:3 reserved or BEEP
/// enables that no write of this module changes.
pub const HM_BANK_SELECT_REGISTER: u8 = 0x4E;
pub const HM_VENDOR_ID_REGISTER: u8 = 0x4F;
/// B07 only: MNTEMP2_SEL bit 4 (CPUTIN) and MNTEMP1_SEL bit 3 (SYSTIN).
pub const HM_TEMPERATURE_SELECTION_REGISTER: u8 = 0x7C;
/// Banked temperature registers in bank 1 (CPUTIN) and bank 2 (AUXTIN).
pub const HM_BANKED_TEMPERATURE_HIGH_REGISTER: u8 = 0x50;
pub const HM_BANKED_TEMPERATURE_LOW_REGISTER: u8 = 0x51;
pub const HM_BANKED_TEMPERATURE_CONFIGURATION_REGISTER: u8 = 0x52;

const HM40_START_BIT: u8 = 1 << 0;
const HM40_INT_CLEAR_BIT: u8 = 1 << 3;
const HM18_OVT1_MODE_BIT: u8 = 1 << 4;
const HM7C_MNTEMP1_SEL_BIT: u8 = 1 << 3;
const HM7C_MNTEMP2_SEL_BIT: u8 = 1 << 4;
/// Bank 1/2 `0x52`: STOP bit 0 and OVTMOD bit 1 must both be clear.
const HM52_STOP_OR_OVTMOD_MASK: u8 = 0b0000_0011;
/// `0x49` bits 2:0 (CPUTIN) and 6:4 (AUXTIN): `000` = the thermal input.
const HM49_SOURCE_MASK: u8 = 0b0000_0111;

/// Only bits 7 (HBACS) and 2:0 (bank) of `0x4E` are ever changed.
const BANK_SELECT_OWNED_BITS: u8 = 0x87;
/// Bits 6:3 of `0x4E`, preserved by every write.
const BANK_SELECT_PRESERVED_BITS: u8 = 0x78;
const BANK_SELECT_BANK_MASK: u8 = 0x07;
const BANK_SELECT_HBACS_BIT: u8 = 0x80;
/// `0x4F` with HBACS = 1, then with HBACS = 0.
const WINBOND_VENDOR_ID: (u8, u8) = (0x5C, 0xA3);

/// Indexes `0x50`-`0x5F` are the only banked ones.
const BANKED_INDEXES: std::ops::RangeInclusive<u8> = 0x50..=0x5F;

pub const WINBOND_BANK_0: u8 = 0;
pub const WINBOND_BANK_1: u8 = 1;
pub const WINBOND_BANK_2: u8 = 2;
pub const WINBOND_BANK_5: u8 = 5;

/// RPM = 1.35 x 10^6 / (count x divisor).
const WINBOND_FAN_RPM_NUMERATOR: u32 = 1_350_000;
/// Project plausibility ceiling shared with the other Super I/O decoders.
const WINBOND_MAX_PLAUSIBLE_RPM: u32 = 23_437;
const WINBOND_INVALID_FAN_COUNT: u8 = 0x00;
const WINBOND_SATURATED_FAN_COUNT: u8 = 0xFF;

/// One hardware-monitor register: an unbanked index, or a banked index in
/// `0x50`-`0x5F` with the bank it must be read under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinbondHmRegister {
  Unbanked(u8),
  Banked { bank: u8, index: u8 },
}

impl WinbondHmRegister {
  pub const fn index(self) -> u8 {
    match self {
      Self::Unbanked(index) | Self::Banked { index, .. } => index,
    }
  }
}

/// Which row of the ID-matching table a chip matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinbondRow {
  /// W83627DHG, `0xA020`-`0xA02F`.
  Dhg,
  /// W83627DHG-P / W83527HG, `0xB070`-`0xB07F`.
  B07,
}

/// One 9-bit banked temperature input (CPUTIN in bank 1, AUXTIN in bank 2).
#[derive(Debug, PartialEq, Eq)]
pub struct WinbondBankedTemperature {
  pub label: &'static str,
  pub bank: u8,
  /// Shift of its 3-bit field in `0x49`.
  pub source_select_shift: u8,
  /// Its B07 `0x7C` selection bit; `None` where `0x7C` does not apply.
  pub temperature_selection_bit: Option<u8>,
}

/// SYSTIN reads at unbanked `0x27`.
pub const WINBOND_SYSTIN_LABEL: &str = "SYSTIN";

const CPUTIN: WinbondBankedTemperature = WinbondBankedTemperature {
  label: "CPUTIN",
  bank: WINBOND_BANK_1,
  source_select_shift: 0,
  temperature_selection_bit: None,
};
const CPUTIN_B07: WinbondBankedTemperature = WinbondBankedTemperature {
  temperature_selection_bit: Some(HM7C_MNTEMP2_SEL_BIT),
  ..CPUTIN
};
const AUXTIN: WinbondBankedTemperature = WinbondBankedTemperature {
  label: "AUXTIN",
  bank: WINBOND_BANK_2,
  source_select_shift: 4,
  temperature_selection_bit: None,
};

/// How a fan input's pin is routed to its tachometer ("Fan inputs").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinbondFanRoute {
  /// `0x4D` bit n = 1 (FANINC1-3).
  FanInOutControl { bit: u8 },
  /// CPUFANIN1: `CR29` bits 2:1 = `00` and `0x47` bit 2 (FANINC4) = 1.
  Cpufanin1,
  /// AUXFANIN1: `CR24` bit 1 = 0 and `0x47` bit 0 (FANINC5) = 1.
  Auxfanin1,
}

/// One fan input, bound to its chip input.
#[derive(Debug, PartialEq, Eq)]
pub struct WinbondFanInput {
  pub label: &'static str,
  pub count: WinbondHmRegister,
  /// Divisor bit 2: register and bit position.
  pub divisor_bit2: (WinbondHmRegister, u8),
  /// Divisor bits 1:0: register and shift of the 2-bit field.
  pub divisor_low_bits: (WinbondHmRegister, u8),
  pub route: WinbondFanRoute,
}

const HM_FAN_DIVISOR_I: WinbondHmRegister =
  WinbondHmRegister::Unbanked(HM_FAN_DIVISOR_I_REGISTER);
const HM_FAN_DIVISOR_II: WinbondHmRegister =
  WinbondHmRegister::Unbanked(HM_FAN_DIVISOR_II_REGISTER);
const HM_SMI_OVT_CONTROL: WinbondHmRegister =
  WinbondHmRegister::Unbanked(HM_SMI_OVT_CONTROL_REGISTER);
const HM_FAN_IN_OUT_CONTROL: WinbondHmRegister =
  WinbondHmRegister::Unbanked(HM_FAN_IN_OUT_CONTROL_REGISTER);
/// Bank 0 `0x59`: fan divisor selection.
pub const HM_FAN_DIVISOR_SELECTION: WinbondHmRegister = WinbondHmRegister::Banked {
  bank: WINBOND_BANK_0,
  index: 0x59,
};
/// Bank 0 `0x5D`: VBAT monitor control (divisor bit 2 of three fans).
pub const HM_VBAT_MONITOR_CONTROL: WinbondHmRegister = WinbondHmRegister::Banked {
  bank: WINBOND_BANK_0,
  index: 0x5D,
};

const FAN1: WinbondFanInput = WinbondFanInput {
  label: "Fan 1",
  count: WinbondHmRegister::Unbanked(0x28),
  divisor_bit2: (HM_VBAT_MONITOR_CONTROL, 5),
  divisor_low_bits: (HM_FAN_DIVISOR_I, 4),
  route: WinbondFanRoute::FanInOutControl { bit: 0 },
};
const FAN2: WinbondFanInput = WinbondFanInput {
  label: "Fan 2",
  count: WinbondHmRegister::Unbanked(0x29),
  divisor_bit2: (HM_VBAT_MONITOR_CONTROL, 6),
  divisor_low_bits: (HM_FAN_DIVISOR_I, 6),
  route: WinbondFanRoute::FanInOutControl { bit: 2 },
};
const FAN3: WinbondFanInput = WinbondFanInput {
  label: "Fan 3",
  count: WinbondHmRegister::Unbanked(0x2A),
  divisor_bit2: (HM_VBAT_MONITOR_CONTROL, 7),
  divisor_low_bits: (HM_FAN_DIVISOR_II, 6),
  route: WinbondFanRoute::FanInOutControl { bit: 4 },
};
const FAN4: WinbondFanInput = WinbondFanInput {
  label: "Fan 4",
  count: WinbondHmRegister::Unbanked(0x3F),
  divisor_bit2: (HM_SMI_OVT_CONTROL, 7),
  divisor_low_bits: (HM_FAN_DIVISOR_SELECTION, 0),
  route: WinbondFanRoute::Cpufanin1,
};
const FAN5: WinbondFanInput = WinbondFanInput {
  label: "Fan 5",
  count: WinbondHmRegister::Banked {
    bank: WINBOND_BANK_5,
    index: 0x53,
  },
  divisor_bit2: (HM_FAN_DIVISOR_SELECTION, 7),
  divisor_low_bits: (HM_FAN_DIVISOR_SELECTION, 2),
  route: WinbondFanRoute::Auxfanin1,
};

/// One scoped profile, selected by raw chip-ID range.
#[derive(Debug, PartialEq, Eq)]
pub struct WinbondProfile {
  pub row: WinbondRow,
  pub first_id: u16,
  pub last_id: u16,
  /// Chip label surfaced in diagnostics and failure text.
  pub chip_label: &'static str,
  /// Source label of every published reading.
  pub source_label: &'static str,
  /// CPUTIN, then AUXTIN on DHG.
  pub banked_temperatures: &'static [WinbondBankedTemperature],
  /// Fan inputs in label order. B07 omits Fan 3 and Fan 5.
  pub fans: &'static [WinbondFanInput],
  /// The unbanked fan control registers sampling step 5 reads, in order.
  pub fan_control_registers: &'static [u8],
  unbanked_reads: &'static [u8],
  banked_reads: &'static [(u8, u8)],
}

/// The ID-matching table.
const WINBOND_PROFILES: [WinbondProfile; 2] = [
  WinbondProfile {
    row: WinbondRow::Dhg,
    first_id: 0xA020,
    last_id: 0xA02F,
    chip_label: "W83627DHG",
    source_label: "W83627DHG / Super I/O",
    banked_temperatures: &[CPUTIN, AUXTIN],
    fans: &[FAN1, FAN2, FAN3, FAN4, FAN5],
    fan_control_registers: &[
      HM_FAN_IN_OUT_CONTROL_REGISTER,
      HM_FAN_DIVISOR_I_REGISTER,
      HM_SMI_OVT_CONTROL_REGISTER,
      HM_FAN_DIVISOR_II_REGISTER,
    ],
    unbanked_reads: &[
      0x18, 0x27, 0x28, 0x29, 0x2A, 0x3F, 0x40, 0x47, 0x49, 0x4B, 0x4C, 0x4D, 0x4E, 0x4F,
    ],
    banked_reads: &[
      (WINBOND_BANK_0, 0x59),
      (WINBOND_BANK_0, 0x5D),
      (WINBOND_BANK_1, 0x50),
      (WINBOND_BANK_1, 0x51),
      (WINBOND_BANK_1, 0x52),
      (WINBOND_BANK_2, 0x50),
      (WINBOND_BANK_2, 0x51),
      (WINBOND_BANK_2, 0x52),
      (WINBOND_BANK_5, 0x53),
    ],
  },
  WinbondProfile {
    row: WinbondRow::B07,
    first_id: 0xB070,
    last_id: 0xB07F,
    chip_label: "W83627DHG-P / W83527HG",
    source_label: "W83627DHG-P / W83527HG / Super I/O",
    banked_temperatures: &[CPUTIN_B07],
    fans: &[FAN1, FAN2, FAN4],
    fan_control_registers: &[
      HM_FAN_IN_OUT_CONTROL_REGISTER,
      HM_FAN_DIVISOR_I_REGISTER,
      HM_SMI_OVT_CONTROL_REGISTER,
    ],
    unbanked_reads: &[
      0x18, 0x27, 0x28, 0x29, 0x3F, 0x40, 0x47, 0x49, 0x4C, 0x4D, 0x4E, 0x4F, 0x7C,
    ],
    banked_reads: &[
      (WINBOND_BANK_0, 0x59),
      (WINBOND_BANK_0, 0x5D),
      (WINBOND_BANK_1, 0x50),
      (WINBOND_BANK_1, 0x51),
      (WINBOND_BANK_1, 0x52),
    ],
  },
];

/// The profile for a raw chip ID (`CR20`:`CR21`), if the document enables it.
pub fn winbond_profile(raw_chip_id: u16) -> Option<&'static WinbondProfile> {
  WINBOND_PROFILES
    .iter()
    .find(|profile| (profile.first_id..=profile.last_id).contains(&raw_chip_id))
}

impl WinbondProfile {
  /// The profile names its chip.
  pub fn identification(&self) -> crate::models::SuperIoIdentification {
    crate::models::SuperIoIdentification::Chip(self.chip_label.to_owned())
  }

  /// Every profile in this document is Experimental.
  pub const fn is_experimental(&self) -> bool {
    true
  }

  /// Whether detection reads `CR24` for the AUXFANIN1 routing (DHG only).
  pub const fn reads_cr24(&self) -> bool {
    matches!(self.row, WinbondRow::Dhg)
  }

  /// Whether sampling reads `0x7C` for the MNTEMP gates (B07 only).
  pub const fn reads_temperature_selection(&self) -> bool {
    matches!(self.row, WinbondRow::B07)
  }

  /// Whether `register` is one of the HM registers this profile reads. Every
  /// HM read is checked against this before any port I/O, so the interrupt
  /// status registers, bank 4, `0x7D` and bank 6 can never be read.
  pub fn is_allowed_hm_read(&self, register: WinbondHmRegister) -> bool {
    match register {
      WinbondHmRegister::Unbanked(index) => {
        !BANKED_INDEXES.contains(&index) && self.unbanked_reads.contains(&index)
      }
      WinbondHmRegister::Banked { bank, index } => {
        self.banked_reads.contains(&(bank, index))
      }
    }
  }

  /// Whether this profile ever selects `bank`.
  pub fn selects_bank(&self, bank: u8) -> bool {
    self
      .banked_reads
      .iter()
      .any(|(allowed_bank, _)| *allowed_bank == bank)
  }
}

/// `CR26` bit 5 (LOCKREG) set: configuration registers are disabled.
pub const fn is_winbond_lockreg_set(cr26: u8) -> bool {
  cr26 & CR26_LOCKREG_BIT != 0
}

/// `CR22` bit 6 set and `CR23` bit 0 clear: the hardware monitor is powered.
pub const fn is_winbond_hardware_monitor_powered(cr22: u8, cr23: u8) -> bool {
  cr22 & CR22_HM_NOT_POWERED_DOWN_BIT != 0 && cr23 & CR23_IPD_BIT == 0
}

/// LDN B `CR30` bit 0 set: the hardware monitor logical device is active.
pub const fn is_winbond_hardware_monitor_active(cr30: u8) -> bool {
  cr30 & CR30_ACTIVE_BIT != 0
}

/// The HM index/data ports derived from an HM base B = `CR60`:`CR61`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WinbondHmPorts {
  pub index: u16,
  pub data: u16,
}

/// Apply the base gate: B in `0x0100`-`0x0FF8` with B & `0x0007` = 0. The
/// ports are B + 5 / B + 6. `None` means the chip is unavailable; no
/// workaround is attempted.
pub const fn winbond_hm_ports(base: u16) -> Option<WinbondHmPorts> {
  if base >= WINBOND_MIN_HM_BASE
    && base <= WINBOND_MAX_HM_BASE
    && base & WINBOND_HM_BASE_ALIGNMENT_MASK == 0
  {
    Some(WinbondHmPorts {
      index: base + WINBOND_HM_INDEX_OFFSET,
      data: base + WINBOND_HM_DATA_OFFSET,
    })
  } else {
    None
  }
}

/// A bank-select restore that failed and is owed ("Bank-select restore"):
/// the bits 7 and 2:0 to put back, for one slot and HM base. Only a
/// successful restore clears it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WinbondOwedBankRestore {
  pub slot: u8,
  pub hm_base: u16,
  /// O AND `0x87`.
  pub bits: u8,
}

impl WinbondOwedBankRestore {
  pub const fn new(slot: u8, hm_base: u16, original: u8) -> Self {
    Self {
      slot,
      hm_base,
      bits: original & BANK_SELECT_OWNED_BITS,
    }
  }

  /// Whether this record belongs to the path at `slot` and `hm_base`.
  pub const fn applies_to(&self, slot: u8, hm_base: u16) -> bool {
    self.slot == slot && self.hm_base == hm_base
  }
}

/// Derive O from the current `0x4E` value C and any owed restore bits of the
/// same slot and base: O = (C AND `0x78`) OR (owed AND `0x87`), else O = C.
pub const fn winbond_original_bank_select(current: u8, owed_bits: Option<u8>) -> u8 {
  match owed_bits {
    Some(bits) => {
      (current & BANK_SELECT_PRESERVED_BITS) | (bits & BANK_SELECT_OWNED_BITS)
    }
    None => current,
  }
}

/// The `0x4E` value that selects `bank`: (O AND `0xF8`) OR bank.
pub const fn winbond_bank_select_value(original: u8, bank: u8) -> u8 {
  (original & !BANK_SELECT_BANK_MASK) | (bank & BANK_SELECT_BANK_MASK)
}

/// The two `0x4E` values of the vendor-ID check: (O AND `0x78`) OR `0x80`,
/// then (O AND `0x78`).
pub const fn winbond_vendor_select_values(original: u8) -> (u8, u8) {
  let preserved = original & BANK_SELECT_PRESERVED_BITS;
  (preserved | BANK_SELECT_HBACS_BIT, preserved)
}

/// Whether `0x4F` read `0x5C` with HBACS set and `0xA3` with it clear.
pub const fn is_winbond_vendor_id(with_hbacs: u8, without_hbacs: u8) -> bool {
  with_hbacs == WINBOND_VENDOR_ID.0 && without_hbacs == WINBOND_VENDOR_ID.1
}

/// `0x40`: Start (bit 0) set and INT_Clear (bit 3) clear.
pub const fn is_winbond_monitoring_running(hm40: u8) -> bool {
  hm40 & HM40_START_BIT != 0 && hm40 & HM40_INT_CLEAR_BIT == 0
}

/// `0x18` bit 4 (OVT1_MODE) set: SYSTIN is in OVT# interrupt mode and its
/// reading must not be read.
pub const fn is_winbond_systin_interrupt_mode(hm18: u8) -> bool {
  hm18 & HM18_OVT1_MODE_BIT != 0
}

/// B07 `0x7C` bit 3 (MNTEMP1_SEL) clear: SYSTIN reads the thermal input.
pub const fn is_winbond_systin_selected(hm7c: u8) -> bool {
  hm7c & HM7C_MNTEMP1_SEL_BIT == 0
}

/// B07 `0x7C`: the input's selection bit is clear.
pub const fn is_winbond_temperature_selected(
  input: &WinbondBankedTemperature,
  hm7c: u8,
) -> bool {
  match input.temperature_selection_bit {
    Some(bit) => hm7c & bit == 0,
    None => true,
  }
}

/// `0x49`: the input's 3-bit source field is `000` (not a PECI agent).
pub const fn is_winbond_thermal_input_source(
  input: &WinbondBankedTemperature,
  hm49: u8,
) -> bool {
  (hm49 >> input.source_select_shift) & HM49_SOURCE_MASK == 0
}

/// Bank 1/2 `0x52`: STOP and OVTMOD both clear.
pub const fn is_winbond_banked_temperature_readable(hm52: u8) -> bool {
  hm52 & HM52_STOP_OR_OVTMOD_MASK == 0
}

/// Decode SYSTIN (`0x27`, signed 8-bit, 1 degree C). `None` is unavailable
/// for this sample: never clamped, never zero.
pub fn decode_winbond_systin(raw: u8) -> Option<f32> {
  let temperature = f32::from(raw as i8);
  is_plausible_super_io_temperature(temperature).then_some(temperature)
}

/// Decode a 9-bit two's-complement reading (high byte = TEMP<8:1>, low byte
/// bit 7 = TEMP<0>, 0.5 degree C per step).
pub fn decode_winbond_9bit_temperature(high: u8, low: u8) -> Option<f32> {
  let raw = (i16::from(high) << 1) | i16::from(low >> 7);
  let value = if raw >= 256 { raw - 512 } else { raw };
  let temperature = f32::from(value) * 0.5;
  is_plausible_super_io_temperature(temperature).then_some(temperature)
}

/// The fan registers a sample read, by register. `None` from [`Self::get`]
/// is a register that was not read or whose read failed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WinbondFanRegisters {
  values: Vec<(WinbondHmRegister, u8)>,
}

impl WinbondFanRegisters {
  pub fn insert(&mut self, register: WinbondHmRegister, value: u8) {
    self.values.push((register, value));
  }

  pub fn get(&self, register: WinbondHmRegister) -> Option<u8> {
    self
      .values
      .iter()
      .find(|(read, _)| *read == register)
      .map(|(_, value)| *value)
  }
}

/// The configuration-space routing registers cached at detection; `None` is
/// a failed or skipped read, which leaves the dependent fan unavailable.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WinbondConfigurationRouting {
  pub cr29: Option<u8>,
  pub cr24: Option<u8>,
}

/// Whether a fan's pin is routed to its tachometer. `None` means a routing
/// register is unknown, so the fan is unavailable.
pub fn is_winbond_fan_routed(
  route: WinbondFanRoute,
  registers: &WinbondFanRegisters,
  routing: WinbondConfigurationRouting,
) -> Option<bool> {
  let hm47_bit = |bit: u8| {
    registers
      .get(HM_FAN_DIVISOR_I)
      .map(|hm47| hm47 & (1 << bit) != 0)
  };
  match route {
    WinbondFanRoute::FanInOutControl { bit } => registers
      .get(HM_FAN_IN_OUT_CONTROL)
      .map(|hm4d| hm4d & (1 << bit) != 0),
    WinbondFanRoute::Cpufanin1 => {
      let pin_function = routing
        .cr29
        .map(|cr29| cr29 & CR29_CPUFANIN1_FUNCTION_MASK == 0)?;
      Some(pin_function && hm47_bit(2)?)
    }
    WinbondFanRoute::Auxfanin1 => {
      let pin_function = routing.cr24.map(|cr24| cr24 & CR24_ENROM_BIT == 0)?;
      Some(pin_function && hm47_bit(0)?)
    }
  }
}

/// The fan's divisor, 2^(bit2·4 + bit1·2 + bit0), or `None` when a divisor
/// register is unknown.
pub fn winbond_fan_divisor(
  fan: &WinbondFanInput,
  registers: &WinbondFanRegisters,
) -> Option<u32> {
  let (bit2_register, bit2_position) = fan.divisor_bit2;
  let (low_register, low_shift) = fan.divisor_low_bits;
  let bit2 = (registers.get(bit2_register)? >> bit2_position) & 0x01;
  let low_bits = (registers.get(low_register)? >> low_shift) & 0x03;
  Some(1 << ((bit2 << 2) | low_bits))
}

/// A decoded fan count ("Fan decode").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinbondFanReading {
  Rpm(u32),
  /// A count of `0x00`, or a result above 23 437 RPM: invalid, no RPM.
  Invalid,
  /// A count of `0xFF`: the counter is saturated at the firmware-selected
  /// divisor, so the input is unavailable (not 0 RPM).
  Saturated,
}

/// Decode an 8-bit count at `divisor`: floor(1 350 000 / (count x divisor)).
pub const fn decode_winbond_fan(count: u8, divisor: u32) -> WinbondFanReading {
  match count {
    WINBOND_INVALID_FAN_COUNT => WinbondFanReading::Invalid,
    WINBOND_SATURATED_FAN_COUNT => WinbondFanReading::Saturated,
    _ => {
      let rpm = WINBOND_FAN_RPM_NUMERATOR / (count as u32 * divisor);
      if rpm > WINBOND_MAX_PLAUSIBLE_RPM {
        WinbondFanReading::Invalid
      } else {
        WinbondFanReading::Rpm(rpm)
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_profile_identifies_the_chip_its_source_label_names() {
    for profile in &WINBOND_PROFILES {
      assert_eq!(
        super::super::identified_source_label(&profile.identification()),
        profile.source_label,
        "{}",
        profile.chip_label
      );
    }
  }

  fn dhg() -> &'static WinbondProfile {
    winbond_profile(0xA023).unwrap()
  }

  fn b07() -> &'static WinbondProfile {
    winbond_profile(0xB071).unwrap()
  }

  fn fan<'a>(profile: &'a WinbondProfile, label: &str) -> &'a WinbondFanInput {
    profile.fans.iter().find(|fan| fan.label == label).unwrap()
  }

  // --- "ID-matching policy" ---

  #[test]
  fn id_matching_covers_the_full_x_ranges_only() {
    for raw_id in [0xA020, 0xA023, 0xA02F] {
      let profile = winbond_profile(raw_id).unwrap();
      assert_eq!(profile.row, WinbondRow::Dhg, "0x{raw_id:04X}");
      assert_eq!(profile.chip_label, "W83627DHG");
    }
    for raw_id in [0xB070, 0xB071, 0xB07F] {
      let profile = winbond_profile(raw_id).unwrap();
      assert_eq!(profile.row, WinbondRow::B07, "0x{raw_id:04X}");
      assert_eq!(profile.chip_label, "W83627DHG-P / W83527HG");
    }
    // "Synthetic cases": the deferred and unsupported targets.
    for raw_id in [
      0x5241, 0x8285, 0x8860, 0x8541, 0xA510, 0xB350, 0xA230, 0xB470, 0xA01F, 0xA030,
      0xB06F, 0xB080, 0xFFFF, 0x0000,
    ] {
      assert!(winbond_profile(raw_id).is_none(), "0x{raw_id:04X}");
    }
  }

  #[test]
  fn b07_row_omits_auxtin_fan3_and_fan5() {
    let labels = |profile: &WinbondProfile| {
      profile.fans.iter().map(|fan| fan.label).collect::<Vec<_>>()
    };
    assert_eq!(labels(dhg()), ["Fan 1", "Fan 2", "Fan 3", "Fan 4", "Fan 5"]);
    assert_eq!(labels(b07()), ["Fan 1", "Fan 2", "Fan 4"]);
    assert_eq!(
      dhg()
        .banked_temperatures
        .iter()
        .map(|input| input.label)
        .collect::<Vec<_>>(),
      ["CPUTIN", "AUXTIN"]
    );
    assert_eq!(b07().banked_temperatures.len(), 1);
    assert_eq!(b07().banked_temperatures[0].label, "CPUTIN");
    assert!(dhg().reads_cr24());
    assert!(!b07().reads_cr24());
    assert!(!dhg().reads_temperature_selection());
    assert!(b07().reads_temperature_selection());
    assert!(dhg().is_experimental() && b07().is_experimental());
  }

  // --- "Registers that clear on read or reset latches (never read)" ---

  #[test]
  fn allow_lists_exclude_the_never_read_registers() {
    for profile in [dhg(), b07()] {
      for index in [0x41, 0x42, 0x45, 0x7D] {
        assert!(!profile.is_allowed_hm_read(WinbondHmRegister::Unbanked(index)));
      }
      for index in 0x50..=0x5F {
        assert!(!profile.is_allowed_hm_read(WinbondHmRegister::Unbanked(index)));
        for bank in [4, 6] {
          assert!(!profile.is_allowed_hm_read(WinbondHmRegister::Banked { bank, index }));
        }
      }
      assert!(!profile.selects_bank(4));
      assert!(!profile.selects_bank(6));
    }
    // B07 never reads the DHG-only inputs; DHG never reads 0x7C.
    for register in [
      WinbondHmRegister::Unbanked(0x2A),
      WinbondHmRegister::Unbanked(0x4B),
      WinbondHmRegister::Banked {
        bank: 2,
        index: 0x50,
      },
      WinbondHmRegister::Banked {
        bank: 5,
        index: 0x53,
      },
    ] {
      assert!(!b07().is_allowed_hm_read(register), "{register:?}");
      assert!(dhg().is_allowed_hm_read(register), "{register:?}");
    }
    assert!(!dhg().is_allowed_hm_read(WinbondHmRegister::Unbanked(0x7C)));
    assert!(b07().is_allowed_hm_read(WinbondHmRegister::Unbanked(0x7C)));
  }

  // --- "Runtime gates" ---

  #[test]
  fn configuration_gates() {
    assert!(!is_winbond_lockreg_set(0x00));
    assert!(is_winbond_lockreg_set(0x20));
    assert!(!is_winbond_lockreg_set(0x40));
    assert!(is_winbond_hardware_monitor_powered(0xFF, 0x00));
    assert!(!is_winbond_hardware_monitor_powered(0xBF, 0x00));
    assert!(!is_winbond_hardware_monitor_powered(0xFF, 0x01));
    assert!(is_winbond_hardware_monitor_active(0x01));
    assert!(!is_winbond_hardware_monitor_active(0x00));
  }

  #[test]
  fn base_gate_accepts_only_aligned_bases_in_range() {
    assert_eq!(
      winbond_hm_ports(0x0290),
      Some(WinbondHmPorts {
        index: 0x0295,
        data: 0x0296
      })
    );
    assert!(winbond_hm_ports(0x0100).is_some());
    assert!(winbond_hm_ports(0x0FF8).is_some());
    // "Synthetic cases": 0x0295, 0x0292, 0x00F8, 0x1000.
    for base in [0x0295, 0x0292, 0x00F8, 0x1000, 0x0000, 0xFFFF] {
      assert!(winbond_hm_ports(base).is_none(), "0x{base:04X}");
    }
  }

  #[test]
  fn sampling_gates() {
    assert!(is_winbond_monitoring_running(0x03));
    for hm40 in [0x02, 0x0B, 0xFF] {
      assert!(!is_winbond_monitoring_running(hm40), "0x{hm40:02X}");
    }
    assert!(!is_winbond_systin_interrupt_mode(0x43));
    assert!(is_winbond_systin_interrupt_mode(0x10));
    assert!(is_winbond_systin_selected(0x10));
    assert!(!is_winbond_systin_selected(0x08));
    let cputin = &b07().banked_temperatures[0];
    assert!(is_winbond_temperature_selected(cputin, 0x08));
    assert!(!is_winbond_temperature_selected(cputin, 0x10));
    assert!(is_winbond_temperature_selected(
      &dhg().banked_temperatures[0],
      0x10
    ));
    let [cputin, auxtin] = [&dhg().banked_temperatures[0], &dhg().banked_temperatures[1]];
    assert!(!is_winbond_thermal_input_source(cputin, 0x02));
    assert!(is_winbond_thermal_input_source(auxtin, 0x02));
    assert!(is_winbond_thermal_input_source(cputin, 0x20));
    assert!(!is_winbond_thermal_input_source(auxtin, 0x20));
    assert!(is_winbond_banked_temperature_readable(0x00));
    assert!(!is_winbond_banked_temperature_readable(0x01));
    assert!(!is_winbond_banked_temperature_readable(0x02));
  }

  // --- "Bank-select restore" ---

  #[test]
  fn bank_select_values_preserve_bits_6_to_3() {
    let original = 0xB0;
    let banks = [1, 2, 0, 5].map(|bank| winbond_bank_select_value(original, bank));
    assert_eq!(banks, [0xB1, 0xB2, 0xB0, 0xB5]);
    assert_eq!(winbond_vendor_select_values(original), (0xB0, 0x30));
    assert_eq!(winbond_vendor_select_values(0x80), (0x80, 0x00));
    assert_eq!(WinbondOwedBankRestore::new(0, 0x0290, 0xB0).bits, 0x80);
  }

  #[test]
  fn original_value_combines_current_bits_with_the_owed_bits() {
    assert_eq!(winbond_original_bank_select(0xB5, None), 0xB5);
    assert_eq!(winbond_original_bank_select(0xB5, Some(0x80)), 0xB0);
    assert_eq!(winbond_original_bank_select(0x95, Some(0x80)), 0x90);
    let owed = WinbondOwedBankRestore::new(1, 0x0290, 0xB0);
    assert!(owed.applies_to(1, 0x0290));
    assert!(!owed.applies_to(0, 0x0290));
    assert!(!owed.applies_to(1, 0x0A40));
  }

  #[test]
  fn vendor_id_requires_both_bytes() {
    assert!(is_winbond_vendor_id(0x5C, 0xA3));
    assert!(!is_winbond_vendor_id(0x5C, 0x12));
    assert!(!is_winbond_vendor_id(0xFF, 0xFF));
    assert!(!is_winbond_vendor_id(0xA3, 0x5C));
  }

  // --- "Temperature decode" ---

  #[test]
  fn systin_bytes_decode_as_signed_degrees() {
    // "Synthetic cases": 0x7D, 0x7E, 0xC9, 0xC8, 0x80, 0x00.
    for (raw, expected) in [
      (0x7D, Some(125.0)),
      (0x7E, None),
      (0xC9, Some(-55.0)),
      (0xC8, None),
      (0x80, None),
      (0x00, Some(0.0)),
      (0x28, Some(40.0)),
    ] {
      assert_eq!(decode_winbond_systin(raw), expected, "0x{raw:02X}");
    }
  }

  #[test]
  fn nine_bit_readings_decode_in_half_degrees() {
    // "Synthetic cases": 0x7D/0x00, 0x7D/0x80, 0xFF/0x00, 0xC8/0x80.
    for (high, low, expected) in [
      (0x7D, 0x00, Some(125.0)),
      (0x7D, 0x80, None),
      (0xFF, 0x00, Some(-1.0)),
      (0xC8, 0x80, None),
      (0x2D, 0x80, Some(45.5)),
      (0xC9, 0x00, Some(-55.0)),
      (0xFF, 0x80, Some(-0.5)),
    ] {
      assert_eq!(
        decode_winbond_9bit_temperature(high, low),
        expected,
        "0x{high:02X}/0x{low:02X}"
      );
    }
    // Reserved low bits 6:0 are ignored.
    assert_eq!(decode_winbond_9bit_temperature(0x2D, 0xFF), Some(45.5));
  }

  // --- "Fan inputs" and "Fan decode" ---

  fn registers(values: &[(WinbondHmRegister, u8)]) -> WinbondFanRegisters {
    let mut registers = WinbondFanRegisters::default();
    for &(register, value) in values {
      registers.insert(register, value);
    }
    registers
  }

  #[test]
  fn fixture_divisors() {
    // "Synthetic cases" fixture 1: 0x47=0x55, 0x4B=0x44, 0x4C=0x10,
    // 0x5D=0x04, 0x59=0x00.
    let fixture = registers(&[
      (HM_FAN_DIVISOR_I, 0x55),
      (HM_FAN_DIVISOR_II, 0x44),
      (HM_SMI_OVT_CONTROL, 0x10),
      (HM_VBAT_MONITOR_CONTROL, 0x04),
      (HM_FAN_DIVISOR_SELECTION, 0x00),
    ]);
    let divisors = dhg()
      .fans
      .iter()
      .map(|fan| winbond_fan_divisor(fan, &fixture).unwrap())
      .collect::<Vec<_>>();
    assert_eq!(divisors, [2, 2, 2, 1, 1]);

    // 0x47 bits 5:4 = 11, 0x5D bit 5 = 0: divisor 8.
    let fan1 = registers(&[(HM_FAN_DIVISOR_I, 0x30), (HM_VBAT_MONITOR_CONTROL, 0x00)]);
    assert_eq!(winbond_fan_divisor(fan(dhg(), "Fan 1"), &fan1), Some(8));
    // 0x59 bits 1:0 = 10, 0x4C bit 7 = 1: divisor 64.
    let fan4 = registers(&[(HM_SMI_OVT_CONTROL, 0x80), (HM_FAN_DIVISOR_SELECTION, 0x02)]);
    assert_eq!(winbond_fan_divisor(fan(dhg(), "Fan 4"), &fan4), Some(64));
    // 0x47 bits 5:4 = 01, 0x5D bit 5 = 1: divisor 32.
    let fan1 = registers(&[(HM_FAN_DIVISOR_I, 0x10), (HM_VBAT_MONITOR_CONTROL, 0x20)]);
    assert_eq!(winbond_fan_divisor(fan(dhg(), "Fan 1"), &fan1), Some(32));
    // Fan 5: 0x59 bit 7 and bits 3:2; Fan 3: 0x5D bit 7 and 0x4B bits 7:6.
    let fan5 = registers(&[(HM_FAN_DIVISOR_SELECTION, 0x8C)]);
    assert_eq!(winbond_fan_divisor(fan(dhg(), "Fan 5"), &fan5), Some(128));
    let fan3 = registers(&[(HM_FAN_DIVISOR_II, 0x40), (HM_VBAT_MONITOR_CONTROL, 0x80)]);
    assert_eq!(winbond_fan_divisor(fan(dhg(), "Fan 3"), &fan3), Some(32));
    // A divisor register that was not read leaves the divisor unknown.
    let missing = registers(&[(HM_FAN_DIVISOR_I, 0x55)]);
    assert_eq!(winbond_fan_divisor(fan(dhg(), "Fan 1"), &missing), None);
  }

  #[test]
  fn fixture_fan_counts() {
    assert_eq!(decode_winbond_fan(0x87, 2), WinbondFanReading::Rpm(5000));
    assert_eq!(decode_winbond_fan(0xFF, 2), WinbondFanReading::Saturated);
    assert_eq!(decode_winbond_fan(0x00, 2), WinbondFanReading::Invalid);
    assert_eq!(decode_winbond_fan(0x87, 1), WinbondFanReading::Rpm(10000));
    assert_eq!(decode_winbond_fan(0x96, 8), WinbondFanReading::Rpm(1125));
    assert_eq!(decode_winbond_fan(0x10, 64), WinbondFanReading::Rpm(1318));
    // "Divisor 1, counts 0x39, 0x3A": invalid (23 684 RPM), 23 275 RPM.
    assert_eq!(decode_winbond_fan(0x39, 1), WinbondFanReading::Invalid);
    assert_eq!(decode_winbond_fan(0x3A, 1), WinbondFanReading::Rpm(23275));
    assert_eq!(decode_winbond_fan(0x87, 32), WinbondFanReading::Rpm(312));
    assert_eq!(decode_winbond_fan(0xFE, 128), WinbondFanReading::Rpm(41));
  }

  #[test]
  fn fan_routing_follows_each_route() {
    let routing = WinbondConfigurationRouting {
      cr29: Some(0x00),
      cr24: Some(0x40),
    };
    // Fixture 1: 0x4D=0x95, 0x47=0x55: every fan routed.
    let fixture = registers(&[(HM_FAN_IN_OUT_CONTROL, 0x95), (HM_FAN_DIVISOR_I, 0x55)]);
    for fan in dhg().fans {
      assert_eq!(
        is_winbond_fan_routed(fan.route, &fixture, routing),
        Some(true),
        "{}",
        fan.label
      );
    }
    // "Synthetic cases": 0x4D bit 2 = 0; CR29 = 0x02; CR24 = 0x42.
    let fan2_off = registers(&[(HM_FAN_IN_OUT_CONTROL, 0x91), (HM_FAN_DIVISOR_I, 0x55)]);
    assert_eq!(
      is_winbond_fan_routed(fan(dhg(), "Fan 2").route, &fan2_off, routing),
      Some(false)
    );
    let gpio = WinbondConfigurationRouting {
      cr29: Some(0x02),
      ..routing
    };
    assert_eq!(
      is_winbond_fan_routed(fan(dhg(), "Fan 4").route, &fixture, gpio),
      Some(false)
    );
    let si = WinbondConfigurationRouting {
      cr24: Some(0x42),
      ..routing
    };
    assert_eq!(
      is_winbond_fan_routed(fan(dhg(), "Fan 5").route, &fixture, si),
      Some(false)
    );
    // FANINC4 / FANINC5 clear in 0x47.
    let no_tach = registers(&[(HM_FAN_IN_OUT_CONTROL, 0x95), (HM_FAN_DIVISOR_I, 0x50)]);
    for label in ["Fan 4", "Fan 5"] {
      assert_eq!(
        is_winbond_fan_routed(fan(dhg(), label).route, &no_tach, routing),
        Some(false),
        "{label}"
      );
    }
    // Unknown routing registers leave the fan unavailable.
    let unknown = WinbondConfigurationRouting::default();
    assert_eq!(
      is_winbond_fan_routed(fan(dhg(), "Fan 4").route, &fixture, unknown),
      None
    );
    assert_eq!(
      is_winbond_fan_routed(
        fan(dhg(), "Fan 1").route,
        &WinbondFanRegisters::default(),
        routing
      ),
      None
    );
  }
}
