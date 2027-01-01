//! Monitoring lifecycle state machine.
//!
//! [`MonitoringState`] tracks whether sensor collection is running,
//! paused, or stopped. Transitions are explicit; same-state transitions
//! and any transition out of `Stopped` are rejected with
//! [`InvalidTransition`]. The App
//! owns the state instance and combines it with worker termination, while
//! `Stopped` is terminal — once reached, the process is on its way out.
//!
//! This module has no I/O.

pub mod state;

pub use state::{InvalidTransition, MonitoringState};
