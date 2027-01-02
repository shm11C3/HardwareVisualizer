use std::io;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::ipc::{Address, Listener};
use crate::query::{QueryError, QueryService};
use crate::wire::{self, FrameError, MAX_ANSWER_BYTES, MAX_QUERY_BYTES, Query};

const MAX_QUERIES: usize = 8;
/// Connections beyond `MAX_QUERIES` are still accepted, to answer `busy`.
const MAX_CONNECTIONS: usize = 2 * MAX_QUERIES;
const QUERY_TIME: Duration = Duration::from_secs(2);
const ANSWER_TIME: Duration = Duration::from_secs(10);
/// For sending the finished answer and waiting until the client has read it.
const HANDOVER_TIME: Duration = Duration::from_secs(2);

/// The application's side of the connection. Only programs of the same user
/// reach it.
pub struct Endpoint {
  listener: Listener,
}

impl Endpoint {
  /// Fails when another process already listens there. The caller holds the
  /// application's single-instance lock, because a socket that a crash left
  /// behind is removed here.
  pub async fn open(address: &Address) -> io::Result<Self> {
    Ok(Self {
      listener: Listener::open(address).await?,
    })
  }

  /// Answers queries until the future is dropped, which also ends the queries
  /// under way and removes the endpoint. It returns only when the endpoint can
  /// no longer accept connections.
  pub async fn serve<S: QueryService>(mut self, service: Arc<S>) -> io::Error {
    let connections = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let queries = Arc::new(Semaphore::new(MAX_QUERIES));
    // Dropping the set aborts its tasks. A panic ends only its own task.
    let mut tasks = JoinSet::new();
    loop {
      let connection = Arc::clone(&connections).acquire_owned().await;
      let stream = match self.listener.accept().await {
        Ok(stream) => stream,
        Err(error) => return error,
      };
      while tasks.try_join_next().is_some() {}
      let query = Arc::clone(&queries).try_acquire_owned();
      let service = Arc::clone(&service);
      tasks.spawn(async move {
        let _connection = connection;
        match query {
          Ok(_query) => answer_query(stream, service.as_ref()).await,
          Err(_) => hand_over(stream, encode::<()>(Err(QueryError::Busy))).await,
        }
      });
    }
  }
}

async fn answer_query<S: QueryService>(
  mut stream: impl AsyncRead + AsyncWrite + Unpin,
  service: &S,
) {
  let query =
    match timeout(QUERY_TIME, wire::read_frame(&mut stream, MAX_QUERY_BYTES)).await {
      Ok(Ok(bytes)) => wire::decode_query(&bytes),
      Ok(Err(FrameError::TooLarge)) => Err(QueryError::InvalidQuery {
        detail: format!("it is larger than {MAX_QUERY_BYTES} bytes"),
      }),
      Ok(Err(FrameError::Closed)) => return,
      Err(_) => Err(QueryError::Timeout),
    };
  let answer = match query {
    Ok((query, client)) => {
      service.asked_by(client.as_ref());
      tokio::select! {
        answer = timeout(ANSWER_TIME, answer(service, query)) => {
          answer.unwrap_or_else(|_| encode::<()>(Err(QueryError::Timeout)))
        }
        // The client sends nothing after its query, so this is it leaving.
        _ = stream.read_u8() => return,
      }
    }
    Err(error) => encode::<()>(Err(error)),
  };
  hand_over(stream, answer).await;
}

async fn answer<S: QueryService>(service: &S, query: Query) -> Vec<u8> {
  match query {
    Query::Capabilities => encode(service.capabilities().await),
    Query::Inventory => encode(service.inventory().await),
    Query::Current(query) => encode(match query.validate() {
      Ok(()) => service.current(query).await,
      Err(error) => Err(error),
    }),
    Query::MetricHistory(query) => encode(match query.validate() {
      Ok(()) => service.metric_history(query).await,
      Err(error) => Err(error),
    }),
    Query::ProcessUsage(query) => encode(match query.validate() {
      Ok(()) => service.process_usage(query).await,
      Err(error) => Err(error),
    }),
    Query::WorkloadPeriods(query) => encode(match query.validate() {
      Ok(()) => service.workload_periods(query).await,
      Err(error) => Err(error),
    }),
    Query::CoolingInsight => encode(service.cooling_insight().await),
  }
}

fn encode<T: Serialize>(answer: Result<T, QueryError>) -> Vec<u8> {
  match serde_json::to_vec(&answer) {
    Ok(bytes) if bytes.len() <= MAX_ANSWER_BYTES => bytes,
    _ => serde_json::to_vec(&Err::<(), _>(QueryError::Internal))
      .expect("an error without data is always valid JSON"),
  }
}

/// Closing right after the write could discard what the client has not read
/// yet, so this waits until the client closes its end.
async fn hand_over(mut stream: impl AsyncRead + AsyncWrite + Unpin, answer: Vec<u8>) {
  let _ = timeout(HANDOVER_TIME, async {
    if wire::write_frame(&mut stream, &answer).await.is_ok() {
      let mut rest = [0; 1024];
      while matches!(stream.read(&mut rest).await, Ok(1..)) {}
    }
  })
  .await;
}

/// These run in memory with a paused clock, so the time limits cost no time.
#[cfg(test)]
mod tests {
  use std::future::pending;

  use tokio::io::{AsyncWriteExt, DuplexStream, duplex};
  use tokio::time::Instant;

  use super::*;
  use crate::query::{
    Capabilities, CoolingInsight, Current, CurrentQuery, History, HistoryQuery,
    HistorySubject, Inventory, Metric, Name, Point, ProcessUsage, ProcessUsageQuery,
    Series, Unit, WorkloadPeriods, WorkloadPeriodsQuery,
  };

  /// Answers `inventory`, never finishes `current`.
  struct Slow;

  impl QueryService for Slow {
    async fn capabilities(&self) -> Result<Capabilities, QueryError> {
      Err(QueryError::NotReady)
    }

    async fn inventory(&self) -> Result<Inventory, QueryError> {
      Ok(Inventory::default())
    }

    async fn current(&self, _: CurrentQuery) -> Result<Current, QueryError> {
      pending().await
    }

    async fn metric_history(&self, _: HistoryQuery) -> Result<History, QueryError> {
      pending().await
    }

    async fn process_usage(
      &self,
      _: ProcessUsageQuery,
    ) -> Result<ProcessUsage, QueryError> {
      pending().await
    }

    async fn workload_periods(
      &self,
      _: WorkloadPeriodsQuery,
    ) -> Result<WorkloadPeriods, QueryError> {
      pending().await
    }

    async fn cooling_insight(&self) -> Result<CoolingInsight, QueryError> {
      pending().await
    }
  }

  async fn error(stream: &mut DuplexStream) -> QueryError {
    let bytes = wire::read_frame(stream, MAX_ANSWER_BYTES).await.unwrap();
    serde_json::from_slice::<Result<serde_json::Value, _>>(&bytes)
      .unwrap()
      .unwrap_err()
  }

  fn connect() -> (DuplexStream, tokio::task::JoinHandle<()>) {
    let (client, server) = duplex(64 * 1024);
    let task = tokio::spawn(async move { answer_query(server, &Slow).await });
    (client, task)
  }

  async fn send(stream: &mut DuplexStream, query: Query) {
    let bytes = wire::encode_query(&query, None).unwrap();
    wire::write_frame(stream, &bytes).await.unwrap();
  }

  #[tokio::test(start_paused = true)]
  async fn a_client_that_sends_nothing_is_dropped() {
    let started = Instant::now();
    let (mut client, task) = connect();
    client.write_all(&[9, 0]).await.unwrap();
    assert_eq!(error(&mut client).await, QueryError::Timeout);
    task.await.unwrap();
    assert!(started.elapsed() <= QUERY_TIME + HANDOVER_TIME);
  }

  #[tokio::test(start_paused = true)]
  async fn an_answer_that_takes_too_long_ends_in_a_timeout() {
    let started = Instant::now();
    let (mut client, _task) = connect();
    send(&mut client, Query::Current(CurrentQuery::default())).await;
    assert_eq!(error(&mut client).await, QueryError::Timeout);
    assert_eq!(started.elapsed().as_secs(), ANSWER_TIME.as_secs());
  }

  #[tokio::test(start_paused = true)]
  async fn a_query_ends_when_its_client_leaves() {
    let started = Instant::now();
    let (mut client, task) = connect();
    send(&mut client, Query::Current(CurrentQuery::default())).await;
    drop(client);
    task.await.unwrap();
    assert!(started.elapsed() < ANSWER_TIME);
  }

  #[tokio::test(start_paused = true)]
  async fn a_client_that_does_not_read_cannot_hold_the_connection() {
    let (client, server) = duplex(1);
    let answer = tokio::spawn(hand_over(server, vec![0; 100]));
    answer.await.unwrap();
    drop(client);
  }

  #[tokio::test(start_paused = true)]
  async fn a_query_that_is_too_large_or_not_valid_is_refused() {
    let (mut client, _task) = connect();
    let too_large = MAX_QUERY_BYTES as u32 + 1;
    client.write_all(&too_large.to_le_bytes()).await.unwrap();
    assert_eq!(error(&mut client).await.code(), "invalid_query");

    let (mut client, _task) = connect();
    wire::write_frame(&mut client, b"{").await.unwrap();
    assert_eq!(error(&mut client).await.code(), "invalid_query");

    let (mut client, _task) = connect();
    let none = CurrentQuery {
      metrics: Some(vec![]),
    };
    send(&mut client, Query::Current(none)).await;
    assert_eq!(error(&mut client).await.code(), "invalid_query");
  }

  #[test]
  fn an_answer_over_the_limit_becomes_an_error() {
    let bytes = encode(Ok("x".repeat(MAX_ANSWER_BYTES)));
    let answer: Result<String, QueryError> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(answer, Err(QueryError::Internal));
  }

  #[test]
  fn the_largest_history_fits_into_an_answer() {
    let value = Some(68_719_476_735.25);
    let point = Point {
      start: "2026-12-31T23:00:00Z".parse().unwrap(),
      average: value,
      minimum: value,
      maximum: value,
      recorded_minutes: 10_000,
    };
    let series = Series {
      metric: Metric::GpuMemoryDedicated,
      unit: Unit::Byte,
      subject: HistorySubject::Gpu {
        name: Name::new(&"あ".repeat(128)),
      },
      points: vec![point; HistoryQuery::MAX_POINTS as usize + 1],
    };
    let bytes = encode(Ok(vec![series; HistoryQuery::MAX_SERIES]));
    assert!(bytes.len() > MAX_ANSWER_BYTES / 2, "{}", bytes.len());
  }
}
