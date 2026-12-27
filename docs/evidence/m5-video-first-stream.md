# Milestone 5: first video stream to MediaMTX (27 December 2026)

One run on real hardware, for UAS-VID-001 and UAS-PRD-009. The server address, stream name and key are left out on purpose.

## Setup

- App: 0.1.0-alpha.1 on the Pixel 7, connected to the DJI controller. Quality LOW (480x360, 300 kbps) was selected on SETTINGS before the run.
- Server: MediaMTX 1.23.0 on the test hub's machine, RTMP on TCP 1935. RCH 3.0.0-rc.5 decides who may publish.
- Address: registered in RCH by hand and entered on SETTINGS → VIDEO SERVER. After SAVE the page showed it with "(credentials hidden)".

## Result, from the MediaMTX log (UTC)

| Time | Event |
|---|---|
| 13:29:04 | RTMP connection from the phone |
| 13:29:07 | Publishing accepted; stream online with one track, H.264 |
| 13:29:11 | A viewer reads the stream over WebRTC, through RCH's playback |
| 13:31:28 | Stream unpublished, after 2 min 21 s |

The operator reported that everything worked as expected.

## Not shown

- Streaming in flight. The run was planned for the ground; no flight state, aircraft model or screenshot was recorded.
- The received picture size, bitrate, delay and quality, and the qualities MEDIUM, HIGH and ORIGINAL.
- Why the stream ended (operator or drop), and recovery after a network loss.
- HLS and RTSP viewing: both are off on this server.
- A refused wrong key. A keyless attempt at an unregistered stream name was refused as "not configured".
- The address given by the hub on STREAM (`mission.video.publish`), which this version does not have.
