use crate::enums::error::PlatformError;
use crate::models::hardware::MotherboardInfo;
use crate::providers::windows::wmi_provider;

pub async fn get_motherboard_info() -> Result<MotherboardInfo, PlatformError> {
  tokio::task::spawn_blocking(wmi_provider::query_motherboard_info)
    .await
    .map_err(|e| PlatformError::fault(format!("Join error: {e}")))?
    .map_err(PlatformError::fault)
}
