//! Prometheus exporter for the local game telemetry service of Star Citizen.
//!
//! Unofficial and independent: not endorsed or supported by Roberts Space Industries or
//! Cloud Imperium Games.

pub mod exporter;
pub mod exposition;
pub mod render;
pub mod session;
pub mod stats;

/// The Star Citizen SDK release this build pins (see `Cargo.toml`).
pub const SDK_TAG: &str = "sc-5.0.4";
