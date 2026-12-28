# Android packaging

Release signing reads Gradle properties outside the repository (`~/.gradle/gradle.properties`), never from it; without them the release APK is unsigned:

| Property | Meaning |
|---|---|
| `r3aktReleaseStoreFile` | path to the release keystore |
| `r3aktReleaseStorePassword`, `r3aktReleaseKeyAlias`, `r3aktReleaseKeyPassword` | keystore secrets |

`r3akt-uas.example.properties` shows the planned runtime settings; it contains no credentials.

## Native libraries

`sim` and `simNet` carry arm64-v8a and x86_64 (emulator); `dji4` and `dji4Net` carry arm64-v8a only, because DJI SDK 4.18 has no x86_64 libraries. A Gradle call that requests only DJI variants also skips building the x86_64 Rust library.

## Minified release (`-Pr3aktMinify=true`)

Off by default. It shrinks the release DEX with R8 and `apps/android/app/proguard-rules.pro`; names are kept and resources are not shrunk. DJI SDK 4 loads packed code that R8 cannot see, so a minified build is implemented but unproven until registration, video and flight actions have been tested on an aircraft:

```bash
./gradlew -Pr3aktPublish=true -Pr3aktMinify=true :app:assembleDji4NetRelease
```

## DJI app key

The `dji4` variant registers with DJI only when it is built with an app key issued by the DJI developer site for package `org.r3akt.uas`. Put it in `~/.gradle/gradle.properties`, never in this repository:

```properties
djiApiKey=<key from developer.dji.com>
```

The first registration needs network access once. Without a key the cockpit shows `NO DJI KEY` and nothing connects.

## RCH publish test builds (`simNet`, `dji4Net`)

The `simNet` variant publishes the simulator to an RCH hub; `dji4Net` publishes a real DJI aircraft (D-18). They are built only with `-Pr3aktPublish=true`, and that build then contains no `sim` or `dji4` variant. CI builds them without a key or hub settings, only to check that they compile. The hub address, hub destination and optional team UID are entered on SETTINGS → HUB and kept in the app's private storage. **Release builds carry no hub settings**; debug builds take defaults from Gradle properties outside the repository:

```bash
./gradlew -Pr3aktPublish=true -Pr3aktHubAddress=<host>:4242 -Pr3aktHubDestination=<hub lxmf.delivery hash> [-Pr3aktTeamUid=<RCH canonical team UID>] :app:assembleSimNetDebug   # or :app:assembleDji4NetDebug, which also needs djiApiKey
```

For REM's default "R3AKT Server", with team BLUE (its address, destination and the BLUE UID are not kept in this repository):

```bash
./gradlew -Pr3aktPublish=true -Pr3aktHubAddress=<hub-address> -Pr3aktHubDestination=<hub-destination> -Pr3aktTeamUid=<team-blue-uid> :app:assembleDji4NetDebug
```

Publishing starts from MESH → START PUBLISH (the menu button was called LOG before 15 November 2026) stops when the cockpit screen pauses, but not when DJI's controller screen opens, and starts again by itself when the cockpit returns (D-16). Each variant keeps its own identity and store, so the DJI aircraft is a separate object from the simulator on the same phone. `dji4Net` sends a fix only with DJI GPS signal level 3 or better, and without accuracy. Its altitude is take-off-relative, so it travels as an unknown datum. DJI SDK 4 reports no position accuracy, so a marker at the aim cross uses assumed error bounds and flat ground at take-off height (D-15 (b)). The hub operator must grant `mission.content.write` to the app destination hash shown in the log before fixes are applied. With a team, the operator also adds that destination hash, and each REM client's destination hash, as members of the team (create the team by its canonical UID); the hub then relays the aircraft to those REM clients.
