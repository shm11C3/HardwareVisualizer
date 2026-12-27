//! Synthetic cases of `superio-nuvoton-nct6796d-supply-voltages.md`
//! revision 2 ("Synthetic cases for implementation review"), driven through
//! the sampler with a controllable monotonic clock: a discovery attempt caches
//! the `0xD421` path at 0 ms and every later request is a sample transaction
//! on that path. All register values are synthetic, not hardware observations.
//! The [`nct6793d`] module runs the `0xD121` cases on the same fake bus.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use super::super::rediscovery::SharedRediscovery;
use super::super::rediscovery::test_support::{BusEvent, TestBackend};
use super::super::{LpcIoOps, MotherboardSamplerCore};
use super::*;
use crate::models::{MotherboardSensorSample, SensorAvailability};

mod nct6793d;

const D421: u16 = 0xD421;
const CHIP_LABEL: &str = "NCT6796D/NCT6796D-E";
const LABELS: [&str; 4] = ["AVSB", "3VCC", "3VSB", "VBAT"];
/// Synthetic case "Nominal": `AVSB` 3296 mV, `3VCC` 3312 mV, `3VSB` 3328 mV,
/// `VBAT` 3008 mV.
const NOMINAL: [Option<u32>; 4] = [Some(3296), Some(3312), Some(3328), Some(3008)];
const NONE: [Option<u32>; 4] = [None; 4];
const WITHOUT_VBAT: [Option<u32>; 4] = [Some(3296), Some(3312), Some(3328), None];
const INDEX_PORT: u16 = 0x0295;
const DATA_PORT: u16 = 0x0296;

/// One hardware-monitor operation, with the bank selected at the time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HmOp {
  SelectBank(u8),
  FailedSelectBank(u8),
  Read {
    bank: u8,
    register: u8,
  },
  /// A data-port write to an index other than the bank select register.
  OtherWrite {
    index: u8,
    value: u8,
  },
}

/// One chip on slot 0 with banked hardware-monitor registers.
struct FakeChip {
  events: Rc<RefCell<Vec<BusEvent>>>,
  chip_id: Cell<u16>,
  bank0: RefCell<HashMap<u8, u8>>,
  bank4: RefCell<HashMap<u8, u8>>,
  selected_index: Cell<Option<u8>>,
  bank: Cell<u8>,
  fail_read: Cell<Option<(u8, u8)>>,
  fail_bank_select: Cell<Option<u8>>,
  /// Fail every bank 4 selection made after a bank 0 selection.
  fail_bank_4_after_bank_0: Cell<bool>,
  hm_log: RefCell<Vec<HmOp>>,
}

impl FakeChip {
  fn new(events: Rc<RefCell<Vec<BusEvent>>>, chip_id: u16) -> Self {
    let mut bank4 =
      HashMap::from([(0x82, 0xCE), (0x83, 0xCF), (0x87, 0xD0), (0x88, 0xBC)]);
    for register in 0x90..=0x95 {
      bank4.insert(register, 0x20);
    }
    for register in [0xC0, 0xC2, 0xC4, 0xC6, 0xC8, 0xCA, 0xCE] {
      bank4.insert(register, 0x03);
      bank4.insert(register + 1, 0x20);
    }
    Self {
      events,
      chip_id: Cell::new(chip_id),
      bank0: RefCell::new(HashMap::from([(0x40, 0x03), (0x5D, 0x05)])),
      bank4: RefCell::new(bank4),
      selected_index: Cell::new(None),
      bank: Cell::new(0x00),
      fail_read: Cell::new(None),
      fail_bank_select: Cell::new(None),
      fail_bank_4_after_bank_0: Cell::new(false),
      hm_log: RefCell::new(Vec::new()),
    }
  }

  fn record(&self, event: BusEvent) {
    self.events.borrow_mut().push(event);
  }

  fn log(&self, op: HmOp) {
    self.hm_log.borrow_mut().push(op);
  }

  fn select_bank(&self, bank: u8) -> Result<(), String> {
    let after_bank_0 = self.hm_log.borrow().contains(&HmOp::SelectBank(0x00));
    if self.fail_bank_select.get() == Some(bank)
      || (bank == 0x04 && after_bank_0 && self.fail_bank_4_after_bank_0.get())
    {
      self.log(HmOp::FailedSelectBank(bank));
      return Err(format!("simulated bank {bank} selection failure"));
    }
    self.bank.set(bank);
    self.log(HmOp::SelectBank(bank));
    Ok(())
  }
}

#[derive(Clone)]
struct FakeClient(Rc<FakeChip>);

impl LpcIoOps for FakeClient {
  fn select_lpc_slot(&self, slot: u64) -> Result<(), String> {
    let slot = u8::try_from(slot).expect("slot 0 or 1");
    self.0.record(BusEvent::SelectSlot(slot));
    Ok(())
  }

  fn find_lpc_bars(&self) -> Result<(), String> {
    self.0.record(BusEvent::FindBars);
    Ok(())
  }

  fn pio_inb(&self, port: u16) -> Result<u8, String> {
    assert_eq!(port, DATA_PORT, "unexpected port read");
    self.0.record(BusEvent::HmRead { port });
    let register = self
      .0
      .selected_index
      .get()
      .expect("an HM index is selected");
    let bank = self.0.bank.get();
    self.0.log(HmOp::Read { bank, register });
    if self.0.fail_read.get() == Some((bank, register)) {
      return Err(format!("simulated bank {bank} 0x{register:02X} failure"));
    }
    let values = match bank {
      0x00 => &self.0.bank0,
      0x04 => &self.0.bank4,
      other => panic!("unexpected bank {other}"),
    };
    Ok(values.borrow().get(&register).copied().unwrap_or(0x00))
  }

  fn pio_outb(&self, port: u16, value: u8) -> Result<(), String> {
    if !matches!(port, INDEX_PORT | DATA_PORT) {
      self.0.record(BusEvent::KeyWrite { slot: 0, value });
      return Ok(());
    }
    self.0.record(BusEvent::HmWrite { port, value });
    if port == INDEX_PORT {
      self.0.selected_index.set(Some(value));
      return Ok(());
    }
    match self
      .0
      .selected_index
      .get()
      .expect("an HM index is selected")
    {
      HM_BANK_SELECT_REGISTER => self.0.select_bank(value),
      index => {
        self.0.log(HmOp::OtherWrite { index, value });
        Ok(())
      }
    }
  }

  fn superio_inb(&self, register: u8) -> Result<u8, String> {
    self.0.record(BusEvent::ConfigRead { slot: 0, register });
    let [id_high, id_low] = self.0.chip_id.get().to_be_bytes();
    Ok(match register {
      0x20 => id_high,
      0x21 => id_low,
      0x30 => 0x01,
      0x60 => 0x02,
      0x61 => 0x90,
      _ => 0x00,
    })
  }

  fn superio_outb(&self, register: u8, value: u8) -> Result<(), String> {
    self.0.record(BusEvent::ConfigWrite {
      slot: 0,
      register,
      value,
    });
    Ok(())
  }
}

type Sampler = MotherboardSamplerCore<TestBackend<FakeClient>>;

struct Fixture {
  chip: Rc<FakeChip>,
  backend: TestBackend<FakeClient>,
  rediscovery: SharedRediscovery,
}

impl Fixture {
  fn new(chip_id: u16) -> Self {
    let events = Rc::new(RefCell::new(Vec::new()));
    let chip = Rc::new(FakeChip::new(Rc::clone(&events), chip_id));
    let shared = Rc::clone(&chip);
    let backend = TestBackend::new(events, move || FakeClient(Rc::clone(&shared)));
    Self {
      chip,
      backend,
      rediscovery: SharedRediscovery::new(),
    }
  }

  fn sampler(&self) -> Sampler {
    MotherboardSamplerCore::new(self.backend.clone(), self.rediscovery.clone())
  }

  /// One sampling request at `ms`, which must return a sample.
  fn request(&self, sampler: &mut Sampler, ms: u64) -> MotherboardSensorSample {
    self
      .try_request(sampler, ms)
      .expect("the S2 sample succeeds")
  }

  fn try_request(
    &self,
    sampler: &mut Sampler,
    ms: u64,
  ) -> Result<MotherboardSensorSample, super::super::MotherboardSensorError> {
    self.chip.hm_log.borrow_mut().clear();
    self.backend.set_ms(ms);
    let sample = sampler.sample();
    self.assert_read_only();
    sample
  }

  fn set_bank0(&self, register: u8, value: u8) {
    self.chip.bank0.borrow_mut().insert(register, value);
  }

  fn set_bank4(&self, register: u8, value: u8) {
    self.chip.bank4.borrow_mut().insert(register, value);
  }

  fn hm_log(&self) -> Vec<HmOp> {
    self.chip.hm_log.borrow().clone()
  }

  fn reads_in_bank(&self, bank: u8) -> Vec<u8> {
    self
      .hm_log()
      .iter()
      .filter_map(|op| match op {
        HmOp::Read {
          bank: read_bank,
          register,
        } if *read_bank == bank => Some(*register),
        _ => None,
      })
      .collect()
  }

  /// Whether any supply-voltage value register was read.
  fn read_a_voltage_register(&self) -> bool {
    self
      .reads_in_bank(4)
      .iter()
      .any(|register| matches!(register, 0x80..=0x8F))
  }

  fn last_selected_bank(&self) -> Option<u8> {
    self.hm_log().iter().rev().find_map(|op| match op {
      HmOp::SelectBank(bank) => Some(*bank),
      _ => None,
    })
  }

  /// Safety notes: the only data writes select bank 0 or bank 4, and the only
  /// bank 0 reads are the two gate registers.
  fn assert_read_only(&self) {
    for op in self.hm_log() {
      match op {
        HmOp::SelectBank(bank) | HmOp::FailedSelectBank(bank) => {
          assert!(matches!(bank, 0x00 | 0x04), "{op:?}");
        }
        HmOp::OtherWrite { .. } => panic!("unexpected HM write {op:?}"),
        HmOp::Read {
          bank: 0x00,
          register,
        } => assert!(matches!(register, 0x40 | 0x5D), "{op:?}"),
        HmOp::Read { bank, register } => {
          assert_eq!(bank, 0x04, "{op:?}");
          assert!(
            matches!(register, 0x82 | 0x83 | 0x87 | 0x88 | 0x90..=0x96 | 0xC0..=0xCB | 0xCE | 0xCF),
            "{op:?}"
          );
        }
      }
    }
  }
}

fn millivolts(sample: &MotherboardSensorSample) -> Vec<Option<u32>> {
  sample
    .voltages
    .iter()
    .map(|voltage| voltage.millivolts)
    .collect()
}

fn reasons(sample: &MotherboardSensorSample) -> Vec<Option<String>> {
  sample
    .voltages
    .iter()
    .map(|voltage| match &voltage.availability {
      SensorAvailability::Available => None,
      SensorAvailability::Unavailable { reason }
      | SensorAvailability::Unsupported { reason } => Some(reason.clone()),
    })
    .collect()
}

fn all_have_reason(sample: &MotherboardSensorSample, expected: &str) -> bool {
  reasons(sample)
    .iter()
    .all(|reason| reason.as_deref() == Some(expected))
}

/// Whether every listed slot is unavailable with an experimental `0xD421`
/// failure that names `operation`.
fn experimental_failures(reasons: &[Option<String>], operation: &str) -> bool {
  experimental_failures_of(CHIP_LABEL, reasons, operation)
}

/// Whether every listed slot is unavailable with an experimental failure of
/// the `chip_label` path that names `operation`.
fn experimental_failures_of(
  chip_label: &str,
  reasons: &[Option<String>],
  operation: &str,
) -> bool {
  reasons.iter().all(|reason| {
    reason.as_deref().is_some_and(|reason| {
      reason.starts_with(&format!(
        "Experimental {chip_label} motherboard sensor path failed"
      )) && reason.contains(&format!(
        "experimental supply-voltage read failed: {operation} failed"
      ))
    })
  })
}

fn assert_s2_values_unchanged(sample: &MotherboardSensorSample) {
  assert_eq!(sample.temperatures.len(), 6);
  assert!(
    sample
      .temperatures
      .iter()
      .all(|temperature| temperature.temperature == 32.0)
  );
  assert_eq!(sample.fan_speeds.len(), 7);
  assert!(sample.fan_speeds.iter().all(|fan| fan.rpm == Some(0x0320)));
}

/// A sampler whose runs started at 0 ms and published at 1600 ms.
fn mature(fixture: &Fixture) -> Sampler {
  let mut sampler = fixture.sampler();
  fixture.request(&mut sampler, 0);
  assert_eq!(millivolts(&fixture.request(&mut sampler, 1_600)), NOMINAL);
  sampler
}

// "Input identity and ordering"; synthetic case "Nominal".
#[test]
fn nominal_bytes_publish_pin_mnemonics_in_register_order() {
  let fixture = Fixture::new(D421);
  let mut sampler = mature(&fixture);

  let sample = fixture.request(&mut sampler, 3_200);

  let names: Vec<&str> = sample.voltages.iter().map(|v| v.name.as_str()).collect();
  assert_eq!(names, LABELS);
  assert_eq!(millivolts(&sample), NOMINAL);
  assert!(sample.voltages.iter().all(|v| v.source == CHIP_LABEL));
  assert_eq!(
    sample.super_io_identification,
    Some(crate::models::SuperIoIdentification::NuvotonFamily)
  );
  assert!(reasons(&sample).iter().all(Option::is_none));
  assert_s2_values_unchanged(&sample);
  // Steps 2-5 follow the S2 reads, and the transaction ends in bank 4.
  let log = fixture.hm_log();
  let bank_0_at = log
    .iter()
    .position(|op| *op == HmOp::SelectBank(0))
    .unwrap();
  assert!(log[..bank_0_at].contains(&HmOp::Read {
    bank: 4,
    register: 0xCF
  }));
  assert_eq!(
    log[bank_0_at..],
    [
      HmOp::SelectBank(0),
      HmOp::Read {
        bank: 0,
        register: 0x40
      },
      HmOp::Read {
        bank: 0,
        register: 0x5D
      },
      HmOp::SelectBank(4),
      HmOp::Read {
        bank: 4,
        register: 0x82
      },
      HmOp::Read {
        bank: 4,
        register: 0x83
      },
      HmOp::Read {
        bank: 4,
        register: 0x87
      },
      HmOp::Read {
        bank: 4,
        register: 0x88
      },
    ]
  );
}

// Synthetic case "Range ends".
#[test]
fn range_end_codes_publish_16_and_4064_millivolts() {
  let fixture = Fixture::new(D421);
  let mut sampler = mature(&fixture);
  fixture.set_bank4(0x82, 0x01);
  fixture.set_bank4(0x88, 0xFE);

  let sample = fixture.request(&mut sampler, 3_200);

  assert_eq!(
    millivolts(&sample),
    [Some(16), Some(3312), Some(3328), Some(4064)]
  );
}

// Synthetic case "Invalid codes".
#[test]
fn bottom_and_top_codes_leave_only_their_input_unavailable() {
  let fixture = Fixture::new(D421);
  let mut sampler = mature(&fixture);
  fixture.set_bank4(0x83, 0x00);
  fixture.set_bank4(0x88, 0xFF);

  let sample = fixture.request(&mut sampler, 3_200);

  assert_eq!(millivolts(&sample), [Some(3296), None, Some(3328), None]);
  let reasons = reasons(&sample);
  assert_eq!(reasons[1].as_deref(), Some(INVALID_CODE_REASON));
  assert_eq!(reasons[3].as_deref(), Some(INVALID_CODE_REASON));
}

// Synthetic cases "First sample" and "Second sample".
#[test]
fn the_first_sample_withholds_every_input_and_the_second_publishes() {
  let fixture = Fixture::new(D421);
  let mut sampler = fixture.sampler();

  let first = fixture.request(&mut sampler, 0);
  assert_eq!(millivolts(&first), NONE);
  assert!(all_have_reason(&first, UPDATE_PENDING_REASON));
  // The four bytes were read but not decoded.
  let voltage_reads: Vec<u8> = fixture
    .reads_in_bank(4)
    .into_iter()
    .filter(|register| matches!(register, 0x80..=0x8F))
    .collect();
  assert_eq!(voltage_reads, [0x82, 0x83, 0x87, 0x88]);
  assert_s2_values_unchanged(&first);

  assert_eq!(millivolts(&fixture.request(&mut sampler, 1_600)), NOMINAL);
}

// Synthetic case "Battery monitor enabled between samples".
#[test]
fn a_battery_monitor_enabled_between_samples_publishes_one_sample_later() {
  let fixture = Fixture::new(D421);
  let mut sampler = fixture.sampler();
  fixture.set_bank0(0x5D, 0x04);

  fixture.request(&mut sampler, 0);
  assert_eq!(
    millivolts(&fixture.request(&mut sampler, 1_600)),
    WITHOUT_VBAT
  );

  fixture.set_bank0(0x5D, 0x05);
  fixture.set_bank4(0x88, 0xA0);
  let at_3200 = fixture.request(&mut sampler, 3_200);
  assert_eq!(millivolts(&at_3200), WITHOUT_VBAT);
  assert_eq!(reasons(&at_3200)[3].as_deref(), Some(UPDATE_PENDING_REASON));
  assert!(fixture.reads_in_bank(4).contains(&0x88));

  fixture.set_bank4(0x88, 0xBC);
  assert_eq!(millivolts(&fixture.request(&mut sampler, 4_800)), NOMINAL);
}

// Synthetic case "Short interval".
#[test]
fn samples_inside_704_ms_of_the_run_start_stay_pending() {
  let fixture = Fixture::new(D421);
  let mut sampler = fixture.sampler();

  for ms in [0, 300, 600] {
    let sample = fixture.request(&mut sampler, ms);
    assert_eq!(millivolts(&sample), NONE, "{ms} ms");
    assert!(all_have_reason(&sample, UPDATE_PENDING_REASON), "{ms} ms");
  }
  assert_eq!(millivolts(&fixture.request(&mut sampler, 900)), NOMINAL);
}

// Synthetic case "Steady cached sampling".
#[test]
fn steady_cached_sampling_keeps_both_runs_and_enters_no_configuration_mode() {
  let fixture = Fixture::new(D421);
  let mut sampler = fixture.sampler();

  assert_eq!(millivolts(&fixture.request(&mut sampler, 0)), NONE);
  let events_after_first = fixture.backend.events.borrow().len();
  for ms in (1_600..=60_000).step_by(1_600) {
    assert_eq!(
      millivolts(&fixture.request(&mut sampler, ms)),
      NOMINAL,
      "{ms} ms"
    );
  }

  let later = fixture.backend.events.borrow()[events_after_first..].to_vec();
  assert!(!later.iter().any(|event| matches!(
    event,
    BusEvent::Open { .. }
      | BusEvent::KeyWrite { .. }
      | BusEvent::ConfigRead { .. }
      | BusEvent::ConfigWrite { .. }
      | BusEvent::SelectSlot(_)
      | BusEvent::FindBars
  )));
  assert_eq!(fixture.backend.open_times_ms(), [0]);
}

// Synthetic case "Path discarded and rediscovered".
#[test]
fn a_rediscovered_path_starts_with_no_runs() {
  let fixture = Fixture::new(D421);
  let sampler = mature(&fixture);

  // Recreating the sampler discards its cached path.
  fixture.backend.set_ms(1_700);
  drop(sampler);
  let mut sampler = fixture.sampler();

  let at_4000 = fixture.request(&mut sampler, 4_000);
  assert_eq!(fixture.backend.open_times_ms(), [0, 4_000]);
  assert_eq!(millivolts(&at_4000), NONE);
  assert!(all_have_reason(&at_4000, UPDATE_PENDING_REASON));
  assert_eq!(millivolts(&fixture.request(&mut sampler, 5_600)), NOMINAL);
}

// Synthetic case "Sampling gap".
#[test]
fn a_gap_above_five_seconds_withholds_the_next_sample() {
  let fixture = Fixture::new(D421);
  let mut sampler = mature(&fixture);

  let at_7600 = fixture.request(&mut sampler, 7_600);

  assert_eq!(millivolts(&at_7600), NONE);
  assert!(all_have_reason(&at_7600, UPDATE_PENDING_REASON));
  assert_eq!(millivolts(&fixture.request(&mut sampler, 9_200)), NOMINAL);
}

// Synthetic case "Battery gate read fails".
#[test]
fn a_failed_battery_gate_read_ends_only_the_battery_run() {
  let fixture = Fixture::new(D421);
  let mut sampler = fixture.sampler();
  fixture.request(&mut sampler, 0);

  fixture.chip.fail_read.set(Some((0, 0x5D)));
  let at_1600 = fixture.request(&mut sampler, 1_600);
  assert_eq!(millivolts(&at_1600), NONE);
  assert!(experimental_failures(
    &reasons(&at_1600),
    "bank 0 0x5D read"
  ));
  assert!(!fixture.read_a_voltage_register());
  assert_eq!(fixture.last_selected_bank(), Some(4));
  assert_s2_values_unchanged(&at_1600);

  fixture.chip.fail_read.set(None);
  let at_3200 = fixture.request(&mut sampler, 3_200);
  assert_eq!(millivolts(&at_3200), WITHOUT_VBAT);
  assert_eq!(reasons(&at_3200)[3].as_deref(), Some(UPDATE_PENDING_REASON));

  assert_eq!(millivolts(&fixture.request(&mut sampler, 4_800)), NOMINAL);
}

// Synthetic case "Battery monitor disabled".
#[test]
fn a_disabled_battery_monitor_skips_0x88_and_keeps_the_other_three() {
  let fixture = Fixture::new(D421);
  let mut sampler = mature(&fixture);
  fixture.set_bank0(0x5D, 0x04);

  let sample = fixture.request(&mut sampler, 3_200);

  assert_eq!(millivolts(&sample), WITHOUT_VBAT);
  assert_eq!(
    reasons(&sample)[3].as_deref(),
    Some(BATTERY_MONITOR_DISABLED_REASON)
  );
  assert!(!fixture.reads_in_bank(4).contains(&0x88));

  // Freshness rule, "Runs": the unsatisfied battery gate ended the battery
  // run, so a re-enable within 5 s starts a new one and `VBAT` waits for it.
  fixture.set_bank0(0x5D, 0x05);
  let reenabled = fixture.request(&mut sampler, 4_800);
  assert_eq!(millivolts(&reenabled), WITHOUT_VBAT);
  assert_eq!(
    reasons(&reenabled)[3].as_deref(),
    Some(UPDATE_PENDING_REASON)
  );
  assert_eq!(millivolts(&fixture.request(&mut sampler, 6_400)), NOMINAL);
}

// Synthetic case "Monitor stopped".
#[test]
fn a_stopped_monitor_reads_no_value_and_ends_both_runs() {
  for configuration in [0x02, 0x0B] {
    let fixture = Fixture::new(D421);
    let mut sampler = mature(&fixture);
    fixture.set_bank0(0x40, configuration);

    let stopped = fixture.request(&mut sampler, 3_200);

    assert_eq!(millivolts(&stopped), NONE, "0x{configuration:02X}");
    assert!(all_have_reason(&stopped, MONITOR_STOPPED_REASON));
    assert_eq!(fixture.reads_in_bank(0), [0x40]);
    assert!(!fixture.read_a_voltage_register());
    assert_eq!(fixture.last_selected_bank(), Some(4));
    assert_s2_values_unchanged(&stopped);

    // Both runs ended: the restarted monitor publishes one sample later.
    fixture.set_bank0(0x40, 0x03);
    assert_eq!(millivolts(&fixture.request(&mut sampler, 4_800)), NONE);
    assert_eq!(millivolts(&fixture.request(&mut sampler, 6_400)), NOMINAL);
  }
}

// Synthetic case "Partial failure".
#[test]
fn a_failed_bank_0_selection_or_0x40_read_ends_both_runs() {
  for (fail_selection, operation) in
    [(true, "bank 0 selection"), (false, "bank 0 0x40 read")]
  {
    let fixture = Fixture::new(D421);
    let mut sampler = mature(&fixture);
    if fail_selection {
      fixture.chip.fail_bank_select.set(Some(0x00));
    } else {
      fixture.chip.fail_read.set(Some((0, 0x40)));
    }

    let failed = fixture.request(&mut sampler, 3_200);

    assert_eq!(millivolts(&failed), NONE, "{operation}");
    assert!(experimental_failures(&reasons(&failed), operation));
    assert!(!fixture.read_a_voltage_register());
    assert_eq!(fixture.last_selected_bank(), Some(4));
    assert_s2_values_unchanged(&failed);

    fixture.chip.fail_bank_select.set(None);
    fixture.chip.fail_read.set(None);
    assert_eq!(millivolts(&fixture.request(&mut sampler, 4_800)), NONE);
    assert_eq!(millivolts(&fixture.request(&mut sampler, 6_400)), NOMINAL);
  }
}

// Synthetic case "Late failure".
#[test]
fn a_late_value_read_failure_keeps_earlier_values_and_both_runs() {
  let fixture = Fixture::new(D421);
  let mut sampler = mature(&fixture);
  fixture.chip.fail_read.set(Some((4, 0x87)));

  let failed = fixture.request(&mut sampler, 3_200);

  assert_eq!(millivolts(&failed), [Some(3296), Some(3312), None, None]);
  assert!(experimental_failures(&reasons(&failed)[2..], "3VSB read"));
  assert!(!fixture.reads_in_bank(4).contains(&0x88));
  // Failure rule: the step 6 bank 4 selection follows the failed read once.
  // Step 5 already selected bank 4, so only the log tail shows the attempt.
  let log = fixture.hm_log();
  assert_eq!(
    log[log.len() - 2..],
    [
      HmOp::Read {
        bank: 4,
        register: 0x87
      },
      HmOp::SelectBank(4),
    ]
  );
  assert_s2_values_unchanged(&failed);

  fixture.chip.fail_read.set(None);
  assert_eq!(millivolts(&fixture.request(&mut sampler, 4_800)), NOMINAL);
}

// Failure rule: a failed step 6 selection is not attempted again, and every
// other failure is followed by one bank 4 selection.
#[test]
fn the_final_bank_4_selection_is_attempted_once() {
  let fixture = Fixture::new(D421);
  let mut sampler = mature(&fixture);
  fixture.chip.fail_bank_4_after_bank_0.set(true);
  let failed_selections = |fixture: &Fixture| {
    fixture
      .hm_log()
      .iter()
      .filter(|op| **op == HmOp::FailedSelectBank(4))
      .count()
  };

  // Monitor stopped: the step 6 selection fails and is not repeated.
  fixture.set_bank0(0x40, 0x02);
  let stopped = fixture.request(&mut sampler, 3_200);
  assert!(all_have_reason(&stopped, MONITOR_STOPPED_REASON));
  assert_eq!(failed_selections(&fixture), 1);
  assert_s2_values_unchanged(&stopped);

  // Step 5 selection fails: the failure rule attempts one more selection.
  fixture.set_bank0(0x40, 0x03);
  let failed = fixture.request(&mut sampler, 4_800);
  assert!(experimental_failures(&reasons(&failed), "bank 4 selection"));
  assert_eq!(failed_selections(&fixture), 2);
  assert!(!fixture.read_a_voltage_register());
  assert_s2_values_unchanged(&failed);
}

// Synthetic case "S2 abort".
#[test]
fn an_s2_abort_reads_no_voltage_and_ends_both_runs() {
  let fixture = Fixture::new(D421);
  let mut sampler = mature(&fixture);
  fixture.chip.fail_read.set(Some((4, 0x92)));

  assert!(fixture.try_request(&mut sampler, 3_200).is_err());
  assert!(fixture.reads_in_bank(0).is_empty());
  assert!(!fixture.hm_log().contains(&HmOp::SelectBank(0)));
  assert!(!fixture.read_a_voltage_register());

  fixture.chip.fail_read.set(None);
  assert_eq!(millivolts(&fixture.request(&mut sampler, 4_800)), NONE);
  assert_eq!(millivolts(&fixture.request(&mut sampler, 6_400)), NOMINAL);
}

// A sample whose ISA mutex wait times out reads no gate, so it extends no run.
#[test]
fn a_sample_without_the_isa_mutex_ends_both_runs() {
  let fixture = Fixture::new(D421);
  let mut sampler = mature(&fixture);

  fixture.backend.mutex_times_out.set(true);
  assert!(fixture.try_request(&mut sampler, 3_200).is_err());
  assert!(fixture.hm_log().is_empty());
  fixture.backend.mutex_times_out.set(false);

  assert_eq!(millivolts(&fixture.request(&mut sampler, 4_800)), NONE);
  assert_eq!(millivolts(&fixture.request(&mut sampler, 6_400)), NOMINAL);
}

// Synthetic case "Other chip".
#[test]
fn other_chips_read_no_voltage() {
  for chip_id in [0xD423, 0xD802] {
    let fixture = Fixture::new(chip_id);
    let mut sampler = fixture.sampler();
    for ms in [0, 1_600] {
      let sample = fixture.request(&mut sampler, ms);
      assert!(sample.voltages.is_empty(), "0x{chip_id:04X}");
      assert!(fixture.reads_in_bank(0).is_empty());
      assert!(!fixture.hm_log().contains(&HmOp::SelectBank(0)));
      assert!(!fixture.read_a_voltage_register());
    }
  }
}
