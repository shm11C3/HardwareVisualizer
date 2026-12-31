//! When batches are sealed and sent.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use hardviz_core::models::{MetricsSnapshot, OptionalSensorProviderOutcomes};
use hardviz_core::utils::sync::lock_unpoisoned;
use tokio::sync::broadcast;

use crate::service::AnalyticsService;

/// The first flush waits so the upload never competes with startup
/// collection and the first window paint.
const FIRST_FLUSH_DELAY: Duration = Duration::from_secs(60);
const FLUSH_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// Runs the flush loop: the first flush after [`FIRST_FLUSH_DELAY`], then
/// every [`FLUSH_INTERVAL`], plus one whenever a grant or renew asks for
/// it. There is no shutdown flush: `WorkersState::terminate_all` aborts this
/// task, which aborts an in-flight request with it.
pub fn spawn_flush_loop(
  runtime: &tokio::runtime::Handle,
  service: Arc<AnalyticsService>,
  snapshots: Option<broadcast::Receiver<Arc<MetricsSnapshot>>>,
  latest_providers: Arc<Mutex<Option<OptionalSensorProviderOutcomes>>>,
) -> tokio::task::JoinHandle<()> {
  runtime.spawn(flush_loop(
    service,
    snapshots,
    latest_providers,
    FIRST_FLUSH_DELAY,
    FLUSH_INTERVAL,
  ))
}

async fn flush_loop(
  service: Arc<AnalyticsService>,
  mut snapshots: Option<broadcast::Receiver<Arc<MetricsSnapshot>>>,
  latest_providers: Arc<Mutex<Option<OptionalSensorProviderOutcomes>>>,
  first_delay: Duration,
  interval: Duration,
) {
  let next_flush = tokio::time::sleep(first_delay);
  tokio::pin!(next_flush);
  loop {
    tokio::select! {
      () = &mut next_flush => {
        service.flush().await;
        next_flush.as_mut().reset(tokio::time::Instant::now() + interval);
      }
      () = service.flush_requested() => service.flush().await,
      received = next_snapshot(&mut snapshots) => {
        match received {
          Ok(snapshot) => {
            *lock_unpoisoned(&latest_providers) = Some(snapshot.optional_sensor_providers);
          }
          Err(broadcast::error::RecvError::Lagged(_)) => {}
          Err(broadcast::error::RecvError::Closed) => snapshots = None,
        }
      }
    }
  }
}

async fn next_snapshot(
  snapshots: &mut Option<broadcast::Receiver<Arc<MetricsSnapshot>>>,
) -> Result<Arc<MetricsSnapshot>, broadcast::error::RecvError> {
  match snapshots {
    Some(receiver) => receiver.recv().await,
    None => std::future::pending().await,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::service::test_support::Harness;
  use crate::settings::{ProductAnalyticsDecision, ProductAnalyticsSettings};

  #[tokio::test(start_paused = true)]
  async fn the_loop_flushes_after_the_first_delay_and_every_interval() {
    let harness = Harness::granted();
    let (sender, receiver) = broadcast::channel(4);
    let latest = Arc::new(Mutex::new(None));
    let worker = tokio::spawn(flush_loop(
      Arc::clone(&harness.service),
      Some(receiver),
      Arc::clone(&latest),
      FIRST_FLUSH_DELAY,
      FLUSH_INTERVAL,
    ));

    tokio::time::sleep(FIRST_FLUSH_DELAY - Duration::from_secs(1)).await;
    assert_eq!(harness.transport.calls(), 0);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(harness.transport.calls(), 1);
    tokio::time::sleep(FLUSH_INTERVAL).await;
    assert_eq!(harness.transport.calls(), 2);

    drop(sender);
    worker.abort();
  }

  #[tokio::test]
  async fn a_grant_flushes_immediately() {
    let harness = Harness::new(ProductAnalyticsSettings::default());
    let worker = tokio::spawn(flush_loop(
      Arc::clone(&harness.service),
      None,
      Arc::new(Mutex::new(None)),
      FLUSH_INTERVAL,
      FLUSH_INTERVAL,
    ));

    harness
      .service
      .set_consent(ProductAnalyticsDecision::Granted)
      .await
      .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
      while harness.transport.calls() == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
      }
    })
    .await
    .expect("the grant's flush runs without waiting for the timer");
    worker.abort();
  }

  fn snapshot() -> MetricsSnapshot {
    MetricsSnapshot {
      cpu_usage: 0.0,
      memory_usage: 0.0,
      processors_usage: vec![],
      gpus: vec![],
      processes: vec![],
      process_gpu_collected_seconds: 0.0,
      cpu_temperature: None,
      cpu_package_thermal_status: None,
      sensor_temperatures: vec![],
      motherboard_temperatures: vec![],
      motherboard_fan_speeds: vec![],
      power_draw: Default::default(),
      cpu_power_support: Default::default(),
      cpu_fastest_core_clock_mhz: None,
      motherboard_fan_support: Default::default(),
      super_io_identification: None,
      external_component_guidance_candidates: vec![],
      optional_sensor_providers: Default::default(),
    }
  }

  #[tokio::test(start_paused = true)]
  async fn the_loop_keeps_the_latest_provider_outcomes() {
    let harness = Harness::granted();
    let (sender, receiver) = broadcast::channel(4);
    let latest = Arc::new(Mutex::new(None));
    let worker = tokio::spawn(flush_loop(
      Arc::clone(&harness.service),
      Some(receiver),
      Arc::clone(&latest),
      FIRST_FLUSH_DELAY,
      FLUSH_INTERVAL,
    ));
    let outcomes = OptionalSensorProviderOutcomes {
      cpu_package_temperature: Some(
        hardviz_core::models::ProviderAttemptOutcome::Answered,
      ),
      motherboard_sensors: Some(hardviz_core::models::ProviderAttemptOutcome::Pending),
    };
    sender
      .send(Arc::new(MetricsSnapshot {
        optional_sensor_providers: outcomes,
        ..snapshot()
      }))
      .unwrap();
    tokio::time::sleep(Duration::from_millis(1)).await;
    assert_eq!(*latest.lock().unwrap(), Some(outcomes));

    // A closed bus does not spin the loop.
    drop(sender);
    tokio::time::sleep(FIRST_FLUSH_DELAY).await;
    assert_eq!(harness.transport.calls(), 1);
    worker.abort();
  }

  #[tokio::test]
  async fn aborting_the_loop_aborts_an_in_flight_request() {
    let harness = Harness::granted();
    let in_flight = harness.transport.in_flight.arm();
    let (_sender, receiver) = broadcast::channel(4);
    let worker = tokio::spawn(flush_loop(
      Arc::clone(&harness.service),
      Some(receiver),
      Arc::new(Mutex::new(None)),
      Duration::ZERO,
      FLUSH_INTERVAL,
    ));
    in_flight.reached().await;

    worker.abort();
    tokio::time::timeout(Duration::from_secs(1), async {
      let _ = worker.await;
    })
    .await
    .expect("the worker stops within the shutdown deadline");
    tokio::task::yield_now().await;

    assert_eq!(
      harness
        .transport
        .completed
        .load(std::sync::atomic::Ordering::SeqCst),
      0
    );
  }
}
