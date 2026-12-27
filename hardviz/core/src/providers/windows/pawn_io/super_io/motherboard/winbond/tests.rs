//! Synthetic cases of `superio-winbond-w83627dhg.md` revision 1 ("Synthetic
//! cases for implementation review"), driven through the sampler with fake
//! `LpcIO` buses and a controllable monotonic clock. Every request runs the
//! full discovery loop (Nuvoton, Fintek and Winbond probes) when no path is
//! cached, then a sample transaction. All register values are synthetic, not
//! hardware observations.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::rc::Rc;

use super::super::rediscovery::SharedRediscovery;
use super::super::rediscovery::test_support::{BusEvent, TestBackend};
use super::super::{ActiveMotherboardSensors, MotherboardSamplerCore};
use super::*;

/// One observable `LpcIO` call, in order. HM index-port writes are checked by
/// the fake and folded into the read or write they address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
  SelectSlot(u8),
  FindBars,
  /// A write to a configuration index port (`0x2E` / `0x4E`).
  ConfigKey(u16, u8),
  ConfigRead(u8),
  ConfigWrite(u8, u8),
  /// An HM data-port read, with the bank the chip had selected for a banked
  /// index.
  HmRead(WinbondHmRegister),
  /// An HM data-port write, which the fake allows only to `0x4E`.
  BankWrite(u8),
}

const fn u(index: u8) -> WinbondHmRegister {
  WinbondHmRegister::Unbanked(index)
}

const fn b(bank: u8, index: u8) -> WinbondHmRegister {
  WinbondHmRegister::Banked { bank, index }
}

/// A synthetic Winbond-style chip: `0x87`, `0x87` enters configuration mode
/// and `0xAA` leaves it.
struct FakeChip {
  chip_id: u16,
  /// Chip IDs reported after each successive configuration entry, in order;
  /// once exhausted, the last one stays. Empty means `chip_id` throughout.
  entry_ids: RefCell<VecDeque<u16>>,
  current_id: Cell<Option<u16>>,
  global: RefCell<HashMap<u8, u8>>,
  ldn_b: RefCell<HashMap<u8, u8>>,
  unbanked: RefCell<HashMap<u8, u8>>,
  banked: RefCell<HashMap<(u8, u8), u8>>,
  /// HM `0x4E`.
  bank_select: Cell<u8>,
  /// `0x4F` with HBACS set, then clear.
  vendor: Cell<(u8, u8)>,
  in_configuration: Cell<bool>,
  pending_entry_key: Cell<bool>,
  selected_ldn: Cell<Option<u8>>,
}

impl FakeChip {
  /// "Synthetic cases" fixture 1: W83627DHG `0xA023` at base `0x0290`.
  fn dhg() -> Self {
    Self {
      chip_id: 0xA023,
      entry_ids: RefCell::new(VecDeque::new()),
      current_id: Cell::new(None),
      global: RefCell::new(HashMap::from([
        (0x22, 0xFF),
        (0x23, 0x00),
        (0x24, 0x40),
        (0x26, 0x00),
        (0x29, 0x00),
      ])),
      ldn_b: RefCell::new(HashMap::from([(0x30, 0x01), (0x60, 0x02), (0x61, 0x90)])),
      unbanked: RefCell::new(HashMap::from([
        (0x40, 0x03),
        (0x18, 0x43),
        (0x49, 0x00),
        (0x27, 0x28),
        (0x4D, 0x95),
        (0x47, 0x55),
        (0x4B, 0x44),
        (0x4C, 0x10),
        (0x28, 0x87),
        (0x29, 0xFF),
        (0x2A, 0x00),
        (0x3F, 0x87),
      ])),
      banked: RefCell::new(HashMap::from([
        ((1, 0x52), 0x00),
        ((1, 0x50), 0x2D),
        ((1, 0x51), 0x80),
        ((2, 0x52), 0x00),
        ((2, 0x50), 0xC9),
        ((2, 0x51), 0x00),
        ((0, 0x5D), 0x04),
        ((0, 0x59), 0x00),
        ((5, 0x53), 0x87),
      ])),
      bank_select: Cell::new(0x80),
      vendor: Cell::new((0x5C, 0xA3)),
      in_configuration: Cell::new(false),
      pending_entry_key: Cell::new(false),
      selected_ldn: Cell::new(None),
    }
  }

  /// "Synthetic cases" fixture 2: `0xB071` with the same values and
  /// `0x7C` = `0x00`, without the DHG-only registers, so any read of them
  /// panics.
  fn b07() -> Self {
    let chip = Self {
      chip_id: 0xB071,
      ..Self::dhg()
    };
    chip.global.borrow_mut().remove(&0x24);
    chip.unbanked.borrow_mut().remove(&0x2A);
    chip.unbanked.borrow_mut().remove(&0x4B);
    chip
      .banked
      .borrow_mut()
      .retain(|(bank, _), _| *bank != 2 && *bank != 5);
    chip.set_hm(0x7C, 0x00);
    chip
  }

  fn with_chip_id(chip_id: u16) -> Self {
    Self {
      chip_id,
      ..Self::dhg()
    }
  }

  fn reported_id(&self) -> u16 {
    self.current_id.get().unwrap_or(self.chip_id)
  }

  fn set_global(&self, register: u8, value: u8) {
    self.global.borrow_mut().insert(register, value);
  }

  fn set_base(&self, base: u16) {
    let [high, low] = base.to_be_bytes();
    self.ldn_b.borrow_mut().insert(0x60, high);
    self.ldn_b.borrow_mut().insert(0x61, low);
  }

  fn set_hm(&self, index: u8, value: u8) {
    self.unbanked.borrow_mut().insert(index, value);
  }

  fn set_banked(&self, bank: u8, index: u8, value: u8) {
    self.banked.borrow_mut().insert((bank, index), value);
  }

  fn base(&self) -> u16 {
    let ldn_b = self.ldn_b.borrow();
    u16::from_be_bytes([ldn_b[&0x60], ldn_b[&0x61]])
  }
}

/// A fake `LpcIO` handle with an optional chip behind each slot. It applies
/// the module's port authorization and panics on any write outside the
/// spec's allowed writes, on a `0x4E` write that changes bits 6:3, and on any
/// never-read HM register.
struct FakeBus {
  chips: [Option<FakeChip>; 2],
  selected_slot: Cell<Option<u8>>,
  bars: RefCell<Vec<u16>>,
  bars_slot: Cell<Option<u8>>,
  hm_index: Cell<Option<u8>>,
  /// Every HM index-port write, in order. Kept apart from `ops`, which folds
  /// an index write into the read or write it addresses.
  hm_index_writes: RefCell<Vec<u8>>,
  ops: RefCell<Vec<Op>>,
  hm_ports: RefCell<BTreeSet<u16>>,
  failed_config_reads: RefCell<Vec<u8>>,
  failed_hm_reads: RefCell<Vec<WinbondHmRegister>>,
  /// `(value, n)`: the `n`-th (1-based) `0x4E` write of `value` in the
  /// current operation log fails.
  failed_bank_writes: RefCell<Vec<(u8, usize)>>,
  fail_config_exit: Cell<bool>,
  fail_second_entry_key: Cell<bool>,
}

impl FakeBus {
  fn new(slot0: Option<FakeChip>, slot1: Option<FakeChip>) -> Self {
    Self {
      chips: [slot0, slot1],
      selected_slot: Cell::new(None),
      bars: RefCell::new(Vec::new()),
      bars_slot: Cell::new(None),
      hm_index: Cell::new(None),
      hm_index_writes: RefCell::new(Vec::new()),
      ops: RefCell::new(Vec::new()),
      hm_ports: RefCell::new(BTreeSet::new()),
      failed_config_reads: RefCell::new(Vec::new()),
      failed_hm_reads: RefCell::new(Vec::new()),
      failed_bank_writes: RefCell::new(Vec::new()),
      fail_config_exit: Cell::new(false),
      fail_second_entry_key: Cell::new(false),
    }
  }

  fn on_slot(slot: u8, chip: FakeChip) -> Self {
    match slot {
      0 => Self::new(Some(chip), None),
      _ => Self::new(None, Some(chip)),
    }
  }

  fn chip(&self, slot: u8) -> &FakeChip {
    self.chips[slot as usize].as_ref().expect("chip on slot")
  }

  fn selected_chip(&self) -> Option<&FakeChip> {
    let slot = self.selected_slot.get().expect("a slot is selected");
    self.chips[slot as usize].as_ref()
  }

  /// The chip whose BARs `ioctl_find_bars` recorded.
  fn hm_chip(&self) -> &FakeChip {
    let slot = self.bars_slot.get().expect("BARs belong to a slot");
    self.chip(slot)
  }

  fn record(&self, op: Op) {
    self.ops.borrow_mut().push(op);
  }

  fn ops(&self) -> Vec<Op> {
    self.ops.borrow().clone()
  }

  fn clear_ops(&self) {
    self.ops.borrow_mut().clear();
    self.hm_index_writes.borrow_mut().clear();
  }

  fn fail_read(&self, register: WinbondHmRegister) {
    self.failed_hm_reads.borrow_mut().push(register);
  }

  fn fail_bank_write(&self, value: u8, occurrence: usize) {
    self
      .failed_bank_writes
      .borrow_mut()
      .push((value, occurrence));
  }

  fn hm_reads(&self) -> Vec<WinbondHmRegister> {
    self
      .ops()
      .into_iter()
      .filter_map(|op| match op {
        Op::HmRead(register) => Some(register),
        _ => None,
      })
      .collect()
  }

  fn bank_writes(&self) -> Vec<u8> {
    bank_writes(&self.ops())
  }

  fn count(&self, wanted: Op) -> usize {
    self.ops().into_iter().filter(|op| *op == wanted).count()
  }

  fn has_hm_access(&self) -> bool {
    self
      .ops()
      .iter()
      .any(|op| matches!(op, Op::HmRead(_) | Op::BankWrite(_)))
  }

  /// The operations after the last configuration-key write: one sample
  /// transaction, since samples never write a key.
  fn sample_ops(&self) -> Vec<Op> {
    let ops = self.ops();
    let start = ops
      .iter()
      .rposition(|op| matches!(op, Op::ConfigKey(..)))
      .map_or(0, |position| position + 1);
    ops[start..].to_vec()
  }

  /// The Winbond probe's operations, from its slot selection through its
  /// exit. It is the only probe that reads `CR26` on these fixtures; the
  /// other probes read only the chip ID of an ID outside their tables.
  fn winbond_probe_ops(&self) -> Vec<Op> {
    let ops = self.ops();
    let gate = ops
      .iter()
      .position(|op| *op == Op::ConfigRead(0x26))
      .expect("the Winbond probe ran");
    let start = ops[..gate]
      .iter()
      .rposition(|op| matches!(op, Op::SelectSlot(_)))
      .expect("the probe selected its slot");
    let end = gate
      + ops[gate..]
        .iter()
        .position(|op| matches!(op, Op::ConfigKey(_, 0xAA)))
        .expect("the probe exited")
      + 1;
    ops[start..end].to_vec()
  }

  fn require_authorized(&self, port: u16) -> Result<(), String> {
    if self.bars.borrow().contains(&(port & !0x0007)) {
      Ok(())
    } else {
      Err(format!("port 0x{port:04X} is not authorized"))
    }
  }
}

fn bank_writes(ops: &[Op]) -> Vec<u8> {
  ops
    .iter()
    .filter_map(|op| match op {
      Op::BankWrite(value) => Some(*value),
      _ => None,
    })
    .collect()
}

impl LpcIoOps for FakeBus {
  fn select_lpc_slot(&self, slot: u64) -> Result<(), String> {
    let slot = u8::try_from(slot).expect("slot fits u8");
    self.record(Op::SelectSlot(slot));
    // Selecting a slot resets the module state and its BAR list.
    self.bars.borrow_mut().clear();
    self.bars_slot.set(None);
    self.selected_slot.set(Some(slot));
    Ok(())
  }

  fn find_lpc_bars(&self) -> Result<(), String> {
    self.record(Op::FindBars);
    let chip = self.selected_chip().expect("BARs found on an empty slot");
    assert!(
      chip.in_configuration.get(),
      "BARs found outside configuration mode"
    );
    assert_eq!(
      chip.selected_ldn.get(),
      Some(0x0B),
      "BARs found before LDN B"
    );
    let ops = self.ops();
    assert!(
      ops.contains(&Op::ConfigRead(0x60)) && ops.contains(&Op::ConfigRead(0x61)),
      "BARs found before base discovery"
    );
    let base = chip.base();
    if base != 0x0000 && base != 0xFFFF && base >= 0x0100 {
      let recorded = if base & 0x0007 == 0x0005 {
        base & !0x0007
      } else {
        base
      };
      self.bars.borrow_mut().push(recorded);
    }
    self.bars_slot.set(self.selected_slot.get());
    Ok(())
  }

  fn pio_inb(&self, port: u16) -> Result<u8, String> {
    self.require_authorized(port)?;
    let chip = self.hm_chip();
    assert_eq!(port, chip.base() + 6, "read of a port other than HM data");
    self.hm_ports.borrow_mut().insert(port);
    let index = self.hm_index.get().expect("HM index selected first");
    let register = if (0x50..=0x5F).contains(&index) {
      b(chip.bank_select.get() & 0x07, index)
    } else {
      u(index)
    };
    if let WinbondHmRegister::Unbanked(0x41 | 0x42 | 0x45 | 0x7D)
    | WinbondHmRegister::Banked { bank: 4 | 6, .. } = register
    {
      panic!("read of never-read HM register {register:?}");
    }
    self.record(Op::HmRead(register));
    if self.failed_hm_reads.borrow().contains(&register) {
      return Err(format!("simulated HM {register:?} failure"));
    }
    Ok(match register {
      WinbondHmRegister::Unbanked(0x4E) => chip.bank_select.get(),
      WinbondHmRegister::Unbanked(0x4F) => {
        let (with_hbacs, without_hbacs) = chip.vendor.get();
        if chip.bank_select.get() & 0x80 != 0 {
          with_hbacs
        } else {
          without_hbacs
        }
      }
      WinbondHmRegister::Unbanked(index) => *chip
        .unbanked
        .borrow()
        .get(&index)
        .unwrap_or_else(|| panic!("read of unmapped HM register 0x{index:02X}")),
      WinbondHmRegister::Banked { bank, index } => {
        *chip.banked.borrow().get(&(bank, index)).unwrap_or_else(|| {
          panic!("read of unmapped HM register bank {bank} 0x{index:02X}")
        })
      }
    })
  }

  fn pio_outb(&self, port: u16, value: u8) -> Result<(), String> {
    if port == 0x2E || port == 0x4E {
      let slot = self.selected_slot.get().expect("a slot is selected");
      let expected = slot_ports(slot).expect("known slot").0;
      assert_eq!(port, expected, "configuration write to another slot's pair");
      self.record(Op::ConfigKey(port, value));
      let Some(chip) = self.selected_chip() else {
        return Ok(());
      };
      match value {
        0x87 if chip.pending_entry_key.get() => {
          if self.fail_second_entry_key.get() {
            return Err("simulated entry key failure".to_string());
          }
          chip.pending_entry_key.set(false);
          chip.in_configuration.set(true);
          if let Some(id) = chip.entry_ids.borrow_mut().pop_front() {
            chip.current_id.set(Some(id));
          }
        }
        0x87 => chip.pending_entry_key.set(true),
        0xAA => {
          chip.pending_entry_key.set(false);
          if self.fail_config_exit.get() {
            return Err("simulated config exit failure".to_string());
          }
          chip.in_configuration.set(false);
          chip.selected_ldn.set(None);
        }
        // The ITE probe's keys, which this chip ignores.
        _ => chip.pending_entry_key.set(false),
      }
      return Ok(());
    }

    self.require_authorized(port)?;
    let chip = self.hm_chip();
    self.hm_ports.borrow_mut().insert(port);
    if port == chip.base() + 5 {
      self.hm_index_writes.borrow_mut().push(value);
      self.hm_index.set(Some(value));
      return Ok(());
    }
    assert_eq!(
      port,
      chip.base() + 6,
      "write to a port other than HM index/data"
    );
    assert_eq!(
      self.hm_index.get(),
      Some(0x4E),
      "HM data write 0x{value:02X} to a register other than 0x4E"
    );
    assert_eq!(
      value & 0x78,
      chip.bank_select.get() & 0x78,
      "0x4E write 0x{value:02X} changes bits 6:3"
    );
    self.record(Op::BankWrite(value));
    let occurrence = self.count(Op::BankWrite(value));
    if self
      .failed_bank_writes
      .borrow()
      .contains(&(value, occurrence))
    {
      return Err(format!("simulated 0x4E=0x{value:02X} write failure"));
    }
    chip.bank_select.set(value);
    Ok(())
  }

  fn superio_inb(&self, register: u8) -> Result<u8, String> {
    self.record(Op::ConfigRead(register));
    let Some(chip) = self.selected_chip() else {
      return Ok(0xFF);
    };
    if !chip.in_configuration.get() {
      return Ok(0xFF);
    }
    if self.failed_config_reads.borrow().contains(&register) {
      return Err(format!("simulated CR{register:02X} failure"));
    }
    Ok(match register {
      0x20 => (chip.reported_id() >> 8) as u8,
      0x21 => chip.reported_id() as u8,
      0x30 | 0x60 | 0x61 => {
        assert_eq!(
          chip.selected_ldn.get(),
          Some(0x0B),
          "LDN register before LDN B"
        );
        chip.ldn_b.borrow()[&register]
      }
      _ => *chip.global.borrow().get(&register).unwrap_or_else(|| {
        panic!("read of undocumented configuration register 0x{register:02X}")
      }),
    })
  }

  fn superio_outb(&self, register: u8, value: u8) -> Result<(), String> {
    self.record(Op::ConfigWrite(register, value));
    match (register, value) {
      (0x07, 0x0B) => {
        if let Some(chip) = self.selected_chip()
          && chip.in_configuration.get()
        {
          chip.selected_ldn.set(Some(value));
        }
      }
      // The ITE probe's exit on the same handle; never from this document.
      (0x02, 0x02) => {}
      _ => panic!(
        "configuration write 0x{register:02X}=0x{value:02X} outside the allow-list"
      ),
    }
    Ok(())
  }
}

/// Lets a fake backend hand out shared buses that a test inspects after the
/// sampler has used them.
impl LpcIoOps for Rc<FakeBus> {
  fn select_lpc_slot(&self, slot: u64) -> Result<(), String> {
    (**self).select_lpc_slot(slot)
  }

  fn find_lpc_bars(&self) -> Result<(), String> {
    (**self).find_lpc_bars()
  }

  fn pio_inb(&self, port: u16) -> Result<u8, String> {
    (**self).pio_inb(port)
  }

  fn pio_outb(&self, port: u16, value: u8) -> Result<(), String> {
    (**self).pio_outb(port, value)
  }

  fn superio_inb(&self, register: u8) -> Result<u8, String> {
    (**self).superio_inb(register)
  }

  fn superio_outb(&self, register: u8, value: u8) -> Result<(), String> {
    (**self).superio_outb(register, value)
  }
}

type WinbondBackend = TestBackend<Rc<FakeBus>>;

/// A sampler whose discovery attempts open the prepared buses in order.
struct Harness {
  backend: WinbondBackend,
  sampler: MotherboardSamplerCore<WinbondBackend>,
  buses: Vec<Rc<FakeBus>>,
}

impl Harness {
  fn new(buses: Vec<FakeBus>) -> Self {
    let buses: Vec<Rc<FakeBus>> = buses.into_iter().map(Rc::new).collect();
    let queue = RefCell::new(buses.iter().map(Rc::clone).collect::<VecDeque<_>>());
    let backend = TestBackend::new(Rc::new(RefCell::new(Vec::new())), move || {
      queue
        .borrow_mut()
        .pop_front()
        .expect("a prepared bus for every attempt")
    });
    let sampler = MotherboardSamplerCore::new(backend.clone(), SharedRediscovery::new());
    Self {
      backend,
      sampler,
      buses,
    }
  }

  fn on_slot0(chip: FakeChip) -> Self {
    Self::new(vec![FakeBus::on_slot(0, chip)])
  }

  fn bus(&self) -> &FakeBus {
    &self.buses[0]
  }

  fn request(
    &mut self,
    ms: u64,
  ) -> Result<MotherboardSensorSample, MotherboardSensorError> {
    self.backend.set_ms(ms);
    self.sampler.sample()
  }

  fn owed_restore(&self) -> Option<WinbondOwedBankRestore> {
    self
      .sampler
      .rediscovery
      .lock_owed_cleanup()
      .winbond_bank_restore()
  }

  fn is_winbond_path(&self) -> bool {
    matches!(
      self.sampler.active,
      Some(ActiveMotherboardSensors::Winbond(_))
    )
  }
}

/// Detect on `slot` directly and hand the bus to the active path with a
/// clear operation log, for checks of the partial-sample diagnostics.
fn activate(bus: FakeBus, slot: u8) -> ActiveWinbondSensors<FakeBus> {
  let detected =
    ActiveWinbondSensors::discover_slot(&bus, slot, &mut OwedCleanup::default())
      .expect("detection succeeds")
      .expect("a Winbond path");
  bus.clear_ops();
  ActiveWinbondSensors::new(bus, detected)
}

fn probe(bus: &FakeBus, slot: u8) -> SlotProbe<DetectedWinbondSlot> {
  ActiveWinbondSensors::probe_slot(bus, slot, &mut OwedCleanup::default())
}

fn temperatures(sample: &MotherboardSensorSample) -> Vec<(&str, f32)> {
  sample
    .temperatures
    .iter()
    .map(|temperature| (temperature.name.as_str(), temperature.temperature))
    .collect()
}

fn temperature_labels(sample: &MotherboardSensorSample) -> Vec<&str> {
  sample
    .temperatures
    .iter()
    .map(|temperature| temperature.name.as_str())
    .collect()
}

fn temperature(sample: &MotherboardSensorSample, label: &str) -> Option<f32> {
  sample
    .temperatures
    .iter()
    .find(|temperature| temperature.name == label)
    .map(|temperature| temperature.temperature)
}

fn fans(sample: &MotherboardSensorSample) -> Vec<(&str, Option<u32>, FanSpeedStatus)> {
  sample
    .fan_speeds
    .iter()
    .map(|fan| (fan.name.as_str(), fan.rpm, fan.status))
    .collect()
}

fn fan(
  sample: &MotherboardSensorSample,
  label: &str,
) -> Option<(Option<u32>, FanSpeedStatus)> {
  sample
    .fan_speeds
    .iter()
    .find(|fan| fan.name == label)
    .map(|fan| (fan.rpm, fan.status))
}

fn reads_bank(reads: &[WinbondHmRegister], wanted: u8) -> bool {
  reads.iter().any(
    |register| matches!(register, WinbondHmRegister::Banked { bank, .. } if *bank == wanted),
  )
}

const DHG_FAILURE_PREFIX: &str = "Experimental W83627DHG motherboard sensor path failed";
const HARDWARE_STATE_PREFIX: &str =
  "Experimental Winbond motherboard sensor path failed: hardware state";

// --- "Synthetic cases" fixtures 1 and 2 ---

#[test]
fn fixture_one_w83627dhg_on_slot_zero() {
  let mut harness = Harness::on_slot0(FakeChip::dhg());

  let sample = harness.request(0).unwrap();

  assert!(harness.is_winbond_path());
  // Detection steps 2-7 of the Winbond probe, the last one on slot 0.
  assert_eq!(
    harness.bus().winbond_probe_ops(),
    [
      Op::SelectSlot(0),
      Op::ConfigKey(0x2E, 0x87),
      Op::ConfigKey(0x2E, 0x87),
      Op::ConfigRead(0x20),
      Op::ConfigRead(0x21),
      Op::ConfigRead(0x26),
      Op::ConfigRead(0x22),
      Op::ConfigRead(0x23),
      Op::ConfigRead(0x29),
      Op::ConfigRead(0x24),
      Op::ConfigWrite(0x07, 0x0B),
      Op::ConfigRead(0x30),
      Op::ConfigRead(0x60),
      Op::ConfigRead(0x61),
      Op::FindBars,
      Op::HmRead(u(0x4E)),
      Op::BankWrite(0x80),
      Op::HmRead(u(0x4F)),
      Op::BankWrite(0x00),
      Op::HmRead(u(0x4F)),
      Op::BankWrite(0x80),
      Op::ConfigKey(0x2E, 0xAA),
    ]
  );
  // Sampling steps 1-6.
  assert_eq!(
    harness.bus().sample_ops(),
    [
      Op::HmRead(u(0x4E)),
      Op::HmRead(u(0x40)),
      Op::HmRead(u(0x18)),
      Op::HmRead(u(0x27)),
      Op::HmRead(u(0x49)),
      Op::BankWrite(0x81),
      Op::HmRead(b(1, 0x52)),
      Op::HmRead(b(1, 0x50)),
      Op::HmRead(b(1, 0x51)),
      Op::BankWrite(0x82),
      Op::HmRead(b(2, 0x52)),
      Op::HmRead(b(2, 0x50)),
      Op::HmRead(b(2, 0x51)),
      Op::HmRead(u(0x4D)),
      Op::HmRead(u(0x47)),
      Op::HmRead(u(0x4C)),
      Op::HmRead(u(0x4B)),
      Op::BankWrite(0x80),
      Op::HmRead(b(0, 0x5D)),
      Op::HmRead(b(0, 0x59)),
      Op::HmRead(u(0x28)),
      Op::HmRead(u(0x29)),
      Op::HmRead(u(0x2A)),
      Op::HmRead(u(0x3F)),
      Op::BankWrite(0x85),
      Op::HmRead(b(5, 0x53)),
      Op::BankWrite(0x80),
    ]
  );
  assert_eq!(
    *harness.bus().hm_ports.borrow(),
    BTreeSet::from([0x0295, 0x0296])
  );
  assert_eq!(
    temperatures(&sample),
    [("SYSTIN", 40.0), ("CPUTIN", 45.5), ("AUXTIN", -55.0)]
  );
  // Fan 2 is saturated and so unavailable: omitted. Fan 3 is invalid.
  assert_eq!(
    fans(&sample),
    [
      ("Fan 1", Some(5000), FanSpeedStatus::Active),
      ("Fan 3", None, FanSpeedStatus::Invalid),
      ("Fan 4", Some(10000), FanSpeedStatus::Active),
      ("Fan 5", Some(10000), FanSpeedStatus::Active),
    ]
  );
  for source in sample
    .temperatures
    .iter()
    .map(|temperature| &temperature.source)
    .chain(sample.fan_speeds.iter().map(|fan| &fan.source))
  {
    assert_eq!(source, "W83627DHG / Super I/O");
  }
  assert_eq!(
    sample.super_io_identification,
    Some(crate::models::SuperIoIdentification::Chip(
      "W83627DHG".into()
    ))
  );
  assert!(harness.owed_restore().is_none());
  assert_eq!(
    harness.sampler.readout().fan_support,
    SensorSupport::Supported
  );
}

#[test]
fn fixture_one_partial_diagnostic_and_summary() {
  let active = activate(FakeBus::on_slot(0, FakeChip::dhg()), 0);

  let (_, partial_failures) = active.collect_sample_unlocked(&mut None).result.unwrap();

  assert_eq!(
    partial_failures,
    ["Fan 2 count is saturated (0xFF) at divisor 2 and is unavailable"]
  );
  assert_eq!(
    active.diagnostic_summary(),
    "active chip=W83627DHG raw_id=0xA023 slot=0 hm_base=0x0290 \
     hm_ports=0x0295/0x0296 cr29=0x00 cr24=0x40"
  );
}

#[test]
fn fixture_two_shared_b07_row() {
  let mut harness = Harness::on_slot0(FakeChip::b07());

  let sample = harness.request(0).unwrap();

  assert!(harness.is_winbond_path());
  let probe = harness.bus().winbond_probe_ops();
  assert!(!probe.contains(&Op::ConfigRead(0x24)), "{probe:?}");
  // No read of bank 2, 0x2A, 0x4B or bank 5.
  assert_eq!(
    harness.bus().sample_ops(),
    [
      Op::HmRead(u(0x4E)),
      Op::HmRead(u(0x40)),
      Op::HmRead(u(0x18)),
      Op::HmRead(u(0x7C)),
      Op::HmRead(u(0x27)),
      Op::HmRead(u(0x49)),
      Op::BankWrite(0x81),
      Op::HmRead(b(1, 0x52)),
      Op::HmRead(b(1, 0x50)),
      Op::HmRead(b(1, 0x51)),
      Op::HmRead(u(0x4D)),
      Op::HmRead(u(0x47)),
      Op::HmRead(u(0x4C)),
      Op::BankWrite(0x80),
      Op::HmRead(b(0, 0x5D)),
      Op::HmRead(b(0, 0x59)),
      Op::HmRead(u(0x28)),
      Op::HmRead(u(0x29)),
      Op::HmRead(u(0x3F)),
      Op::BankWrite(0x80),
    ]
  );
  assert_eq!(temperatures(&sample), [("SYSTIN", 40.0), ("CPUTIN", 45.5)]);
  // Fan 3 and Fan 5 are never read; Fan 4 keeps its label.
  assert_eq!(
    fans(&sample),
    [
      ("Fan 1", Some(5000), FanSpeedStatus::Active),
      ("Fan 4", Some(10000), FanSpeedStatus::Active),
    ]
  );
  assert_eq!(
    sample.temperatures[0].source,
    "W83627DHG-P / W83527HG / Super I/O"
  );
}

// --- "Synthetic cases": fan divisors and counts ---

#[test]
fn fixture_fan_divisor_bits() {
  // 0x47 bits 5:4 = 11, 0x5D bit 5 = 0, count 0x96: divisor 8, 1125 RPM.
  let chip = FakeChip::dhg();
  chip.set_hm(0x47, 0x75);
  chip.set_hm(0x28, 0x96);
  let mut harness = Harness::on_slot0(chip);
  let sample = harness.request(0).unwrap();
  assert_eq!(
    fan(&sample, "Fan 1"),
    Some((Some(1125), FanSpeedStatus::Active))
  );

  // CPUFANIN1: 0x59 bits 1:0 = 10, 0x4C bit 7 = 1, count 0x10: divisor 64,
  // 1318 RPM.
  let chip = FakeChip::dhg();
  chip.set_banked(0, 0x59, 0x02);
  chip.set_hm(0x4C, 0x90);
  chip.set_hm(0x3F, 0x10);
  let mut harness = Harness::on_slot0(chip);
  let sample = harness.request(0).unwrap();
  assert_eq!(
    fan(&sample, "Fan 4"),
    Some((Some(1318), FanSpeedStatus::Active))
  );
}

#[test]
fn fixture_divisor_one_ceiling() {
  // Divisor 1, counts 0x39 and 0x3A: invalid (23 684 RPM), 23 275 RPM.
  for (count, expected) in [
    (0x39, (None, FanSpeedStatus::Invalid)),
    (0x3A, (Some(23_275), FanSpeedStatus::Active)),
  ] {
    let chip = FakeChip::dhg();
    chip.set_hm(0x3F, count);
    let mut harness = Harness::on_slot0(chip);
    let sample = harness.request(0).unwrap();
    assert_eq!(fan(&sample, "Fan 4"), Some(expected), "0x{count:02X}");
  }
}

// --- "Synthetic cases": temperature decode ---

#[test]
fn fixture_systin_bytes() {
  for (raw, expected) in [
    (0x7D, Some(125.0)),
    (0x7E, None),
    (0xC9, Some(-55.0)),
    (0xC8, None),
    (0x80, None),
    (0x00, Some(0.0)),
  ] {
    let chip = FakeChip::dhg();
    chip.set_hm(0x27, raw);
    let mut harness = Harness::on_slot0(chip);
    let sample = harness.request(0).unwrap();
    assert_eq!(temperature(&sample, "SYSTIN"), expected, "0x{raw:02X}");
    // Not clamped, not zero, and the sibling channels stay.
    assert_eq!(
      sample.temperatures.len(),
      2 + usize::from(expected.is_some()),
      "0x{raw:02X}"
    );
  }
}

#[test]
fn fixture_cputin_bytes() {
  for (high, low, expected) in [
    (0x7D, 0x00, Some(125.0)),
    (0x7D, 0x80, None),
    (0xFF, 0x00, Some(-1.0)),
    (0xC8, 0x80, None),
  ] {
    let chip = FakeChip::dhg();
    chip.set_banked(1, 0x50, high);
    chip.set_banked(1, 0x51, low);
    let mut harness = Harness::on_slot0(chip);
    let sample = harness.request(0).unwrap();
    assert_eq!(
      temperature(&sample, "CPUTIN"),
      expected,
      "0x{high:02X}/0x{low:02X}"
    );
    assert_eq!(temperature(&sample, "SYSTIN"), Some(40.0));
  }
}

// --- "Synthetic cases": per-input gates ---

#[test]
fn fixture_ovt_interrupt_mode_skips_systin_only() {
  let chip = FakeChip::dhg();
  chip.set_hm(0x18, 0x53);
  let mut harness = Harness::on_slot0(chip);

  let sample = harness.request(0).unwrap();

  assert!(!harness.bus().hm_reads().contains(&u(0x27)));
  assert_eq!(temperature_labels(&sample), ["CPUTIN", "AUXTIN"]);
  assert_eq!(sample.fan_speeds.len(), 4);
}

#[test]
fn fixture_stop_or_ovtmod_skips_the_cputin_reading() {
  for hm52 in [0x02, 0x01] {
    let chip = FakeChip::dhg();
    chip.set_banked(1, 0x52, hm52);
    let mut harness = Harness::on_slot0(chip);

    let sample = harness.request(0).unwrap();

    let reads = harness.bus().hm_reads();
    assert!(reads.contains(&b(1, 0x52)), "0x{hm52:02X}");
    assert!(!reads.contains(&b(1, 0x50)), "0x{hm52:02X}");
    assert!(!reads.contains(&b(1, 0x51)), "0x{hm52:02X}");
    assert_eq!(
      temperature_labels(&sample),
      ["SYSTIN", "AUXTIN"],
      "0x{hm52:02X}"
    );
  }
}

#[test]
fn fixture_peci_source_select() {
  // 0x49 = 0x02: no bank 1 select or read for CPUTIN; AUXTIN still read.
  let chip = FakeChip::dhg();
  chip.set_hm(0x49, 0x02);
  let mut harness = Harness::on_slot0(chip);
  let sample = harness.request(0).unwrap();
  assert!(!harness.bus().bank_writes().contains(&0x81));
  assert!(!reads_bank(&harness.bus().hm_reads(), 1));
  assert_eq!(temperature_labels(&sample), ["SYSTIN", "AUXTIN"]);

  // 0x49 = 0x20 on DHG: AUXTIN not read.
  let chip = FakeChip::dhg();
  chip.set_hm(0x49, 0x20);
  let mut harness = Harness::on_slot0(chip);
  let sample = harness.request(0).unwrap();
  assert!(!harness.bus().bank_writes().contains(&0x82));
  assert!(!reads_bank(&harness.bus().hm_reads(), 2));
  assert_eq!(temperature_labels(&sample), ["SYSTIN", "CPUTIN"]);
}

#[test]
fn fixture_b07_temperature_selection() {
  // 0x7C = 0x08: SYSTIN not read; then 0x10: CPUTIN not read.
  let chip = FakeChip::b07();
  chip.set_hm(0x7C, 0x08);
  let mut harness = Harness::on_slot0(chip);
  let sample = harness.request(0).unwrap();
  assert!(!harness.bus().hm_reads().contains(&u(0x27)));
  assert_eq!(temperature_labels(&sample), ["CPUTIN"]);

  let chip = FakeChip::b07();
  chip.set_hm(0x7C, 0x10);
  let mut harness = Harness::on_slot0(chip);
  let sample = harness.request(0).unwrap();
  assert!(!harness.bus().bank_writes().contains(&0x81));
  assert!(!reads_bank(&harness.bus().hm_reads(), 1));
  assert_eq!(temperature_labels(&sample), ["SYSTIN"]);
}

#[test]
fn fixture_monitoring_not_running_makes_every_input_unavailable() {
  for hm40 in [0x02, 0x0B, 0xFF] {
    let chip = FakeChip::dhg();
    chip.set_hm(0x40, hm40);
    let mut harness = Harness::on_slot0(chip);

    let failure = harness.request(0).unwrap_err();

    assert_eq!(
      failure.to_string(),
      format!(
        "{HARDWARE_STATE_PREFIX} (W83627DHG): hardware monitoring is not running \
         (HM 0x40=0x{hm40:02X})"
      )
    );
    assert!(!failure.offers_pawnio_guidance());
    // No temperature or count read, and nothing written, so no restore.
    assert_eq!(
      harness.bus().sample_ops(),
      [Op::HmRead(u(0x4E)), Op::HmRead(u(0x40))],
      "0x{hm40:02X}"
    );
    // A failed sample keeps the cached path and starts no detection.
    assert!(harness.is_winbond_path());
  }
}

/// A fixture change applied to the fixture 1 chip.
type ConfigureChip = fn(&FakeChip);

#[test]
fn fixture_unrouted_fans_are_never_read() {
  // 0x4D bit 2 = 0; CR29 = 0x02; DHG CR24 = 0x42.
  let cases: [(ConfigureChip, &str, WinbondHmRegister); 3] = [
    (|chip| chip.set_hm(0x4D, 0x91), "Fan 2", u(0x29)),
    (|chip| chip.set_global(0x29, 0x02), "Fan 4", u(0x3F)),
    (|chip| chip.set_global(0x24, 0x42), "Fan 5", b(5, 0x53)),
  ];
  for (configure, label, count) in cases {
    let chip = FakeChip::dhg();
    configure(&chip);
    let mut harness = Harness::on_slot0(chip);

    let sample = harness.request(0).unwrap();

    assert!(!harness.bus().hm_reads().contains(&count), "{label}");
    assert!(fan(&sample, label).is_none(), "{label}");
    // The other routed fans keep their labels.
    assert_eq!(
      fan(&sample, "Fan 1"),
      Some((Some(5000), FanSpeedStatus::Active)),
      "{label}"
    );
  }
}

#[test]
fn failed_routing_read_leaves_only_its_fan_unavailable() {
  // "Detection" step 8: a failed CR29 read leaves Fan 4 unavailable while
  // the path stays cached.
  let bus = FakeBus::on_slot(0, FakeChip::dhg());
  bus.failed_config_reads.borrow_mut().push(0x29);
  let mut harness = Harness::new(vec![bus]);

  let sample = harness.request(0).unwrap();

  assert!(harness.is_winbond_path());
  assert!(!harness.bus().hm_reads().contains(&u(0x3F)));
  assert!(fan(&sample, "Fan 4").is_none());
  assert!(fan(&sample, "Fan 5").is_some());
}

// --- "Synthetic cases": detection gates ---

#[test]
fn fixture_refused_detection_gates_issue_no_hm_access() {
  let mut cases: Vec<FakeChip> = [0x0295, 0x0292, 0x00F8, 0x1000]
    .into_iter()
    .map(|base| {
      let chip = FakeChip::dhg();
      chip.set_base(base);
      chip
    })
    .collect();
  let inactive = FakeChip::dhg();
  inactive.ldn_b.borrow_mut().insert(0x30, 0x00);
  cases.push(inactive);
  let powered_down = FakeChip::dhg();
  powered_down.set_global(0x22, 0xBF);
  cases.push(powered_down);
  let locked = FakeChip::dhg();
  locked.set_global(0x26, 0x20);
  cases.push(locked);

  for chip in cases {
    let bus = FakeBus::on_slot(0, chip);

    let probe = probe(&bus, 0);

    assert!(!probe.owes_cleanup());
    let failure = probe.into_result().unwrap_err();
    let error = failure.to_string();
    assert!(error.starts_with(HARDWARE_STATE_PREFIX), "{error}");
    assert!(error.ends_with("(raw chip ID 0xA023)"), "{error}");
    assert!(!failure.is_eligible_for_rediscovery(), "{error}");
    assert!(!failure.offers_pawnio_guidance(), "{error}");
    assert!(!bus.has_hm_access(), "{error}");
    assert_eq!(bus.count(Op::FindBars), 0, "{error}");
    assert_eq!(
      bus.ops().last(),
      Some(&Op::ConfigKey(0x2E, 0xAA)),
      "{error}"
    );
  }

  // Through the sampler the refusal is not eligible and caches no path.
  let locked = FakeChip::dhg();
  locked.set_global(0x26, 0x20);
  let mut harness = Harness::on_slot0(locked);
  let failure = harness.request(0).unwrap_err();
  assert!(!failure.is_eligible_for_rediscovery());
  assert!(harness.sampler.active.is_none());
}

#[test]
fn fixture_vendor_id_mismatch_and_failed_vendor_read() {
  // Vendor bytes 0xFF/0xFF: path not cached; not eligible.
  let chip = FakeChip::dhg();
  chip.vendor.set((0xFF, 0xFF));
  let mut harness = Harness::on_slot0(chip);
  let failure = harness.request(0).unwrap_err();
  assert_eq!(
    failure.to_string(),
    format!(
      "{HARDWARE_STATE_PREFIX} (W83627DHG): unexpected hardware-monitor vendor ID \
       0xFF/0xFF (HM 0x4F) (raw chip ID 0xA023)"
    )
  );
  assert!(!failure.is_eligible_for_rediscovery());
  assert!(harness.sampler.active.is_none());

  // A failed vendor-port read: path not cached; eligible.
  let bus = FakeBus::on_slot(0, FakeChip::dhg());
  bus.fail_read(u(0x4F));
  let mut harness = Harness::new(vec![bus]);
  let failure = harness.request(0).unwrap_err();
  let error = failure.to_string();
  assert!(
    error.starts_with(&format!("{DHG_FAILURE_PREFIX}: HM vendor ID read failed")),
    "{error}"
  );
  assert!(failure.is_eligible_for_rediscovery());
  assert!(harness.sampler.active.is_none());
}

// --- "Synthetic cases": bank-select writes and the restore ---

#[test]
fn fixture_bank_select_preserves_hbacs_and_beep_bits() {
  // 0x4E reads 0xB0 (HBACS and both BEEP enables set).
  let chip = FakeChip::dhg();
  chip.bank_select.set(0xB0);
  let mut harness = Harness::on_slot0(chip);

  harness.request(0).unwrap();

  let ops = harness.bus().ops();
  let find_bars = ops.iter().position(|op| *op == Op::FindBars).unwrap();
  let last_key = ops
    .iter()
    .rposition(|op| matches!(op, Op::ConfigKey(..)))
    .unwrap();
  assert_eq!(bank_writes(&ops[find_bars..last_key]), [0xB0, 0x30, 0xB0]);
  assert_eq!(
    bank_writes(&harness.bus().sample_ops()),
    [0xB1, 0xB2, 0xB0, 0xB5, 0xB0]
  );
  assert_eq!(harness.bus().chip(0).bank_select.get(), 0xB0);
}

#[test]
fn fixture_detection_restores_before_the_exit() {
  // The first 0x4F read fails: writes 0xB0, the restore 0xB0, then 0xAA;
  // eligible.
  let chip = FakeChip::dhg();
  chip.bank_select.set(0xB0);
  let bus = FakeBus::on_slot(0, chip);
  bus.fail_read(u(0x4F));
  let mut harness = Harness::new(vec![bus]);
  let failure = harness.request(0).unwrap_err();
  assert!(failure.is_eligible_for_rediscovery());
  assert_eq!(
    harness.bus().winbond_probe_ops()[15..],
    [
      Op::HmRead(u(0x4E)),
      Op::BankWrite(0xB0),
      Op::HmRead(u(0x4F)),
      Op::BankWrite(0xB0),
      Op::ConfigKey(0x2E, 0xAA),
    ]
  );

  // Vendor bytes 0x5C/0x12: writes 0xB0, 0x30, the restore 0xB0, then 0xAA;
  // not eligible.
  let chip = FakeChip::dhg();
  chip.bank_select.set(0xB0);
  chip.vendor.set((0x5C, 0x12));
  let mut harness = Harness::on_slot0(chip);
  let failure = harness.request(0).unwrap_err();
  assert!(!failure.is_eligible_for_rediscovery());
  assert_eq!(
    harness.bus().winbond_probe_ops()[15..],
    [
      Op::HmRead(u(0x4E)),
      Op::BankWrite(0xB0),
      Op::HmRead(u(0x4F)),
      Op::BankWrite(0x30),
      Op::HmRead(u(0x4F)),
      Op::BankWrite(0xB0),
      Op::ConfigKey(0x2E, 0xAA),
    ]
  );
  assert!(harness.owed_restore().is_none());
}

#[test]
fn fixture_failed_detection_restore_is_owed_and_repaid_by_the_next_detection() {
  // Same mismatch, but the restore write fails: 0xAA still issued; eligible;
  // restore owed with bits 0x80 for that slot and base.
  let chip = FakeChip::dhg();
  chip.bank_select.set(0xB0);
  chip.vendor.set((0x5C, 0x12));
  let first = FakeBus::on_slot(0, chip);
  first.fail_bank_write(0xB0, 2);
  // The chip keeps the last successful write, 0x30.
  let second_chip = FakeChip::dhg();
  second_chip.bank_select.set(0x30);
  let mut harness = Harness::new(vec![first, FakeBus::on_slot(0, second_chip)]);

  let failure = harness.request(0).unwrap_err();

  assert!(failure.is_eligible_for_rediscovery());
  assert!(
    failure
      .to_string()
      .contains("bank-select restore of HM 0x4E=0xB0 failed"),
    "{failure}"
  );
  assert_eq!(
    harness.bus().winbond_probe_ops().last(),
    Some(&Op::ConfigKey(0x2E, 0xAA))
  );
  assert_eq!(
    harness.owed_restore(),
    Some(WinbondOwedBankRestore {
      slot: 0,
      hm_base: 0x0290,
      bits: 0x80
    })
  );

  // The owed restore outlives the session and the sampler. The next
  // detection derives O = (0x30 AND 0x78) OR 0x80 = 0xB0 and repays it.
  let rediscovery = harness.sampler.rediscovery.clone();
  rediscovery.lock().end_session();
  harness.sampler = MotherboardSamplerCore::new(harness.backend.clone(), rediscovery);
  harness.request(2_000).unwrap();
  let second = &harness.buses[1];
  let ops = second.ops();
  let find_bars = ops.iter().position(|op| *op == Op::FindBars).unwrap();
  assert_eq!(
    ops[find_bars + 1..find_bars + 7],
    [
      Op::HmRead(u(0x4E)),
      Op::BankWrite(0xB0),
      Op::HmRead(u(0x4F)),
      Op::BankWrite(0x30),
      Op::HmRead(u(0x4F)),
      Op::BankWrite(0xB0),
    ]
  );
  assert!(harness.owed_restore().is_none());
  assert_eq!(second.chip(0).bank_select.get(), 0xB0);
}

/// "DHG sample 1": `0x4E` = `0xB0`, its last bank write is `0xB5`, and the
/// step 6 restore `0xB0` fails. The harness is left with a clear log.
fn harness_with_failed_sample_restore() -> Harness {
  let chip = FakeChip::dhg();
  chip.bank_select.set(0xB0);
  let mut harness = Harness::on_slot0(chip);
  harness.request(0).unwrap();
  harness.bus().clear_ops();
  // Sample 1 writes 0xB1, 0xB2, 0xB0 (bank 0), 0xB5, then the restore, the
  // second 0xB0.
  harness.bus().fail_bank_write(0xB0, 2);

  // Values already read are published.
  let sample = harness.request(1_600).unwrap();

  assert_eq!(sample.temperatures.len(), 3);
  assert_eq!(sample.fan_speeds.len(), 4);
  assert_eq!(harness.bus().bank_writes(), [0xB1, 0xB2, 0xB0, 0xB5, 0xB0]);
  assert_eq!(harness.bus().chip(0).bank_select.get(), 0xB5);
  harness.bus().failed_bank_writes.borrow_mut().clear();
  harness.bus().clear_ops();
  harness
}

#[test]
fn fixture_failed_sample_restore_keeps_values_and_the_path() {
  let harness = harness_with_failed_sample_restore();

  assert_eq!(
    harness.owed_restore(),
    Some(WinbondOwedBankRestore {
      slot: 0,
      hm_base: 0x0290,
      bits: 0x80
    })
  );
  // The cached path is kept and no detection starts.
  assert!(harness.is_winbond_path());
  assert_eq!(harness.backend.open_times_ms(), [0]);

  // The partial-sample diagnostic records the failed restore.
  let chip = FakeChip::dhg();
  chip.bank_select.set(0xB0);
  let active = activate(FakeBus::on_slot(0, chip), 0);
  active.client.fail_bank_write(0xB0, 2);
  let mut owed = None;
  let (sample, partial_failures) =
    active.collect_sample_unlocked(&mut owed).result.unwrap();
  assert_eq!(sample.temperatures.len(), 3);
  assert_eq!(
    partial_failures.last().unwrap(),
    "bank-select restore of HM 0x4E=0xB0 failed: simulated 0x4E=0xB0 write failure"
  );
  assert_eq!(owed.map(|record| record.bits), Some(0x80));
}

#[test]
fn fixture_sample_two_repays_the_owed_restore() {
  // Sample 2 reads 0x4E = 0xB5: O = 0xB0, not 0xB5.
  let mut harness = harness_with_failed_sample_restore();
  let sample = harness.request(3_200).unwrap();
  assert_eq!(sample.temperatures.len(), 3);
  assert_eq!(harness.bus().bank_writes(), [0xB1, 0xB2, 0xB0, 0xB5, 0xB0]);
  assert!(harness.owed_restore().is_none());
  assert_eq!(harness.bus().chip(0).bank_select.get(), 0xB0);

  // Sample 2 instead reads 0x95 (firmware cleared BEEP bit 5): O = 0x90.
  let mut harness = harness_with_failed_sample_restore();
  harness.bus().chip(0).bank_select.set(0x95);
  harness.request(3_200).unwrap();
  assert_eq!(harness.bus().bank_writes(), [0x91, 0x92, 0x90, 0x95, 0x90]);
  assert!(harness.owed_restore().is_none());
  assert_eq!(harness.bus().chip(0).bank_select.get(), 0x90);
}

#[test]
fn fixture_standby_sample_still_repays_the_owed_restore() {
  // Sample 2 reads 0x40 = 0x02 (standby) while a restore is owed.
  let mut harness = harness_with_failed_sample_restore();
  harness.bus().chip(0).set_hm(0x40, 0x02);

  let failure = harness.request(3_200).unwrap_err();

  assert!(
    failure
      .to_string()
      .contains("hardware monitoring is not running"),
    "{failure}"
  );
  assert_eq!(
    harness.bus().ops(),
    [
      Op::HmRead(u(0x4E)),
      Op::HmRead(u(0x40)),
      Op::BankWrite(0xB0),
    ]
  );
  assert!(harness.owed_restore().is_none());
  assert!(harness.is_winbond_path());
}

#[test]
fn fixture_failed_bank_select_read_keeps_the_debt() {
  // Sample 2's 0x4E read fails while a restore is owed.
  let mut harness = harness_with_failed_sample_restore();
  harness.bus().fail_read(u(0x4E));

  let failure = harness.request(3_200).unwrap_err();

  assert!(
    failure
      .to_string()
      .starts_with(&format!("{DHG_FAILURE_PREFIX}: HM 0x4E read failed")),
    "{failure}"
  );
  assert_eq!(harness.bus().ops(), [Op::HmRead(u(0x4E))]);
  assert_eq!(harness.owed_restore().map(|record| record.bits), Some(0x80));
  // The failed sample keeps the path and starts no detection.
  assert!(harness.is_winbond_path());
  assert_eq!(harness.backend.open_times_ms(), [0]);
}

#[test]
fn fixture_failed_bank1_select_keeps_the_other_values() {
  let mut harness = Harness::on_slot0(FakeChip::dhg());
  harness.request(0).unwrap();
  harness.bus().clear_ops();
  harness.bus().fail_bank_write(0x81, 1);

  let sample = harness.request(1_600).unwrap();

  assert!(!reads_bank(&harness.bus().hm_reads(), 1));
  assert_eq!(temperature_labels(&sample), ["SYSTIN", "AUXTIN"]);
  // Fan 1, Fan 3, Fan 4 and Fan 5, as in fixture 1.
  assert_eq!(sample.fan_speeds.len(), 4);
  assert_eq!(
    fan(&sample, "Fan 1"),
    Some((Some(5000), FanSpeedStatus::Active))
  );
}

#[test]
fn fixture_bank0_is_selected_before_the_divisor_reads() {
  // Bank 0 0x5D = 0x20 and bank 2 0x5D = 0x00 (a different register);
  // 0x47 bits 5:4 = 01; SYSFANIN count 0x87.
  let chip = FakeChip::dhg();
  chip.set_banked(0, 0x5D, 0x20);
  chip.set_banked(2, 0x5D, 0x00);
  chip.set_hm(0x47, 0x15);
  let mut harness = Harness::on_slot0(chip);

  let sample = harness.request(0).unwrap();

  let ops = harness.bus().sample_ops();
  let position = |op: Op| ops.iter().position(|recorded| *recorded == op).unwrap();
  assert!(position(Op::BankWrite(0x82)) < position(Op::HmRead(b(2, 0x51))));
  assert!(position(Op::HmRead(b(2, 0x51))) < position(Op::BankWrite(0x80)));
  assert!(position(Op::BankWrite(0x80)) < position(Op::HmRead(b(0, 0x5D))));
  assert!(position(Op::HmRead(b(0, 0x5D))) < position(Op::HmRead(b(0, 0x59))));
  assert!(!ops.contains(&Op::HmRead(b(2, 0x5D))));
  // Divisor 32 (101), 312 RPM.
  assert_eq!(
    fan(&sample, "Fan 1"),
    Some((Some(312), FanSpeedStatus::Active))
  );

  // As above, but the bank 0 write fails: no 0x5D, 0x59 or count-based RPM
  // is published; every fan is unavailable; temperatures kept.
  harness.bus().clear_ops();
  harness.bus().fail_bank_write(0x80, 1);
  let sample = harness.request(1_600).unwrap();
  let reads = harness.bus().hm_reads();
  assert!(!reads.contains(&b(0, 0x5D)));
  assert!(!reads.contains(&b(0, 0x59)));
  assert!(sample.fan_speeds.is_empty());
  assert_eq!(temperature_labels(&sample), ["SYSTIN", "CPUTIN", "AUXTIN"]);
}

// --- "Synthetic cases": recorded transaction, IDs, slots and the mutex ---

#[test]
fn fixture_recorded_transaction_writes_only_the_allowed_plumbing() {
  for chip in [FakeChip::dhg(), FakeChip::b07()] {
    let mut harness = Harness::on_slot0(chip);
    harness.request(0).unwrap();

    for op in harness.bus().ops() {
      match op {
        Op::ConfigKey(port, value) => {
          assert_eq!(port, 0x2E);
          assert!(matches!(value, 0x87 | 0xAA), "key 0x{value:02X}");
        }
        Op::ConfigWrite(register, value) => {
          assert_eq!((register, value), (0x07, 0x0B));
        }
        // The fake panics on the never-read registers, allows a data-port
        // write only to 0x4E, and only with bits 6:3 unchanged.
        Op::HmRead(_)
        | Op::BankWrite(_)
        | Op::SelectSlot(_)
        | Op::FindBars
        | Op::ConfigRead(_) => {}
      }
    }
  }
}

#[test]
fn fixture_ids_outside_the_table_are_left_alone() {
  for raw_id in [
    0x5241, 0x8285, 0x8860, 0x8541, 0xA510, 0xB350, 0xA230, 0xB470,
  ] {
    let bus = FakeBus::on_slot(0, FakeChip::with_chip_id(raw_id));

    let probe = probe(&bus, 0);

    assert!(!probe.owes_cleanup());
    assert!(probe.into_result().unwrap().is_none(), "0x{raw_id:04X}");
    assert_eq!(
      bus.ops(),
      [
        Op::SelectSlot(0),
        Op::ConfigKey(0x2E, 0x87),
        Op::ConfigKey(0x2E, 0x87),
        Op::ConfigRead(0x20),
        Op::ConfigRead(0x21),
        Op::ConfigKey(0x2E, 0xAA),
      ],
      "0x{raw_id:04X}"
    );
  }
}

#[test]
fn fixture_slot0_pass_ends_detection_without_selecting_slot1() {
  let mut harness = Harness::new(vec![FakeBus::new(
    Some(FakeChip::dhg()),
    Some(FakeChip::b07()),
  )]);

  harness.request(0).unwrap();

  assert!(harness.is_winbond_path());
  assert_eq!(harness.bus().count(Op::FindBars), 1);
  assert!(!harness.bus().ops().contains(&Op::SelectSlot(1)));
}

#[test]
fn slot1_match_is_used_when_slot0_holds_no_chip() {
  let mut harness = Harness::new(vec![FakeBus::on_slot(1, FakeChip::b07())]);

  let sample = harness.request(0).unwrap();

  assert!(harness.is_winbond_path());
  assert_eq!(sample.temperatures.len(), 2);
  let ops = harness.bus().ops();
  let find_bars = ops.iter().position(|op| *op == Op::FindBars).unwrap();
  assert!(
    !ops[find_bars..]
      .iter()
      .any(|op| matches!(op, Op::SelectSlot(_)))
  );
  assert!(ops.contains(&Op::ConfigKey(0x4E, 0xAA)));
  assert_eq!(
    *harness.bus().hm_ports.borrow(),
    BTreeSet::from([0x0295, 0x0296])
  );
}

#[test]
fn fixture_slot1_withhold_ids_issue_no_exit_write() {
  for raw_id in [0x8733, 0x8790, 0x8695, 0x8883] {
    let bus = FakeBus::on_slot(1, FakeChip::with_chip_id(raw_id));

    let probe = probe(&bus, 1);

    assert!(matches!(probe, SlotProbe::ExitWithheld), "0x{raw_id:04X}");
    assert!(!probe.owes_cleanup());
    assert_eq!(
      bus.ops(),
      [
        Op::SelectSlot(1),
        Op::ConfigKey(0x4E, 0x87),
        Op::ConfigKey(0x4E, 0x87),
        Op::ConfigRead(0x20),
        Op::ConfigRead(0x21),
      ],
      "0x{raw_id:04X}"
    );
  }
}

#[test]
fn fixture_mutex_timeout_skips_the_sample_without_port_io() {
  let mut harness = Harness::on_slot0(FakeChip::dhg());
  harness.request(0).unwrap();
  harness.bus().clear_ops();
  harness.backend.mutex_times_out.set(true);

  let failure = harness.request(1_600).unwrap_err();

  assert!(matches!(failure, MotherboardSensorError::Mutex(_)));
  assert!(harness.bus().ops().is_empty());
  assert!(harness.is_winbond_path());
  assert_eq!(
    harness.backend.events.borrow().last(),
    Some(&BusEvent::AcquireTimedOut)
  );
}

// --- "Detection" step 7 and "Rediscovery eligibility" ---

#[test]
fn exit_failure_after_a_match_owes_cleanup() {
  let bus = FakeBus::on_slot(0, FakeChip::dhg());
  bus.fail_config_exit.set(true);

  let probe = probe(&bus, 0);

  assert!(probe.owes_cleanup());
  let failure = probe.into_result().unwrap_err();
  assert_eq!(
    failure.to_string(),
    format!(
      "{DHG_FAILURE_PREFIX}: {WINBOND_CONFIGURATION_EXIT_FAILURE_CONTEXT}: simulated \
       config exit failure (raw chip ID 0xA023)"
    )
  );
  assert!(failure.is_eligible_for_rediscovery());
}

#[test]
fn a_failed_entry_key_still_attempts_the_exit() {
  let bus = FakeBus::on_slot(0, FakeChip::dhg());
  bus.fail_second_entry_key.set(true);

  let probe = probe(&bus, 0);

  assert!(probe.owes_cleanup());
  assert!(
    probe
      .into_result()
      .unwrap_err()
      .is_eligible_for_rediscovery()
  );
  assert_eq!(bus.count(Op::ConfigKey(0x2E, 0xAA)), 1);
  assert!(!bus.ops().contains(&Op::ConfigRead(0x20)));
}

#[test]
fn refused_reads_issue_no_port_io() {
  let active = activate(FakeBus::on_slot(0, FakeChip::b07()), 0);
  let transaction = HmTransaction {
    client: &active.client,
    ports: active.detected.ports,
    profile: active.detected.profile,
    original: 0x80,
    selected_bank: Some(2),
    wrote_bank_select: false,
  };

  for register in [
    u(0x41),
    u(0x42),
    u(0x45),
    u(0x7D),
    u(0x2A),
    b(2, 0x50),
    b(4, 0x50),
  ] {
    assert!(transaction.read(register).is_err(), "{register:?}");
  }
  // A banked read needs its own bank selected in this transaction.
  let transaction = HmTransaction {
    selected_bank: None,
    ..transaction
  };
  assert!(transaction.read(b(0, 0x5D)).is_err());
  // No index-port write and no data-port access reached the bus.
  assert!(active.client.hm_index_writes.borrow().is_empty());
  assert!(active.client.ops().is_empty());

  // The trace does record an allowed read's index write.
  transaction.read(u(0x40)).unwrap();
  assert_eq!(*active.client.hm_index_writes.borrow(), [0x40]);
}

// --- Review follow-ups ---

/// The operations of the last visit to `slot` in one discovery attempt.
fn last_visit(ops: &[Op], slot: u8) -> Vec<Op> {
  let start = ops
    .iter()
    .rposition(|op| *op == Op::SelectSlot(slot))
    .expect("the slot was visited");
  let end = ops[start + 1..]
    .iter()
    .position(|op| matches!(op, Op::SelectSlot(_)))
    .map_or(ops.len(), |offset| start + 1 + offset);
  ops[start..end].to_vec()
}

fn discover_unsupported(bus: &Rc<FakeBus>) {
  match ActiveMotherboardSensors::discover(Rc::clone(bus), &mut OwedCleanup::default()) {
    Ok(_) => panic!("no path is expected"),
    Err(failure) => assert!(failure.is_unsupported(), "{failure}"),
  }
}

#[test]
fn winbond_slot1_withhold_ends_every_later_probe_on_that_slot() {
  // The unified Winbond-lineage probe sees a withhold-set ID on slot 1 and
  // skips both 0xAA and the ITE probe on that slot.
  let chip = FakeChip::with_chip_id(0x8733);
  let bus = Rc::new(FakeBus::new(None, Some(chip)));

  discover_unsupported(&bus);

  let ops = bus.ops();
  // One unified Winbond-lineage probe; no 0xAA exit and no ITE visit.
  assert_eq!(bus.count(Op::SelectSlot(1)), 1);
  assert_eq!(bus.count(Op::ConfigKey(0x4E, 0xAA)), 0);
  assert_eq!(
    last_visit(&ops, 1),
    [
      Op::SelectSlot(1),
      Op::ConfigKey(0x4E, 0x87),
      Op::ConfigKey(0x4E, 0x87),
      Op::ConfigRead(0x20),
      Op::ConfigRead(0x21),
    ]
  );
  // No ITE entry key and no ITE exit reach slot 1.
  assert_eq!(bus.count(Op::ConfigKey(0x4E, 0x01)), 0);
  assert_eq!(bus.count(Op::ConfigKey(0x4E, 0x55)), 0);
  assert!(bus.chip(1).in_configuration.get());
}

#[test]
fn an_ordinary_winbond_miss_still_reaches_the_ite_probe() {
  let bus = Rc::new(FakeBus::on_slot(1, FakeChip::with_chip_id(0x1234)));

  discover_unsupported(&bus);

  let ops = bus.ops();
  // One unified Winbond-lineage probe plus one ITE probe.
  assert_eq!(bus.count(Op::SelectSlot(1)), 2);
  assert_eq!(
    last_visit(&ops, 1),
    [
      Op::SelectSlot(1),
      Op::ConfigKey(0x4E, 0x87),
      Op::ConfigKey(0x4E, 0x01),
      Op::ConfigKey(0x4E, 0x55),
      Op::ConfigKey(0x4E, 0xAA),
      Op::ConfigRead(0x20),
      Op::ConfigRead(0x21),
      Op::ConfigWrite(0x02, 0x02),
    ]
  );
}

impl Harness {
  fn winbond(&self) -> &ActiveWinbondSensors<Rc<FakeBus>> {
    match &self.sampler.active {
      Some(ActiveMotherboardSensors::Winbond(active)) => active,
      _ => panic!("a Winbond path is cached"),
    }
  }
}

#[test]
fn a_failed_restore_is_logged_even_while_an_input_is_missing() {
  // Fixture 1's saturated Fan 2 starts a run of partial samples.
  let mut harness = Harness::on_slot0(FakeChip::dhg());
  harness.request(0).unwrap();
  assert!(harness.winbond().partial_failure_logged);
  assert!(!harness.winbond().restore_failure_logged);

  // Sample 2: 0x81, 0x82, 0x80, 0x85, then the restore, the second 0x80,
  // fails. The readings are still returned, and the restore failure starts
  // its own run although the partial-sample run was already logged.
  harness.bus().clear_ops();
  harness.bus().fail_bank_write(0x80, 2);
  let sample = harness.request(1_600).unwrap();
  assert_eq!(harness.bus().bank_writes(), [0x81, 0x82, 0x80, 0x85, 0x80]);
  assert_eq!(sample.temperatures.len(), 3);
  assert_eq!(sample.fan_speeds.len(), 4);
  assert!(harness.winbond().partial_failure_logged);
  assert!(harness.winbond().restore_failure_logged);

  // Sample 3 repays the restore, which ends the run.
  harness.bus().failed_bank_writes.borrow_mut().clear();
  harness.bus().clear_ops();
  harness.request(3_200).unwrap();
  assert_eq!(harness.bus().bank_writes().last(), Some(&0x80));
  assert!(harness.owed_restore().is_none());
  assert!(!harness.winbond().restore_failure_logged);
}
