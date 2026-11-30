//! Synthetic cases of `superio-nuvoton-nct6793d-supply-voltages.md`
//! revision 1 ("Synthetic cases for implementation review"), driven through
//! the sampler with a controllable monotonic clock: a discovery attempt caches
//! the `0xD121` path at 0 ms and every later request is a sample transaction
//! on that path. All register values are synthetic, not hardware observations.

use super::*;

const D121: u16 = 0xD121;
const D121_CHIP_LABEL: &str = "NCT6793D";
const D121_LABELS: [&str; 3] = ["AVSB", "3VCC", "3VSB"];
/// Synthetic case "Nominal": `AVSB` 3296 mV, `3VCC` 3312 mV, `3VSB` 3328 mV.
const D121_NOMINAL: [Option<u32>; 3] = [Some(3296), Some(3312), Some(3328)];
const D121_NONE: [Option<u32>; 3] = [None; 3];

/// One sampling request at `ms` on the `0xD121` path, which must return a
/// sample. Every request also checks the "VBAT" case: bank 0 `0x5D` and bank 4
/// `0x88` are never read.
fn request(fixture: &Fixture, sampler: &mut Sampler, ms: u64) -> MotherboardSensorSample {
  let sample = fixture.request(sampler, ms);
  assert_reads_no_battery_register(fixture);
  sample
}

fn assert_reads_no_battery_register(fixture: &Fixture) {
  assert!(
    !fixture.reads_in_bank(0).contains(&0x5D),
    "bank 0 0x5D read"
  );
  assert!(
    !fixture.reads_in_bank(4).contains(&0x88),
    "bank 4 0x88 read"
  );
}

/// The six temperatures and six fans of the S2 `0xD121` profile.
fn assert_d121_s2_values_unchanged(sample: &MotherboardSensorSample) {
  assert_eq!(sample.temperatures.len(), 6);
  assert!(
    sample
      .temperatures
      .iter()
      .all(|temperature| temperature.temperature == 32.0)
  );
  assert_eq!(sample.fan_speeds.len(), 6);
  assert!(sample.fan_speeds.iter().all(|fan| fan.rpm == Some(0x0320)));
}

/// A sampler whose monitor run started at 0 ms and published at 1600 ms.
fn d121_mature(fixture: &Fixture) -> Sampler {
  let mut sampler = fixture.sampler();
  request(fixture, &mut sampler, 0);
  assert_eq!(
    millivolts(&request(fixture, &mut sampler, 1_600)),
    D121_NOMINAL
  );
  sampler
}

// "Input identity and ordering"; synthetic case "Nominal".
#[test]
fn nominal_bytes_publish_three_pin_mnemonics_in_register_order() {
  let fixture = Fixture::new(D121);
  let mut sampler = d121_mature(&fixture);

  let sample = request(&fixture, &mut sampler, 3_200);

  let names: Vec<&str> = sample.voltages.iter().map(|v| v.name.as_str()).collect();
  assert_eq!(names, D121_LABELS);
  assert_eq!(millivolts(&sample), D121_NOMINAL);
  assert!(sample.voltages.iter().all(|v| v.source == D121_CHIP_LABEL));
  assert!(reasons(&sample).iter().all(Option::is_none));
  assert_d121_s2_values_unchanged(&sample);
  // Steps 2-4 follow the S2 reads, and the transaction ends in bank 4.
  let log = fixture.hm_log();
  let bank_0_at = log
    .iter()
    .position(|op| *op == HmOp::SelectBank(0))
    .unwrap();
  assert!(log[..bank_0_at].contains(&HmOp::Read {
    bank: 4,
    register: 0xCB
  }));
  assert_eq!(
    log[bank_0_at..],
    [
      HmOp::SelectBank(0),
      HmOp::Read {
        bank: 0,
        register: 0x40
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
    ]
  );
}

// Synthetic case "Range ends".
#[test]
fn range_end_codes_publish_16_and_4064_millivolts() {
  let fixture = Fixture::new(D121);
  let mut sampler = d121_mature(&fixture);
  fixture.set_bank4(0x82, 0x01);
  fixture.set_bank4(0x87, 0xFE);

  let sample = request(&fixture, &mut sampler, 3_200);

  assert_eq!(millivolts(&sample), [Some(16), Some(3312), Some(4064)]);
}

// Synthetic case "Invalid codes".
#[test]
fn bottom_and_top_codes_leave_only_their_input_unavailable() {
  let fixture = Fixture::new(D121);
  let mut sampler = d121_mature(&fixture);
  fixture.set_bank4(0x82, 0x00);
  fixture.set_bank4(0x87, 0xFF);

  let sample = request(&fixture, &mut sampler, 3_200);

  assert_eq!(millivolts(&sample), [None, Some(3312), None]);
  let reasons = reasons(&sample);
  assert_eq!(reasons[0].as_deref(), Some(INVALID_CODE_REASON));
  assert_eq!(reasons[1], None);
  assert_eq!(reasons[2].as_deref(), Some(INVALID_CODE_REASON));
}

// Synthetic cases "First sample" and "Second sample".
#[test]
fn the_first_sample_withholds_every_input_and_the_second_publishes() {
  let fixture = Fixture::new(D121);
  let mut sampler = fixture.sampler();

  let first = request(&fixture, &mut sampler, 0);
  assert_eq!(millivolts(&first), D121_NONE);
  assert!(all_have_reason(&first, RUN_START_PENDING_REASON));
  // The three bytes were read but not decoded.
  let voltage_reads: Vec<u8> = fixture
    .reads_in_bank(4)
    .into_iter()
    .filter(|register| matches!(register, 0x80..=0x8F))
    .collect();
  assert_eq!(voltage_reads, [0x82, 0x83, 0x87]);
  assert_d121_s2_values_unchanged(&first);

  assert_eq!(
    millivolts(&request(&fixture, &mut sampler, 1_600)),
    D121_NOMINAL
  );
}

// Synthetic case "Close samples": the rule counts samples and has no time
// bound.
#[test]
fn a_close_second_sample_publishes() {
  let fixture = Fixture::new(D121);
  let mut sampler = fixture.sampler();

  let first = request(&fixture, &mut sampler, 0);
  assert_eq!(millivolts(&first), D121_NONE);
  assert!(all_have_reason(&first, RUN_START_PENDING_REASON));
  assert_eq!(
    millivolts(&request(&fixture, &mut sampler, 300)),
    D121_NOMINAL
  );
}

// Synthetic case "Steady cached sampling".
#[test]
fn steady_cached_sampling_keeps_the_run_and_enters_no_configuration_mode() {
  let fixture = Fixture::new(D121);
  let mut sampler = fixture.sampler();

  assert_eq!(millivolts(&request(&fixture, &mut sampler, 0)), D121_NONE);
  let events_after_first = fixture.backend.events.borrow().len();
  for ms in (1_600..=60_000).step_by(1_600) {
    assert_eq!(
      millivolts(&request(&fixture, &mut sampler, ms)),
      D121_NOMINAL,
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
fn a_rediscovered_path_starts_with_no_run() {
  let fixture = Fixture::new(D121);
  let sampler = d121_mature(&fixture);

  // Recreating the sampler discards its cached path.
  fixture.backend.set_ms(1_700);
  drop(sampler);
  let mut sampler = fixture.sampler();

  let at_4000 = request(&fixture, &mut sampler, 4_000);
  assert_eq!(fixture.backend.open_times_ms(), [0, 4_000]);
  assert_eq!(millivolts(&at_4000), D121_NONE);
  assert!(all_have_reason(&at_4000, RUN_START_PENDING_REASON));
  assert_eq!(
    millivolts(&request(&fixture, &mut sampler, 5_600)),
    D121_NOMINAL
  );
}

// Synthetic case "Sampling gap".
#[test]
fn a_gap_above_five_seconds_starts_a_new_run() {
  let fixture = Fixture::new(D121);
  let mut sampler = d121_mature(&fixture);

  let at_7600 = request(&fixture, &mut sampler, 7_600);

  assert_eq!(millivolts(&at_7600), D121_NONE);
  assert!(all_have_reason(&at_7600, RUN_START_PENDING_REASON));
  assert_eq!(
    millivolts(&request(&fixture, &mut sampler, 9_200)),
    D121_NOMINAL
  );
}

// "Other run ends": the gap must exceed 5 s.
#[test]
fn a_gap_of_exactly_five_seconds_keeps_the_run() {
  let fixture = Fixture::new(D121);
  let mut sampler = d121_mature(&fixture);

  assert_eq!(
    millivolts(&request(&fixture, &mut sampler, 6_600)),
    D121_NOMINAL
  );
}

// Synthetic case "Monitor stopped".
#[test]
fn a_stopped_monitor_reads_no_value_and_ends_the_run() {
  for configuration in [0x02, 0x0B] {
    let fixture = Fixture::new(D121);
    let mut sampler = d121_mature(&fixture);
    fixture.set_bank0(0x40, configuration);

    let stopped = request(&fixture, &mut sampler, 3_200);

    assert_eq!(millivolts(&stopped), D121_NONE, "0x{configuration:02X}");
    assert!(all_have_reason(&stopped, MONITOR_STOPPED_REASON));
    assert_eq!(fixture.reads_in_bank(0), [0x40]);
    assert!(!fixture.read_a_voltage_register());
    assert_eq!(fixture.last_selected_bank(), Some(4));
    assert_d121_s2_values_unchanged(&stopped);

    // The run ended: the restarted monitor publishes one sample later.
    fixture.set_bank0(0x40, 0x03);
    assert_eq!(
      millivolts(&request(&fixture, &mut sampler, 4_800)),
      D121_NONE
    );
    assert_eq!(
      millivolts(&request(&fixture, &mut sampler, 6_400)),
      D121_NOMINAL
    );
  }
}

// Synthetic case "Monitor restarted".
#[test]
fn a_restarted_monitor_publishes_from_the_second_running_sample() {
  let fixture = Fixture::new(D121);
  let mut sampler = fixture.sampler();
  request(&fixture, &mut sampler, 0);

  fixture.set_bank0(0x40, 0x0B);
  let at_1600 = request(&fixture, &mut sampler, 1_600);
  assert_eq!(millivolts(&at_1600), D121_NONE);
  assert!(all_have_reason(&at_1600, MONITOR_STOPPED_REASON));

  fixture.set_bank0(0x40, 0x03);
  let at_3200 = request(&fixture, &mut sampler, 3_200);
  assert_eq!(millivolts(&at_3200), D121_NONE);
  assert!(all_have_reason(&at_3200, RUN_START_PENDING_REASON));

  assert_eq!(
    millivolts(&request(&fixture, &mut sampler, 4_800)),
    D121_NOMINAL
  );
}

// Synthetic case "Partial failure".
#[test]
fn a_failed_bank_0_selection_or_0x40_read_ends_the_run() {
  for (fail_selection, operation) in
    [(true, "bank 0 selection"), (false, "bank 0 0x40 read")]
  {
    let fixture = Fixture::new(D121);
    let mut sampler = d121_mature(&fixture);
    if fail_selection {
      fixture.chip.fail_bank_select.set(Some(0x00));
    } else {
      fixture.chip.fail_read.set(Some((0, 0x40)));
    }

    let failed = request(&fixture, &mut sampler, 3_200);

    assert_eq!(millivolts(&failed), D121_NONE, "{operation}");
    assert!(experimental_failures_of(
      D121_CHIP_LABEL,
      &reasons(&failed),
      operation
    ));
    assert!(!fixture.read_a_voltage_register());
    assert_eq!(fixture.last_selected_bank(), Some(4));
    assert_d121_s2_values_unchanged(&failed);

    fixture.chip.fail_bank_select.set(None);
    fixture.chip.fail_read.set(None);
    assert_eq!(
      millivolts(&request(&fixture, &mut sampler, 4_800)),
      D121_NONE
    );
    assert_eq!(
      millivolts(&request(&fixture, &mut sampler, 6_400)),
      D121_NOMINAL
    );
  }
}

// Synthetic case "Late failure".
#[test]
fn a_late_value_read_failure_keeps_earlier_values_and_the_run() {
  let fixture = Fixture::new(D121);
  let mut sampler = d121_mature(&fixture);
  fixture.chip.fail_read.set(Some((4, 0x87)));

  let failed = request(&fixture, &mut sampler, 3_200);

  assert_eq!(millivolts(&failed), [Some(3296), Some(3312), None]);
  assert!(experimental_failures_of(
    D121_CHIP_LABEL,
    &reasons(&failed)[2..],
    "3VSB read"
  ));
  // Failure rule: the step 5 bank 4 selection follows the failed read once.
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
  assert_d121_s2_values_unchanged(&failed);

  fixture.chip.fail_read.set(None);
  assert_eq!(
    millivolts(&request(&fixture, &mut sampler, 4_800)),
    D121_NOMINAL
  );
}

// Failure rule: a failed step 5 selection is not attempted again, and a
// failed step 4 selection is followed by one step 5 selection.
#[test]
fn the_final_bank_4_selection_is_attempted_once() {
  let fixture = Fixture::new(D121);
  let mut sampler = d121_mature(&fixture);
  fixture.chip.fail_bank_4_after_bank_0.set(true);
  let failed_selections = |fixture: &Fixture| {
    fixture
      .hm_log()
      .iter()
      .filter(|op| **op == HmOp::FailedSelectBank(4))
      .count()
  };

  // Monitor stopped: the step 5 selection fails and is not repeated.
  fixture.set_bank0(0x40, 0x02);
  let stopped = request(&fixture, &mut sampler, 3_200);
  assert!(all_have_reason(&stopped, MONITOR_STOPPED_REASON));
  assert_eq!(failed_selections(&fixture), 1);
  assert_d121_s2_values_unchanged(&stopped);

  // Step 4 selection fails: the failure rule attempts one more selection.
  fixture.set_bank0(0x40, 0x03);
  let failed = request(&fixture, &mut sampler, 4_800);
  assert!(experimental_failures_of(
    D121_CHIP_LABEL,
    &reasons(&failed),
    "bank 4 selection"
  ));
  assert_eq!(failed_selections(&fixture), 2);
  assert!(!fixture.read_a_voltage_register());
  assert_d121_s2_values_unchanged(&failed);
}

// Synthetic case "S2 abort".
#[test]
fn an_s2_abort_reads_no_voltage_and_ends_the_run() {
  let fixture = Fixture::new(D121);
  let mut sampler = d121_mature(&fixture);
  fixture.chip.fail_read.set(Some((4, 0x92)));

  assert!(fixture.try_request(&mut sampler, 3_200).is_err());
  assert!(fixture.reads_in_bank(0).is_empty());
  assert!(!fixture.hm_log().contains(&HmOp::SelectBank(0)));
  assert!(!fixture.read_a_voltage_register());

  fixture.chip.fail_read.set(None);
  assert_eq!(
    millivolts(&request(&fixture, &mut sampler, 4_800)),
    D121_NONE
  );
  assert_eq!(
    millivolts(&request(&fixture, &mut sampler, 6_400)),
    D121_NOMINAL
  );
}

// "Publication rule": a sample whose ISA mutex wait times out reads no gate,
// so it ends the run.
#[test]
fn a_sample_without_the_isa_mutex_ends_the_run() {
  let fixture = Fixture::new(D121);
  let mut sampler = d121_mature(&fixture);

  fixture.backend.mutex_times_out.set(true);
  assert!(fixture.try_request(&mut sampler, 3_200).is_err());
  assert!(fixture.hm_log().is_empty());
  fixture.backend.mutex_times_out.set(false);

  assert_eq!(
    millivolts(&request(&fixture, &mut sampler, 4_800)),
    D121_NONE
  );
  assert_eq!(
    millivolts(&request(&fixture, &mut sampler, 6_400)),
    D121_NOMINAL
  );
}

// Synthetic case "VBAT": even with the battery monitor enabled and a decodable
// `0x88`, no `VBAT` input exists for `0xD121`.
#[test]
fn no_vbat_input_exists_and_its_registers_are_never_read() {
  let fixture = Fixture::new(D121);
  fixture.set_bank0(0x5D, 0x05);
  fixture.set_bank4(0x88, 0xBC);
  let mut sampler = fixture.sampler();

  for ms in [0, 1_600, 3_200] {
    let sample = request(&fixture, &mut sampler, ms);
    assert_eq!(sample.voltages.len(), 3, "{ms} ms");
    assert!(sample.voltages.iter().all(|v| v.name != "VBAT"), "{ms} ms");
  }
}

// Synthetic case "Other chip".
#[test]
fn other_d12x_versions_and_d352_read_no_voltage() {
  for chip_id in [0xD120, 0xD122, 0xD352] {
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
