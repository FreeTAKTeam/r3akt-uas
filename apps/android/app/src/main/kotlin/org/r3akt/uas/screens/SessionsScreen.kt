package org.r3akt.uas.screens

import android.app.Activity
import android.app.AlertDialog
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import org.r3akt.uas.Contact
import org.r3akt.uas.MediaItem
import org.r3akt.uas.SessionLog
import org.r3akt.uas.SessionRecord
import org.r3akt.uas.Variant
import org.r3akt.uas.hud.Hud
import org.r3akt.uas.hud.HudState
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * Why aircraft media must not be used now, or null: download mode takes the camera and the live view.
 * Without an aircraft (no video) it stays allowed, and the source itself says there is no camera.
 */
internal fun mediaBlocked(state: HudState): String? = when {
    state.airborne == true -> "the aircraft is airborne"
    state.recording == true -> "the camera is recording"
    state.streaming -> "the live stream is running"
    state.airborne == null && state.video -> "the aircraft does not report whether it is airborne"
    else -> null
}

/**
 * Past cockpit sessions from the local session record (UAS-VID-008), newest first; a tap opens
 * one session's events. RECORDINGS lists the aircraft's card on request and copies chosen files
 * to the phone; closing the page gives the camera back to shooting.
 */
class SessionsScreen(private val activity: Activity, close: () -> Unit) : ScreenPage {
    private val frame = PageFrame(activity, Screen.SESSIONS.title, close)
    private val content = LinearLayout(activity).apply {
        orientation = LinearLayout.VERTICAL
        val pad = PageFrame.dp(activity, 16)
        setPadding(pad, 0, pad, pad)
    }
    private val scroll = ScrollView(activity).apply { addView(content) }
    override val view = frame.root.also { frame.body.addView(scroll) }

    private val media = Variant.source.media()
    /** Where downloads go: app-specific external storage, readable over USB, removed with the app. */
    private val mediaDir = File(activity.getExternalFilesDir(null) ?: activity.filesDir, "aircraft-media")

    private val mediaNote = text("", Hud.AMBER).apply { visibility = View.GONE }
    private val mediaFiles = LinearLayout(activity).apply { orientation = LinearLayout.VERTICAL }
    private val listButton = Button(activity).apply {
        text = "LIST AIRCRAFT MEDIA"
        setOnClickListener { listMedia() }
    }
    private var blocked: String? = null
    private var closed = false

    init { showList() }

    override fun update(state: HudState, contacts: List<Contact>?) {
        val why = mediaBlocked(state)
        if (why == blocked) return
        if (blocked == null) {
            media?.close()
            mediaFiles.removeAllViews()
        }
        blocked = why
        listButton.isEnabled = why == null
        mediaNote.text = "Aircraft media is not available: $why."
        mediaNote.visibility = if (why == null) View.GONE else View.VISIBLE
    }

    override fun close() {
        closed = true
        media?.close()
    }

    private fun showList() {
        content.removeAllViews()
        content.addView(title("SESSIONS"))
        content.addView(text("Reading…", Hud.DIM))
        SessionLog.read(activity) { records -> activity.runOnUiThread { showSessions(records) } }
    }

    private fun showSessions(records: List<Pair<File, SessionRecord>>) {
        content.removeAllViews()
        content.addView(title("SESSIONS"))
        content.addView(text("Kept on this device only: the newest ${SessionLog.MAX_SESSIONS} sessions, " +
            "${SessionLog.MAX_BYTES / 1024} KiB each, track fix every ${SessionLog.FIX_INTERVAL_MS / 1000} s in flight.", Hud.DIM))
        if (records.isEmpty()) content.addView(text("No sessions recorded.", Hud.WHITE))
        for ((file, r) in records) {
            val current = file.name == SessionLog.currentFile
            content.addView(LinearLayout(activity).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(0, PageFrame.dp(activity, 8), 0, PageFrame.dp(activity, 8))
                addView(text(summary(r, current), Hud.WHITE).apply {
                    contentDescription = "Open session events"
                    setOnClickListener { showEvents(r) }
                }, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
                if (!current) addView(Button(activity).apply {
                    text = "DELETE"
                    setOnClickListener { confirmDelete(file, r) }
                })
            })
        }
        content.addView(title("RECORDINGS"))
        if (media == null) {
            content.addView(text("This build has no aircraft media. No recordings are kept by this app.", Hud.AMBER))
            return
        }
        content.addView(text("Photos and video stay on the aircraft's card until you download them here, " +
            "on the ground with nothing recording or streaming. Saved to $mediaDir", Hud.DIM))
        content.addView(mediaNote)
        content.addView(listButton)
        content.addView(mediaFiles)
    }

    private fun listMedia() {
        val box = mediaFiles
        box.removeAllViews()
        box.addView(text("Reading the aircraft's card…", Hud.DIM))
        media?.list { files, error -> activity.runOnUiThread {
            box.removeAllViews()
            // A listing still entering download mode when it was closed ends here, in download mode: leave it again.
            if (closed || blocked != null) return@runOnUiThread media.close()
            when {
                files == null -> box.addView(text("Not listed: ${error ?: "no reason reported"}", Hud.AMBER))
                files.isEmpty() -> box.addView(text("The card holds no files.", Hud.WHITE))
                else -> files.forEach { box.addView(mediaRow(it)) }
            }
        } }
    }

    private fun mediaRow(m: MediaItem): View {
        val kept = File(mediaDir, m.name)
        val label = text(mediaSummary(m) + if (kept.isFile) "\non this phone" else "", Hud.WHITE)
        return LinearLayout(activity).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, PageFrame.dp(activity, 4), 0, PageFrame.dp(activity, 4))
            addView(label, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            addView(Button(activity).apply {
                text = "DOWNLOAD"
                setOnClickListener { button ->
                    button.isEnabled = false
                    media?.download(m.name, mediaDir,
                        onProgress = { done, total -> activity.runOnUiThread {
                            label.text = mediaSummary(m) + "\ndownloading " + if (total > 0) "${done * 100 / total}%" else "${done / 1024} KiB"
                        } },
                        onDone = { file, error -> activity.runOnUiThread {
                            button.isEnabled = true
                            label.text = mediaSummary(m) + "\n" + (file?.let { "saved: ${it.path}" } ?: "not downloaded: ${error ?: "no reason reported"}")
                            label.setTextColor(if (file != null) Hud.WHITE else Hud.AMBER)
                        } })
                }
            })
        }
    }

    private fun mediaSummary(m: MediaItem): String {
        val kind = when (m.video) { true -> "video"; false -> "photo"; null -> "type unknown" }
        val size = m.sizeBytes?.let { "%.1f MB".format(Locale.ROOT, it / 1_000_000.0) } ?: "size unknown"
        val length = m.durationS?.let { " · ${duration((it * 1000).toLong())}" }.orEmpty()
        return "${m.name} · $kind · $size$length\n${m.created ?: "date not reported"}"
    }

    private fun summary(r: SessionRecord, current: Boolean): String {
        val sim = when (r.simulated) { true -> " · SIMULATED"; false -> ""; null -> " · simulated unknown" }
        val duration = when {
            current -> "in progress"
            r.endMs != null -> duration(r.endMs - r.startMs)
            else -> "≥ ${duration(r.lastMs - r.startMs)} (no end record)"
        }
        val alt = r.maxTakeoffAltM?.let { "%.0f m".format(Locale.ROOT, it) } ?: "unknown"
        return "${time(r.startMs)} · $duration\n${r.variant}$sim\n" +
            "flights ${r.flights} · max alt above take-off $alt · actions ${r.actions}, rejected ${r.rejections}" +
            if (r.truncated) "\nrecord full: later events not recorded" else ""
    }

    private fun showEvents(r: SessionRecord) {
        content.removeAllViews()
        content.addView(TextView(activity).apply {
            text = "‹ SESSIONS"
            typeface = frame.label
            textSize = 16f
            setTextColor(Hud.GREEN)
            setPadding(0, PageFrame.dp(activity, 8), 0, PageFrame.dp(activity, 8))
            setOnClickListener { showList() }
        })
        content.addView(text(summary(r, false) + "\nsession ${r.id}", Hud.WHITE))
        content.addView(text(r.events.joinToString("\n") { "+${duration(it.timeMs - r.startMs).padEnd(8)} #${it.seq}  ${it.text}" }, Hud.WHITE)
            .apply { setTextIsSelectable(true) })
        scroll.scrollTo(0, 0)
    }

    private fun confirmDelete(file: File, r: SessionRecord) {
        AlertDialog.Builder(activity)
            .setMessage("Delete the session of ${time(r.startMs)}? It cannot be recovered.")
            .setPositiveButton("DELETE") { _, _ -> SessionLog.delete(file) { activity.runOnUiThread { showList() } } }
            .setNegativeButton("CANCEL", null)
            .show()
    }

    private fun title(s: String) = TextView(activity).apply {
        text = s
        typeface = frame.label
        textSize = 16f
        letterSpacing = 0.1f
        setTextColor(Hud.GREEN)
        setPadding(0, PageFrame.dp(activity, 16), 0, PageFrame.dp(activity, 4))
    }

    private fun text(s: String, color: Int) = TextView(activity).apply {
        text = s
        typeface = frame.mono
        textSize = 13f
        setTextColor(color)
    }

    private fun time(ms: Long) = SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.ROOT).format(Date(ms))

    private fun duration(ms: Long): String {
        val s = (ms / 1000).coerceAtLeast(0)
        return if (s >= 3600) "%dh%02dm%02ds".format(Locale.ROOT, s / 3600, s / 60 % 60, s % 60) else "%dm%02ds".format(Locale.ROOT, s / 60, s % 60)
    }
}
