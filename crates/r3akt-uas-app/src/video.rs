//! The address to stream video to, asked from the hub (UAS-VID-010).
//!
//! RCH gives each team client an RTMP address of its own on `mission.video.publish`, and
//! refuses a client that an operator revoked. The address holds a key, so it goes to the caller
//! only: never into the status, the log or storage.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use r3akt_profile_rch::{
    CommandResultEnvelope, CommandResultStatus, MissionCommandEnvelope, RchSource,
};
use rand_core::{OsRng, RngCore};

use crate::publish::{PublishError, publish_status, submit_fields};

/// The hub drops a request it could not answer within this time.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

type Answer = Result<String, String>;
/// Every command ID of a video request starts here.
pub(crate) const COMMAND_ID_PREFIX: &str = "uas-video-publish-";
/// The requests that wait for the hub, by command ID.
static WAITING: Mutex<Option<HashMap<String, Sender<Answer>>>> = Mutex::new(None);

fn waiting<T>(f: impl FnOnce(&mut HashMap<String, Sender<Answer>>) -> T) -> T {
    f(WAITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get_or_insert_default())
}

/// One waiting request; dropping it removes that request only.
struct Waiter {
    id: String,
    answer: Receiver<Answer>,
}

impl Waiter {
    fn new(id: String) -> Self {
        let (tx, answer) = channel();
        waiting(|all| all.insert(id.clone(), tx));
        Self { id, answer }
    }
}

impl Drop for Waiter {
    fn drop(&mut self) {
        waiting(|all| all.remove(&self.id));
    }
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
    let id = format!("{COMMAND_ID_PREFIX}{}", crate::received::hex(&nonce));
    let fields = crate::markers::encode(command(&id, &source, &object_id, &team), None, None)?;

    let waiter = Waiter::new(id);
    submit_fields(fields)?;
    waiter
        .answer
        .recv_timeout(ANSWER_TIMEOUT)
        .map_err(|_| "the hub did not answer".to_owned())?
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

/// Hands the hub's answers to the requests that wait for them; other results are ignored.
pub(crate) fn on_results(results: &serde_json::Value) {
    waiting(|all| {
        for (id, tx) in all {
            if let Some(answer) = answer_to(results, id) {
                let _ = tx.send(answer); // The request may have timed out just now.
            }
        }
    });
}

/// The final answer to command `id` in a `FIELD_RESULTS` value (one envelope or a list).
fn answer_to(results: &serde_json::Value, id: &str) -> Option<Answer> {
    let one = std::slice::from_ref(results);
    let result = results
        .as_array()
        .map_or(one, Vec::as_slice)
        .iter()
        .filter(|r| r["command_id"] == id)
        .filter_map(|r| serde_json::from_value::<CommandResultEnvelope>(r.clone()).ok())
        .find(|r| r.status != CommandResultStatus::Accepted)?;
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
    fn two_requests_each_get_their_own_answer() {
        let (a, b) = (Waiter::new("uas-a".into()), Waiter::new("uas-b".into()));
        let result = |id: &str, url: &str| json!({"command_id": id, "status": "result", "result": {"url": url}});
        on_results(&result("uas-a", "rtmp://a"));
        assert_eq!(a.answer.try_recv(), Ok(Ok("rtmp://a".to_owned())));
        assert!(b.answer.try_recv().is_err());
        drop(a); // the first request ending leaves the second one waiting
        on_results(&json!([result("uas-b", "rtmp://b")]));
        assert_eq!(b.answer.try_recv(), Ok(Ok("rtmp://b".to_owned())));
        drop(b);
        assert!(waiting(
            |all| !all.contains_key("uas-a") && !all.contains_key("uas-b")
        ));
    }

    #[test]
    fn the_request_fits_what_the_hub_accepts() {
        let args = command("uas-1", &"ab".repeat(16), &"cd".repeat(16), "team").args;
        assert!(args["name"].as_str().is_some_and(|n| n.len() <= 24));
        assert_eq!(args["device"], "drone");
        assert_eq!(args["team_uid"], "team");
    }
}
