package org.r3akt.uas.screens

import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test
import org.r3akt.uas.hud.HudState

class SessionsScreenTest {
    private val ground = HudState(status = "", simulated = false, airborne = false, recording = false, video = true)

    @Test
    fun mediaOnlyOnTheGroundWithTheCameraFree() {
        assertNull(mediaBlocked(ground))
        assertNotNull(mediaBlocked(ground.copy(airborne = true)))
        assertNotNull(mediaBlocked(ground.copy(recording = true)))
        assertNotNull(mediaBlocked(ground.copy(streaming = true)))
        assertNotNull(mediaBlocked(ground.copy(airborne = null)))
        // No aircraft: the source answers for itself.
        assertNull(mediaBlocked(HudState(status = "NO AIRCRAFT", simulated = false)))
    }
}
