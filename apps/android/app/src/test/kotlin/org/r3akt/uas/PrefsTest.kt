package org.r3akt.uas

import android.content.ContextWrapper
import android.content.SharedPreferences
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.lang.reflect.Proxy

class PrefsTest {
    /** Preferences in a map, counting the reads. */
    private class FakeContext : ContextWrapper(null) {
        val stored = mutableMapOf<String, Any?>("radar_range_m" to 2000, "announce_interval_s" to 5L)
        var reads = 0
        private val editor: SharedPreferences.Editor = proxy { name, args ->
            if (name.startsWith("put")) stored[args[0] as String] = args[1]
            if (name == "apply") null else edit()
        }
        private fun edit() = editor
        private val prefs: SharedPreferences = proxy { name, args ->
            if (name == "edit") editor else { reads++; stored[args[0] as String] ?: args[1] }
        }
        override fun getSharedPreferences(name: String?, mode: Int) = prefs

        private inline fun <reified T> proxy(crossinline call: (String, Array<out Any?>) -> Any?): T =
            Proxy.newProxyInstance(T::class.java.classLoader, arrayOf(T::class.java)) { _, m, args -> call(m.name, args ?: emptyArray()) } as T
    }

    @Test
    fun polledValuesAreReadOnceAndFollowTheirSetters() {
        val c = FakeContext()
        repeat(3) {
            assertEquals(2000, Prefs.radarRangeM(c))
            assertEquals(Prefs.ANNOUNCE_MIN_S, Prefs.announceIntervalS(c))
        }
        assertEquals(2, c.reads)
        Prefs.setRadarRangeM(c, 5000)
        Prefs.setAnnounceIntervalS(c, 900)
        assertEquals(5000, Prefs.radarRangeM(c))
        assertEquals(900L, Prefs.announceIntervalS(c))
        assertEquals(5000, c.stored["radar_range_m"])
        assertEquals(900L, c.stored["announce_interval_s"])
    }

    @Test
    fun streamUrlValidation() {
        assertTrue(Prefs.validStreamUrl("rtmp://10.0.0.5:1935/uas/aircraft-1"))
        assertTrue(Prefs.validStreamUrl("rtmps://video.example/uas/a?user=u&pass=p"))
        assertFalse(Prefs.validStreamUrl("http://video.example/uas/a"))
        assertFalse(Prefs.validStreamUrl("rtmp://"))
        assertFalse(Prefs.validStreamUrl("rtmp://host/with space"))
    }

    @Test
    fun hubValidation() {
        assertTrue(Prefs.validHubAddress("hub.example:4242"))
        assertFalse(Prefs.validHubAddress("hub.example"))
        assertFalse(Prefs.validHubAddress("hub example:4242"))
        assertTrue(Prefs.validHex32("0123456789abcdef0123456789ABCDEF"))
        assertFalse(Prefs.validHex32("0123456789abcdef"))
        assertFalse(Prefs.validHex32("0123456789abcdef0123456789abcdeg"))
    }

    @Test
    fun redactRemovesCredentials() {
        assertEquals("rtmp://host:1935/uas/a (credentials hidden)", Prefs.redact("rtmp://host:1935/uas/a?user=pilot&pass=secret"))
        assertEquals("rtmp://host/uas/a (credentials hidden)", Prefs.redact("rtmp://pilot:secret@host/uas/a"))
        assertEquals("rtmp://host/uas/a", Prefs.redact("rtmp://host/uas/a"))
    }
}

class StreamQualityTest {
    @Test
    fun lowIsTheCheapestReEncodedPreset() {
        val encoded = StreamQuality.entries.filter { it.kbps != null }
        assertEquals(StreamQuality.LOW, encoded.minBy { it.kbps!! })
        assertEquals(135, StreamQuality.LOW.mbPerHour)
        assertEquals(null, StreamQuality.ORIGINAL.mbPerHour)
    }
}
