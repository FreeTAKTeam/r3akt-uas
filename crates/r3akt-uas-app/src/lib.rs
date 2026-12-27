//! Thin R3AKT UAS application integration.
//!
//! This crate normalizes aircraft values at the DJI/simulator boundary and calls
//! the shared R3AKT libraries for every wire format. It must not grow its own
//! Reticulum stack, LXMF envelope, telemetry codec, routing policy or delivery
//! queue (see `AGENTS.md` and `docs/specification/architecture.md`).

#![allow(unsafe_code)] // Only UniFFI's generated scaffolding; hand-written code stays safe.
uniffi::setup_scaffolding!();

#[cfg(feature = "publish")]
pub mod aircraft;
pub mod camera;
pub mod dji;
#[cfg(feature = "publish")]
pub mod identity;
#[cfg(feature = "publish")]
pub mod markers;
#[cfg(feature = "publish")]
pub mod publish;
#[cfg(feature = "publish")]
pub mod received;
pub mod sim;
pub mod telemetry;
#[cfg(feature = "publish")]
pub mod video;

pub use dji::{AircraftPose, DjiFlightState, dji_sample, normalize_dji};
pub use telemetry::{AltitudeReference, DecodedTelemetry, TelemetrySample, UasError};

/// All of `bytes` in lower-case hex.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn hex_keeps_every_byte() {
        assert_eq!(super::hex(&[0x0a; 32]), "0a".repeat(32));
        assert_eq!(super::hex(&[]), "");
    }
}
