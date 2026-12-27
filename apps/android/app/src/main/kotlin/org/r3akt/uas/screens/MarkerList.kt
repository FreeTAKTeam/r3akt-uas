package org.r3akt.uas.screens

import android.app.Activity
import android.app.AlertDialog
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import org.r3akt.uas.MarkerOps
import org.r3akt.uas.hud.Hud
import java.util.Locale

/**
 * The app's own operator markers with MOVE HERE, DELETE and RESEND LAST FIX: one list for the
 * MESH's MARKERS panel and the OBSERVATIONS page, re-read every second while on screen. Every [MarkerOps] call runs on its worker.
 * It shows the last change made here or received and how many are still stored; never the hub's state.
 */
class MarkerList(private val activity: Activity, private val ops: MarkerOps) {
    private val header = TextView(activity).apply { setTextColor(Hud.WHITE) }
    private val rows = LinearLayout(activity).apply { orientation = LinearLayout.VERTICAL }
    val view: View = LinearLayout(activity).apply {
        orientation = LinearLayout.VERTICAL
        addView(header)
        addView(rows)
        addView(Button(activity).apply {
            text = "RESEND LAST FIX"
            setOnClickListener { ops.worker.execute { ops.resendLastFix() } }
        })
    }

    private var shown: Any? = null
    private val poll: Runnable = Runnable { refresh() }

    init {
        view.addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
            override fun onViewAttachedToWindow(v: View) { refresh() }
            override fun onViewDetachedFromWindow(v: View) { v.removeCallbacks(poll) }
        })
    }

    fun refresh(): Unit = ops.worker.execute {
        val markers = runCatching { ops.list() }.getOrNull()
        val pending = runCatching { ops.pending() }.getOrDefault("?")
        val publishing = ops.publishing
        activity.runOnUiThread {
            // Rebuilt only on a change, so a tap or the scroll position is not lost every second.
            val now = Triple(markers, pending, publishing)
            if (now != shown) show(markers, pending, publishing)
            shown = now
            view.removeCallbacks(poll)
            if (view.isAttachedToWindow) view.postDelayed(poll, 1000)
        }
    }

    private fun show(markers: List<MarkerOps.Marker>?, pending: String, publishing: Boolean) {
        // Stored is not sent: the outbox may still hold the latest change (UAS-PRD-010).
        header.text = (if (publishing) "" else "Publishing is off: open MESH, tap START PUBLISH.\n") +
            "This app's markers (last change made here or received from others)\n$pending change(s) stored, waiting for the hub"
        rows.removeAllViews()
        if (markers.isNullOrEmpty()) rows.addView(TextView(activity).apply {
            text = if (markers == null) "The marker list could not be read" else "none"
            setTextColor(if (markers == null) Hud.AMBER else Hud.DIM)
        })
        for (m in markers.orEmpty()) {
            rows.addView(LinearLayout(activity).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                addView(View(activity).apply {
                    setBackgroundColor(ContactSymbol.color(m.symbol))
                    contentDescription = m.symbol
                }, LinearLayout.LayoutParams(24, 24).apply { marginEnd = 16 })
                addView(TextView(activity).apply {
                    setTextColor(if (m.stale) Hud.DIM else Hud.WHITE)
                    text = "${m.name} · ${m.symbol}${if (m.stale) " · STALE, OFF THE MAP" else ""}\n%.5f, %.5f".format(Locale.ROOT, m.lat, m.lon) + (m.notes?.let { "\n$it" } ?: "")
                }, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
                addView(Button(activity).apply {
                    text = "MOVE HERE"
                    setOnClickListener {
                        AlertDialog.Builder(activity)
                            .setMessage("Move ${m.name} to the aircraft's position? The move is sent to the hub.")
                            .setPositiveButton("MOVE HERE") { _, _ -> run("moved") { ops.moveHere(m.id) } }
                            .setNegativeButton("CANCEL", null)
                            .show()
                    }
                })
                addView(Button(activity).apply {
                    text = "DELETE"
                    setOnClickListener {
                        AlertDialog.Builder(activity)
                            .setMessage("Delete ${m.name}? The deletion is sent to the hub.")
                            .setPositiveButton("DELETE") { _, _ -> run("deleted") { ops.delete(m.id); m.name } }
                            .setNegativeButton("CANCEL", null)
                            .show()
                    }
                })
            })
        }
    }

    /** Runs one marker call on the worker and reports its outcome. */
    private fun run(done: String, call: () -> String) = ops.worker.execute {
        val message = runCatching { "${call()} $done (stored for the hub)" }
            .getOrElse { "Not done: ${it.message?.removePrefix("reason=") ?: it}" }
        activity.runOnUiThread { Toast.makeText(activity, message, Toast.LENGTH_LONG).show() }
        refresh()
    }
}
