//! Detected Changes through the dispatch boundary: a change that the user
//! recorded by hand is settled, so going back to the former part is suggested as
//! a change of its own.
//!
//! In a file of its own, because the boundary's state is process-wide.

mod selected_database;

use chrono::NaiveDateTime;
use hardviz_persistence::database::dispatch;
use hardviz_persistence::detected_hardware::{self, DetectedChange, ReportedPart};
use hardviz_persistence::hardware_change::{
  self, HardwareChange, HardwareChangePart, HardwareChangeParts,
};
use selected_database::SelectedDatabase;

async fn start(cpu: &str, now: NaiveDateTime) {
  let part = ReportedPart {
    part: HardwareChangePart::Cpu,
    name: cpu.to_owned(),
  };
  detected_hardware::observe(vec![part], now).await.unwrap();
}

async fn suggested() -> Vec<DetectedChange> {
  match detected_hardware::detected_changes().await.unwrap() {
    dispatch::NativeOnly::Available(changes) => changes,
    dispatch::NativeOnly::NeedsNativeDatabase => unreachable!(),
  }
}

#[tokio::test]
async fn going_back_after_a_recorded_change_is_another_change() {
  let _database = SelectedDatabase::open().await;

  let at = |text: &str| text.parse::<NaiveDateTime>().unwrap();
  start("A", at("2026-09-01T09:00:00")).await;
  start("B", at("2026-09-02T18:20:00")).await;
  assert_eq!(suggested().await.len(), 1);

  let parts = HardwareChangeParts::new([HardwareChangePart::Cpu]).unwrap();
  let by_hand = HardwareChange::new(at("2026-09-02T00:00:00").date(), parts, None);
  hardware_change::record(by_hand).await.unwrap();
  assert_eq!(suggested().await, []);

  start("A", at("2026-11-05T10:00:00")).await;
  let back = suggested().await;
  assert_eq!(back.len(), 1);
  assert_eq!(back[0].moment, at("2026-11-05T10:00:00"));
  assert_eq!(
    (
      back[0].parts[0].before.as_str(),
      back[0].parts[0].after.as_str()
    ),
    ("B", "A")
  );

  dispatch::shutdown().await.unwrap();
}
