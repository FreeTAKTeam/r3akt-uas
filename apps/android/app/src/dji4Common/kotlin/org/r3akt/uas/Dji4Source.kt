package org.r3akt.uas

import android.app.Application
import android.content.Context
import android.view.View
import org.r3akt.uas.bridge.AltitudeReference
import org.r3akt.uas.bridge.TelemetrySample
import org.r3akt.uas.bridge.CameraPose
import org.r3akt.uas.bridge.djiCameraPose
import org.r3akt.uas.bridge.djiSample
import org.r3akt.uas.dji4.Dji4Action
import org.r3akt.uas.dji4.Dji4CameraMode
import org.r3akt.uas.dji4.Dji4Link
import org.r3akt.uas.dji4.Dji4Loader
import org.r3akt.uas.dji4.Dji4Sdk
import org.r3akt.uas.dji4.Dji4State
import org.r3akt.uas.dji4.Dji4VideoView
import org.r3akt.uas.hud.CameraMode
import org.r3akt.uas.hud.FlightAction
import org.r3akt.uas.hud.HudState
import java.lang.ref.WeakReference

/** A real aircraft through DJI SDK 4. Flight actions go straight to the SDK and nowhere else. */
object Dji4Source : AircraftSource {
    override val name = "DJI SDK 4"
    override val periodMs = 100L // DJI reports flight state at 10 Hz.

    // The loader only: touching Dji4Sdk here, before the DJI classes exist, breaks its callbacks.
    override fun install(app: Application) = Dji4Loader.install(app)

    private var appContext: Context? = null

    override fun start(context: Context) {
        appContext = context.applicationContext
        Dji4Sdk.start(context)
    }

    override fun startStream(url: String, onResult: (String?) -> Unit) {
        val q = appContext?.let(Prefs::streamQuality) ?: StreamQuality.LOW
        Dji4Sdk.startStream(url, q.width, q.height, q.kbps, onResult)
    }

    override fun describe() = Dji4Sdk.describe()

    override fun media() = object : AircraftMedia {
        override fun list(onResult: (List<MediaItem>?, String?) -> Unit) = Dji4Sdk.listMedia { files, error ->
            onResult(files?.map { MediaItem(it.name, it.sizeBytes, it.created, it.durationS, it.video) }, error)
        }
        override fun download(name: String, dir: java.io.File, onProgress: (Long, Long) -> Unit, onDone: (java.io.File?, String?) -> Unit) =
            Dji4Sdk.downloadMedia(name, dir, onProgress, onDone)
        override fun close() = Dji4Sdk.closeMedia()
    }

    // Weak: this object outlives the activity the view belongs to.
    private var video: WeakReference<Dji4VideoView>? = null

    override fun videoView(context: Context): View = Dji4VideoView(context).also { video = WeakReference(it) }

    // The original goes to the aircraft's card; the crops come from the live frame, because reading
    // the card needs media-download mode, which stops the live view in flight (issue #19: video keeps priority).
    // shortcut: the frame is the preview's resolution (often below 1600 × 1200); read the card's photo after landing if more is needed.
    override fun capturePicture(onDone: (android.graphics.Bitmap?, String?) -> Unit) {
        val frame = video?.get()?.takeIf { it.isAvailable }?.bitmap ?: return onDone(null, "No live video frame")
        val main = android.os.Handler(android.os.Looper.getMainLooper())
        if (Dji4Sdk.state().cameraMode != Dji4CameraMode.PHOTO) return onDone(frame, "Camera not in photo mode: no photo on the card")
        Dji4Sdk.perform(Dji4Action.PHOTO) { error -> main.post { onDone(frame, error?.let { "No photo on the card: $it" }) } }
    }

    override fun perform(action: FlightAction, onResult: (String?) -> Unit) = when (action) {
        FlightAction.STREAM_START -> appContext?.let(Prefs::streamUrl)?.let { startStream(it, onResult) }
            ?: onResult("No video server set: SETTINGS → VIDEO SERVER")
        FlightAction.STREAM_STOP -> Dji4Sdk.stopStream(onResult)
        FlightAction.ANNOUNCE -> onResult("Announcing needs a publish build")
        else -> flight(action, onResult)
    }

    private fun flight(action: FlightAction, onResult: (String?) -> Unit) = Dji4Sdk.perform(
        when (action) {
            FlightAction.TAKEOFF -> Dji4Action.TAKEOFF
            FlightAction.LAND -> Dji4Action.LAND
            FlightAction.RTH -> Dji4Action.RTH
            FlightAction.STOP_RTH -> Dji4Action.STOP_RTH
            FlightAction.PHOTO -> Dji4Action.PHOTO
            FlightAction.RECORD_START -> Dji4Action.RECORD_START
            FlightAction.RECORD_STOP -> Dji4Action.RECORD_STOP
            FlightAction.PHOTO_MODE -> Dji4Action.PHOTO_MODE
            FlightAction.VIDEO_MODE -> Dji4Action.VIDEO_MODE
            FlightAction.GIMBAL_DOWN -> Dji4Action.GIMBAL_DOWN
            FlightAction.GIMBAL_LEVEL -> Dji4Action.GIMBAL_LEVEL
            FlightAction.STREAM_START, FlightAction.STREAM_STOP, FlightAction.ANNOUNCE -> error("not a flight action")
        },
        onResult,
    )

    /** The state [cockpit] just showed, for the [fix] of the same tick; taken once, so never from an earlier one. */
    private var tickState: Dji4State? = null

    override fun cockpit(seq: UInt): HudState {
        tickState = null
        val d = Dji4Sdk.state()
        tickState = d
        val connected = d.link == Dji4Link.CONNECTED
        val pose = d.pose
        return HudState(
            status = when {
                d.link == Dji4Link.NO_KEY -> "NO DJI KEY"
                d.link == Dji4Link.REGISTERING -> "REGISTERING"
                d.link == Dji4Link.REGISTRATION_FAILED -> "REGISTRATION FAILED"
                !connected -> "NO AIRCRAFT"
                d.landing -> "LANDING"
                d.goingHome -> "RETURNING HOME"
                d.flying == true -> "IN FLIGHT"
                d.motorsOn == true -> "MOTORS ON"
                d.flying == false -> "ON GROUND"
                else -> "CONNECTED"
            },
            simulated = d.simulated == true,
            airborne = d.flying,
            rthActive = d.goingHome,
            flightMode = d.flightMode,
            headingDeg = pose?.headingDeg,
            groundSpeedMps = pose?.groundSpeedMps,
            verticalSpeedMps = pose?.verticalSpeedMps,
            altitudeM = pose?.altitudeM,
            altitudeReference = pose?.altitudeReference ?: AltitudeReference.UNKNOWN,
            latitudeDeg = pose?.latitudeDeg,
            longitudeDeg = pose?.longitudeDeg,
            homeDistanceM = d.homeDistanceM,
            batteryPercent = d.batteryPercent,
            gpsSatellites = d.satellites,
            gimbalPitchDeg = d.gimbalPitchDeg,
            flightTimeS = d.flightTimeS,
            video = connected,
            cameraMode = when (d.cameraMode) {
                Dji4CameraMode.PHOTO -> CameraMode.PHOTO
                Dji4CameraMode.VIDEO -> CameraMode.VIDEO
                null -> null
            },
            recording = d.recording,
            recordingTimeS = d.recordingTimeS,
            linkPercent = d.linkPercent,
            streaming = d.streaming,
            // UAS-FLT-002: an action is offered only while the aircraft reports a state that allows it.
            actions = buildSet {
                if (d.flying == false) add(FlightAction.TAKEOFF)
                if (d.flying == true) add(FlightAction.LAND)
                if (d.flying == true && !d.goingHome && d.homeDistanceM != null) add(FlightAction.RTH)
                if (d.goingHome) add(FlightAction.STOP_RTH)
                // Camera actions follow the reported mode; while it is unknown none is offered.
                if (connected && d.hasCamera && d.recording == false) when (d.cameraMode) {
                    Dji4CameraMode.PHOTO -> { add(FlightAction.PHOTO); add(FlightAction.VIDEO_MODE) }
                    Dji4CameraMode.VIDEO -> { add(FlightAction.RECORD_START); add(FlightAction.PHOTO_MODE) }
                    null -> {}
                }
                if (connected && d.recording == true) add(FlightAction.RECORD_STOP)
                if (connected && !d.streaming) add(FlightAction.STREAM_START)
                if (d.streaming) add(FlightAction.STREAM_STOP)
                if (connected && d.hasGimbal && d.gimbalPitchDeg != null) { add(FlightAction.GIMBAL_DOWN); add(FlightAction.GIMBAL_LEVEL) }
            },
        )
    }

    override fun setupItems(): List<SetupItem> {
        val d = Dji4Sdk.state()
        val registered = d.link == Dji4Link.NO_AIRCRAFT || d.link == Dji4Link.CONNECTED
        val connected = d.link == Dji4Link.CONNECTED
        val needsRegistration = SetupItem("", SetupState.WAITING, "Needs DJI registration first")
        return listOf(
            when {
                !Dji4Sdk.started -> SetupItem("DJI SDK key", SetupState.WAITING, "Not checked yet: the SDK starts after the INTERNET permission answer")
                d.link == Dji4Link.NO_KEY -> SetupItem("DJI SDK key", SetupState.PROBLEM, "No djiApiKey in this build; the SDK is not registered and nothing connects")
                else -> SetupItem("DJI SDK key", SetupState.OK, "Present in this build (not shown)")
            },
            when (d.link) {
                Dji4Link.NO_KEY -> SetupItem("DJI registration", SetupState.WAITING, "Not attempted without a key")
                Dji4Link.REGISTERING -> SetupItem("DJI registration", SetupState.WAITING, "Registering with DJI…")
                Dji4Link.REGISTRATION_FAILED -> SetupItem("DJI registration", SetupState.PROBLEM, "DJI: ${d.error ?: "no error reported"}")
                else -> SetupItem("DJI registration", SetupState.OK, "Registered, DJI SDK ${Dji4Sdk.sdkVersion() ?: "version not reported"}")
            },
            when (Dji4Sdk.remoteControllerConnected()) {
                true -> SetupItem("Remote controller", SetupState.OK, "Connected (reported by the SDK)")
                false -> SetupItem("Remote controller", SetupState.WAITING, "Not connected (reported by the SDK)")
                null -> if (registered) SetupItem("Remote controller", SetupState.UNKNOWN, "Not reported: no DJI product on USB")
                else needsRegistration.copy(item = "Remote controller")
            },
            when {
                connected -> SetupItem("Aircraft", SetupState.OK, "Connected: ${d.model ?: "model not reported"}")
                registered -> SetupItem("Aircraft", SetupState.WAITING, "No aircraft connected")
                else -> needsRegistration.copy(item = "Aircraft")
            },
            Dji4Sdk.firmware()?.let { SetupItem("Firmware", SetupState.OK, it) }
                ?: SetupItem("Firmware", SetupState.UNKNOWN, if (connected) "Not reported by the SDK" else "No aircraft connected"),
            // The decoder's health is in the MESH report; reading it here would reset its rate counters.
            if (connected) SetupItem("Video", SetupState.UNKNOWN, "Primary feed opened behind the HUD; feed rate and decoder state: MESH")
            else SetupItem("Video", SetupState.WAITING, "No aircraft connected, no video"),
        )
    }

    override fun configItems() = listOf(
        "DJI SDK key" to when {
            !Dji4Sdk.started -> "not checked yet"
            Dji4Sdk.state().link == Dji4Link.NO_KEY -> "not configured"
            else -> "configured (not shown)"
        },
    )

    /** The DJI state of this tick as a publishable fix, or `null`: the rules are Rust's `dji_sample`.
     *  Main thread, right after [cockpit].
     *  None while DJI's simulator runs or may run: `dji_sample` can only mark a fix real. */
    fun fix(): Pair<TelemetrySample, () -> CameraPose?>? {
        val d = tickState ?: Dji4Sdk.state()
        tickState = null
        if (d.simulated != false) return null
        val pose = d.pose ?: return null
        val at = d.receivedAtMs ?: return null
        val fix = djiSample(
            pose,
            d.gpsLevel?.toUByte(),
            d.batteryPercent?.toDouble(),
            at.toULong(),
            System.currentTimeMillis().toULong(),
        ) ?: return null
        // Where the camera aimed at this fix, or `null` without heading or gimbal angles: the rules are Rust's `dji_camera_pose`.
        return fix to { djiCameraPose(fix, pose.headingDeg, d.gimbalYawRelativeDeg, d.gimbalPitchDeg) }
    }
}
