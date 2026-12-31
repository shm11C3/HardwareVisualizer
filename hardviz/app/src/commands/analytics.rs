//! Product Analytics commands (ADR 0028). Enforcement lives in
//! `crate::analytics`; these commands only delegate.

use std::sync::Arc;

use crate::analytics::AnalyticsService;
use crate::models::product_analytics::ProductEvent;

/// Counts one Product Event if Analytics Consent is effective. Otherwise it
/// does nothing; it never fails and never reports whether analytics is on.
#[tauri::command]
pub fn record_product_event(
  state: tauri::State<'_, Arc<AnalyticsService>>,
  event: ProductEvent,
) {
  state.record(event.into());
}

/// Reports whether the consent dialog is open and unanswered, so quitting
/// the app while it is open can count as a decline.
#[tauri::command]
pub fn set_product_analytics_prompt_open(
  state: tauri::State<'_, Arc<AnalyticsService>>,
  open: bool,
) {
  state.set_prompt_open(open);
}
