//! What travels between the application and the MCP server: a 32-bit
//! little-endian length, then JSON. One connection carries one query and one
//! answer.

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::query::{
  CurrentQuery, HistoryQuery, Name, ProcessUsageQuery, QueryError, WorkloadPeriodsQuery,
};

/// Raise it with every change to a query, a result or this module. Both ends
/// come from the same build, so nothing older has to be understood.
pub const VERSION: u32 = 6;

pub const MAX_QUERY_BYTES: usize = 16 * 1024;
pub const MAX_ANSWER_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
  tag = "name",
  content = "arguments",
  rename_all = "snake_case",
  deny_unknown_fields
)]
pub enum Query {
  Capabilities,
  Inventory,
  Current(CurrentQuery),
  MetricHistory(HistoryQuery),
  ProcessUsage(ProcessUsageQuery),
  WorkloadPeriods(WorkloadPeriodsQuery),
  CoolingInsight,
}

/// The part every version can read, so a mismatch is recognized even when the
/// query itself is not.
#[derive(Serialize, Deserialize)]
struct Envelope<Q> {
  version: u32,
  /// Absent from programs that do not say who they are.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  client: Option<Name>,
  query: Q,
}

pub fn encode_query(query: &Query, client: Option<&Name>) -> Result<Vec<u8>, QueryError> {
  serde_json::to_vec(&Envelope {
    version: VERSION,
    client: client.cloned(),
    query,
  })
  .map_err(|_| QueryError::Internal)
}

pub fn decode_query(bytes: &[u8]) -> Result<(Query, Option<Name>), QueryError> {
  let invalid = |error: serde_json::Error| QueryError::InvalidQuery {
    detail: error.to_string(),
  };
  let envelope: Envelope<serde_json::Value> =
    serde_json::from_slice(bytes).map_err(invalid)?;
  if envelope.version != VERSION {
    return Err(QueryError::IncompatibleVersion);
  }
  let query = serde_json::from_value(envelope.query).map_err(invalid)?;
  Ok((query, envelope.client))
}

#[derive(Debug)]
pub enum FrameError {
  TooLarge,
  /// The other end closed the connection or it broke.
  Closed,
}

/// Checks the length before it allocates.
pub async fn read_frame(
  stream: &mut (impl AsyncRead + Unpin),
  max_bytes: usize,
) -> Result<Vec<u8>, FrameError> {
  let length = stream.read_u32_le().await.map_err(|_| FrameError::Closed)?;
  let length = usize::try_from(length).map_err(|_| FrameError::TooLarge)?;
  if length > max_bytes {
    return Err(FrameError::TooLarge);
  }
  let mut bytes = vec![0; length];
  stream
    .read_exact(&mut bytes)
    .await
    .map_err(|_| FrameError::Closed)?;
  Ok(bytes)
}

pub async fn write_frame(
  stream: &mut (impl AsyncWrite + Unpin),
  bytes: &[u8],
) -> std::io::Result<()> {
  let length = u32::try_from(bytes.len()).map_err(std::io::Error::other)?;
  stream.write_all(&length.to_le_bytes()).await?;
  stream.write_all(bytes).await?;
  stream.flush().await
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::query::{Metric, UsageOrder};

  fn queries() -> [Query; 8] {
    [
      Query::Capabilities,
      Query::Inventory,
      Query::Current(CurrentQuery { metrics: None }),
      Query::Current(CurrentQuery {
        metrics: Some(vec![Metric::CpuUsage, Metric::GpuFanLevel]),
      }),
      Query::MetricHistory(HistoryQuery {
        metrics: vec![Metric::CpuUsage, Metric::GpuUsage],
        start: "2027-01-31T18:00:00+09:00".parse().unwrap(),
        end: "2027-01-31T10:00:00Z".parse().unwrap(),
        points: Some(60),
        device: Some(Name::new("Some GPU")),
      }),
      Query::ProcessUsage(ProcessUsageQuery {
        order_by: UsageOrder::Gpu,
        limit: Some(5),
        ..Default::default()
      }),
      Query::WorkloadPeriods(WorkloadPeriodsQuery {
        start: "2027-01-31T18:00:00+09:00".parse().unwrap(),
        end: "2027-01-31T10:00:00Z".parse().unwrap(),
        name: Some(Name::new("some.exe")),
        limit: None,
      }),
      Query::CoolingInsight,
    ]
  }

  #[test]
  fn a_query_survives_the_trip() {
    for client in [None, Some(Name::new("Some client"))] {
      for query in queries() {
        let bytes = encode_query(&query, client.as_ref()).unwrap();
        assert_eq!(decode_query(&bytes).unwrap(), (query, client.clone()));
      }
    }
  }

  #[test]
  fn another_version_is_recognized_even_when_its_query_is_unknown() {
    let later = br#"{"version":4294967295,"query":{"kind":"new"},"more":true}"#;
    assert_eq!(decode_query(later), Err(QueryError::IncompatibleVersion));
  }

  #[test]
  fn a_field_nobody_knows_is_refused() {
    let query = serde_json::json!({
      "version": VERSION,
      "query": { "name": "current", "arguments": { "limit": 3 } },
    });
    assert!(matches!(
      decode_query(query.to_string().as_bytes()),
      Err(QueryError::InvalidQuery { .. })
    ));
  }

  /// Damaged frames must end in an error or a query, never in a panic or an
  /// allocation larger than the limit. The generator is seeded, so a failure
  /// repeats.
  #[tokio::test]
  async fn damaged_frames_are_refused_without_a_panic() {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = move |below: usize| {
      state ^= state << 13;
      state ^= state >> 7;
      state ^= state << 17;
      (state % below as u64) as usize
    };
    let queries = queries();
    for _ in 0..20_000 {
      let query = encode_query(&queries[random(queries.len())], None).unwrap();
      let mut frame = Vec::new();
      write_frame(&mut frame, &query).await.unwrap();
      for _ in 0..=random(4) {
        let at = random(frame.len());
        match random(3) {
          0 => frame[at] = random(256) as u8,
          1 => frame.truncate(at.max(1)),
          _ => frame.insert(at, random(256) as u8),
        }
      }
      if let Ok(bytes) = read_frame(&mut frame.as_slice(), MAX_QUERY_BYTES).await {
        assert!(bytes.len() <= MAX_QUERY_BYTES);
        let _ = decode_query(&bytes);
      }
    }
  }

  #[tokio::test]
  async fn a_long_frame_is_refused_by_its_length_alone() {
    let frame = u32::MAX.to_le_bytes();
    assert!(matches!(
      read_frame(&mut frame.as_slice(), MAX_QUERY_BYTES).await,
      Err(FrameError::TooLarge)
    ));
  }
}
