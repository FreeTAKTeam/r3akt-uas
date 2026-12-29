# R3AKT UAS: user guide

How to set up and use the app, for version 0.2.2. It is an alpha: read [what is not proven yet](#what-is-not-proven-yet) before you fly.

You fly with the DJI remote controller. The app adds a cockpit on the phone, take-off, landing and return home from the screen, markers shared with your team, and live video to a server. Nothing received over the network can command the aircraft.

![The cockpit on a Pixel 7, with the menu open and no aircraft connected](images/cockpit.png)

## What you need

- **App:** an APK from the [releases page](https://github.com/FreeTAKTeam/r3akt-uas/releases).
  - `dji4Net` flies a real DJI aircraft and shares with a hub.
  - `simNet` flies a simulated aircraft and shares with a hub. Use it to learn the app. Everything it shows is marked SIMULATED.
- **Phone:** Android 8 or later. `dji4Net` needs a 64-bit ARM phone.
- **Aircraft:** one from the [supported aircraft](#supported-aircraft) list. Only the Mavic Air 2 with its standard remote controller has flown with this app.
- **Hub:** a Reticulum Community Hub (RCH), for sharing positions, markers and video. You can fly without one.

Both APKs use the same app name, so installing one replaces the other. Updating keeps your settings and the app's identity; uninstalling deletes them.

## First start

1. Open the app and allow the permissions it asks for. The first start of `dji4Net` needs the internet, to register with DJI.
2. Connect the phone to the remote controller by USB, then switch on the controller and the aircraft.
3. Check the status at the top left. It goes from `REGISTERING` to `NO AIRCRAFT`, then `ON GROUND` when the aircraft is connected.
4. If it stays on something else, open **MENU → SETUP**. It lists every permission and connection, and what is missing.

## Connect to a hub

Do this once per phone.

1. Get three values from the hub operator: its address (`host:port`), its destination (32 characters) and your team UID (32 characters).
2. Tap **•••** at the top right, enter them under **HUB**, and tap **SAVE**.
3. Go back, tap **MENU → MESH**, then **START PUBLISH**.
4. Open **•••** again and read **App identity (destination hash)** near the bottom. You can select and copy it.
5. Send it to the hub operator. They must give it the `mission.content.write` right **and add it to the team**. Without this the hub may drop your markers without telling you.

**MESH** at the top of the cockpit shows the link to the hub:

| MESH | Meaning |
|---|---|
| `OFF` | Not publishing |
| `DOWN` | Publishing, but the hub is not connected |
| `ON` | Connected to the hub |

Tap START PUBLISH each time you start the app. Publishing stops while the app is in the background and starts again when you return to the cockpit.

`SENT` means the app handed the message over. It does not mean the hub accepted it. If the hub refuses something, the reason appears in **MENU → MESH**.

## The cockpit

| Where | What it shows |
|---|---|
| Top left | Aircraft status, `SIMULATED` if so, and DJI's flight mode |
| Top right | Satellites, hub link, video stream, controller link and battery. Link and battery turn amber at 30% |
| Top centre | Aircraft heading |
| Left scale | Ground speed; vertical speed below it |
| Right scales | Altitude, with its reference, and camera angle |
| Bottom left | Small radar; tap it to open the full one |
| Bottom | Distance to home, position and flight time |

- A dash (`—`) means the aircraft does not report the value. The app never guesses.
- `TKOF REL` means the altitude is measured from the take-off point. It is not height above the ground below you.

## Fly

Tap **FLIGHT**, then an action. A greyed-out button means the aircraft is not in a state that allows it.

| Button | What happens |
|---|---|
| **TAKEOFF** | Climbs to 1.2 m and hovers |
| **LAND** | Lands where it is. Check that the area below is clear |
| **RTH** | Flies back to the home point and lands. Needs a recorded home point |
| **STOP RTH** | Stops the return at once, with no confirmation |

The first three ask you to **slide to confirm**. A second finger on the slider or **CANCEL** stops it.

The app sends each action once. If DJI refuses it, a red message says why, and the app does not try again. Keep the remote controller in your hands: its sticks and its own buttons always work without the app.

## Camera

- **Photo or video:** tap the camera icon on the right to switch.
- **Shutter:** the round button takes a photo, or starts and stops a recording. `REC` and the time show while it records.
- **Camera angle:** tap the `GMBL` scale to point the camera straight down; tap again to level it.

Photos and recordings are saved on the aircraft's card. To copy them to the phone, land, stop any recording and stream, then open **MENU → HIST → LIST AIRCRAFT MEDIA** and tap **DOWNLOAD**.

## Place a marker

Markers need publishing on and a current aircraft position (at most 5 seconds old).

**Where the camera looks**

1. Put the cross in the middle of the screen on the target, and tap it.
2. Check **NAME**. The app suggests Alpha-1, Alpha-2 and so on.
3. Check **AFFILIATION**: friendly, hostile, neutral or unknown. **It starts on HOSTILE**, then keeps your last choice.
4. Tap **PLACE MARKER**. The position is read at that moment, so keep the cross on the target.

The app calculates this point as if the ground were flat at take-off height. On hills or slopes it will be wrong. The camera must point at least 5° below the horizon, and the target must be within 2 km.

**With a picture:** choose **PICTURE** under AFFILIATION. The app takes a picture and shares it with the marker.

**From the radar:** open the radar and long-press an empty spot.

"Stored for the hub" means the marker is saved on the phone. If the hub is not reachable, it is sent when the link returns.

## Change or delete a marker

Open **MENU → OBS**, or **MENU → MESH → MARKERS**. The list shows the markers this app placed.

- **MOVE HERE** moves the marker to the **aircraft's** position, not to where the camera looks.
- **DELETE** removes it for everyone.
- `STALE, OFF THE MAP` means nobody changed the marker within its lifetime, one day unless the hub sets another. It leaves the radar and map but stays in this list.

Anyone on the team can also move, rename or delete your markers. The newest change wins.

## Radar and map

**Radar** (**MENU → RADAR**) shows contacts around the aircraft.

- The aircraft's nose points up. Without a heading, north is up and the screen says so.
- Choose a range: 500 m, 1 km, 2 km or 5 km. The app remembers it.
- Tap a contact for its distance, true bearing, source and age.
- At most the 50 nearest contacts are shown. Dimmed contacts with a dashed ring have a position more than 2 minutes old, or of unknown age.

**Map** (**MENU → MAP**) shows the aircraft, its track and the contacts, with north up. It has no background map yet. Drag to move it, pinch or use **+** and **−** to zoom, and tap **CENTRE** to follow the aircraft again.

Neither uses the phone's own position.

## Stream live video

With `dji4Net` and an aircraft connected:

1. Start publishing, with a team set.
2. Tap **MENU → STREAM**. The hub gives the app its video address. `STRM LIVE` shows when it works.
3. Tap **STOP** in the same place to end it.

The hub must be set up for video, and recent enough to give addresses. Your team watches the stream through the hub, not in this app.

Choose the quality under **••• → VIDEO SERVER**. It sets how much mobile data you use:

| Quality | Size | Data per hour |
|---|---|---|
| LOW (default) | 480x360 | about 135 MB |
| MEDIUM | 960x540 | about 360 MB |
| HIGH | 1280x720 | about 900 MB |
| ORIGINAL | the aircraft's own | often several GB |

To use another server, enter its RTMP address in the same place. Leave it empty to use the hub.

## Past flights

**MENU → HIST** lists your sessions: time, flights, highest altitude above take-off, and each action with DJI's answer. The newest 50 are kept, on this phone only. Tap one for details.

## If something goes wrong

| You see | Do this |
|---|---|
| `NO DJI KEY` | This build cannot connect to DJI. Install the APK from the releases page |
| `REGISTRATION FAILED` | Check the internet connection and restart the app. **MENU → SETUP** shows DJI's reason |
| `NO AIRCRAFT` | Check the USB cable, the controller and the aircraft. Close DJI's own app, which may hold the connection |
| `MESH DOWN` | Check the phone's network, and the hub address under **•••** |
| MESH is `ON` but the team sees no markers | Ask the hub operator to check the right and the team membership of your app identity |
| MESH is `ON` but the hub never sees the app | Connect the app to the hub directly. A stock Reticulum 1.6.2 relay between them drops the app's announces |
| `NO MARKER · PUBLISHING OFF` | **MENU → MESH → START PUBLISH** |
| `NOT PLACED: no camera point` | Point the camera further down, or go closer |
| The aircraft is missing on the hub | It is sent only with a good GPS signal, and never while DJI's simulator runs |
| Someone deleted the aircraft on the hub | It comes back when the app reconnects (from 0.2.1): leave the app and return to it |
| STREAM is refused | Read the message. `Hub:` means the hub refused; `DJI:` means the aircraft or the video server did |

**MENU → MESH** has the full technical report. Its text can be copied, which helps when you report a problem. It contains your hub address and position, so remove those before you post it in public.

## Supported aircraft

The app uses DJI SDK 4.18, which recognises these aircraft:

| Family | Models |
|---|---|
| Mavic | Mavic Pro, Mavic Air, **Mavic Air 2** (flown with this app), Mavic Mini, Mavic 2 Pro, Mavic 2 Zoom |
| Mavic 2 Enterprise | Enterprise, Enterprise Dual, Enterprise Advanced |
| Air, Mini, Spark | Air 2S, Mini 2, Mini SE, Spark |
| Phantom 3 | Standard, 4K, SE, Advanced, Professional |
| Phantom 4 | Phantom 4, Advanced, Pro, Pro V2, RTK, Multispectral |
| Inspire | Inspire 1, Inspire 1 Pro, Inspire 1 RAW, Inspire 2 |
| Matrice 100 and 600 | M100, M600, M600 Pro |
| Matrice 200 series | M200, M210, M210 RTK, M200 V2, M210 V2, M210 RTK V2 |
| Matrice 300 and 350 | M300 RTK, M350 RTK |

It also recognises custom aircraft with a DJI A3 or N3 flight controller.

The list is the SDK's own model table (`dji.common.product.Model`). It means the SDK knows the aircraft, not that this app has been tested with it. Camera, gimbal and video support can differ by model, firmware and remote controller, so try a new model on the ground first.

Aircraft missing from the list are not expected to work. That includes the Mini 3, Mini 4 Pro, Mavic 3, Air 3, Matrice 30 and Matrice 4.

## What is not proven yet

Take-off, landing, return home and markers at the aircraft's position have been shown in flight, on one aircraft and phone. These have code but no recorded proof on an aircraft:

- photos, recording and camera angle control in flight, and downloading from the aircraft's card;
- the accuracy of markers placed where the camera looks;
- the video address from the hub, and the qualities above LOW;
- marker changes made in REM.

Object detection is not built. [acceptance.md](specification/acceptance.md) has the full status of every requirement.
