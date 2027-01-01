package app.prism.mobile

import app.prism.mobile.format.statusView
import app.prism.mobile.core.ffi.Hold
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.icons.PrismIcons
import app.prism.mobile.nav.Tab
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Every name of an icon that can reach the screen has a picture. */
class IconsTest {
    @Test fun allDrawingsAreThere() = assertEquals(TestTexts.icons, PrismIcons.names)

    @Test fun iconsOfTheCore() {
        // The names are string literals beside a tint, in the schema and in the category table.
        val types = Regex(""""([a-z-]+)",\s*"type-[a-z]+"""").findAll(TestTexts.rust("crates/prism-mobile/src/texts.rs")).map { it.groupValues[1] }.toSet()
        val sections = Regex("""section\("[a-zA-Z]+",\s*"[^"]+",\s*"([a-z-]+)"""").findAll(TestTexts.rust("crates/prism-mobile/src/schema.rs")).map { it.groupValues[1] }.toSet()
        assertTrue("no icons of files found, the test must be changed", types.size >= 8)
        assertTrue("no icons of sections found, the test must be changed", sections.size >= 8)
        val categories = setOf("video", "music", "documents", "programs", "compressed", "images", "other", "custom-folder")
        for (name in types + sections + categories) assertTrue("no icon $name", PrismIcons.has(name))
    }

    @Test fun iconsOfTheApp() {
        for (s in Status.entries) assertTrue(PrismIcons.has(statusView(s).icon))
        for (h in Hold.entries) assertTrue(PrismIcons.has(statusView(Status.QUEUED, h).icon))
        for (t in Tab.entries) assertTrue(PrismIcons.has(t.icon))
    }
}
