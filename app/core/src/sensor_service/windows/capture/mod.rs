//! Records what the threads of the caller's programs do.
//!
//! A capture has its own threads and never takes the sensor provider gate,
//! so a slow or failed recorder cannot delay sensor readings.

mod identity;
mod session;
mod target;
mod threads;

use crate::sensor_service::protocol::CaptureRefusal;

/// The reason for the client, and details for the log.
type Failure = (CaptureRefusal, String);
