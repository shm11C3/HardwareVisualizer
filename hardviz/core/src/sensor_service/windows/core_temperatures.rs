use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant as ThreadDeadline};

use tokio::sync::{Mutex, oneshot};
use tokio::time::{Instant, timeout_at};

use super::{providers::CPU_INTERVAL_MS, uptime_ms};
use crate::infrastructure::providers::windows::{
  pawn_io::cpu::core_temperature::{
    CoreDtsBoard, CoreDtsProfile, CoreTemperatureClient, CoreTopology, read_topology,
    supported_profile,
  },
  wmi_provider::{
    Win32BaseBoard, query_windows_11_client, start_baseboard_identity_query,
  },
};
use crate::models::CpuCoreTemperature;
use crate::sensor_service::protocol::Reading;

// Keep the core request within the existing two-second pipe exchange.
const CORE_WAIT_BUDGET: Duration = Duration::from_millis(750);
// Release the reusable worker thread and its IntelMSR PawnIO handle when no
// client polls core temperatures for 30 seconds.
const WORKER_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
static INVALIDATION_EPOCH: AtomicU64 = AtomicU64::new(0);

type CoreReading = Reading<Vec<CpuCoreTemperature>>;
type BaseboardQuery = Receiver<Result<Vec<Win32BaseBoard>, String>>;
type AcquireFn = Box<
  dyn FnOnce(
      &mut CoreTemperatureClient,
      CoreDtsProfile,
      &CoreTopology,
      ThreadDeadline,
    ) -> Option<Vec<CpuCoreTemperature>>
    + Send,
>;
type QueryOsFn = Box<dyn FnOnce() -> Result<bool, String> + Send>;

struct WorkerJob {
  profile: CoreDtsProfile,
  topology: CoreTopology,
  epoch: u64,
  deadline: ThreadDeadline,
  windows_11_client: Arc<OnceLock<bool>>,
  query_os: QueryOsFn,
  acquire: AcquireFn,
  reply: oneshot::Sender<Option<CoreReading>>,
}

enum WorkerSlot {
  /// Reusable worker thread waiting for requests while holding an open
  /// `CoreTemperatureClient`.
  Ready {
    jobs: SyncSender<WorkerJob>,
    handle: JoinHandle<()>,
    epoch: u64,
  },
  /// Previous worker timed out, was cancelled, invalidated, or returned no
  /// reading. Its job sender has been dropped so it will exit once any
  /// in-flight call finishes; no new affinity-changing pass may start until
  /// `handle.is_finished()`.
  Draining(JoinHandle<()>),
}

impl WorkerSlot {
  #[cfg(test)]
  fn join(self) -> thread::Result<()> {
    match self {
      Self::Ready { jobs, handle, .. } => {
        drop(jobs);
        handle.join()
      }
      Self::Draining(handle) => handle.join(),
    }
  }
}

#[derive(Default)]
enum BoardLookup {
  #[default]
  Unstarted,
  Pending {
    query: BaseboardQuery,
    can_retry: bool,
  },
  Resolved(Option<Win32BaseBoard>),
}

impl BoardLookup {
  fn qualifies(
    &mut self,
    required: CoreDtsBoard,
    start_query: impl FnOnce() -> BaseboardQuery,
  ) -> bool {
    let can_retry = match self {
      Self::Unstarted => {
        *self = Self::Pending {
          query: start_query(),
          can_retry: required == CoreDtsBoard::KabyLakeZ270F,
        };
        return false;
      }
      Self::Pending { query, can_retry } => match query.try_recv() {
        Ok(Ok(mut records)) => {
          let board = if records.len() == 1 {
            records.pop()
          } else {
            None
          };
          let qualified = matches_required_board(board.as_ref(), required);
          *self = Self::Resolved(board);
          return qualified;
        }
        Err(TryRecvError::Empty) => return false,
        Ok(Err(_)) | Err(TryRecvError::Disconnected) => *can_retry,
      },
      Self::Resolved(board) => return matches_required_board(board.as_ref(), required),
    };

    *self = if can_retry {
      Self::Pending {
        query: start_query(),
        can_retry: false,
      }
    } else {
      Self::Resolved(None)
    };
    false
  }
}

fn matches_required_board(
  board: Option<&Win32BaseBoard>,
  required: CoreDtsBoard,
) -> bool {
  board.is_some_and(|board| {
    board.matches_manufacturer_product("ASUSTeK COMPUTER INC.", required.product())
  })
}

pub(super) fn invalidate() {
  INVALIDATION_EPOCH.fetch_add(1, Ordering::AcqRel);
}

#[derive(Default)]
pub(super) struct CoreTemperatures {
  // Separate from the ordinary batch so even a timed-out PawnIO call cannot
  // hold the package, power or motherboard providers' locks.
  state: Mutex<State>,
  // A pending WMI worker outlives the request. This decision belongs to the
  // service and is independent of motherboard sensor preferences or demand.
  board: Mutex<BoardLookup>,
  windows_11_client: Arc<OnceLock<bool>>,
  #[cfg(test)]
  epoch_override: Option<Arc<AtomicU64>>,
}

#[derive(Default)]
struct State {
  cache: Option<(Context, CoreReading)>,
  worker: Option<WorkerSlot>,
  last_attempt_ms: Option<u64>,
}

#[derive(PartialEq, Eq)]
struct Context {
  profile: CoreDtsProfile,
  topology: CoreTopology,
  epoch: u64,
}

fn spawn_worker(
  idle_timeout: Duration,
) -> Option<(SyncSender<WorkerJob>, JoinHandle<()>)> {
  let (jobs_tx, jobs_rx) = mpsc::sync_channel::<WorkerJob>(1);
  let handle = thread::Builder::new()
    .name("intel-core-dts".into())
    .spawn(move || {
      let mut client = CoreTemperatureClient::default();
      let mut client_epoch: Option<u64> = None;

      while let Ok(job) = jobs_rx.recv_timeout(idle_timeout) {
        if client_epoch != Some(job.epoch) {
          client.clear();
          client_epoch = Some(job.epoch);
        }

        let result = (|| {
          if job.topology.is_two_group() {
            let allowed = if let Some(&cached) = job.windows_11_client.get() {
              cached
            } else {
              let result = (job.query_os)().ok()?;
              // Successful WMI results describe this boot. A failed query may
              // be retried at the existing acquisition cadence.
              let _ = job.windows_11_client.set(result);
              result
            };
            if !allowed || ThreadDeadline::now() >= job.deadline {
              return None;
            }
          }
          let value =
            (job.acquire)(&mut client, job.profile, &job.topology, job.deadline)?;
          Some(Reading {
            acquired_at_ms: uptime_ms(),
            value,
          })
        })();
        let _ = job.reply.send(result);
      }
    })
    .ok()?;
  Some((jobs_tx, handle))
}

impl CoreTemperatures {
  #[cfg(test)]
  fn with_isolated_epoch() -> (Self, Arc<AtomicU64>) {
    let epoch = Arc::new(AtomicU64::new(0));
    (
      Self {
        epoch_override: Some(Arc::clone(&epoch)),
        ..Self::default()
      },
      epoch,
    )
  }

  fn current_epoch(&self) -> u64 {
    #[cfg(test)]
    if let Some(epoch) = &self.epoch_override {
      return epoch.load(Ordering::Acquire);
    }
    INVALIDATION_EPOCH.load(Ordering::Acquire)
  }

  pub(super) async fn request(&self) -> Option<CoreReading> {
    self
      .sample_with_client(
        supported_profile()?,
        start_baseboard_identity_query,
        read_topology,
        |client, profile, topology, deadline| client.acquire(profile, topology, deadline),
        query_windows_11_client,
        CORE_WAIT_BUDGET,
      )
      .await
  }

  /// Drops an idle worker immediately after an invalidation epoch bump so a
  /// stale PawnIO handle does not linger until `WORKER_IDLE_TIMEOUT`.
  pub(super) fn reap_stale_worker(&self) {
    let Ok(mut state) = self.state.try_lock() else {
      return;
    };
    let current_epoch = self.current_epoch();
    match state.worker.take() {
      Some(WorkerSlot::Ready {
        jobs,
        handle,
        epoch,
      }) => {
        if handle.is_finished() {
          drop(jobs);
        } else if epoch != current_epoch {
          drop(jobs);
          state.cache = None;
          state.worker = Some(WorkerSlot::Draining(handle));
        } else {
          state.worker = Some(WorkerSlot::Ready {
            jobs,
            handle,
            epoch,
          });
        }
      }
      Some(WorkerSlot::Draining(handle)) if !handle.is_finished() => {
        state.worker = Some(WorkerSlot::Draining(handle));
      }
      Some(WorkerSlot::Draining(_)) | None => {}
    }
  }

  #[cfg(test)]
  async fn sample(
    &self,
    profile: CoreDtsProfile,
    start_board_query: impl FnOnce() -> BaseboardQuery,
    read_topology: impl Fn() -> Option<CoreTopology>,
    acquire: impl FnOnce(
      CoreDtsProfile,
      &CoreTopology,
      ThreadDeadline,
    ) -> Option<Vec<CpuCoreTemperature>>
    + Send
    + 'static,
    query_os: impl FnOnce() -> Result<bool, String> + Send + 'static,
    budget: Duration,
  ) -> Option<CoreReading> {
    self
      .sample_with_client(
        profile,
        start_board_query,
        read_topology,
        move |_, profile, topology, deadline| acquire(profile, topology, deadline),
        query_os,
        budget,
      )
      .await
  }

  async fn sample_with_client(
    &self,
    profile: CoreDtsProfile,
    start_board_query: impl FnOnce() -> BaseboardQuery,
    read_topology: impl Fn() -> Option<CoreTopology>,
    acquire: impl FnOnce(
      &mut CoreTemperatureClient,
      CoreDtsProfile,
      &CoreTopology,
      ThreadDeadline,
    ) -> Option<Vec<CpuCoreTemperature>>
    + Send
    + 'static,
    query_os: impl FnOnce() -> Result<bool, String> + Send + 'static,
    budget: Duration,
  ) -> Option<CoreReading> {
    let deadline = Instant::now() + budget;
    if let Some(board) = profile.required_board()
      && !self.board.lock().await.qualifies(board, start_board_query)
    {
      return None;
    }

    // Observe topology even if concurrent demand consumes this request's
    // wait budget. When queued, observe again before sharing a result.
    let topology = read_topology();
    let mut state = match self.state.try_lock() {
      Ok(state) => state,
      Err(_) => {
        let mut state = timeout_at(deadline, self.state.lock()).await.ok()?;
        if read_topology() != topology {
          state.cache = None;
          return None;
        }
        state
      }
    };
    let epoch = self.current_epoch();
    let Some(topology) = topology.filter(|topology| profile.supports_topology(topology))
    else {
      state.cache = None;
      return None;
    };
    let context = Context {
      profile,
      topology,
      epoch,
    };
    let now = uptime_ms();
    if let Some((cached_context, reading)) = &state.cache
      && cached_context == &context
      && reading.is_fresh(now)
      && now - reading.acquired_at_ms < CPU_INTERVAL_MS
      && self.current_epoch() == epoch
      && Instant::now() < deadline
    {
      return Some(reading.clone());
    }
    state.cache = None;

    if state
      .last_attempt_ms
      .is_some_and(|last| now.saturating_sub(last) < CPU_INTERVAL_MS)
      || Instant::now() >= deadline
    {
      return None;
    }

    let (jobs, handle) = match state.worker.take() {
      Some(WorkerSlot::Draining(handle)) => {
        if !handle.is_finished() {
          state.worker = Some(WorkerSlot::Draining(handle));
          return None;
        }
        spawn_worker(WORKER_IDLE_TIMEOUT)?
      }
      Some(WorkerSlot::Ready { jobs, handle, .. }) => {
        if handle.is_finished() {
          drop(jobs);
          spawn_worker(WORKER_IDLE_TIMEOUT)?
        } else {
          (jobs, handle)
        }
      }
      None => spawn_worker(WORKER_IDLE_TIMEOUT)?,
    };

    let (sender, receiver) = oneshot::channel();
    let job = WorkerJob {
      profile,
      topology: context.topology.clone(),
      epoch,
      deadline: deadline.into_std(),
      windows_11_client: self.windows_11_client.clone(),
      query_os: Box::new(query_os),
      acquire: Box::new(acquire),
      reply: sender,
    };

    let (jobs, handle) = match jobs.try_send(job) {
      Ok(()) => (jobs, handle),
      Err(TrySendError::Disconnected(job)) => {
        // The idle worker exited right before we dispatched; wait for it to
        // finish before starting another pass if it is still unwinding.
        if !handle.is_finished() {
          state.worker = Some(WorkerSlot::Draining(handle));
          return None;
        }
        let (fresh_jobs, fresh_handle) = spawn_worker(WORKER_IDLE_TIMEOUT)?;
        if fresh_jobs.try_send(job).is_err() {
          state.worker = Some(WorkerSlot::Draining(fresh_handle));
          return None;
        }
        (fresh_jobs, fresh_handle)
      }
      Err(TrySendError::Full(_)) => {
        state.worker = Some(WorkerSlot::Draining(handle));
        return None;
      }
    };

    // Place the handle in `Draining` before awaiting so any timeout or caller
    // cancellation automatically drops `jobs` (telling the worker to exit) and
    // prevents a second affinity-changing pass until this thread terminates.
    state.worker = Some(WorkerSlot::Draining(handle));
    state.last_attempt_ms = Some(now);

    let outcome = timeout_at(deadline, receiver).await.ok()?.ok()?;

    let invalidated = self.current_epoch() != epoch;
    if outcome.is_some() && !invalidated {
      // The worker finished the job and returned to idle; restore it for reuse.
      if let Some(WorkerSlot::Draining(handle)) = state.worker.take() {
        state.worker = Some(WorkerSlot::Ready {
          jobs,
          handle,
          epoch,
        });
      }
    } else {
      // Drop `jobs` so a failed or invalidated worker closes its PawnIO client
      // and exits immediately instead of lingering with stale state.
      drop(jobs);
    }

    let reading = outcome?;
    if read_topology().as_ref() != Some(&context.topology)
      || invalidated
      || Instant::now() >= deadline
    {
      return None;
    }

    state.cache = Some((context, reading.clone()));
    Some(reading)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  use std::cell::Cell;
  use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
    mpsc,
  };

  use crate::infrastructure::providers::windows::pawn_io::cpu::core_temperature::{
    synthetic_grouped_topology, synthetic_topology,
  };

  const FIXTURE_PROFILE: CoreDtsProfile = CoreDtsProfile::Legacy {
    signature: 0x0001_06a4,
    zero_offset_mask: 0,
  };

  const SAPPHIRE_RAPIDS: CoreDtsProfile = CoreDtsProfile::Legacy {
    signature: 0x0008_06f8,
    zero_offset_mask: 0,
  };
  const SKYLAKE_Z170_P_D3: CoreDtsProfile = CoreDtsProfile::Legacy {
    signature: 0x0005_06e3,
    zero_offset_mask: 0,
  };
  const KABY_LAKE_Z270F: CoreDtsProfile = CoreDtsProfile::Legacy {
    signature: 0x0009_06e9,
    zero_offset_mask: 0,
  };

  fn unexpected_os_query() -> Result<bool, String> {
    panic!("unexpected OS qualification query")
  }

  fn unexpected_board_query() -> BaseboardQuery {
    panic!("unexpected baseboard query")
  }

  fn board(manufacturer: Option<&str>, product: Option<&str>) -> Win32BaseBoard {
    serde_json::from_value(serde_json::json!({
      "Manufacturer": manufacturer,
      "Product": product,
    }))
    .unwrap()
  }

  fn matching_board(product: &str) -> Win32BaseBoard {
    board(Some(" ASUSTeK COMPUTER INC. "), Some(product))
  }

  fn fixture_topology() -> Option<CoreTopology> {
    Some(synthetic_topology(&[0b0101, 0b1010]))
  }

  async fn assert_board_unqualified(
    sampler: &CoreTemperatures,
    profile: CoreDtsProfile,
    start_query: impl FnOnce() -> BaseboardQuery,
  ) {
    assert!(
      sampler
        .sample(
          profile,
          start_query,
          || panic!("topology discovery before board admission"),
          |_, _, _| panic!("MSR acquisition before board admission"),
          unexpected_os_query,
          CORE_WAIT_BUDGET,
        )
        .await
        .is_none()
    );
  }

  #[tokio::test]
  async fn pending_exact_board_admits_only_after_local_query_and_caches_the_result() {
    for (profile, product) in [
      (SKYLAKE_Z170_P_D3, " Z170-P D3 "),
      (KABY_LAKE_Z270F, " STRIX Z270F GAMING "),
    ] {
      let sampler = CoreTemperatures::default();
      let (sender, receiver) = mpsc::channel();
      assert_board_unqualified(&sampler, profile, || receiver).await;
      assert_board_unqualified(&sampler, profile, unexpected_board_query).await;

      // Other supported processors do not wait for the optional board query.
      assert_eq!(
        sampler
          .sample(
            FIXTURE_PROFILE,
            unexpected_board_query,
            fixture_topology,
            |_, _, _| Some(readings()),
            unexpected_os_query,
            CORE_WAIT_BUDGET,
          )
          .await
          .unwrap()
          .value,
        readings()
      );
      // The worker sends the sample just before it exits. Finish that
      // synthetic acquisition before switching to the board-gated profile.
      let worker = {
        let mut state = sampler.state.lock().await;
        state.last_attempt_ms = None;
        state.worker.take().unwrap()
      };
      worker.join().unwrap();

      sender.send(Ok(vec![matching_board(product)])).unwrap();
      let sampled = sampler
        .sample(
          profile,
          unexpected_board_query,
          fixture_topology,
          move |admitted, _, _| {
            assert_eq!(admitted, profile);
            Some(readings())
          },
          unexpected_os_query,
          CORE_WAIT_BUDGET,
        )
        .await
        .unwrap();
      let cached = sampler
        .sample(
          profile,
          unexpected_board_query,
          fixture_topology,
          |_, _, _| panic!("fresh board-qualified sample should be reused"),
          unexpected_os_query,
          CORE_WAIT_BUDGET,
        )
        .await
        .unwrap();
      assert_eq!(sampled.acquired_at_ms, cached.acquired_at_ms);
      assert_eq!(sampled.value, cached.value);
    }
  }

  #[tokio::test]
  async fn completed_unqualified_board_inventory_is_cached_without_retry() {
    for (profile, correct_product, other_product) in [
      (SKYLAKE_Z170_P_D3, "Z170-P D3", "Z170-P"),
      (KABY_LAKE_Z270F, "STRIX Z270F GAMING", "STRIX Z270E GAMING"),
    ] {
      for records in [
        vec![],
        vec![matching_board(other_product)],
        vec![matching_board(&correct_product.to_ascii_lowercase())],
        vec![board(Some("ASUS"), Some(correct_product))],
        vec![board(None, Some(correct_product))],
        vec![board(Some("ASUSTeK COMPUTER INC."), None)],
        vec![
          matching_board(correct_product),
          matching_board(correct_product),
        ],
        vec![
          matching_board(correct_product),
          matching_board(other_product),
        ],
      ] {
        let sampler = CoreTemperatures::default();
        let (sender, receiver) = mpsc::channel();
        sender.send(Ok(records)).unwrap();
        assert_board_unqualified(&sampler, profile, || receiver).await;
        assert_board_unqualified(&sampler, profile, unexpected_board_query).await;
        assert_board_unqualified(&sampler, profile, unexpected_board_query).await;
      }
    }
  }

  #[tokio::test]
  async fn kaby_lake_retries_one_failed_or_disconnected_board_query() {
    for disconnect in [false, true] {
      let sampler = CoreTemperatures::default();
      let (sender, receiver) = mpsc::channel();
      assert_board_unqualified(&sampler, KABY_LAKE_Z270F, || receiver).await;
      if !disconnect {
        sender.send(Err("WMI unavailable".into())).unwrap();
      }
      drop(sender);
      let (retry_sender, retry_receiver) = mpsc::channel();
      assert_board_unqualified(&sampler, KABY_LAKE_Z270F, || retry_receiver).await;
      assert_board_unqualified(&sampler, KABY_LAKE_Z270F, unexpected_board_query).await;
      retry_sender
        .send(Ok(vec![matching_board("STRIX Z270F GAMING")]))
        .unwrap();
      assert_eq!(
        sampler
          .sample(
            KABY_LAKE_Z270F,
            unexpected_board_query,
            fixture_topology,
            |_, _, _| Some(readings()),
            unexpected_os_query,
            CORE_WAIT_BUDGET,
          )
          .await
          .unwrap()
          .value,
        readings()
      );
    }
  }

  #[tokio::test]
  async fn exhausted_board_query_failures_stay_unavailable() {
    for profile in [SKYLAKE_Z170_P_D3, KABY_LAKE_Z270F] {
      let sampler = CoreTemperatures::default();
      let (sender, receiver) = mpsc::channel();
      assert_board_unqualified(&sampler, profile, || receiver).await;
      drop(sender);
      if profile == KABY_LAKE_Z270F {
        let (retry_sender, retry_receiver) = mpsc::channel();
        retry_sender.send(Err("WMI unavailable".into())).unwrap();
        assert_board_unqualified(&sampler, profile, || retry_receiver).await;
      }
      assert_board_unqualified(&sampler, profile, unexpected_board_query).await;
      assert_board_unqualified(&sampler, profile, unexpected_board_query).await;
    }
  }

  fn readings() -> Vec<CpuCoreTemperature> {
    vec![
      CpuCoreTemperature {
        processor_group: 0,
        logical_processor: 0,
        temperature_celsius: Some(58.0),
      },
      CpuCoreTemperature {
        processor_group: 0,
        logical_processor: 1,
        temperature_celsius: None,
      },
    ]
  }

  #[tokio::test]
  async fn two_group_requests_qualify_only_exact_sapphire_and_cache_os_facts() {
    let sampler = CoreTemperatures::default();
    let first = synthetic_grouped_topology(vec![(0, 0b01), (1, 0b01), (1, 0b10)]);
    let reordered = synthetic_grouped_topology(vec![(1, 0b10), (0, 0b01), (1, 0b01)]);
    let changed = synthetic_grouped_topology(vec![(0, 0b01), (1, 0b11)]);
    let expected = vec![
      CpuCoreTemperature {
        processor_group: 0,
        logical_processor: 0,
        temperature_celsius: Some(37.0),
      },
      CpuCoreTemperature {
        processor_group: 1,
        logical_processor: 0,
        temperature_celsius: None,
      },
      CpuCoreTemperature {
        processor_group: 1,
        logical_processor: 1,
        temperature_celsius: Some(34.0),
      },
    ];
    assert!(
      sampler
        .sample(
          FIXTURE_PROFILE,
          unexpected_board_query,
          || Some(first.clone()),
          |_, _, _| panic!("unexpected two-group acquisition"),
          unexpected_os_query,
          CORE_WAIT_BUDGET,
        )
        .await
        .is_none()
    );
    let acquired = expected.clone();
    let initial = sampler
      .sample(
        SAPPHIRE_RAPIDS,
        unexpected_board_query,
        || Some(first.clone()),
        move |_, _, _| Some(acquired),
        || Ok(true),
        CORE_WAIT_BUDGET,
      )
      .await
      .unwrap();
    assert_eq!(initial.value, expected);
    let cached = sampler
      .sample(
        SAPPHIRE_RAPIDS,
        unexpected_board_query,
        || Some(reordered.clone()),
        |_, _, _| panic!("reordered equivalent topology must reuse the cache"),
        unexpected_os_query,
        CORE_WAIT_BUDGET,
      )
      .await
      .unwrap();
    assert_eq!(cached.acquired_at_ms, initial.acquired_at_ms);
    assert_eq!(cached.value, expected);

    assert!(
      sampler
        .sample(
          SAPPHIRE_RAPIDS,
          unexpected_board_query,
          || Some(changed.clone()),
          |_, _, _| panic!("changed topology must not bypass the acquisition rate"),
          unexpected_os_query,
          CORE_WAIT_BUDGET,
        )
        .await
        .is_none()
    );
    assert!(sampler.state.lock().await.cache.is_none());
    let worker = {
      let mut state = sampler.state.lock().await;
      state.last_attempt_ms = None;
      state.worker.take().unwrap()
    };
    worker.join().unwrap();

    let snapshots = Cell::new(0);
    assert!(
      sampler
        .sample(
          SAPPHIRE_RAPIDS,
          unexpected_board_query,
          || {
            let calls = snapshots.replace(snapshots.get() + 1);
            Some(if calls == 0 {
              first.clone()
            } else {
              changed.clone()
            })
          },
          |_, _, _| Some(readings()),
          unexpected_os_query,
          CORE_WAIT_BUDGET,
        )
        .await
        .is_none()
    );
    assert_eq!(snapshots.get(), 2);
    assert!(sampler.state.lock().await.cache.is_none());

    let single_group = CoreTemperatures::default();
    assert!(
      single_group
        .sample(
          SAPPHIRE_RAPIDS,
          unexpected_board_query,
          fixture_topology,
          |_, _, _| Some(readings()),
          unexpected_os_query,
          CORE_WAIT_BUDGET,
        )
        .await
        .is_some()
    );
  }

  #[tokio::test]
  async fn two_group_unqualified_or_unavailable_os_never_acquires() {
    for os in [Ok(false), Err("WMI unavailable".to_owned())] {
      let sampler = CoreTemperatures::default();
      let topology = || Some(synthetic_grouped_topology(vec![(0, 1), (1, 1)]));
      assert!(
        sampler
          .sample(
            SAPPHIRE_RAPIDS,
            unexpected_board_query,
            topology,
            |_, _, _| panic!("an unqualified or unavailable OS must not read MSRs"),
            move || os,
            CORE_WAIT_BUDGET,
          )
          .await
          .is_none()
      );
      let worker = sampler.state.lock().await.worker.take().unwrap();
      worker.join().unwrap();
      assert!(sampler.state.lock().await.cache.is_none());
    }
  }

  #[tokio::test]
  async fn late_os_qualification_never_reads_msrs_or_starts_a_second_worker() {
    let sampler = CoreTemperatures::default();
    let topology = || Some(synthetic_grouped_topology(vec![(0, 1), (1, 1)]));
    let (release, blocked) = mpsc::channel();
    assert!(
      sampler
        .sample(
          SAPPHIRE_RAPIDS,
          unexpected_board_query,
          topology,
          |_, _, _| panic!("deadline expired while looking up the OS"),
          move || {
            blocked.recv_timeout(Duration::from_secs(5)).unwrap();
            Ok(true)
          },
          Duration::from_millis(100),
        )
        .await
        .is_none()
    );
    sampler.state.lock().await.last_attempt_ms = None;
    assert!(
      sampler
        .sample(
          SAPPHIRE_RAPIDS,
          unexpected_board_query,
          topology,
          |_, _, _| panic!("a second worker must wait for the previous one to exit"),
          unexpected_os_query,
          CORE_WAIT_BUDGET,
        )
        .await
        .is_none()
    );
    release.send(()).unwrap();
    let worker = sampler.state.lock().await.worker.take().unwrap();
    worker.join().unwrap();
    assert!(sampler.state.lock().await.cache.is_none());
  }

  #[tokio::test]
  async fn concurrent_demand_shares_one_acquisition_and_preserves_its_time() {
    let sampler = CoreTemperatures::default();
    let topology = || Some(synthetic_topology(&[0b0101, 0b1010]));
    let starts = Arc::new(AtomicUsize::new(0));

    let request = || {
      let starts = starts.clone();
      sampler.sample(
        FIXTURE_PROFILE,
        unexpected_board_query,
        topology,
        move |_, _, _| {
          starts.fetch_add(1, Ordering::Relaxed);
          Some(readings())
        },
        unexpected_os_query,
        CORE_WAIT_BUDGET,
      )
    };

    let (first, second) = tokio::join!(request(), request());
    let first = first.unwrap();
    let second = second.unwrap();
    assert_eq!(starts.load(Ordering::Relaxed), 1);
    assert_eq!(first.acquired_at_ms, second.acquired_at_ms);
    assert_eq!(first.value, second.value);
    assert_eq!(first.value, readings());
  }

  #[tokio::test]
  async fn changed_topology_discards_fresh_results_and_never_reuses_cached_slots() {
    let sampler = CoreTemperatures::default();
    let before = synthetic_topology(&[0b0101, 0b1010]);
    // Both snapshots have representative processors 0 and 1.
    let after = synthetic_topology(&[0b1001, 0b0110]);
    let observations = Cell::new(0);
    let outcome = sampler
      .sample(
        FIXTURE_PROFILE,
        unexpected_board_query,
        || {
          let previous = observations.replace(observations.get() + 1);
          Some(if previous == 0 {
            before.clone()
          } else {
            after.clone()
          })
        },
        |_, _, _| Some(readings()),
        unexpected_os_query,
        CORE_WAIT_BUDGET,
      )
      .await;
    assert!(outcome.is_none());
    assert!(sampler.state.lock().await.cache.is_none());

    let sampler = CoreTemperatures::default();
    assert!(
      sampler
        .sample(
          FIXTURE_PROFILE,
          unexpected_board_query,
          || Some(before.clone()),
          |_, _, _| Some(readings()),
          unexpected_os_query,
          CORE_WAIT_BUDGET,
        )
        .await
        .is_some()
    );
    assert!(
      sampler
        .sample(
          FIXTURE_PROFILE,
          unexpected_board_query,
          || Some(after.clone()),
          |_, _, _| {
            panic!("a changed topology does not bypass the CPU acquisition rate")
          },
          unexpected_os_query,
          CORE_WAIT_BUDGET,
        )
        .await
        .is_none()
    );
    assert!(sampler.state.lock().await.cache.is_none());
  }

  #[tokio::test]
  async fn expired_worker_is_discarded_and_blocks_new_passes_until_exit() {
    let sampler = CoreTemperatures::default();
    let topology = || Some(synthetic_topology(&[0b0101, 0b1010]));
    let (release, blocked) = mpsc::channel();
    let first_worker = Arc::new(std::sync::Mutex::new(None));
    let worker_id = first_worker.clone();
    let expired = sampler
      .sample(
        FIXTURE_PROFILE,
        unexpected_board_query,
        topology,
        move |_, _, _| {
          *worker_id.lock().unwrap() = Some(thread::current().id());
          blocked.recv_timeout(Duration::from_secs(5)).unwrap();
          Some(readings())
        },
        unexpected_os_query,
        Duration::from_millis(100),
      )
      .await;
    assert!(expired.is_none());

    // Remove the rate gate to exercise the in-flight gate independently.
    sampler.state.lock().await.last_attempt_ms = None;
    assert!(
      sampler
        .sample(
          FIXTURE_PROFILE,
          unexpected_board_query,
          topology,
          |_, _, _| {
            panic!("a second pass cannot start before the expired thread exits")
          },
          unexpected_os_query,
          CORE_WAIT_BUDGET,
        )
        .await
        .is_none()
    );

    release.send(()).unwrap();
    let worker = sampler.state.lock().await.worker.take().unwrap();
    worker.join().unwrap();
    assert!(sampler.state.lock().await.cache.is_none());

    let fresh = sampler
      .sample(
        FIXTURE_PROFILE,
        unexpected_board_query,
        topology,
        move |_, _, _| {
          assert_ne!(Some(thread::current().id()), *first_worker.lock().unwrap());
          Some(readings())
        },
        unexpected_os_query,
        CORE_WAIT_BUDGET,
      )
      .await;
    assert_eq!(fresh.unwrap().value, readings());
  }

  #[tokio::test]
  async fn steady_state_requests_reuse_worker_thread_and_reap_on_invalidation() {
    let (sampler, epoch) = CoreTemperatures::with_isolated_epoch();
    let first_thread = Arc::new(std::sync::Mutex::new(None));
    let second_thread = Arc::new(std::sync::Mutex::new(None));

    let id1 = first_thread.clone();
    assert!(
      sampler
        .sample(
          FIXTURE_PROFILE,
          unexpected_board_query,
          fixture_topology,
          move |_, _, _| {
            *id1.lock().unwrap() = Some(thread::current().id());
            Some(readings())
          },
          unexpected_os_query,
          CORE_WAIT_BUDGET,
        )
        .await
        .is_some()
    );

    // Simulate the next 1 Hz interval so a fresh sample is acquired on the same worker.
    {
      let mut state = sampler.state.lock().await;
      state.cache = None;
      state.last_attempt_ms = None;
    }

    let id2 = second_thread.clone();
    assert!(
      sampler
        .sample(
          FIXTURE_PROFILE,
          unexpected_board_query,
          fixture_topology,
          move |_, _, _| {
            *id2.lock().unwrap() = Some(thread::current().id());
            Some(readings())
          },
          unexpected_os_query,
          CORE_WAIT_BUDGET,
        )
        .await
        .is_some()
    );
    assert_eq!(
      *first_thread.lock().unwrap(),
      *second_thread.lock().unwrap(),
      "steady-state polls must reuse the dedicated core-temperature worker thread"
    );

    // Invalidation followed by housekeeping reaps the idle worker cleanly
    // without touching the process-global epoch used by parallel tests.
    epoch.fetch_add(1, Ordering::AcqRel);
    sampler.reap_stale_worker();
    let worker = sampler.state.lock().await.worker.take().unwrap();
    worker.join().unwrap();
  }
}
