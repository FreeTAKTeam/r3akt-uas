# Companion RCH and REM changes

Status: **specified**; C-RCH-5 (RCH #343, merged as `577e4667`) and C-REM-4 (REM #351, merged as `48d60acd`) merged upstream, the others not started. Each change is made in its own repository under that repository's instructions (`AGENTS.md`), with its own review and fixtures. Nothing here is edited from this repository.

## RCH

| ID | Change | Evidence required |
|---|---|---|
| C-RCH-1 | Carry the optional `uas` object through REM telemetry forwarding. `rem_telemetry_command_fields` (`crates/r3akt-rch-server/src/lib.rs:12522` at `c2bf78a`) copies a fixed list (`uid`, `mission_uid`, `callsign`, `lat`, `lon`, `alt`, `speed`, `course`, `accuracy`, `battery`, `notes`, `source_identity`) and silently drops anything else (gap G-04). | Fixture: telemetry with `uas` forwarded intact; telemetry without `uas` byte-identical to today. |
| C-RCH-2 | Accept, validate and store `uas` on the receive and storage paths using the shared `r3akt-map-core` types (G-01), within existing payload bounds. | Round-trip fixtures; oversized/invalid `uas` rejected without losing the standard telemetry. |
| C-RCH-3 | Map UAS events and video references through `r3akt-profile-rch` (G-02); resolve playback through current authorization; never store credentials in shared metadata. | Authorized/denied/revoked playback tests; metadata scan for secrets. |
| C-RCH-5 | Picture marker (G-25, [contract](picture-marker.md)): `picture` catalog entry and record field, the field-6 encoder, thumbnail storage and team relay, `mission.marker.picture.upload` (hub only) and `.get` (requester only). | Round-trip fixtures; relay carries field 6; upload never relayed; get answers ok/pending/unavailable/unauthorized. |
| C-RCH-6 | Let every team client stream without a grant, with an operator's revoke per person or device (`mission.video.publish`). | RCH tests: a team phone gets an address; a revoked one is refused and its live video ends. |
| C-RCH-4 | Treat the UAS aircraft as one canonical independent object (R3S origin), never the app identity's own position. | Recipient-side map evidence: one aircraft, correct position, no duplicate. |

## REM

| ID | Change | Evidence required |
|---|---|---|
| C-REM-1 | Keep consuming standard markers/telemetry unchanged when `uas` is present (baseline compatibility, UAS-PRF-008). | Old fixtures still pass; screenshot of an aircraft marker on an unmodified REM build. |
| C-REM-3 | Apply the R3S origin-fix events RCH relays to the marker REM already shows for that object, so it follows the object's position (requested as [REM #341](https://github.com/FreeTAKTeam/reticulum_mobile_emergency_management/issues/341)). REM `0cfa422` drops them and the marker stops at the first delivered relay. | REM screenshots of a relayed object moving; older fixes ignored. |
| C-REM-4 | Draw a `picture` marker's thumbnail as the marker itself with a visible anchor, an explicit fallback when it is missing, a larger preview on selection and an on-demand reduced-image fetch (`mission.marker.picture.get`); other markers unchanged (G-25). | REM screenshots: thumbnail, fallback, preview, pending/unavailable fetch. |
| C-REM-2 | Narrow presentation extension: show aircraft altitude with its datum, heading, and sensor/FOV state from R3S. | REM screenshots from the receiving device. |

Ordering: C-RCH-1 and C-REM-1 before milestone 3 data is published. C-RCH-4 needs no RCH change for milestone 2a: RCH at `c2bf78a` already keeps the aircraft as its own R3S origin when the fix arrives as an origin-fix event. Reaching REM (step 2b) used the shared encoder RCH added for G-15 (`f5822210`) and needed no RCH or REM change; REM shows the object once (appearance only) until C-REM-3.
