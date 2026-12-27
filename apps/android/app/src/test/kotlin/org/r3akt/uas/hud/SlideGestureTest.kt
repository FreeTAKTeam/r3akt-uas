package org.r3akt.uas.hud

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The slider confirms flight actions, so everything but one full slide must abort. */
class SlideGestureTest {
    private val slide = SlideGesture()

    private fun dragToEnd(id: Int = 0) {
        slide.start(id, onKnob = true)
        slide.move(id, 0.5f)
        slide.move(id, 1.2f)
    }

    @Test fun fullSlideConfirmsOnce() {
        dragToEnd()
        assertEquals(1f, slide.position)
        assertTrue(slide.end(0, 1.2f))
        assertEquals(0f, slide.position)
        assertFalse(slide.end(0, 1.2f))
    }

    @Test fun shortSlideAndTapDoNot() {
        slide.start(0, onKnob = true)
        slide.move(0, 0.94f)
        assertFalse(slide.end(0, 0.94f))
        slide.start(0, onKnob = true)
        assertFalse(slide.end(0, 1f))
    }

    @Test fun slidingBackBeforeReleaseDoesNot() {
        dragToEnd()
        assertFalse(slide.end(0, 0.5f))
    }

    @Test fun startOffTheKnobDoesNot() {
        slide.start(0, onKnob = false)
        slide.move(0, 1f)
        assertEquals(0f, slide.position)
        assertFalse(slide.end(0, 1f))
    }

    @Test fun anotherFingerNeitherMovesNorConfirms() {
        slide.start(0, onKnob = true)
        slide.move(1, 1f)
        assertEquals(0f, slide.position)
        slide.move(0, 1f)
        assertFalse(slide.end(1, 1f))
        assertFalse(slide.end(0, 1f))
    }

    @Test fun abortedSlideNeedsANewStart() {
        dragToEnd()
        slide.reset()
        assertEquals(0f, slide.position)
        slide.move(0, 1f)
        assertFalse(slide.end(0, 1f))
    }
}
