//! The address to stream video to, asked from the hub (UAS-VID-010).
//!
//! RCH gives each team client an RTMP address of its own on `mission.video.publish`, and
//! refuses a client that an operator revoked. The address holds a key, so it goes to the caller
//! only: never into the status, the log or storage.

use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use r3akt_profile_rch::{
    CommandResultEnvelope, CommandResultStatus, MissionCommandEnvelope, RchSource,
};
use rand_core::{OsRng, RngCore};

use crate::publish::{PublishError, publish_status, submit_fields};

/// The hub drops a request it could not answer within this time.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

type Answer = Result<String, String>;
/// The request that waits for the hub, by command ID.
static WAITING: Mutex<Option<(String, Sender<Answer>)>> = Mutex::new(None);

fn waiting() -> std::sync::MutexGuard<'static, Option<(String, Sender<Answer>)>> {
    WAITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Asks the hub where this app may stream the aircraft's video, and waits for the answer (up to
/// a minute): call it off the UI thread. The address is secret and valid for this app only.
///
/// # Errors
/// [`PublishError::Video`] without a hub connection or team, when the hub refuses (video is off,
/// or an operator revoked this client), or when it does not answer.
#[uniffi::export]
pub fn video_publish_url() -> Result<String, PublishError> {
    request().map_err(|reason| PublishError::Video { reason })
}

fn request() -> Answer {
    let status = publish_status();
    let (true, Some(source), Some(object_id)) = (
        status.hub_connected,
        status.destination_hash,
        status.object_id,
    ) else {
        return Err("not connected to the hub".to_owned());
    };
    let team = status
        .team_uid
        .ok_or("no team set: SETTINGS → HUB → Team UID")?;
    // Random, so that nobody but the hub can answer with an address of their own.
    let mut nonce = [0u8; 16];
    OsRng.fill_bytes(&mut nonce);
    let id = format!(
        "{}video-publish-{}",
        crate::markers::COMMAND_ID_PREFIX,
        crate::received::hex(&nonce)
    );
    let fields = crate::markers::encode(command(&id, &source, &object_id, &team), None, None)?;

    let (tx, rx) = channel();
    *waiting() = Some((id, tx));
    let answer = submit_fields(fields).and_then(|()| {
        rx.recv_timeout(ANSWER_TIMEOUT)
            .map_err(|_| "the hub did not answer".to_owned())?
    });
    *waiting() = None;
    answer
}

fn command(id: &str, source: &str, object_id: &str, team: &str) -> MissionCommandEnvelope {
    MissionCommandEnvelope {
        command_id: id.to_owned(),
        source: RchSource::new(source),
        timestamp: r3akt_map_core::time::iso8601_from_unix_ms(crate::markers::now_ms()),
        command_type: "mission.video.publish".to_owned(),
        args: serde_json::json!({
            // RCH takes names of up to 24 bytes.
            "name": format!("R3AKT UAS {}", source.get(..8).unwrap_or(source)),
            "team_uid": team, "device": "drone", "object_id": object_id,
        }),
        correlation_id: None,
        topics: Vec::new(),
    }
}

/// Hands the hub's answer to the request that waits for it; other results are ignored.
pub(crate) fn on_results(results: &serde_json::Value) {
    let mut waiting = waiting();
    let answer = waiting.as_ref().and_then(|(id, _)| answer_to(results, id));
    if let Some(answer) = answer
        && let Some((_, tx)) = waiting.take()
    {
        let _ = tx.send(answer); // The request may have timed out just now.
    }
}

/// The final answer to command `id` in a `FIELD_RESULTS` value (one envelope or a list).
fn answer_to(results: &serde_json::Value, id: &str) -> Option<Answer> {
    let one = std::slice::from_ref(results);
    let result = results
        .as_array()
        .map_or(one, Vec::as_slice)
        .iter()
        .filter_map(|r| serde_json::from_value::<CommandResultEnvelope>(r.clone()).ok())
        .find(|r| r.command_id == id && r.status != CommandResultStatus::Accepted)?;
    if result.status == CommandResultStatus::Rejected {
        let why = result.reason.or(result.reason_code);
        return Some(Err(why.unwrap_or_else(|| "refused".to_owned())));
    }
    let url = result.result["url"].as_str();
    Some(
        url.map(str::to_owned)
            .ok_or_else(|| "the hub gave no address".to_owned()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_final_answer_to_this_request_counts() {
        let url = "rtmp://hub.example:1935/r3v-1?user=rch&pass=k";
        let done = json!({"command_id": "uas-1", "status": "result", "result": {"status": "ok", "url": url}});
        assert_eq!(answer_to(&done, "uas-1"), Some(Ok(url.to_owned())));
        assert_eq!(answer_to(&json!([done]), "uas-1"), Some(Ok(url.to_owned())));
        assert_eq!(answer_to(&done, "uas-2"), None);
        let accepted = json!({"command_id": "uas-1", "status": "accepted"});
        assert_eq!(answer_to(&accepted, "uas-1"), None);
        let revoked = json!({"command_id": "uas-1", "status": "rejected", "reason_code": "unauthorized",
            "reason": "an operator revoked video for this client"});
        assert_eq!(
            answer_to(&revoked, "uas-1"),
            Some(Err("an operator revoked video for this client".to_owned()))
        );
        let none = json!({"command_id": "uas-1", "status": "result", "result": {"url": null}});
        assert!(answer_to(&none, "uas-1").is_some_and(|a| a.is_err()));
    }

    #[test]
    fn the_request_fits_what_the_hub_accepts() {
        let args = command("uas-1", &"ab".repeat(16), &"cd".repeat(16), "team").args;
        assert!(args["name"].as_str().is_some_and(|n| n.len() <= 24));
        assert_eq!(args["device"], "drone");
        assert_eq!(args["team_uid"], "team");
    }
}
