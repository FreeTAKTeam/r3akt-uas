package org.r3akt.uas

import android.app.Application
import android.content.Context
import android.view.View
import org.r3akt.uas.hud.FlightAction
import org.r3akt.uas.hud.HudState

/** The variant-specific aircraft source. Each flavor provides `Variant`. */
interface AircraftSource {
    val name: String

    /** Cockpit refresh period. */
    val periodMs: Long get() = 1000

    /** Called from Application.attachBaseContext. */
    fun install(app: Application) {}

    /** Called once from the cockpit activity; a source that connects to hardware starts here. */
    fun start(context: Context) {}

    /** A human-readable status report, shown from the cockpit's MESH button. */
    fun describe(): String

    /** Cockpit state for update `seq` (polled every [periodMs]). Unknown values stay null. */
    fun cockpit(seq: UInt): HudState

    /** Runs a local flight action now; `onResult(null)` = accepted, otherwise the error text. May call back on any thread. */
    fun perform(action: FlightAction, onResult: (String?) -> Unit) = onResult("Not available")

    /** Streams the live video to [url], which may hold a key: never log it. [onResult] as in [perform]. */
    fun startStream(url: String, onResult: (String?) -> Unit) = onResult("Not available")

    /** An extra button in the session log as (label, action on the cockpit activity), or null for none. */
    fun logAction(): Pair<String, (android.app.Activity) -> Unit>? = null

    /** What a tap on the aim cross does, on the cockpit activity and its HUD; null when markers are not offered. */
    fun aimAction(): ((android.app.Activity, org.r3akt.uas.hud.HudView) -> Unit)? = null

    /** Contacts for the radar and the map; empty when this source has none. */
    fun contacts(): List<Contact> = emptyList()

    /** The app's own operator markers (publish builds only); null when this build does not publish. */
    fun markerOps(): MarkerOps? = null

    /** A long-press on an empty radar spot at (range m, true bearing) from the aircraft (D-10 (b)); null when markers are not offered. */
    fun radarPick(): ((android.app.Activity, Double, Double) -> Unit)? = null

    /** Media on the aircraft's card, or null when this source has none. */
    fun media(): AircraftMedia? = null

    /**
     * Takes a picture now for a picture marker (UAS-OBS-005); the source keeps its own original.
     * [onDone] runs on the main thread with the frame to crop, or null and the reason. With a frame
     * the text, if any, is a warning (for example: the card photo failed).
     */
    fun capturePicture(onDone: (android.graphics.Bitmap?, String?) -> Unit) = onDone(null, "Pictures are not available from this source")

    /** Live video surface to place behind the HUD, or null. */
    fun videoView(context: Context): View? = null

    /** Connection/setup checklist rows this source reports; what it cannot report stays [SetupState.UNKNOWN]. */
    fun setupItems(): List<SetupItem> = emptyList()

    /** Read-only build configuration as (name, value) for the settings page; never a credential. */
    fun configItems(): List<Pair<String, String>> = emptyList()
}
