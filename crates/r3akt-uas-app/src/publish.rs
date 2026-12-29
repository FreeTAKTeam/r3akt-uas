//! Aircraft position publication as the shared R3S origin-fix event (UAS-PRF-010).
//!
//! Every wire type here is shared: `r3akt_map_core::sensor_wire` owns the event
//! and its validation, `r3akt_profile_rch::encode_events` owns field 13. This
//! module only maps a [`TelemetrySample`] onto the shared `OriginPosition`.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::camera::origin_position;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use lxmf_propagation::{MessageKind, StoreLimits};
use lxmf_runtime::{
    EXT_FIELDS_BASE64, EXT_LINK_CONNECT_TIMEOUT_MS, EXT_RAW_BYTES_BASE64, InProcessBackend,
    InProcessBackendConfig, LocalPropagation, PropagationRouteLimits,
};
use lxmf_sdk::{SdkBackend, SendRequest};
use r3akt_map_core::sensor_wire::{OriginFixEvent, SensorEvent, encode_object_fields};
use r3akt_profile_rch::{EventEnvelope, RchSource, encode_events};
use rns_transport::destination::{DestinationName, ProofStrategy, SingleInputDestination};
use rns_transport::hash::AddressHash;
use rns_transport::identity::PrivateIdentity;
use rns_transport::iface::tcp_client::{TcpClient, TcpRuntimeStatusHandle};
use rns_transport::iface::{IfaceRole, InterfaceMode};
use rns_transport::transport::{Transport, TransportConfig};

use crate::aircraft::create_command;
use crate::identity::AppIdentity;
use crate::markers::{self, Change};
use crate::telemetry::TelemetrySample;
use r3akt_map_core::MarkerRecord;

#[derive(Debug, thiserror::Error)]
pub enum FixError {
    /// The shared R3S validation rejected the fix.
    #[error("origin fix rejected: {0}")]
    Invalid(&'static str),
    #[error("shared event encoder failed: {0}")]
    Encode(String),
}

/// Encodes `sample` as the aircraft object's fix message. Without a team it is
/// one origin-fix event (field 13 only, step 2a); with a team it is the shared
/// object message of `sensor_wire::encode_object_fields` (fields 3, 11 and 13),
/// which RCH relays to REM members of that team (step 2b).
///
/// `fix_time_s` must be wall-clock time; the hub ignores older fixes and
/// refuses fixes more than 30 s ahead of its clock.
///
/// # Errors
/// [`FixError::Invalid`] when shared validation rejects the values,
/// [`FixError::Encode`] when the shared encoder fails.
pub fn fix_message(
    identity: &AppIdentity,
    sample: &TelemetrySample,
    team: Option<&str>,
) -> Result<Vec<u8>, FixError> {
    let position = origin_position(sample);
    if let Some(team) = team {
        return encode_object_fields(identity.object_id(), Some(&position), &[], Some(team))
            .map_err(FixError::Invalid);
    }
    let event = SensorEvent::OriginFix(OriginFixEvent {
        origin_id: identity.object_id().to_owned(),
        position,
    });
    event.validate().map_err(FixError::Invalid)?;
    // The shared event serializes as `{event_type, payload}`, as the hub's own producer does.
    let mut envelope: EventEnvelope = serde_json::to_value(&event)
        .and_then(serde_json::from_value)
        .map_err(|error| FixError::Encode(error.to_string()))?;
    envelope.source = Some(RchSource::new(identity.destination_hash()));
    encode_events(&[envelope]).map_err(|error| FixError::Encode(error.to_string()))
}

// ---- Publisher worker (task 5, R-2: construction only) ----------------------

/// What the publisher last did. "Sent" means handed to LXMF, never accepted by the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PublishState {
    Stopped,
    Connecting,
    /// Waiting for a first fix or for the create command to be sent.
    Creating,
    Sent,
    Failed,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PublishStatus {
    pub state: PublishState,
    /// The app's `lxmf.delivery` destination hash: the hash the hub grants.
    pub destination_hash: Option<String>,
    pub object_id: Option<String>,
    pub hub_connected: bool,
    pub create_sent: bool,
    pub fixes_sent: u64,
    pub last_sent_fix: Option<TelemetrySample>,
    pub last_error: Option<String>,
    /// RCH team UID carried in field 11, or `None` for the field-13-only message.
    pub team_uid: Option<String>,
    /// Marker changes held by the custody outbox and not yet delivered to the hub.
    pub markers_pending: u32,
    /// When the app last announced itself, epoch seconds; peers need it to reach the app.
    pub last_announce_s: Option<i64>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq, uniffi::Error)]
pub enum PublishError {
    #[error("publisher is already running")]
    AlreadyRunning,
    #[error("invalid publisher configuration: {reason}")]
    Config { reason: String },
    #[error("marker not placed: {reason}")]
    Marker { reason: String },
    #[error("{reason}")]
    Video { reason: String },
}

enum Cmd {
    Fix(TelemetrySample),
    Marker {
        change: Change,
        record: Box<MarkerRecord>,
        reply: std::sync::mpsc::Sender<Result<(), String>>,
    },
    Picture {
        record: Box<MarkerRecord>,
        capture: Box<markers::PictureCapture>,
        reply: std::sync::mpsc::Sender<Result<(), String>>,
    },
    /// A command sent once, now: its sender waits for the hub's answer.
    Fields {
        fields: Vec<u8>,
        reply: std::sync::mpsc::Sender<Result<(), String>>,
    },
    ResendLast,
    Announce,
    Stop,
}

struct Worker {
    tx: std::sync::mpsc::Sender<Cmd>,
    thread: std::thread::JoinHandle<()>,
}

/// Longest wait for the hub's path per send, bounding how long a stop can take.
pub const SEND_PATH_TIMEOUT_MS: u64 = 5_000;

/// Held by start and stop only, across the join: two workers never share the stores and status.
static LIFECYCLE: Mutex<()> = Mutex::new(());
static WORKER: Mutex<Option<Worker>> = Mutex::new(None);
/// The hub's last refusal of a command: kept until the next marker change or session, because
/// the 1 Hz fixes clear send errors.
static REFUSAL: Mutex<Option<String>> = Mutex::new(None);
/// The latest offered fix: the aircraft position a marker is placed at (D-10 (a)).
static LAST_FIX: Mutex<Option<TelemetrySample>> = Mutex::new(None);
static STORE_DIR: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);
/// Longest wait for one marker deposit; the worker may be finishing a send.
const MARKER_REPLY_TIMEOUT: Duration = Duration::from_secs(30);
static STATUS: Mutex<PublishStatus> = Mutex::new(STATUS_STOPPED);

fn update(f: impl FnOnce(&mut PublishStatus)) {
    f(&mut lock(&STATUS));
}

/// Starts publishing to the hub at `hub_address` (`host:port`, Reticulum TCP)
/// whose `lxmf.delivery` destination is `hub_destination`. Identity and create
/// command live in `store_dir`. Nothing is sent before the first offered fix.
/// With `team_uid` (an RCH canonical team UID) fixes go out as the shared object
/// message that the hub relays to that team's REM members.
/// Waits for a [`publish_stop`] in progress to finish: call it off the UI thread too.
///
/// # Errors
/// [`PublishError::AlreadyRunning`], or [`PublishError::Config`] for a
/// malformed hub destination or team UID.
#[uniffi::export]
pub fn publish_start(
    store_dir: String,
    hub_address: String,
    hub_destination: &str,
    team_uid: Option<String>,
) -> Result<(), PublishError> {
    let hub = hex32(hub_destination, "hub destination")?;
    let team = team_uid
        .map(|t| hex32(&t, "team UID"))
        .transpose()?
        .map(|t| {
            if r3akt_profile_rch::teams::is_canonical_team_uid(&t) {
                Ok(t)
            } else {
                Err(PublishError::Config {
                    reason: format!("team UID {t} is not an RCH canonical team"),
                })
            }
        })
        .transpose()?;
    let _lifecycle = lock(&LIFECYCLE);
    if lock(&WORKER)
        .as_ref()
        .is_some_and(|w| !w.thread.is_finished())
    {
        return Err(PublishError::AlreadyRunning);
    }
    forget_session();
    update(|s| {
        *s = PublishStatus {
            state: PublishState::Connecting,
            team_uid: team.clone(),
            ..STATUS_STOPPED
        };
    });
    *lock(&STORE_DIR) = Some(std::path::PathBuf::from(&store_dir));
    let (tx, rx) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        // A panic in shared code must not leave the status claiming "Sent".
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(
                Path::new(&store_dir),
                &hub_address,
                &hub,
                team.as_deref(),
                &rx,
            )
        }))
        .unwrap_or_else(|_| Err("publisher worker panicked".to_owned()));
        update(|s| {
            s.hub_connected = false;
            match result {
                Ok(()) => s.state = PublishState::Stopped,
                Err(error) => {
                    s.state = PublishState::Failed;
                    s.last_error = Some(error);
                }
            }
        });
    });
    *lock(&WORKER) = Some(Worker { tx, thread });
    Ok(())
}

/// A new session never uses the previous one's fix, publication clock or hub refusal.
fn forget_session() {
    *lock(&LAST_OFFERED_S) = None;
    *lock(&LAST_FIX) = None;
    *lock(&REFUSAL) = None;
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

const STATUS_STOPPED: PublishStatus = PublishStatus {
    state: PublishState::Stopped,
    destination_hash: None,
    object_id: None,
    hub_connected: false,
    create_sent: false,
    fixes_sent: 0,
    last_sent_fix: None,
    last_error: None,
    team_uid: None,
    markers_pending: 0,
    last_announce_s: None,
};

/// Lower-cases a 32-hex hash; RCH matches hashes and team UIDs in lower case.
fn hex32(value: &str, what: &str) -> Result<String, PublishError> {
    let value = value.trim().to_ascii_lowercase();
    if value.len() == 32 && value.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(value)
    } else {
        Err(PublishError::Config {
            reason: format!("{what} must be 32 hex characters"),
        })
    }
}

/// Fix time of the last fix handed to the worker, for the publication rate.
static LAST_OFFERED_S: Mutex<Option<u64>> = Mutex::new(None);

/// UAS-VID-005: 1 Hz while moving, 0.2 Hz while stationary.
fn due(last_offered_s: Option<u64>, sample: &TelemetrySample) -> bool {
    let interval_s = if sample.ground_speed_mps >= crate::dji::MIN_MOVING_SPEED_MPS {
        1
    } else {
        5
    };
    // A fix time before the last one is a clock step, not a repeat.
    last_offered_s.is_none_or(|last| {
        sample.fix_time_s < last || sample.fix_time_s >= last.saturating_add(interval_s)
    })
}

/// Offers the latest fix, however often the source polls. It always becomes the
/// marker placement position; it goes to the hub only at the publication rate,
/// replacing any fix not yet sent. Nothing is queued.
#[uniffi::export]
pub fn publish_offer_fix(sample: TelemetrySample) {
    *lock(&LAST_FIX) = Some(sample.clone());
    let mut last = lock(&LAST_OFFERED_S);
    if due(*last, &sample) {
        *last = Some(sample.fix_time_s);
        send_cmd(Cmd::Fix(sample));
    }
}

pub(crate) fn last_fix() -> Option<TelemetrySample> {
    lock(&LAST_FIX).clone()
}

/// Shows a hub refusal in the status' `last_error`.
pub(crate) fn report_refusal(refusal: String) {
    *lock(&REFUSAL) = Some(refusal);
}

pub(crate) fn store_dir() -> Option<std::path::PathBuf> {
    lock(&STORE_DIR).clone()
}

/// The worker did not answer in time: it may still deposit the change.
pub(crate) const NO_ANSWER: &str = "publisher did not answer";

/// Hands one marker change to the worker and waits until the custody outbox holds it.
pub(crate) fn submit_marker(change: Change, record: MarkerRecord) -> Result<(), String> {
    submit(|reply| Cmd::Marker {
        change,
        record: Box::new(record),
        reply,
    })
}

/// Hands a picture marker and its images to the worker; waits until the outbox holds both messages.
pub(crate) fn submit_picture(
    record: MarkerRecord,
    capture: markers::PictureCapture,
) -> Result<(), String> {
    submit(|reply| Cmd::Picture {
        record: Box::new(record),
        capture: Box::new(capture),
        reply,
    })
}

/// Sends encoded fields to the hub once; nothing is queued.
pub(crate) fn submit_fields(fields: Vec<u8>) -> Result<(), String> {
    submit(|reply| Cmd::Fields { fields, reply })
}

fn submit(
    cmd: impl FnOnce(std::sync::mpsc::Sender<Result<(), String>>) -> Cmd,
) -> Result<(), String> {
    let (reply, result) = std::sync::mpsc::channel();
    let sent = lock(&WORKER)
        .as_ref()
        .is_some_and(|w| w.tx.send(cmd(reply)).is_ok());
    if !sent {
        return Err("start publishing first".to_owned());
    }
    // The worker answers as soon as it has deposited, so a dropped reply means it took nothing.
    result
        .recv_timeout(MARKER_REPLY_TIMEOUT)
        .map_err(|e| match e {
            RecvTimeoutError::Timeout => NO_ANSWER.to_owned(),
            RecvTimeoutError::Disconnected => "publisher stopped".to_owned(),
        })?
}

/// Seconds between announces while connected (owner, 15 November 2026: default 1800).
pub const DEFAULT_ANNOUNCE_INTERVAL_S: u64 = 1800;
/// Shortest interval accepted, so announces never flood a constrained link.
pub const MIN_ANNOUNCE_INTERVAL_S: u64 = 60;
static ANNOUNCE_INTERVAL_S: AtomicU64 = AtomicU64::new(DEFAULT_ANNOUNCE_INTERVAL_S);

/// Sets the announce interval; the running worker uses it from its next pass.
///
/// # Errors
/// [`PublishError::Config`] below [`MIN_ANNOUNCE_INTERVAL_S`].
#[uniffi::export]
pub fn publish_set_announce_interval(seconds: u64) -> Result<(), PublishError> {
    if seconds < MIN_ANNOUNCE_INTERVAL_S {
        return Err(PublishError::Config {
            reason: format!("announce interval must be at least {MIN_ANNOUNCE_INTERVAL_S} s"),
        });
    }
    ANNOUNCE_INTERVAL_S.store(seconds, Ordering::Relaxed);
    Ok(())
}

/// Announces the app now (or as soon as the hub link is up), so peers can reach it.
#[uniffi::export]
pub fn publish_announce() {
    send_cmd(Cmd::Announce);
}

/// Re-sends the exact bytes of the last sent fix (replay check).
#[uniffi::export]
pub fn publish_resend_last_fix() {
    send_cmd(Cmd::ResendLast);
}

#[uniffi::export]
#[must_use]
pub fn publish_status() -> PublishStatus {
    let mut status = lock(&STATUS).clone();
    if let Some(refusal) = lock(&REFUSAL).clone() {
        status.last_error = Some(match status.last_error {
            Some(error) => format!("{refusal}; {error}"),
            None => refusal,
        });
    }
    status
}

/// Stops the publisher and waits for its thread to end. It can block for up to
/// one send's path wait ([`SEND_PATH_TIMEOUT_MS`]); call it off the UI thread.
#[uniffi::export]
pub fn publish_stop() {
    let _lifecycle = lock(&LIFECYCLE);
    let worker = lock(&WORKER).take(); // released before the join: offers and markers never wait for it
    if let Some(worker) = worker {
        let _ = worker.tx.send(Cmd::Stop);
        let _ = worker.thread.join();
    }
    forget_session();
}

fn send_cmd(cmd: Cmd) {
    if let Some(worker) = lock(&WORKER).as_ref() {
        let _ = worker.tx.send(cmd);
    }
}

type Net = (
    Arc<Transport>,
    Arc<tokio::sync::Mutex<SingleInputDestination>>,
    TcpRuntimeStatusHandle,
);

/// REM's announce capabilities (owner ruling D-19): RCH lists a peer as a REM client, which an
/// operator can add to a team, only with `r3akt` and `emergencymessages`. The app handles no
/// Emergency Action Messages; of what it receives it keeps only team markers (UAS-PRD-013).
const ANNOUNCE_CAPABILITIES: [&str; 3] = ["r3akt", "emergencymessages", "telemetry"];

/// The LXMF delivery announce app data RCH lists the app by: a display name and
/// [`ANNOUNCE_CAPABILITIES`], encoded by LXMF-rs.
fn announce_app_data(destination_hash: &str) -> Option<Vec<u8>> {
    let name = format!(
        "R3AKT UAS {}",
        destination_hash.get(..8).unwrap_or(destination_hash)
    );
    let capabilities = ANNOUNCE_CAPABILITIES.map(str::to_owned);
    lxmf_core::announce::encode_delivery_announce_app_data_with_capabilities(
        &name,
        None,
        &capabilities,
    )
    .ok()
}

/// Constructs the transport, the announced delivery destination and one TCP client.
/// Path responses carry the same `app_data` as the announce, or a hub asking for a path
/// to the app would overwrite the app's name and capabilities with an empty announce.
fn connect(
    runtime: &tokio::runtime::Runtime,
    private: &PrivateIdentity,
    hub_address: &str,
    app_data: Option<Vec<u8>>,
) -> Result<Net, String> {
    runtime.block_on(async {
        let transport = Arc::new(Transport::new(TransportConfig::new(
            "r3akt-uas",
            private,
            true,
        )));
        let destination = transport
            .add_destination(private.clone(), DestinationName::new("lxmf", "delivery"))
            .await;
        // As LXMF and REM do: without a proof the hub never sees its message delivered and
        // sends it again. Since Fabric v0.21.0 (LXMF-rs #860) data over a link needs this too.
        destination
            .lock()
            .await
            .set_proof_strategy(ProofStrategy::All);
        crate::received::spawn(&transport, destination.lock().await.desc.address_hash);
        transport
            .set_destination_announce_app_data(&destination, app_data)
            .await;
        let manager = transport.iface_manager();
        let client = manager
            .lock()
            .await
            .spawn_as_with_mode_and_handle(
                TcpClient::new(hub_address),
                TcpClient::spawn,
                IfaceRole::default(),
                InterfaceMode::default(),
            )
            .1;
        let tcp = client
            .lock()
            .map_err(|_| "TCP client state poisoned".to_owned())?
            .runtime_status_handle();
        Ok::<_, String>((transport, destination, tcp))
    })
}

/// The shared in-process backend and the shared custody outbox over one transport.
fn backend_and_outbox(
    runtime: &tokio::runtime::Runtime,
    transport: Arc<Transport>,
    private: PrivateIdentity,
    source: AddressHash,
    dir: &Path,
) -> Result<(InProcessBackend, LocalPropagation), String> {
    let mut config = InProcessBackendConfig::new(
        "r3akt-uas",
        runtime.handle().clone(),
        transport,
        private,
        source,
    );
    // Bounds one outbox recovery, and with it how long a stop or a marker call waits.
    config.link_connect_timeout = Duration::from_millis(SEND_PATH_TIMEOUT_MS);
    config.resource_transfer_timeout = Duration::from_secs(20);
    let outbox = LocalPropagation::open(
        config.clone(),
        dir.join("outbox.sqlite"),
        StoreLimits::default(),
    )
    .map_err(|e| format!("custody outbox: {e}"))?;
    Ok((InProcessBackend::new(config), outbox))
}

/// The worker thread: owns the runtime, transport and backend; `send` blocks here only.
#[expect(
    clippy::too_many_lines,
    reason = "one loop owns the runtime, transport, outbox and their per-connection state"
)]
fn run(
    dir: &Path,
    hub_address: &str,
    hub: &str,
    team: Option<&str>,
    rx: &std::sync::mpsc::Receiver<Cmd>,
) -> Result<(), String> {
    let identity = AppIdentity::load_or_create(dir).map_err(|e| e.to_string())?;
    let source_hex = identity.destination_hash();
    let announce_data = announce_app_data(&source_hex);
    update(|s| {
        s.destination_hash = Some(source_hex.clone());
        s.object_id = Some(identity.object_id().to_owned());
    });
    // Not `current_thread`: `InProcessBackend::send` calls `Handle::block_on`, which neither runs
    // inside a runtime nor drives one, so the transport's tasks need a thread of their own.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .map_err(|e| format!("tokio runtime: {e}"))?;
    let private = identity.private_identity().clone();
    let (transport, destination, tcp) =
        connect(&runtime, &private, hub_address, announce_data.clone())?;
    let source = runtime.block_on(async { destination.lock().await.desc.address_hash });
    let (backend, outbox) = backend_and_outbox(&runtime, transport.clone(), private, source, dir)?;
    let hub_hash =
        AddressHash::new_from_hex_string(hub).map_err(|_| "hub destination".to_owned())?;
    let send = |fields: &[u8]| send_fields(&backend, &source_hex, hub, fields);
    let mut hub_remembered = false;
    let mut outbox_pending = true; // an earlier session may have left changes behind

    let mut slot: Option<TelemetrySample> = None;
    let mut resend = false;
    let mut last_announce: Option<Instant> = None; // None: announce on the next connected pass
    let mut create: Option<Vec<u8>> = None;
    let mut created = false;
    let mut last_sent: Option<Vec<u8>> = None;
    loop {
        // Drain every pending command; only the newest fix survives.
        let mut next = rx.recv_timeout(Duration::from_secs(1));
        loop {
            match next {
                Ok(Cmd::Fix(sample)) => slot = Some(sample),
                Ok(Cmd::ResendLast) => resend = true,
                Ok(Cmd::Announce) => last_announce = None,
                Ok(Cmd::Marker {
                    change,
                    record,
                    reply,
                }) => {
                    let result =
                        deposit_marker(&runtime, &outbox, &source_hex, hub, team, change, &record);
                    outbox_pending = deposited(&outbox, result, &reply);
                }
                Ok(Cmd::Picture {
                    record,
                    capture,
                    reply,
                }) => {
                    let result = deposit_picture(
                        &runtime,
                        &outbox,
                        &source_hex,
                        hub,
                        team,
                        &record,
                        &capture,
                    );
                    outbox_pending = deposited(&outbox, result, &reply);
                }
                Ok(Cmd::Fields { fields, reply }) => {
                    let _ = reply.send(send(&fields));
                }
                Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Err(RecvTimeoutError::Timeout) => break,
            }
            next = rx.try_recv().map_err(|e| match e {
                TryRecvError::Empty => RecvTimeoutError::Timeout,
                TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
            });
        }

        // The hub verifies the sender only after an announce on this connection.
        let connected = tcp.to_json()["stream_state"].as_str() == Some("connected");
        update(|s| s.hub_connected = connected);
        if !connected {
            // The create is fire-and-forget, and the hub ignores a command id it has seen:
            // the next connection sends a new create, which brings back a marker removed there.
            last_announce = None;
            created = false;
            create = None;
            continue;
        }
        let every = Duration::from_secs(ANNOUNCE_INTERVAL_S.load(Ordering::Relaxed));
        if last_announce.is_none_or(|at| at.elapsed() >= every) {
            runtime.block_on(transport.send_announce(&destination, announce_data.as_deref()));
            last_announce = Some(Instant::now());
            update(|s| s.last_announce_s = Some(now_s()));
        }

        if !created {
            if create.is_none() {
                let Some(first) = &slot else { continue };
                create = Some(create_command(&identity, first).map_err(|e| e.to_string())?);
                update(|s| s.state = PublishState::Creating);
            }
            match send(create.as_deref().unwrap_or_default()) {
                Ok(()) => {
                    created = true;
                    update(|s| s.create_sent = true);
                    // Packets can arrive reordered and the hub skips a fix that precedes
                    // its create, so the first fix waits for the next pass (1 s).
                    continue;
                }
                Err(error) => {
                    update(|s| s.last_error = Some(format!("create not sent: {error}")));
                    continue;
                }
            }
        }

        // Marker changes: keep the hub's identity for offline deposits, then deliver the
        // oldest pending change only, so the hub sees create, moves and delete in order.
        if !hub_remembered {
            hub_remembered = runtime
                .block_on(outbox.remember_recipient(hub_hash, now_s()))
                .is_ok();
        }
        if outbox_pending {
            outbox_pending = recover_oldest_marker(&runtime, &outbox);
        }

        if std::mem::take(&mut resend)
            && let Some(bytes) = &last_sent
            && let Err(error) = send(bytes)
        {
            update(|s| s.last_error = Some(format!("replay not sent: {error}")));
        }
        if let Some(sample) = slot.take() {
            match fix_message(&identity, &sample, team) {
                Err(error) => update(|s| s.last_error = Some(error.to_string())),
                Ok(bytes) => {
                    if record_send(send(&bytes), &sample) {
                        last_sent = Some(bytes);
                    } else {
                        slot = Some(sample); // retried unless a newer fix replaces it
                    }
                }
            }
        }
    }
}

fn now_s() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Answers a deposit and shows the new pending count; false when nothing is left to deliver.
/// The answer goes first: `submit` reads a dropped reply as "nothing was deposited".
fn deposited(
    outbox: &LocalPropagation,
    result: Result<(), String>,
    reply: &std::sync::mpsc::Sender<Result<(), String>>,
) -> bool {
    if result.is_ok() {
        *lock(&REFUSAL) = None;
    }
    let _ = reply.send(result);
    any_pending(outbox)
}

/// Shows the pending count; true when changes are left to deliver (or the outbox cannot say).
fn any_pending(outbox: &LocalPropagation) -> bool {
    outbox
        .status(now_s())
        .map_or(true, |all| show_pending(outbox, &all) > 0)
}

/// When to admit the next message about one marker. The outbox delivers by (admission second,
/// transient ID), so a follow-up is admitted after every message of its marker still pending,
/// up to a few seconds ahead of the clock; that delays no delivery (`next_attempt_at` is 0).
fn admission(outbox: &LocalPropagation, key: &str) -> Result<i64, String> {
    let pending = outbox
        .application_messages(key)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|s| !s.state.terminal())
        .map(|s| s.admitted_at.saturating_add(1))
        .max();
    Ok(now_s().max(pending.unwrap_or(i64::MIN)))
}

/// Encodes one marker change with the shared encoder and deposits it in the custody outbox.
/// A create is never superseded; moves and the delete of one marker share a replacement key.
fn deposit_marker(
    runtime: &tokio::runtime::Runtime,
    outbox: &LocalPropagation,
    source: &str,
    hub: &str,
    team: Option<&str>,
    change: Change,
    record: &MarkerRecord,
) -> Result<(), String> {
    let key = markers::replacement_key(record);
    let fields = markers::message(change, record, source, team)?;
    let prepared = prepare(runtime, outbox, source, hub, &key, &fields)?;
    let admitted = admission(outbox, &key)?;
    let kind = match change {
        Change::Create => MessageKind::Application,
        Change::Move | Change::Delete => MessageKind::Telemetry { key },
    };
    outbox
        .deposit_own(prepared, kind, admitted, None)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// `key` names the marker in the outbox's own records only; it is not sent.
fn prepare(
    runtime: &tokio::runtime::Runtime,
    outbox: &LocalPropagation,
    source: &str,
    hub: &str,
    key: &str,
    fields: &[u8],
) -> Result<lxmf_runtime::PreparedOutgoing, String> {
    let mut request = fields_request(source, hub, fields);
    request.correlation_id = Some(key.to_owned());
    runtime
        .block_on(outbox.prepare(&request))
        .map_err(|e| format!("{e} (the hub must have been reached once)"))
}

/// Deposits a picture marker (message 1) and the reduced-image upload (message 2) naming
/// message 1's LXMF message ID, the picture ID.
///
/// The outbox orders by (admission second, transient ID) and delivers the oldest first, so the
/// upload is admitted one second after the marker: the hub refuses an upload that arrives
/// before its marker (`unknown_picture`, issue #21). The upload is deposited first, so a
/// failure can never leave a shared marker reported as not placed; an upload left without its
/// marker is refused by the hub and never attaches to another one.
fn deposit_picture(
    runtime: &tokio::runtime::Runtime,
    outbox: &LocalPropagation,
    source: &str,
    hub: &str,
    team: Option<&str>,
    record: &MarkerRecord,
    capture: &markers::PictureCapture,
) -> Result<(), String> {
    let now = now_s().saturating_mul(1000);
    let marker = markers::picture_message(record, &capture.thumbnail, source, team, now)?;
    let key = markers::replacement_key(record);
    let marker = prepare(runtime, outbox, source, hub, &key, &marker)?;
    let message_id = marker.message_id().map_err(|e| e.to_string())?;
    let upload = markers::upload_message(record, &message_id, capture, source, now)?;
    let upload = prepare(runtime, outbox, source, hub, &key, &upload)?;
    let admitted = now_s();
    for (prepared, at) in [(upload, admitted.saturating_add(1)), (marker, admitted)] {
        outbox
            .deposit_own(prepared, MessageKind::Application, at, None)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Recovers the oldest undelivered change, as a Resource so its completion records delivery
/// (recipient proofs are not read). False when nothing is left to deliver.
fn recover_oldest_marker(runtime: &tokio::runtime::Runtime, outbox: &LocalPropagation) -> bool {
    let now = now_s();
    let Ok(all) = outbox.status(now) else {
        return true;
    };
    let pending = show_pending(outbox, &all);
    let oldest = all.into_iter().find(|s| !s.state.terminal());
    if let Some(status) = oldest.filter(|s| s.next_attempt_at <= now) {
        let limits = PropagationRouteLimits {
            max_packet_bytes: Some(0),
            link_connect_timeout: Some(Duration::from_millis(SEND_PATH_TIMEOUT_MS)),
        };
        let result = runtime.block_on(outbox.recover_direct(
            &status.transient_id,
            now,
            now + 30,
            limits,
            |_, _| true,
        ));
        if let Err(error) = result {
            update(|s| s.last_error = Some(format!("marker not sent yet: {error}")));
        }
        return any_pending(outbox);
    }
    pending > 0
}

/// Shows how many of `all` are left to deliver, and acknowledges the finished ones: the outbox
/// deletes only acknowledged rows (7 days after admission) and refuses deposits at 8192 rows.
fn show_pending(outbox: &LocalPropagation, all: &[lxmf_propagation::Status]) -> u32 {
    for finished in all.iter().filter(|s| s.state.terminal()) {
        // On an error the row is still listed by the next status, and tried again.
        let _ = outbox.acknowledge_status(&finished.transient_id);
    }
    let pending =
        u32::try_from(all.iter().filter(|s| !s.state.terminal()).count()).unwrap_or(u32::MAX);
    update(|s| s.markers_pending = pending);
    pending
}

fn fields_request(source: &str, hub: &str, fields: &[u8]) -> SendRequest {
    let mut request = SendRequest::new(source, hub, serde_json::json!({}));
    let ext = &mut request.extensions;
    ext.insert(EXT_RAW_BYTES_BASE64.to_owned(), serde_json::json!(""));
    ext.insert(
        EXT_LINK_CONNECT_TIMEOUT_MS.to_owned(),
        serde_json::json!(SEND_PATH_TIMEOUT_MS),
    );
    ext.insert(
        EXT_FIELDS_BASE64.to_owned(),
        serde_json::json!(BASE64_STANDARD.encode(fields)),
    );
    request
}

/// One fields-only LXMF message to the hub through the shared in-process backend.
fn send_fields(
    backend: &InProcessBackend,
    source: &str,
    hub: &str,
    fields: &[u8],
) -> Result<(), String> {
    backend
        .send(fields_request(source, hub, fields))
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn record_send(result: Result<(), String>, sample: &TelemetrySample) -> bool {
    let sent = result.is_ok();
    update(|s| match result {
        Ok(()) => {
            s.state = PublishState::Sent;
            s.fixes_sent += 1;
            s.last_sent_fix = Some(sample.clone());
            s.last_error = None;
        }
        Err(error) => s.last_error = Some(format!("fix not sent: {error}")),
    });
    sent
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::AltitudeReference;
    use r3akt_map_core::sensor::{AltitudeDatum, OriginPosition};
    use r3akt_map_core::sensor_frame;

    fn sample(reference: AltitudeReference) -> TelemetrySample {
        TelemetrySample {
            sample_time_s: 1_800_000_000,
            fix_time_s: 1_800_000_000,
            latitude_deg: 52.5,
            longitude_deg: 13.4,
            altitude_m: 30.0,
            altitude_reference: reference,
            ground_speed_mps: 5.0,
            course_deg: Some(90.0),
            horizontal_accuracy_m: Some(2.0),
            battery_percent: None,
            simulated: true,
        }
    }

    /// RCH's canonical BLUE team UID, from the shared profile.
    fn blue() -> &'static str {
        r3akt_profile_rch::teams::canonical_team_uid_for_color("BLUE").unwrap()
    }

    #[test]
    fn the_delivery_destination_proves_what_it_receives() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let private = PrivateIdentity::new_from_name("uas-proofs");
        let (_transport, destination, _tcp) =
            connect(&runtime, &private, "127.0.0.1:1", None).unwrap();
        let strategy = runtime.block_on(async { destination.lock().await.proof_strategy() });
        assert_eq!(strategy, ProofStrategy::All);
    }

    fn decode_one(id: &AppIdentity, s: &TelemetrySample, team: Option<&str>) -> OriginPosition {
        let bytes = fix_message(id, s, team).unwrap();
        let frame = sensor_frame::decode(&bytes, &id.destination_hash()).unwrap();
        assert!(frame.diagnostics.is_empty());
        let [SensorEvent::OriginFix(fix)] = frame.events.as_slice() else {
            panic!("expected exactly one origin fix, got {:?}", frame.events);
        };
        assert_eq!(fix.origin_id, id.object_id());
        let fields = r3akt_map_core::msgpack::to_json(&bytes).unwrap();
        assert_eq!(fields.get("11").and_then(|t| t.as_str()), team);
        fix.position.clone()
    }

    #[test]
    fn fix_decodes_to_one_origin_fix_for_the_object() {
        let dir = std::env::temp_dir().join(format!("r3akt-uas-publish-{}", std::process::id()));
        let id = AppIdentity::load_or_create(&dir).unwrap();

        for team in [None, Some(blue())] {
            let msl = decode_one(&id, &sample(AltitudeReference::Msl), team);
            assert_eq!(
                (msl.lat, msl.lon, msl.fix_at_ms),
                (52.5, 13.4, 1_800_000_000_000)
            );
            assert_eq!(
                (msl.alt_m, msl.altitude_datum),
                (Some(30.0), AltitudeDatum::Msl)
            );
            for reference in [
                AltitudeReference::TakeoffRelative,
                AltitudeReference::Unknown,
            ] {
                let unknown = decode_one(&id, &sample(reference), team);
                assert_eq!(
                    (unknown.alt_m, unknown.altitude_datum),
                    (None, AltitudeDatum::Unknown)
                );
            }
            let mut bad = sample(AltitudeReference::Msl);
            bad.latitude_deg = 91.0;
            assert!(matches!(
                fix_message(&id, &bad, team),
                Err(FixError::Invalid(_))
            ));
        }
        // With a team the message is the shared object message (field 3 present);
        // without one it is still step 2a's field-13-only message.
        let with_team = fix_message(&id, &sample(AltitudeReference::Msl), Some(blue())).unwrap();
        let without = fix_message(&id, &sample(AltitudeReference::Msl), None).unwrap();
        let keys = |b: &[u8]| {
            let mut k: Vec<String> = r3akt_map_core::msgpack::to_json(b)
                .unwrap()
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect();
            k.sort();
            k
        };
        assert_eq!(keys(&with_team), ["11", "13", "3"]);
        assert_eq!(keys(&without), ["13"]);
    }

    #[test]
    fn publication_rate_is_1_hz_moving_and_0_2_hz_stationary() {
        let moving = sample(AltitudeReference::Msl);
        let at = |s: &TelemetrySample, t: u64| TelemetrySample {
            fix_time_s: t,
            ..s.clone()
        };
        assert!(due(None, &moving));
        assert!(!due(Some(100), &at(&moving, 100)));
        assert!(due(Some(100), &at(&moving, 101)));
        let still = TelemetrySample {
            ground_speed_mps: 0.4,
            ..moving
        };
        assert!(!due(Some(100), &at(&still, 104)));
        assert!(due(Some(100), &at(&still, 105)));
        // The clock went back, or simulator time follows wall-clock time.
        assert!(due(Some(100), &at(&still, 99)));
    }

    // Tests that start the process-wide publisher run one at a time.
    static SERIAL: Mutex<()> = Mutex::new(());
    /// Refuses connections: the worker runs, but never reaches a hub.
    const NO_HUB: &str = "127.0.0.1:1";

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("r3akt-uas-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn start(dir: &Path, address: &str, hub: &str) -> Result<(), PublishError> {
        publish_start(
            dir.to_str().unwrap().to_owned(),
            address.to_owned(),
            hub,
            None,
        )
    }

    fn marker(name: &str) -> MarkerRecord {
        let kind = markers::Affiliation::Hostile;
        markers::new_record(name, kind, 45.0, 7.0, true, markers::now_ms()).unwrap()
    }

    #[test]
    fn a_start_during_a_stop_waits_and_keeps_its_own_status() {
        let _serial = lock(&SERIAL);
        let dir = temp_dir("lifecycle");
        start(&dir, NO_HUB, blue()).unwrap();
        for _ in 0..10 {
            assert_eq!(
                start(&dir, NO_HUB, blue()),
                Err(PublishError::AlreadyRunning)
            );
            let stop = std::thread::spawn(publish_stop);
            while lock(&WORKER).is_some() {
                std::thread::yield_now(); // the stop has taken the worker and now joins it
            }
            start(&dir, NO_HUB, blue()).unwrap();
            stop.join().unwrap();
            assert_ne!(publish_status().state, PublishState::Stopped);
        }
        publish_stop();
        assert_eq!(publish_status().state, PublishState::Stopped);
    }

    #[test]
    fn a_new_session_forgets_the_last_one() {
        let _serial = lock(&SERIAL);
        let dir = temp_dir("session");
        publish_offer_fix(sample(AltitudeReference::Msl));
        report_refusal("hub refused uas-1".to_owned());
        start(&dir, NO_HUB, blue()).unwrap();
        assert_eq!((last_fix(), *lock(&LAST_OFFERED_S)), (None, None));
        assert_eq!(publish_status().last_error, None);
        publish_offer_fix(sample(AltitudeReference::Msl));
        assert!(last_fix().is_some());
        publish_stop();
        assert_eq!((last_fix(), *lock(&LAST_OFFERED_S)), (None, None));
    }

    #[test]
    fn a_worker_that_stops_before_taking_a_marker_rolls_it_back() {
        let _serial = lock(&SERIAL);
        let dir = temp_dir("rollback");
        let (tx, rx) = std::sync::mpsc::channel::<Cmd>();
        let thread = std::thread::spawn(move || {
            drop(rx.recv()); // the marker's command, never answered
        });
        *lock(&WORKER) = Some(Worker { tx, thread });
        let rec = marker("Alpha-1");
        let result = markers::save_then_share(&dir, &rec, None, || {
            submit_marker(Change::Create, rec.clone())
        });
        publish_stop();
        assert!(
            matches!(result, Err(PublishError::Marker { reason }) if reason == "publisher stopped")
        );
        assert!(markers::list(&dir).unwrap().is_empty());
    }

    #[test]
    fn concurrent_video_requests_each_get_their_own_address() {
        let _serial = lock(&SERIAL);
        update(|s| {
            s.hub_connected = true;
            s.destination_hash = Some("ab".repeat(16));
            s.object_id = Some("cd".repeat(16));
            s.team_uid = Some(blue().to_owned());
        });
        let (tx, rx) = std::sync::mpsc::channel::<Cmd>();
        // Takes both requests before the hub answers either, the later one first.
        let thread = std::thread::spawn(move || {
            let mut ids = Vec::new();
            while ids.len() < 2 {
                let Ok(Cmd::Fields { fields, reply }) = rx.recv() else {
                    return;
                };
                let commands = r3akt_profile_rch::decode_commands(&fields).unwrap();
                ids.push(commands[0].command_id.clone());
                reply.send(Ok(())).unwrap();
            }
            for id in ids.iter().rev() {
                crate::video::on_results(&serde_json::json!({
                    "command_id": id, "status": "result", "result": {"url": format!("rtmp://{id}")},
                }));
            }
        });
        *lock(&WORKER) = Some(Worker { tx, thread });
        let ask = || std::thread::spawn(crate::video::video_publish_url);
        let (a, b) = (ask(), ask());
        let (a, b) = (a.join().unwrap().unwrap(), b.join().unwrap().unwrap());
        publish_stop();
        update(|s| *s = STATUS_STOPPED);
        assert!(a.starts_with("rtmp://uas-video-publish-") && b.starts_with("rtmp://"));
        assert_ne!(a, b);
    }

    #[test]
    fn a_hub_refusal_survives_the_next_fix() {
        let _serial = lock(&SERIAL);
        let fix = sample(AltitudeReference::Msl);
        report_refusal("hub refused uas-1".to_owned());
        record_send(Err("no path".to_owned()), &fix);
        assert_eq!(
            publish_status().last_error.as_deref(),
            Some("hub refused uas-1; fix not sent: no path")
        );
        record_send(Ok(()), &fix);
        assert_eq!(
            publish_status().last_error.as_deref(),
            Some("hub refused uas-1")
        );
        publish_stop();
        assert_eq!(publish_status().last_error, None);
    }

    /// A hub on this host: announces itself and keeps the marker commands it receives, in order.
    struct Hub {
        runtime: tokio::runtime::Runtime,
        transport: Arc<Transport>,
        destination: Arc<tokio::sync::Mutex<SingleInputDestination>>,
        address: String,
        hash: String,
        commands: Arc<Mutex<Vec<String>>>,
    }

    impl Hub {
        fn new() -> Self {
            use lxmf_core::inbound_decode::{InboundPayloadMode, decode_inbound_message};
            use rns_transport::iface::tcp_server::TcpServer;
            let port = std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
            let address = format!("127.0.0.1:{port}");
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .unwrap();
            let commands = Arc::new(Mutex::new(Vec::new()));
            let (seen, listen) = (commands.clone(), address.clone());
            let (transport, destination, hash) = runtime.block_on(async move {
                let private = PrivateIdentity::new_from_rand(rand_core::OsRng);
                let transport =
                    Arc::new(Transport::new(TransportConfig::new("hub", &private, true)));
                let destination = transport
                    .add_destination(private, DestinationName::new("lxmf", "delivery"))
                    .await;
                let hash = destination.lock().await.desc.address_hash;
                let manager = transport.iface_manager();
                let server = TcpServer::new(listen, manager.clone());
                manager.lock().await.spawn(server, TcpServer::spawn);
                // Marker changes always go out as Resources.
                let mut resources = transport.resource_events();
                tokio::spawn(async move {
                    while let Ok(event) = resources.recv().await {
                        let rns_transport::resource::ResourceEventKind::Complete(done) = event.kind
                        else {
                            continue;
                        };
                        let to: [u8; 16] = hash.as_slice().try_into().unwrap();
                        let message =
                            decode_inbound_message(to, &done.data, InboundPayloadMode::FullWire)
                                .unwrap();
                        let fields = serde_json::to_value(message.fields).unwrap();
                        for command in fields["9"].as_array().unwrap() {
                            let id = command["command_id"].as_str().unwrap();
                            lock(&seen).push(id.to_owned());
                        }
                    }
                });
                (transport, destination, hash.to_hex_string())
            });
            Self {
                runtime,
                transport,
                destination,
                address,
                hash,
                commands,
            }
        }

        /// Announces the hub every 200 ms until `done`, as an app that just connected needs.
        fn until(&self, what: &str, mut done: impl FnMut() -> bool) {
            for _ in 0..150 {
                if done() {
                    return;
                }
                self.runtime
                    .block_on(self.transport.send_announce(&self.destination, None));
                std::thread::sleep(Duration::from_millis(200));
            }
            panic!("{what}: {:?}", publish_status());
        }
    }

    #[test]
    fn changes_to_one_marker_stay_in_order_and_finished_ones_are_purged() {
        let _serial = lock(&SERIAL);
        let dir = temp_dir("order");
        let hub = Hub::new();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let private = PrivateIdentity::new_from_rand(rand_core::OsRng);
        let (transport, destination, _tcp) =
            connect(&runtime, &private, &hub.address, None).unwrap();
        let source = runtime.block_on(async { destination.lock().await.desc.address_hash });
        let (_, outbox) = backend_and_outbox(&runtime, transport, private, source, &dir).unwrap();
        let to = AddressHash::new_from_hex_string(&hub.hash).unwrap();
        hub.until("hub identity", || {
            runtime
                .block_on(outbox.remember_recipient(to, now_s()))
                .is_ok()
        });
        let source = source.to_hex_string();
        let deposit = |change, rec: &MarkerRecord| {
            deposit_marker(&runtime, &outbox, &source, &hub.hash, None, change, rec).unwrap();
        };
        // Transient IDs are random, so without distinct admission seconds half of these reorder.
        for n in 0..10 {
            let rec = marker(&format!("Alpha-{n}"));
            let key = markers::replacement_key(&rec);
            deposit(Change::Create, &rec);
            deposit(Change::Move, &rec);
            deposit(Change::Delete, &rec);
            let pending: Vec<_> = outbox
                .status(now_s())
                .unwrap()
                .into_iter()
                .filter(|s| !s.state.terminal() && s.application_key.as_ref() == Some(&key))
                .collect();
            assert_eq!(pending.len(), 2, "the delete supersedes the move");
            assert_eq!(pending[0].kind, MessageKind::Application);
            assert!(pending[0].admitted_at < pending[1].admitted_at);
            assert_eq!(pending[1].next_attempt_at, 0, "eligible at once");
        }

        // Finished rows (here the superseded moves) go with the first deposit after the retention.
        let rec = marker("Bravo-1");
        let key = markers::replacement_key(&rec);
        deposit(Change::Create, &rec);
        deposit(Change::Move, &rec);
        deposit(Change::Delete, &rec);
        let rows = || outbox.application_messages(&key).unwrap().len();
        assert!(any_pending(&outbox));
        assert_eq!(rows(), 3, "kept during the retention");
        let fields = markers::message(Change::Create, &marker("Later-1"), &source, None).unwrap();
        let later = prepare(&runtime, &outbox, &source, &hub.hash, "later", &fields).unwrap();
        let after = now_s() + StoreLimits::default().retention_secs + 60;
        outbox
            .deposit_own(later, MessageKind::Application, after, None)
            .unwrap();
        assert_eq!(
            rows(),
            2,
            "the finished move is gone, the undelivered rows are not"
        );
    }

    #[test]
    fn a_session_with_a_hub_on_this_host_publishes_and_delivers_markers_in_order() {
        let _serial = lock(&SERIAL);
        let dir = temp_dir("loopback");
        let hub = Hub::new();
        start(&dir, &hub.address, &hub.hash).unwrap();
        let offer = || {
            let now = u64::try_from(now_s()).unwrap();
            publish_offer_fix(TelemetrySample {
                sample_time_s: now,
                fix_time_s: now,
                ..sample(AltitudeReference::Msl)
            });
        };
        hub.until("first fix", || {
            offer();
            publish_status().fixes_sent > 0
        });
        report_refusal("hub refused uas-1".to_owned());
        offer();
        let made = markers::marker_create("Alpha-1", markers::Affiliation::Hostile).unwrap();
        assert_eq!(*lock(&REFUSAL), None, "a new change clears it");
        let moved = markers::marker_move(&made.object_id).unwrap();
        assert!(moved.updated_ms > made.updated_ms);
        markers::marker_delete(&made.object_id).unwrap();
        let delete = format!("uas-marker-delete-{}", made.object_id);
        hub.until("delete delivered", || {
            lock(&hub.commands).last() == Some(&delete)
        });
        hub.until("nothing pending", || publish_status().markers_pending == 0);
        let mut seen = lock(&hub.commands).clone();
        seen.retain(|id| id.starts_with("uas-marker-"));
        assert_eq!(seen[0], format!("uas-marker-create-{}", made.object_id));
        let stopping = Instant::now();
        publish_stop();
        assert!(stopping.elapsed() < Duration::from_secs(3));
        assert_eq!(publish_status().state, PublishState::Stopped);
    }

    #[test]
    fn announce_names_the_app_like_a_rem_client() {
        use lxmf_core::announce::{
            capabilities_from_delivery_app_data, display_name_from_app_data,
        };
        let data = announce_app_data("8db226748847da27261859bff6e54ebe").unwrap();
        assert_eq!(
            display_name_from_app_data(Some(&data)).as_deref(),
            Some("R3AKT UAS 8db22674")
        );
        assert_eq!(
            capabilities_from_delivery_app_data(&data).unwrap(),
            ["r3akt", "emergencymessages", "telemetry"]
        );
    }

    #[test]
    fn non_canonical_team_is_refused_before_starting() {
        let err = publish_start(
            String::new(),
            "127.0.0.1:1".to_owned(),
            blue(),
            Some("00112233445566778899aabbccddeeff".to_owned()),
        );
        assert!(
            matches!(err, Err(PublishError::Config { reason }) if reason.contains("canonical"))
        );
    }

    #[test]
    fn team_uid_is_lower_cased_and_checked() {
        assert_eq!(
            hex32(&blue().to_ascii_uppercase(), "team UID").unwrap(),
            blue()
        );
        let short = &blue()[..31];
        for bad in ["Blue", "", short, &format!("{short}z")] {
            assert!(matches!(
                hex32(bad, "team UID"),
                Err(PublishError::Config { .. })
            ));
        }
    }

    #[test]
    fn announce_interval_has_a_floor() {
        assert!(publish_set_announce_interval(MIN_ANNOUNCE_INTERVAL_S - 1).is_err());
        assert!(publish_set_announce_interval(MIN_ANNOUNCE_INTERVAL_S).is_ok());
        assert!(publish_set_announce_interval(DEFAULT_ANNOUNCE_INTERVAL_S).is_ok());
        assert_eq!(ANNOUNCE_INTERVAL_S.load(Ordering::Relaxed), 1800);
    }
}
