use serde::{Deserialize, Serialize};
use std;

#[derive(Serialize, Deserialize)]
pub struct CachedData<T> {
  pub timestamp: u64, // UNIX time millis
  pub data: T,
}

const MAX_AGE_SECS: u64 = 60 * 60 * 24;

/// Read data from cache
pub fn read_cache<T>(cache_path: &std::path::PathBuf) -> std::io::Result<T>
where
  T: for<'de> Deserialize<'de>,
{
  let content = std::fs::read_to_string(cache_path)?;
  let wrapper: CachedData<T> = serde_json::from_str(&content)?;

  let now = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_err(std::io::Error::other)?
    .as_secs();

  let cache_time = wrapper.timestamp / 1000;

  if is_fresh(now, cache_time) {
    Ok(wrapper.data)
  } else {
    Err(std::io::Error::other("Cache expired"))
  }
}

/// A cache written in the future (the clock moved back since) has no
/// known age, so it is treated as expired.
fn is_fresh(now_secs: u64, cache_secs: u64) -> bool {
  now_secs
    .checked_sub(cache_secs)
    .is_some_and(|age| age <= MAX_AGE_SECS)
}

/// Save data to cache
pub fn write_cache<T>(data: &T, cache_path: &std::path::PathBuf) -> std::io::Result<()>
where
  T: Serialize + Clone,
{
  if let Some(parent) = cache_path.parent() {
    std::fs::create_dir_all(parent)?;
  }

  let now = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_err(std::io::Error::other)?
    .as_millis() as u64;

  let wrapper = CachedData {
    timestamp: now,
    data: data.clone(),
  };

  let json = serde_json::to_string_pretty(&wrapper)?;
  std::fs::write(cache_path, json)
}

/// Get cache path for memory information
pub fn get_memory_cache_path() -> std::path::PathBuf {
  dirs::cache_dir()
    .unwrap_or_else(|| std::path::PathBuf::from("/tmp"))
    .join("hardware_visualizer")
    .join("memory_info.json")
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn cache_age_is_checked_without_overflow() {
    assert!(is_fresh(1_000, 1_000));
    assert!(is_fresh(1_000 + MAX_AGE_SECS, 1_000));
    assert!(!is_fresh(1_001 + MAX_AGE_SECS, 1_000));
    assert!(!is_fresh(1_000, 1_001));
  }
}
