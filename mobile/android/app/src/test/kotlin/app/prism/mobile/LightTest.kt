package app.prism.mobile

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.unit.dp
import app.prism.mobile.feature.send.TURN
import app.prism.mobile.feature.send.wait
import app.prism.mobile.nav.Tab
import app.prism.mobile.nav.lightAt
import app.prism.mobile.theme.prismColors
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The lights: over the open tab, and the one of the radar. */
class LightTest {
    private fun contrast(a: Color, b: Color): Float = listOf(a.luminance(), b.luminance()).let { (it.max() + 0.05f) / (it.min() + 0.05f) }

    @Test fun theNameOfTheOpenTabCanBeRead() {
        for (dark in listOf(true, false)) for (glass in listOf(true, false)) for (tab in Tab.entries) {
            val c = prismColors(dark, "prism", "", glass)
            // The name stands where the light has nearly gone.
            val ground = c.ray(tab.ordinal).copy(alpha = 0.1f).compositeOver(c.glass.compositeOver(c.canvas))
            for (ink in listOf(c.rayInk(tab.ordinal), c.text2)) contrast(ink, ground).let { assertTrue("$tab, dark $dark: $it", it >= 4.5f) }
        }
    }

    @Test fun theLightStandsOverTheMiddleOfItsTab() {
        // 6 at the sides, four tabs of 65, and the button "+" with 62 between them.
        assertEquals(listOf(38.5.dp, 103.5.dp, 230.5.dp, 295.5.dp), List(4) { lightAt(it, 334.dp) })
    }

    @Test fun aDeviceLightsUpWhenTheLightComesOverIt() {
        assertEquals("at the top, where it begins", 0f, wait(-90.0, 0f), 0.001f)
        assertEquals("to the right", TURN / 4, wait(0.0, 0f), 0.001f)
        assertEquals("the light has just passed", TURN * 0.75f, wait(-90.0, 90f), 0.001f)
        assertEquals("the third turn", TURN / 4, wait(90.0, 720f + 90f), 0.001f)
    }
}
