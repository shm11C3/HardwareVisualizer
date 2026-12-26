use super::db;
use crate::archive_data::GpuData;

/// Insert one archived GPU minute, stamped with the write cycle's own
/// `timestamp` - see [`super::hardware_archive::insert`] for why every
/// table of one cycle must share a single instant.
pub async fn insert(
  data: GpuData,
  timestamp: chrono::DateTime<chrono::Utc>,
) -> Result<(), sqlx::Error> {
  let pool = db::get_pool().await?;

  sqlx::query(
    "INSERT INTO GPU_DATA_ARCHIVE (gpu_id, gpu_name, usage_avg, usage_max, usage_min, temperature_avg, temperature_max, temperature_min, dedicated_memory_avg, dedicated_memory_max, dedicated_memory_min, core_clock_avg, core_clock_max, core_clock_min, memory_clock_avg, memory_clock_max, memory_clock_min, timestamp)
    VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18)",
  ).bind(data.gpu_id).bind(data.gpu_name).bind(data.usage_avg).bind(data.usage_max).bind(data.usage_min).bind(data.temperature_avg).bind(data.temperature_max).bind(data.temperature_min).bind(data.dedicated_memory_avg).bind(data.dedicated_memory_max).bind(data.dedicated_memory_min).bind(data.core_clock_avg).bind(data.core_clock_max).bind(data.core_clock_min).bind(data.memory_clock_avg).bind(data.memory_clock_max).bind(data.memory_clock_min).bind(timestamp).execute(&pool).await?;

  Ok(())
}

/// Move every row archived under `from` to the subject `to`, returning how
/// many moved.
pub async fn rename_gpu_name(from: &str, to: &str) -> Result<u64, sqlx::Error> {
  let pool = db::get_pool().await?;

  let result =
    sqlx::query("UPDATE GPU_DATA_ARCHIVE SET gpu_name = $1 WHERE gpu_name = $2")
      .bind(to)
      .bind(from)
      .execute(&pool)
      .await?;

  Ok(result.rows_affected())
}

pub async fn delete_old_data(retention_days: u32) -> Result<(), sqlx::Error> {
  let pool = db::get_pool().await?;

  sqlx::query("DELETE FROM GPU_DATA_ARCHIVE WHERE timestamp < $1")
    .bind(chrono::Utc::now() - chrono::Duration::days(retention_days as i64))
    .execute(&pool)
    .await?;

  Ok(())
}
