//! The aircraft object's `mission.marker.create` command (UAS-PRF-003, D-3).
//!
//! The command is encoded anew for every hub connection, with a `command_id` of its own.
//! The hub handles a `command_id` from one sender once and ignores every repeat, so one
//! stored command could never bring back an aircraft marker removed on the hub, and the hub
//! skips every fix of an aircraft without a marker.

use r3akt_profile_rch::{MissionCommandEnvelope, RchSource, encode_commands};
use serde_json::json;

use crate::identity::AppIdentity;
use crate::telemetry::TelemetrySample;

const CREATE_COMMAND: &str = "mission.marker.create";
/// Starts every aircraft create's `command_id`.
const CREATE_ID_PREFIX: &str = "uas-create-";
/// The hub's reason when the aircraft marker is already there and has moved since its creation.
const ALREADY_THERE: &str = "already identifies a different marker";

#[derive(Debug, thiserror::Error)]
pub enum CreateError {
    #[error("shared command encoder failed: {0}")]
    Encode(String),
}

/// The create command (LXMF fields map holding field 9) for the aircraft at `first`.
/// On the hub it creates the marker when there is none; when there is one it changes nothing.
///
/// # Errors
/// [`CreateError::Encode`] when the shared encoder fails.
pub fn create_command(
    identity: &AppIdentity,
    first: &TelemetrySample,
) -> Result<Vec<u8>, CreateError> {
    encode_commands(&[envelope(identity, first)])
        .map_err(|error| CreateError::Encode(error.to_string()))
}

/// Whether a hub refusal only says the aircraft marker exists: the expected answer to every
/// create after the first, and nothing to report.
// shortcut: matches the hub's reason text, which has no code of its own; use the code when RCH adds one.
pub(crate) fn already_created(command_id: &str, reason: Option<&str>) -> bool {
    command_id.starts_with(CREATE_ID_PREFIX) && reason.is_some_and(|r| r.contains(ALREADY_THERE))
}

fn envelope(identity: &AppIdentity, first: &TelemetrySample) -> MissionCommandEnvelope {
    let object_id = identity.object_id();
    let kind = if first.simulated {
        "SIMULATED UAS"
    } else {
        "UAS"
    };
    // shortcut: no typed create builder exists upstream (G-16); args written by name.
    let args = json!({
        "object_destination_hash": object_id,
        "name": format!("{kind} {}", &object_id[..8]),
        "category": "uav",
        "symbol": "uav",
        "lat": first.latitude_deg,
        "lon": first.longitude_deg,
    });
    let fix_ms = i64::try_from(first.fix_time_s.saturating_mul(1000)).unwrap_or(i64::MAX);
    MissionCommandEnvelope {
        // The fix time makes the id new for each connection.
        command_id: format!("{CREATE_ID_PREFIX}{object_id}-{}", first.fix_time_s),
        // The hub compares this with the LXMF sender, the delivery destination.
        source: RchSource::new(identity.destination_hash()),
        timestamp: r3akt_map_core::time::iso8601_from_unix_ms(fix_ms),
        command_type: CREATE_COMMAND.to_owned(),
        args,
        correlation_id: None,
        topics: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::AltitudeReference;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn temp_dir() -> std::path::PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "r3akt-uas-aircraft-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn sample(lat: f64, fix_time_s: u64) -> TelemetrySample {
        TelemetrySample {
            sample_time_s: fix_time_s,
            fix_time_s,
            latitude_deg: lat,
            longitude_deg: 13.4,
            altitude_m: 30.0,
            altitude_reference: AltitudeReference::TakeoffRelative,
            ground_speed_mps: 5.0,
            course_deg: Some(90.0),
            horizontal_accuracy_m: Some(2.0),
            battery_percent: None,
            simulated: true,
        }
    }

    #[test]
    fn create_decodes_to_one_marker_create_for_the_object() {
        let id = AppIdentity::load_or_create(&temp_dir()).unwrap();
        let bytes = create_command(&id, &sample(52.5, 1_800_000_000)).unwrap();

        let commands = r3akt_profile_rch::decode_commands(&bytes).unwrap();
        assert_eq!(commands.len(), 1);
        let c = &commands[0];
        assert_eq!(c.command_type, "mission.marker.create");
        assert_eq!(c.args["object_destination_hash"], id.object_id());
        assert_eq!(c.source.rns_identity, id.destination_hash());
        assert!(c.args["name"].as_str().unwrap().contains("SIMULATED"));
        assert_eq!(c.args["lat"], 52.5);
        assert_eq!(c.timestamp, "2027-01-15T08:00:00Z");
    }

    /// The hub ignores a repeated `command_id`, so a later connection needs a new one.
    #[test]
    fn a_later_fix_gives_a_new_command_id_for_the_same_object() {
        let id = AppIdentity::load_or_create(&temp_dir()).unwrap();
        let command = |fix_time_s| {
            let bytes = create_command(&id, &sample(52.5, fix_time_s)).unwrap();
            r3akt_profile_rch::decode_commands(&bytes)
                .unwrap()
                .remove(0)
        };
        let (first, later) = (command(1_800_000_000), command(1_800_000_060));
        assert_ne!(first.command_id, later.command_id);
        assert_eq!(
            first.args["object_destination_hash"],
            later.args["object_destination_hash"]
        );
    }

    #[test]
    fn only_the_marker_exists_answer_to_a_create_is_expected() {
        let reason = Some("object_destination_hash already identifies a different marker");
        assert!(already_created("uas-create-ab12-1800000000", reason));
        assert!(!already_created("uas-marker-create-ab12", reason));
        assert!(!already_created(
            "uas-create-ab12-1800000000",
            Some("Capability 'mission.content.write' is required")
        ));
        assert!(!already_created("uas-create-ab12-1800000000", None));
    }
}
