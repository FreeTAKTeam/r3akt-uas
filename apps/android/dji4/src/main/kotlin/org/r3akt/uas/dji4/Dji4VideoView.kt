package org.r3akt.uas.dji4

import android.content.Context
import android.graphics.SurfaceTexture
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.SystemClock
import android.view.TextureView
import dji.sdk.camera.VideoFeeder
import dji.sdk.codec.DJICodecManager

/** Live preview of the aircraft's primary video feed. Create it only while an aircraft is connected. */
class Dji4VideoView(context: Context) : TextureView(context), TextureView.SurfaceTextureListener {
    /** Guarded by [lock]: DJI's video thread must not feed a decoder while it is destroyed. */
    private var codec: DJICodecManager? = null
    private val listener = VideoFeeder.VideoDataListener { data, size ->
        synchronized(lock) {
            codec?.let {
                bytes += size
                packets++
                it.sendDataToDecoder(data, size)
            }
        }
    }

    init {
        surfaceTextureListener = this
    }

    // shortcut: letterboxed to 16:9, so a 4:3 photo-mode feed is stretched; size from the codec's reported video size once tested on an aircraft.
    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val w = MeasureSpec.getSize(widthMeasureSpec)
        val h = MeasureSpec.getSize(heightMeasureSpec)
        if (w * 9 > h * 16) setMeasuredDimension(h * 16 / 9, h) else setMeasuredDimension(w, w * 9 / 16)
    }

    override fun onSurfaceTextureAvailable(surface: SurfaceTexture, width: Int, height: Int) {
        // One decoder at a time, process-wide: a decoder that is not destroyed stays registered
        // inside the SDK and keeps decoding, so every extra one adds to the phone's load.
        current?.release()
        val created = DJICodecManager(context, surface, width, height)
        softwareDecoder?.let(created::setCodecName)
        synchronized(lock) {
            codec = created
            current = this
        }
        VideoFeeder.getInstance()?.primaryVideoFeed?.addVideoDataListener(listener)
    }

    override fun onSurfaceTextureDestroyed(surface: SurfaceTexture): Boolean {
        release()
        return true
    }

    /** Stops feeding this view's decoder and destroys it. Main thread; does nothing the second time. */
    private fun release() {
        // Outside [lock]: DJI's video thread waits for [lock] in the listener, maybe holding the SDK's own locks.
        VideoFeeder.getInstance()?.primaryVideoFeed?.removeVideoDataListener(listener)
        synchronized(lock) {
            val old = codec ?: return
            codec = null
            if (current === this) current = null
            old.cleanSurface()
            // cleanSurface alone leaves the decoder and its SDK registration alive (DJI SDK 4.18).
            old.destroyCodec()
        }
    }

    override fun onSurfaceTextureSizeChanged(surface: SurfaceTexture, width: Int, height: Int) {}

    override fun onSurfaceTextureUpdated(surface: SurfaceTexture) {}

    companion object {
        private val lock = Any()
        // All guarded by [lock]. The view holding the one live decoder; set on the main thread only.
        private var current: Dji4VideoView? = null
        private var bytes = 0L
        private var packets = 0L
        private var lastAt = SystemClock.elapsedRealtime()
        private var lastBytes = 0L
        private var lastPackets = 0L

        // DJI SDK 4.18 falls back to software decoding only on the Pixel 6 (raven, oriole). Other
        // phones whose default H.264 decoder is the Exynos one (Pixel 7) decode no frames: issue #9.
        private val softwareDecoder: String? by lazy {
            val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, 1440, 1088)
            val default = MediaCodecList(MediaCodecList.REGULAR_CODECS).findDecoderForFormat(format)
            if (default?.startsWith("c2.exynos") == true) "c2.android.avc.decoder" else null
        }

        /** Video feed and decoder state since the previous report, for the MESH dialog. */
        fun report(): String = synchronized(lock) {
            val now = SystemClock.elapsedRealtime()
            val seconds = ((now - lastAt) / 1000.0).coerceAtLeast(0.001)
            val b = bytes
            val p = packets
            val kbps = (b - lastBytes) * 8 / 1000.0 / seconds
            val pps = (p - lastPackets) / seconds
            lastAt = now
            lastBytes = b
            lastPackets = p
            val c = current?.codec ?: return "Video: no decoder, feed %.0f kbit/s".format(kbps)
            val size = runCatching { "${c.videoWidth}x${c.videoHeight}" }.getOrDefault("-")
            val ok = runCatching { c.isDecoderOK }.getOrNull()
            return "Video: feed %.0f kbit/s, %.0f packets/s, decoder %s%s, %s".format(
                kbps, pps, when (ok) { true -> "ok"; false -> "NOT OK"; null -> "-" },
                if (softwareDecoder != null) " (software)" else "", size,
            )
        }
    }
}
