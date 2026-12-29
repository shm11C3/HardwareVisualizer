//! JSON objects that HardwareVisualizer 1.x also writes. This app does not know
//! every value in them, so it changes only its own.

use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

/// For the fields of a saved struct: one value that cannot be used must not take
/// the others with it.
pub fn or_default<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
  deserializer: D,
) -> Result<T, D::Error> {
  let value = Value::deserialize(deserializer)?;
  Ok(serde_json::from_value(value).unwrap_or_else(|error| {
    tracing::warn!(%error, "using the default for a saved value");
    T::default()
  }))
}

/// A file that does not exist yet is empty.
pub fn read<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
  serde_json::from_value(Value::Object(object(path)?)).map_err(|e| e.to_string())
}

fn object(path: &Path) -> Result<Map<String, Value>, String> {
  match std::fs::read(path) {
    Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
    Err(error) => Err(error.to_string()),
  }
}

/// Change the file and keep everything else in it. Written beside the target and
/// renamed, so an interrupted write cannot leave a truncated file.
pub fn update(
  path: &Path,
  change: impl FnOnce(&mut Map<String, Value>) -> Result<(), String>,
) -> Result<(), String> {
  let mut document = object(path)?;
  change(&mut document)?;
  let json = serde_json::to_vec(&document).map_err(|e| e.to_string())?;
  let temporary = path.with_extension("json.tmp");
  std::fs::write(&temporary, json).map_err(|e| e.to_string())?;
  std::fs::rename(&temporary, path).map_err(|e| e.to_string())
}

/// Puts the fields that differ between `saved` and `next` into `document`. The
/// others may hold a value this app could not use, which has to stay.
pub fn merge_changes<T: Serialize>(
  document: &mut Map<String, Value>,
  saved: &T,
  next: &T,
) -> Result<(), String> {
  let saved = fields(saved)?;
  for (key, value) in fields(next)? {
    if saved.get(&key) == Some(&value) {
      continue;
    }
    if value.is_null() {
      document.remove(&key);
    } else {
      document.insert(key, value);
    }
  }
  Ok(())
}

fn fields(values: &impl Serialize) -> Result<Map<String, Value>, String> {
  match serde_json::to_value(values) {
    Ok(Value::Object(fields)) => Ok(fields),
    Ok(_) => Err("the saved values must be a JSON object".to_owned()),
    Err(error) => Err(error.to_string()),
  }
}
