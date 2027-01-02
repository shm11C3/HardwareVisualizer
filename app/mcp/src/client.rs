use std::time::Duration;

use serde::de::DeserializeOwned;
use tokio::sync::watch;
use tokio::time::timeout;

use crate::ipc::{Address, ConnectError, connect};
use crate::query::{
  Capabilities, CoolingInsight, Current, CurrentQuery, History, HistoryQuery, Inventory,
  Name, ProcessUsage, ProcessUsageQuery, QueryError, QueryService, WorkloadPeriods,
  WorkloadPeriodsQuery,
};
use crate::wire::{self, MAX_ANSWER_BYTES, Query};

/// Longer than every limit of the endpoint together, so its own `timeout`
/// arrives first. It ends the wait for an application that hangs.
const TOTAL_TIME: Duration = Duration::from_secs(16);

/// Asks the running application. Each query is its own connection, so the
/// application may start, stop or restart in between.
pub struct Client {
  address: Address,
  /// Who asks, for the application to show.
  name: watch::Sender<Option<Name>>,
}

impl Client {
  pub fn new(address: Address) -> Self {
    Self {
      address,
      name: watch::Sender::default(),
    }
  }

  async fn ask<T: DeserializeOwned>(&self, query: Query) -> Result<T, QueryError> {
    let query = wire::encode_query(&query, self.name.borrow().as_ref())?;
    timeout(TOTAL_TIME, async {
      let mut stream = connect(&self.address).await.map_err(|error| match error {
        ConnectError::Busy => QueryError::Busy,
        ConnectError::Unavailable => QueryError::AppUnavailable,
      })?;
      // A refusal such as `busy` can arrive before the query is written, so a
      // failed write does not end the attempt.
      let _ = wire::write_frame(&mut stream, &query).await;
      let answer = wire::read_frame(&mut stream, MAX_ANSWER_BYTES)
        .await
        // The application quit or External Access was turned off meanwhile.
        .map_err(|_| QueryError::AppUnavailable)?;
      // Both ends of one build agree on the format.
      serde_json::from_slice::<Result<T, QueryError>>(&answer)
        .unwrap_or(Err(QueryError::IncompatibleVersion))
    })
    .await
    .unwrap_or(Err(QueryError::Timeout))
  }
}

impl QueryService for Client {
  fn asked_by(&self, client: Option<&Name>) {
    self.name.send_replace(client.cloned());
  }

  async fn capabilities(&self) -> Result<Capabilities, QueryError> {
    self.ask(Query::Capabilities).await
  }

  async fn inventory(&self) -> Result<Inventory, QueryError> {
    self.ask(Query::Inventory).await
  }

  async fn current(&self, query: CurrentQuery) -> Result<Current, QueryError> {
    self.ask(Query::Current(query)).await
  }

  async fn metric_history(&self, query: HistoryQuery) -> Result<History, QueryError> {
    self.ask(Query::MetricHistory(query)).await
  }

  async fn process_usage(
    &self,
    query: ProcessUsageQuery,
  ) -> Result<ProcessUsage, QueryError> {
    self.ask(Query::ProcessUsage(query)).await
  }

  async fn workload_periods(
    &self,
    query: WorkloadPeriodsQuery,
  ) -> Result<WorkloadPeriods, QueryError> {
    self.ask(Query::WorkloadPeriods(query)).await
  }

  async fn cooling_insight(&self) -> Result<CoolingInsight, QueryError> {
    self.ask(Query::CoolingInsight).await
  }
}
