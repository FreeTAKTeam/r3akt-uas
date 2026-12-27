package org.r3akt.uas

import android.app.Application
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The real Android bitmap code: a 4:3 frame needs no crop, so Android hands back the frame itself. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], manifest = Config.NONE, application = Application::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class PictureImageBitmapTest {
    private fun size(jpeg: ByteArray) = BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size).let { it.width to it.height }

    @Test
    fun fourByThreeFrameSurvivesBothTiers() {
        // Smaller than, equal to and larger than the reduced tier; Android reuses only immutable frames.
        for ((w, h) in listOf(160 to 120, 800 to 600, 1600 to 1200, 4000 to 3000)) {
            val frame = Bitmap.createBitmap(IntArray(w * h) { -0x1000000 or it }, w, h, Bitmap.Config.ARGB_8888)
            assertSame("the case under test", frame, Bitmap.createBitmap(frame, 0, 0, w, h))
            assertEquals(160 to 120, size(PictureImage.thumbnail(frame)))
            assertFalse("$w x $h frame recycled by thumbnail()", frame.isRecycled)
            assertEquals(minOf(w, 1600) to minOf(h, 1200), size(PictureImage.reduced(frame)))
            assertFalse("$w x $h frame recycled by reduced()", frame.isRecycled)
        }
    }
}
