package org.r3akt.uas

import android.app.Activity
import android.app.AlertDialog
import android.widget.ScrollView
import org.r3akt.uas.bridge.markerDelete
import org.r3akt.uas.bridge.markerList
import org.r3akt.uas.bridge.markerMove
import org.r3akt.uas.bridge.publishResendLastFix
import org.r3akt.uas.bridge.publishStatus
import org.r3akt.uas.screens.MarkerList
import java.util.concurrent.Executor

/**
 * The app's own operator markers (test build) through the native bridge; the same operations
 * back the MESH dialog's MARKERS panel and the OBSERVATIONS page. New markers are placed from the aim
 * cross ([AimMarkerPanel]). Every bridge call runs on [worker]: it may wait for the publisher.
 */
class BridgeMarkerOps(
    override val worker: Executor,
    /** Called on [worker] after every change, refused or not: a change that timed out may still be stored. */
    private val onChanged: () -> Unit,
    private val isPublishing: () -> Boolean,
) : MarkerOps {
    override val publishing get() = isPublishing()
    override fun list() = System.currentTimeMillis().let { now ->
        markerList().map { MarkerOps.Marker(it.objectId, it.name, it.symbol, it.lat, it.lon, it.notes, stale = it.staleAtMs <= now) }
    }
    override fun pending() = publishStatus().markersPending.toString()
    override fun moveHere(id: String) = try { markerMove(id).name } finally { onChanged() }
    override fun delete(id: String) = try { markerDelete(id) } finally { onChanged() }
    override fun resendLastFix() = publishResendLastFix()
}

/** The MESH dialog's MARKERS panel: the shared [MarkerList] in a dialog. */
class MarkerPanel(private val activity: Activity, private val ops: MarkerOps) {
    fun show() {
        val list = MarkerList(activity, ops)
        list.view.setPadding(32, 16, 32, 16)
        current?.dismiss()
        current = AlertDialog.Builder(activity)
            .setTitle("Your markers")
            .setView(ScrollView(activity).apply { addView(list.view) })
            .setNegativeButton("CLOSE", null)
            .show()
        owner = activity
    }

    companion object {
        private var current: AlertDialog? = null
        private var owner: Activity? = null

        /** Closes the dialog left open on [activity], when it is destroyed. */
        fun closeCurrent(activity: Activity) {
            if (owner !== activity) return
            current?.dismiss()
            current = null
            owner = null
        }
    }
}
