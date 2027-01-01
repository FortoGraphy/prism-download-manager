package app.prism.mobile.feature.settings

import app.prism.mobile.TestTexts
import app.prism.mobile.core.ffi.Choice
import app.prism.mobile.core.ffi.Condition
import app.prism.mobile.core.ffi.Group
import app.prism.mobile.core.ffi.Row
import app.prism.mobile.core.ffi.RowKind
import app.prism.mobile.core.ffi.Section
import app.prism.mobile.i18n.I18n
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SettingsLogicTest {
    private fun row(path: String, title: String, kind: RowKind = RowKind.Switch(false), hint: String? = null, showIf: Condition? = null) = Row(path, title, hint, kind, showIf, false)
    private fun section(id: String, title: String, vararg rows: Row) = Section(id, title, "settings", "", false, null, listOf(Group(null, rows.toList())))

    private val policy = row(
        "mobile.network.policy", "Stahovat přes mobilní data",
        RowKind.Choices(listOf(Choice("\"always\"", "Vždy", false), Choice("\"ask\"", "Ptát se", false))),
    )
    private val above = row("mobile.network.askAboveMb", "Zeptat se nad", RowKind.Number(10, 5000, 10, "MB"), showIf = Condition("mobile.network.policy", listOf("\"ask\"")))
    private val schema = listOf(
        section("mobile", "Mobilní data a baterie", policy, above),
        section("prismTube", "Přehrávač", row("mobile.player.skipSecs", "Dvojité klepnutí přeskočí", hint = "Ve videu i v hudbě")),
        section("storage", "Úložiště", row("", "Úložiště", RowKind.Screen("storage"))),
    )

    @Test fun findsWithoutAccentsAndInChoices() {
        assertEquals("prismTube", find(schema, "prehravac") { it }.first().section.id)
        assertEquals(policy, find(schema, "ptat data") { it }.first().row)
        // The best is where the title itself says it.
        assertEquals(above, find(schema, "zeptat") { it }.first().row)
        assertTrue(find(schema, "nesmysl") { it }.isEmpty())
        // A section that is only a door is there once.
        assertEquals(1, find(schema, "uloziste") { it }.size)
    }

    @Test fun linksLeadToTheirRow() {
        assertEquals(Place("mobile", null), placeOf(schema, "mobile"))
        assertEquals(Place("mobile", null), placeOf(schema, "network"))
        assertEquals(Place("mobile", "mobile.network.policy"), placeOf(schema, "network.policy"))
        assertNull(placeOf(schema, "nowhere"))
    }

    @Test fun rowsComeAndGoWithWhatTheyDependOn() {
        val v = Values("""{"mobile":{"network":{"policy":"always","askAboveMb":100}}}""")
        assertFalse(v.shows(above))
        assertTrue(v.with(mapOf("mobile.network.policy" to "ask")).shows(above))
        // A link to a hidden row lights up the one that hides it.
        assertEquals("mobile.network.policy", visibleRow(schema[0], v, above.path))
    }

    @Test fun numbersAreTheSameHoweverWritten() {
        val v = Values("""{"a":{"ratio":1.0,"list":["x"],"none":null}}""")
        assertTrue(v.isAt("a.ratio", "1"))
        assertTrue(v.isAt("a.none", "null"))
        assertEquals("""["a","b"]""", jsonOf(listOf("a", "b")))
        assertEquals("null", jsonOf(null))
    }

    @Test fun stepsGoToWholeTens() {
        assertEquals(20, step(17, 1, 0, 100, 10))
        assertEquals(10, step(17, -1, 0, 100, 10))
        assertEquals(100, step(100, 1, 0, 100, 10))
        assertEquals(3, step(3, -1, 3, 120, 1))
    }

    @Test fun typedListsAreTakenApart() {
        assertEquals(listOf("zip", "rar"), tagsOf("capture.extensions", "*.ZIP, .rar", false))
        assertEquals(listOf("two words"), tagsOf("archives.passwords", "two words", true))
    }

    /** The core answers before the video tools do: until then nobody knows that they are missing. */
    @Test fun toolsAreNotMissingWhileTheyAreAsked() {
        I18n.use(TestTexts.load("cs"), TestTexts.load("en"))
        assertEquals("Kontrola\u2026", toolSays(null, false))
        assertEquals("Nenalezeno", toolSays(null, true))
        assertEquals("2026.12.08", toolSays("2026.12.08", true))
    }

    /** Chosen at two in the afternoon, today at one at night would never come. */
    @Test fun onceIsInTheFuture() {
        val now = java.time.LocalDateTime.of(2027, 1, 31, 14, 0, 30)
        assertEquals("2027-02-01", nextDay("01:00", now))
        assertEquals("2027-02-01", nextDay("14:00", now))
        assertEquals("2027-01-31", nextDay("14:01", now))
        assertEquals("2027-01-31", nextDay(null, now))
    }
}
