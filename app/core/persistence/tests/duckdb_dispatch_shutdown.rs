//! Shutdown must close the dispatch boundary to late database consumers.

mod selected_database;

use hardviz_persistence::database::dispatch::{self, DispatchError};
use selected_database::SelectedDatabase;

async fn read() -> Result<(), DispatchError> {
  dispatch::process_stats::select_process_stats(
    "2026-08-31T00:00:00Z",
    "2026-09-02T00:00:00Z",
    false,
  )
  .await
  .map(|_| ())
}

#[tokio::test]
async fn only_an_open_boundary_answers() {
  assert!(matches!(read().await, Err(DispatchError::NotOpened)));

  let _database = SelectedDatabase::open().await;
  read().await.unwrap();

  dispatch::shutdown().await.unwrap();
  dispatch::shutdown().await.unwrap();
  assert!(matches!(read().await, Err(DispatchError::Shutdown)));

  // A start that arrives late must not open the database again.
  assert!(matches!(
    dispatch::adopt_startup_native_selected().await,
    Err(DispatchError::Shutdown)
  ));
  assert!(matches!(read().await, Err(DispatchError::Shutdown)));
}
