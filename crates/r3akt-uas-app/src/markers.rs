//! Operator-placed markers (operator-marker plan, D-10 to D-13).
//!
//! Records, the local list and the command encoding are shared code:
//! `r3akt_map_core::{MarkerDraft, MarkerRecord}`, the map-core marker store and
//! `r3akt_profile_rch::encode_commands`. Durability belongs to the LXMF-rs custody
//! outbox driven by the publisher (`publish.rs`); nothing here queues or retries.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use r3akt_map_core::marker_picture::{self as picture, MarkerPicture, PictureCamera, PictureCrop};
use r3akt_map_core::{MarkerDraft, MarkerRecord, Position, marker};
use r3akt_profile_rch::{MissionCommandEnvelope, RchSource, encode_commands_for_team_with_image};
use rand_core::{OsRng, RngCore};

/// NATO affiliation; each is a map-core catalog symbol (D-11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Affiliation {
    Friendly,
    Hostile,
    Neutral,
    Unknown,
}

impl Affiliation {
    fn symbol(self) -> &'static str {
        match self {
            Self::Friendly => "friendly",
            Self::Hostile => "hostile",
            Self::Neutral => "neutral",
            Self::Unknown => "unknown",
        }
    }
}

/// One of the app's markers: its last change here, or a newer one received from anyone ([`change_own`]).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct OwnMarker {
    pub object_id: String,
    pub name: String,
    pub symbol: String,
    pub lat: f64,
    pub lon: f64,
    pub notes: Option<String>,
    /// When the record last changed, epoch milliseconds (shared `updated_ts_ms`).
    pub updated_ms: i64,
    /// When the marker goes stale and leaves the maps, epoch milliseconds (shared `stale_at_ms`).
    pub stale_at_ms: i64,
}

impl From<&MarkerRecord> for OwnMarker {
    fn from(r: &MarkerRecord) -> Self {
        Self {
            object_id: r.object_destination_hash.clone(),
            name: r.name.clone(),
            symbol: r.symbol.clone(),
            lat: r.lat,
            lon: r.lon,
            notes: r.notes.clone(),
            updated_ms: r.updated_ts_ms,
            stale_at_ms: r.stale_at_ms(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    Create,
    Move,
    Delete,
}

/// A new marker at the aircraft's position (mode D-10 (a)), labelled as such.
pub(crate) fn new_record(
    name: &str,
    affiliation: Affiliation,
    lat: f64,
    lon: f64,
    simulated: bool,
    now_ms: i64,
) -> Result<MarkerRecord, String> {
    record_of(affiliation.symbol(), name, lat, lon, simulated, now_ms)
}

/// A new marker of map-core catalog `kind` (an affiliation or `picture`).
fn record_of(
    kind: &str,
    name: &str,
    lat: f64,
    lon: f64,
    simulated: bool,
    now_ms: i64,
) -> Result<MarkerRecord, String> {
    let symbol = marker::marker_symbol(kind).map_err(|e| e.to_string())?;
    let mut id = [0u8; 16];
    OsRng.fill_bytes(&mut id);
    let draft = MarkerDraft {
        marker_type: marker::marker_type(kind).map_err(|e| e.to_string())?,
        category: symbol.clone(),
        symbol,
        name: marker::normalize_name(name).ok_or("marker name is empty")?,
        position: Position::new(lat, lon).map_err(|e| e.to_string())?,
        notes: Some(position_note(simulated)),
        origin_rch: String::new(),
    };
    Ok(MarkerRecord::create_with_id(
        draft,
        hex(&id),
        hex(&id),
        now_ms,
    ))
}

pub(crate) fn position_note(simulated: bool) -> String {
    format!(
        "{}at aircraft position",
        if simulated { "SIMULATED · " } else { "" }
    )
}

/// The fields map for one change: a mission command on field 9 and, with a team, field 11,
/// both written by the shared encoder; RCH relays the result to that team's REM clients.
/// One fixed `command_id` per stored message, so a re-sent copy is the same command; a move's
/// carries `updated_ts_ms`, which [`next_update_ms`] keeps different for every move of a marker.
pub(crate) fn message(
    change: Change,
    record: &MarkerRecord,
    source: &str,
    team: Option<&str>,
) -> Result<Vec<u8>, String> {
    encode(
        envelope(change, record, source, record.updated_ts_ms),
        team,
        None,
    )
}

/// A picture marker's create with its thumbnail in LXMF field 6 (UAS-OBS-005, `picture-marker.md`
/// message 1); RCH relays both to the team.
pub(crate) fn picture_message(
    record: &MarkerRecord,
    thumbnail: &[u8],
    source: &str,
    team: Option<&str>,
    now_ms: i64,
) -> Result<Vec<u8>, String> {
    encode(
        envelope(Change::Create, record, source, now_ms),
        team,
        Some(thumbnail),
    )
}

/// Every command ID this app sends starts here, so the hub's answers to it can be recognised.
pub(crate) const COMMAND_ID_PREFIX: &str = "uas-";
const UPLOAD_ID_PREFIX: &str = "uas-picture-upload-";

/// The reduced image for the hub only (message 2): no team field, so RCH relays it to nobody.
/// `message_id` is the picture marker message's LXMF message ID, the picture ID.
pub(crate) fn upload_message(
    record: &MarkerRecord,
    message_id: &str,
    capture: &PictureCapture,
    source: &str,
    now_ms: i64,
) -> Result<Vec<u8>, String> {
    let command = MissionCommandEnvelope {
        command_id: format!("{UPLOAD_ID_PREFIX}{message_id}"),
        source: RchSource::new(source),
        timestamp: r3akt_map_core::time::iso8601_from_unix_ms(now_ms),
        command_type: picture::UPLOAD_COMMAND.to_owned(),
        args: serde_json::json!({
            "object_destination_hash": record.object_destination_hash, "message_id": message_id,
            "media_type": "image/jpeg", "width": capture.reduced_width,
            "height": capture.reduced_height, "sha256": picture::sha256_hex(&capture.reduced),
        }),
        correlation_id: None,
        topics: Vec::new(),
    };
    encode(command, None, Some(&capture.reduced))
}

pub(crate) fn encode(
    command: MissionCommandEnvelope,
    team: Option<&str>,
    jpeg: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    encode_commands_for_team_with_image(&[command], team, jpeg.map(|b| ("jpg", b)))
        .map_err(|e| e.to_string())
}

fn envelope(
    change: Change,
    record: &MarkerRecord,
    source: &str,
    now_ms: i64,
) -> MissionCommandEnvelope {
    let id = &record.object_destination_hash;
    let (command_type, command_id, args) = match change {
        Change::Create => (
            "mission.marker.create",
            format!("uas-marker-create-{id}"),
            serde_json::json!({
                "object_destination_hash": id, "marker_type": record.marker_type,
                "symbol": record.symbol, "name": record.name, "category": record.category,
                "lat": record.lat, "lon": record.lon, "notes": record.notes,
            }),
        ),
        Change::Move => (
            "mission.marker.position.patch",
            format!("uas-marker-move-{id}-{now_ms}"),
            serde_json::json!({"object_destination_hash": id, "lat": record.lat, "lon": record.lon}),
        ),
        Change::Delete => (
            "mission.marker.delete",
            format!("uas-marker-delete-{id}"),
            serde_json::json!({"object_destination_hash": id}),
        ),
    };
    let mut args = args;
    if let (Change::Create, Some(p)) = (change, &record.picture) {
        args["picture"] = serde_json::to_value(p).unwrap_or_default();
    }
    MissionCommandEnvelope {
        command_id,
        source: RchSource::new(source),
        timestamp: r3akt_map_core::time::iso8601_from_unix_ms(now_ms),
        command_type: command_type.to_owned(),
        args,
        correlation_id: None,
        topics: Vec::new(),
    }
}

/// The custody-outbox replacement key: a newer move or a delete supersedes a pending move.
pub(crate) fn replacement_key(record: &MarkerRecord) -> String {
    format!("marker:{}", record.object_destination_hash)
}

// ---- UniFFI exports --------------------------------------------------------

use crate::publish::{PublishError, last_fix, store_dir, submit_marker, submit_picture};

fn refused(reason: impl Into<String>) -> PublishError {
    PublishError::Marker {
        reason: reason.into(),
    }
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The time of the next change to `record`: now, but always after its last change, whatever the
/// clock did since.
fn next_update_ms(record: &MarkerRecord, now_ms: i64) -> i64 {
    now_ms.max(record.updated_ts_ms.saturating_add(1))
}

/// Oldest aircraft fix a marker is placed from; fix times are whole seconds, so this allows
/// about 4 s of real age. An older fix means the aircraft position is no longer known.
const MAX_FIX_AGE_S: u64 = 5;

fn placement() -> Result<(std::path::PathBuf, crate::telemetry::TelemetrySample), PublishError> {
    let dir = store_dir().ok_or_else(|| refused("start publishing first"))?;
    let fix = last_fix().ok_or_else(|| refused("aircraft position unknown"))?;
    let now_s = u64::try_from(now_ms() / 1000).unwrap_or(0);
    fresh(&fix, now_s)?;
    Ok((dir, fix))
}

/// Refuses a fix older than [`MAX_FIX_AGE_S`]: the last fix stays stored after the aircraft
/// stops reporting, and a marker placed from it would claim an old position as current.
fn fresh(fix: &crate::telemetry::TelemetrySample, now_s: u64) -> Result<(), PublishError> {
    let age_s = now_s.saturating_sub(fix.fix_time_s);
    if age_s > MAX_FIX_AGE_S {
        return Err(refused(format!(
            "aircraft position is {age_s} s old: no current position"
        )));
    }
    Ok(())
}

/// Places a marker at the aircraft's current position (D-10 (a)). Returns once the
/// custody outbox holds it; delivery to the hub follows ("sent", never "accepted").
///
/// # Errors
/// [`PublishError::Marker`] when publishing is off, the aircraft position or name is
/// missing, or the outbox could not take the change.
#[uniffi::export]
pub fn marker_create(name: &str, affiliation: Affiliation) -> Result<OwnMarker, PublishError> {
    let (dir, fix) = placement()?;
    let record = new_record(
        name,
        affiliation,
        fix.latitude_deg,
        fix.longitude_deg,
        fix.simulated,
        now_ms(),
    )
    .map_err(refused)?;
    save_then_share(&dir, &record, None, || {
        submit_marker(Change::Create, record.clone())
    })
}

/// Places a marker where the camera centre meets the ground (mode D-10 (c)), with the
/// shared ground point (RCH #313). The bound and ground model go in the notes until a
/// shared field carries them. Refused, never estimated, when the geometry is not valid.
///
/// # Errors
/// As [`marker_create`], or the reason the camera point cannot be placed.
#[uniffi::export]
pub fn marker_create_at_camera(
    name: &str,
    affiliation: Affiliation,
    pose: crate::camera::CameraPose,
) -> Result<OwnMarker, PublishError> {
    let (dir, fix) = placement()?;
    let now = now_ms();
    let point = crate::camera::camera_point(&fix, &pose, u64::try_from(now).unwrap_or(0))
        .map_err(|e| refused(format!("no camera point: {e}")))?;
    let mut record = new_record(
        name,
        affiliation,
        point.position.lat(),
        point.position.lon(),
        fix.simulated,
        now,
    )
    .map_err(refused)?;
    record.notes = Some(camera_note(fix.simulated, &point));
    save_then_share(&dir, &record, None, || {
        submit_marker(Change::Create, record.clone())
    })
}

/// The two transmitted images of a picture marker, JPEG bytes cropped by the app (UAS-OBS-005).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PictureCapture {
    /// 160 × 120, sent with the marker.
    pub thumbnail: Vec<u8>,
    /// At most 1600 × 1200, uploaded to the hub only.
    pub reduced: Vec<u8>,
    pub reduced_width: u32,
    pub reduced_height: u32,
    /// When the picture was taken, epoch milliseconds.
    pub captured_ms: i64,
}

/// Thumbnail size fixed by issue #19.
const THUMB_W: u32 = 160;
const THUMB_H: u32 = 120;

/// A `picture` marker at the camera point, with what is known of the camera at capture.
/// Heading and gimbal yaw are not sent: the pose carries only their sum (never guessed).
pub(crate) fn picture_record(
    name: &str,
    fix: &crate::telemetry::TelemetrySample,
    pose: &crate::camera::CameraPose,
    point: &r3akt_map_core::camera_ground::GroundPoint,
    capture: &PictureCapture,
    now_ms: i64,
) -> Result<MarkerRecord, String> {
    use crate::telemetry::AltitudeReference as A;
    let mut record = record_of(
        picture::MARKER_TYPE,
        name,
        point.position.lat(),
        point.position.lon(),
        fix.simulated,
        now_ms,
    )?;
    record.notes = Some(camera_note(fix.simulated, point));
    let reference = match fix.altitude_reference {
        A::Msl => Some("msl"),
        A::Hae => Some("hae"),
        A::Agl => Some("agl"),
        A::TakeoffRelative => Some("takeoff"),
        A::Unknown => None,
    };
    record.picture = Some(MarkerPicture {
        message_id: None,
        thumbnail: picture::PictureImage {
            media_type: "image/jpeg".to_owned(),
            width: THUMB_W,
            height: THUMB_H,
            sha256: picture::sha256_hex(&capture.thumbnail),
        },
        captured_at: Some(r3akt_map_core::time::iso8601_from_unix_ms(
            capture.captured_ms,
        )),
        camera: Some(PictureCamera {
            lat: Some(fix.latitude_deg),
            lon: Some(fix.longitude_deg),
            altitude_m: reference.map(|_| fix.altitude_m),
            altitude_reference: reference.map(str::to_owned),
            heading_deg: None,
            gimbal_pitch_deg: Some(pose.elevation_deg),
            gimbal_yaw_deg: None,
        }),
        crop: Some(PictureCrop::Centre),
    });
    Ok(record)
}

/// Places a picture marker where the camera centre meets the ground (UAS-OBS-005): one marker
/// message with the thumbnail, then the reduced-image upload, both held by the custody outbox,
/// so a capture is not lost while the hub is unreachable. Refused, never estimated, without a
/// valid camera point.
///
/// # Errors
/// As [`marker_create_at_camera`], or an empty image.
#[uniffi::export]
pub fn marker_create_picture(
    name: &str,
    pose: crate::camera::CameraPose,
    capture: PictureCapture,
) -> Result<OwnMarker, PublishError> {
    if capture.thumbnail.is_empty() || capture.reduced.is_empty() {
        return Err(refused("empty picture"));
    }
    let (dir, fix) = placement()?;
    let now = now_ms();
    let point = crate::camera::camera_point(&fix, &pose, u64::try_from(now).unwrap_or(0))
        .map_err(|e| refused(format!("no camera point: {e}")))?;
    let record = picture_record(name, &fix, &pose, &point, &capture, now).map_err(refused)?;
    save_then_share(&dir, &record, None, || {
        submit_picture(record.clone(), capture)
    })
}

/// Saves `record` in the local list, then shares it with `submit`. Saving first means a failed
/// save never leaves a shared marker reported as not placed (issue #21). A refused share puts
/// `previous` back (or removes a new marker); one the worker may still finish keeps the save.
pub(crate) fn save_then_share(
    dir: &Path,
    record: &MarkerRecord,
    previous: Option<&MarkerRecord>,
    submit: impl FnOnce() -> Result<(), String>,
) -> Result<OwnMarker, PublishError> {
    save(dir, record).map_err(refused)?;
    if let Err(error) = submit() {
        if error != crate::publish::NO_ANSWER {
            let _ = match previous {
                Some(old) => save(dir, old),
                None => remove(dir, &record.object_destination_hash),
            };
        }
        return Err(refused(error));
    }
    Ok(OwnMarker::from(record))
}

/// Farthest offset placement: the radar's largest range (UAS-PRD-005).
const MAX_OFFSET_M: f64 = 5_000.0;

/// Places a marker at a range and true bearing chosen by the operator from the aircraft's
/// position, through the shared great-circle `sensor_geometry::destination`. The notes say
/// so: the offset is the operator's choice, not a measurement.
///
/// # Errors
/// As [`marker_create`], or a range outside 0 to 5 km or a non-finite bearing.
#[uniffi::export]
pub fn marker_create_at_offset(
    name: &str,
    affiliation: Affiliation,
    bearing_deg: f64,
    range_m: f64,
) -> Result<OwnMarker, PublishError> {
    let (dir, fix) = placement()?;
    let position = offset_position(&fix, bearing_deg, range_m).map_err(refused)?;
    let mut record = new_record(
        name,
        affiliation,
        position.lat(),
        position.lon(),
        fix.simulated,
        now_ms(),
    )
    .map_err(refused)?;
    record.notes = Some(offset_note(fix.simulated, bearing_deg, range_m));
    save_then_share(&dir, &record, None, || {
        submit_marker(Change::Create, record.clone())
    })
}

pub(crate) fn offset_position(
    fix: &crate::telemetry::TelemetrySample,
    bearing_deg: f64,
    range_m: f64,
) -> Result<Position, String> {
    if !(range_m > 0.0 && range_m <= MAX_OFFSET_M) {
        return Err(format!(
            "range must be above 0 and at most {MAX_OFFSET_M} m"
        ));
    }
    let origin = Position::new(fix.latitude_deg, fix.longitude_deg).map_err(|e| e.to_string())?;
    r3akt_map_core::sensor_geometry::destination(origin, bearing_deg, range_m)
        .map_err(str::to_owned)
}

pub(crate) fn offset_note(simulated: bool, bearing_deg: f64, range_m: f64) -> String {
    format!(
        "{}{range_m:.0} m at {:03.0}° true from aircraft position (operator offset)",
        if simulated { "SIMULATED · " } else { "" },
        crate::dji::degrees_360(bearing_deg.round()),
    )
}

pub(crate) fn camera_note(
    simulated: bool,
    point: &r3akt_map_core::camera_ground::GroundPoint,
) -> String {
    use r3akt_map_core::camera_ground::GroundModel;
    let ground = match point.ground {
        GroundModel::Flat { .. } => "flat ground",
        GroundModel::TakeoffRelative { .. } => "flat ground at take-off height",
    };
    format!(
        "{}camera point ±{:.0} m (bound, {ground}), {:.0} m from aircraft",
        if simulated { "SIMULATED · " } else { "" },
        point.uncertainty_radius_m.ceil(),
        point.ground_range_m,
    )
}

/// Moves one of the app's markers to the aircraft's current position.
///
/// # Errors
/// As [`marker_create`], or when the marker is not one of the app's markers.
#[uniffi::export]
pub fn marker_move(object_id: &str) -> Result<OwnMarker, PublishError> {
    let (dir, fix) = placement()?;
    let previous = load(&dir, object_id)
        .map_err(refused)?
        .ok_or_else(|| refused("not one of this app's markers"))?;
    let position =
        Position::new(fix.latitude_deg, fix.longitude_deg).map_err(|e| refused(e.to_string()))?;
    let mut record = previous.clone();
    record.move_to(position, next_update_ms(&previous, now_ms()));
    record.notes = Some(position_note(fix.simulated));
    save_then_share(&dir, &record, Some(&previous), || {
        submit_marker(Change::Move, record.clone())
    })
}

/// Deletes one of the app's markers.
///
/// # Errors
/// As [`marker_move`].
#[uniffi::export]
pub fn marker_delete(object_id: &str) -> Result<(), PublishError> {
    let dir = store_dir().ok_or_else(|| refused("start publishing first"))?;
    let mut record = load(&dir, object_id)
        .map_err(refused)?
        .ok_or_else(|| refused("not one of this app's markers"))?;
    record.updated_ts_ms = next_update_ms(&record, now_ms());
    submit_marker(Change::Delete, record).map_err(refused)?;
    remove(&dir, object_id).map_err(refused)
}

/// The app's markers, with newer changes received from others applied; none before the first publish.
///
/// # Errors
/// The local store cannot be read.
#[uniffi::export]
pub fn marker_list() -> Result<Vec<OwnMarker>, PublishError> {
    let Some(dir) = store_dir() else {
        return Ok(Vec::new());
    };
    let all = list(&dir).map_err(refused)?;
    Ok(all.iter().map(OwnMarker::from).collect())
}

// ---- Local list of own markers, in the shared map-core marker store ----------

/// The open store of the last used directory: the app polls the list.
static STORE: Mutex<Option<(PathBuf, rusqlite::Connection)>> = Mutex::new(None);

fn with_store<T>(
    dir: &Path,
    f: impl FnOnce(&rusqlite::Connection) -> Result<T, r3akt_map_core::sqlite::StoreError>,
) -> Result<T, String> {
    let file = dir.join("own-markers.sqlite");
    let mut store = STORE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // A deleted file stays usable through its open connection, but nothing written there survives.
    let connection = match store.take() {
        Some((open, connection)) if open == file && file.exists() => connection,
        _ => {
            let c = rusqlite::Connection::open(&file).map_err(|e| e.to_string())?;
            r3akt_map_core::sqlite::ensure_schema(&c).map_err(|e| e.to_string())?;
            c
        }
    };
    let result = f(&connection).map_err(|e| e.to_string())?; // after an error, the next call reopens
    *store = Some((file, connection));
    Ok(result)
}

pub(crate) fn save(dir: &Path, record: &MarkerRecord) -> Result<(), String> {
    with_store(dir, |c| r3akt_map_core::sqlite::upsert(c, record))
}

pub(crate) fn remove(dir: &Path, object_id: &str) -> Result<(), String> {
    with_store(dir, |c| r3akt_map_core::sqlite::delete(c, object_id))
}

pub(crate) fn load(dir: &Path, object_id: &str) -> Result<Option<MarkerRecord>, String> {
    with_store(dir, |c| r3akt_map_core::sqlite::get(c, object_id))
}

pub(crate) fn list(dir: &Path) -> Result<Vec<MarkerRecord>, String> {
    with_store(dir, r3akt_map_core::sqlite::load_all)
}

/// Applies a received version of a marker to the app's own list, newest change first as for every
/// replica; `None` deletes it. Returns whether the marker is one of the app's own.
pub(crate) fn change_own(
    dir: &Path,
    object_id: &str,
    received: Option<&MarkerRecord>,
) -> Result<bool, String> {
    use r3akt_map_core::sqlite::{delete, get, upsert};
    with_store(dir, |c| {
        let Some(own) = get(c, object_id)? else {
            return Ok(false);
        };
        match received {
            None => delete(c, object_id)?,
            Some(new) if r3akt_map_core::replica::supersedes(new, Some(&own)) => {
                upsert(c, &with_received_change(own, new))?;
            }
            Some(_) => {}
        }
        Ok(true)
    })
}

/// The notes say how this app got the position, so they hold only until someone else changes it.
fn with_received_change(own: MarkerRecord, new: &MarkerRecord) -> MarkerRecord {
    let moved = (own.lat, own.lon) != (new.lat, new.lon);
    let simulated = own
        .notes
        .as_deref()
        .is_some_and(|n| n.starts_with("SIMULATED"));
    MarkerRecord {
        local_id: own.local_id,
        origin_rch: own.origin_rch,
        notes: if moved {
            let prefix = if simulated { "SIMULATED · " } else { "" };
            Some(format!("{prefix}position changed by another user"))
        } else {
            own.notes
        },
        picture: own.picture,
        ..new.clone()
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use r3akt_profile_rch::decode_commands;

    #[test]
    fn create_move_delete_decode_with_the_shared_decoder() {
        let rec = new_record(
            "Alpha-1",
            Affiliation::Hostile,
            45.0,
            7.0,
            true,
            1_800_000_000_000,
        )
        .unwrap();
        assert_eq!(rec.symbol, "hostile");
        assert_eq!(
            rec.notes.as_deref(),
            Some("SIMULATED · at aircraft position")
        );
        for (change, ty) in [
            (Change::Create, "mission.marker.create"),
            (Change::Move, "mission.marker.position.patch"),
            (Change::Delete, "mission.marker.delete"),
        ] {
            let team = r3akt_profile_rch::teams::canonical_team_uid_for_color("BLUE");
            let bytes = message(change, &rec, "4d8ffce8db31d5f2a063a7906f46d191", team).unwrap();
            let fields = r3akt_map_core::msgpack::to_json(&bytes).unwrap();
            assert_eq!(fields.get("11").and_then(|t| t.as_str()), team);
            let commands = decode_commands(&bytes).unwrap();
            assert_eq!(commands.len(), 1);
            assert_eq!(commands[0].command_type, ty);
            assert_eq!(
                commands[0].args["object_destination_hash"],
                rec.object_destination_hash
            );
        }
        // The create is the same command when rebuilt: its id is fixed per marker.
        let command =
            |c, r: &MarkerRecord| decode_commands(&message(c, r, "s", None).unwrap()).unwrap();
        let mut later = rec.clone();
        later.updated_ts_ms += 1;
        let (a, b) = (
            command(Change::Create, &rec),
            command(Change::Create, &later),
        );
        // Without a team only field 9 is written (RCH only, no REM relay).
        let keys =
            r3akt_map_core::msgpack::to_json(&message(Change::Delete, &rec, "s", None).unwrap())
                .unwrap();
        assert_eq!(keys.as_object().unwrap().keys().collect::<Vec<_>>(), ["9"]);
        assert_eq!(a[0].command_id, b[0].command_id);
        // Moves within one millisecond, or after the clock went back, are different commands.
        let mut moved = rec.clone();
        moved.updated_ts_ms = next_update_ms(&rec, rec.updated_ts_ms);
        let mut again = moved.clone();
        again.updated_ts_ms = next_update_ms(&moved, moved.updated_ts_ms - 60_000);
        assert!(rec.updated_ts_ms < moved.updated_ts_ms);
        assert!(moved.updated_ts_ms < again.updated_ts_ms);
        assert_ne!(
            command(Change::Move, &moved)[0].command_id,
            command(Change::Move, &again)[0].command_id
        );
    }

    #[test]
    fn picture_marker_and_upload_decode_with_the_shared_decoder() {
        let fix = crate::sim::sample(10);
        let pose = crate::sim::camera(10);
        let point =
            crate::camera::camera_point(&fix, &pose, (crate::sim::START_TIME_S + 10) * 1000)
                .unwrap();
        let capture = PictureCapture {
            thumbnail: vec![0xFF, 0xD8, 1, 2],
            reduced: vec![0xFF, 0xD8, 3, 4, 5],
            reduced_width: 1440,
            reduced_height: 1080,
            captured_ms: 1_800_000_000_000,
        };
        let rec = picture_record("Alpha-1", &fix, &pose, &point, &capture, 1).unwrap();
        assert_eq!(
            (rec.marker_type.as_str(), rec.symbol.as_str()),
            ("picture", "picture")
        );
        let team = r3akt_profile_rch::teams::canonical_team_uid_for_color("BLUE");

        // Message 1: the create with picture metadata, team field 11 and the thumbnail in field 6.
        let bytes = picture_message(&rec, &capture.thumbnail, "s", team, 1).unwrap();
        let fields = r3akt_map_core::msgpack::to_json(&bytes).unwrap();
        assert_eq!(fields.get("11").and_then(|t| t.as_str()), team);
        assert_eq!(
            picture::image_field(&fields["6"]),
            Some(("jpg".to_owned(), capture.thumbnail.clone()))
        );
        let create = &decode_commands(&bytes).unwrap()[0];
        assert_eq!(create.command_type, "mission.marker.create");
        let meta = MarkerPicture::parse(&create.args["picture"]).unwrap();
        assert_eq!(
            meta.thumbnail.sha256,
            picture::sha256_hex(&capture.thumbnail)
        );
        assert_eq!((meta.thumbnail.width, meta.thumbnail.height), (160, 120));
        let camera = meta.camera.unwrap();
        // The simulated orbit has no heading, and the pose cannot split heading from gimbal yaw.
        assert_eq!((camera.heading_deg, camera.gimbal_yaw_deg), (None, None));

        // Message 2: hub only (no field 11), naming the picture ID, reduced image in field 6.
        let id = "ab".repeat(32);
        let bytes = upload_message(&rec, &id, &capture, "s", 1).unwrap();
        let fields = r3akt_map_core::msgpack::to_json(&bytes).unwrap();
        assert!(fields.get("11").is_none());
        assert_eq!(
            picture::image_field(&fields["6"]).unwrap().1,
            capture.reduced
        );
        let upload = &decode_commands(&bytes).unwrap()[0];
        assert_eq!(upload.command_type, picture::UPLOAD_COMMAND);
        assert_eq!(upload.args["message_id"], id);
        assert_eq!(upload.args["width"], 1440);
        assert_eq!(upload.args["sha256"], picture::sha256_hex(&capture.reduced));

        // Ordinary markers carry no picture and no field 6.
        let plain = new_record("Bravo-1", Affiliation::Hostile, 45.0, 7.0, true, 1).unwrap();
        let bytes = message(Change::Create, &plain, "s", team).unwrap();
        assert!(
            r3akt_map_core::msgpack::to_json(&bytes)
                .unwrap()
                .get("6")
                .is_none()
        );
        assert!(
            decode_commands(&bytes).unwrap()[0]
                .args
                .get("picture")
                .is_none()
        );
    }

    #[test]
    fn camera_note_carries_the_bound_and_ground_model() {
        let point = crate::camera::camera_point(
            &crate::sim::sample(10),
            &crate::sim::camera(10),
            (crate::sim::START_TIME_S + 10) * 1000,
        )
        .unwrap();
        let note = camera_note(true, &point);
        assert!(note.starts_with("SIMULATED · camera point ±"), "{note}");
        assert!(
            note.contains("flat ground") && note.ends_with("200 m from aircraft"),
            "{note}"
        );
    }

    #[test]
    fn offset_marker_is_500_m_away_and_says_so() {
        let fix = crate::sim::sample(0);
        let p = offset_position(&fix, 0.0, 500.0).unwrap();
        let north_m = (p.lat() - fix.latitude_deg).to_radians() * 6_371_008.8;
        assert!((north_m - 500.0).abs() < 0.5, "{north_m}");
        assert!((p.lon() - fix.longitude_deg).abs() < 1e-9);
        assert_eq!(
            offset_note(true, 0.0, 500.0),
            "SIMULATED · 500 m at 000° true from aircraft position (operator offset)"
        );
        for bearing in [359.6, -0.4, 720.0] {
            assert!(offset_note(false, bearing, 500.0).contains(" 000° "));
        }
        assert!(offset_note(false, 359.4, 500.0).contains(" 359° "));
        assert!(offset_position(&fix, 0.0, 0.0).is_err());
        assert!(offset_position(&fix, 0.0, 5_001.0).is_err());
        assert!(offset_position(&fix, f64::NAN, 500.0).is_err());
    }

    #[test]
    fn a_stale_fix_places_no_marker() {
        let fix = crate::sim::sample(0);
        let t = fix.fix_time_s;
        assert!(fresh(&fix, t).is_ok());
        assert!(fresh(&fix, t + MAX_FIX_AGE_S).is_ok());
        assert!(
            fresh(&fix, t - 1).is_ok(),
            "a fix slightly ahead of the clock is current"
        );
        let err = fresh(&fix, t + MAX_FIX_AGE_S + 1).unwrap_err();
        assert!(matches!(err, PublishError::Marker { reason } if reason.contains("6 s old")));
    }

    #[test]
    fn newer_received_changes_reach_the_own_list() {
        let dir = std::env::temp_dir().join(format!("r3akt-uas-hub-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let own = new_record("Alpha-9", Affiliation::Friendly, 45.0, 7.0, true, 1_000).unwrap();
        let id = own.object_destination_hash.clone();
        let stored = || load(&dir, &id).unwrap();
        // Not (yet) one of this app's markers.
        assert_eq!(change_own(&dir, &id, Some(&own)), Ok(false));
        assert_eq!(stored(), None);
        save(&dir, &own).unwrap();

        // The hub's copy of the create, with its own time and notes, changes no position or note.
        let mut hub = own.clone();
        hub.notes = None;
        hub.touch(1_001);
        assert_eq!(change_own(&dir, &id, Some(&hub)), Ok(true));
        assert_eq!(stored().unwrap().notes, own.notes);

        hub.move_to(Position::new(45.1, 7.1).unwrap(), 2_000);
        hub.name = "Renamed".to_owned();
        assert_eq!(change_own(&dir, &id, Some(&hub)), Ok(true));
        let got = stored().unwrap();
        assert_eq!(
            (got.lat, got.lon, got.name.as_str()),
            (45.1, 7.1, "Renamed")
        );
        assert_eq!(
            got.notes.as_deref(),
            Some("SIMULATED · position changed by another user")
        );
        // One day after the last change, by the shared rule.
        assert_eq!(OwnMarker::from(&got).stale_at_ms, 2_000 + 86_400_000);

        // An older change is ignored; a delete removes the marker.
        assert_eq!(change_own(&dir, &id, Some(&own)), Ok(true));
        assert_eq!(stored(), Some(got));
        assert_eq!(change_own(&dir, &id, None), Ok(true));
        assert_eq!(stored(), None);
    }

    #[test]
    fn local_list_round_trip_and_refusals() {
        let dir = std::env::temp_dir().join(format!("r3akt-uas-markers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut rec = new_record("Bravo-1", Affiliation::Friendly, 45.0, 7.0, false, 1).unwrap();
        save(&dir, &rec).unwrap();
        rec.move_to(Position::new(45.1, 7.1).unwrap(), 2);
        save(&dir, &rec).unwrap();
        let got = load(&dir, &rec.object_destination_hash).unwrap().unwrap();
        assert_eq!(
            (got.lat, got.lon, got.notes.as_deref()),
            (45.1, 7.1, Some("at aircraft position"))
        );
        assert_eq!(OwnMarker::from(&got).updated_ms, 2);
        assert_eq!(list(&dir).unwrap().len(), 1);
        remove(&dir, &rec.object_destination_hash).unwrap();
        assert!(list(&dir).unwrap().is_empty());
        assert!(new_record("  ", Affiliation::Unknown, 45.0, 7.0, false, 1).is_err());

        // A refused share undoes the save; one the worker may still finish keeps it.
        let fail = || Err::<(), _>("outbox full".to_owned());
        assert!(save_then_share(&dir, &rec, None, fail).is_err());
        assert!(list(&dir).unwrap().is_empty());
        let no_answer = || Err::<(), _>(crate::publish::NO_ANSWER.to_owned());
        assert!(save_then_share(&dir, &rec, None, no_answer).is_err());
        assert_eq!(list(&dir).unwrap().len(), 1);
        let mut moved = rec.clone();
        moved.move_to(Position::new(46.0, 8.0).unwrap(), 3);
        assert!(save_then_share(&dir, &moved, Some(&rec), fail).is_err());
        let stored = || load(&dir, &rec.object_destination_hash).unwrap().unwrap();
        assert_eq!(stored(), rec);
        assert!(save_then_share(&dir, &moved, Some(&rec), || Ok(())).is_ok());
        assert_eq!(stored(), moved);
        assert!(new_record("x", Affiliation::Unknown, 91.0, 7.0, false, 1).is_err());

        // A deleted and recreated directory is a new, empty store, not the cached one.
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        assert!(list(&dir).unwrap().is_empty());
        save(&dir, &rec).unwrap();
        assert!(dir.join("own-markers.sqlite").exists());
    }
}
