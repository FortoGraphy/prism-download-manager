package app.prism.mobile

import app.prism.mobile.i18n.Catalog
import app.prism.mobile.i18n.I18n
import app.prism.mobile.i18n.Plural
import app.prism.mobile.i18n.t
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class I18nTest {
    private val cs = TestTexts.load("cs")
    private val en = TestTexts.load("en")

    @Before fun czech() = I18n.use(cs, en)

    @Test fun plurals() {
        assertEquals("Stahuje se 1 soubor", t("Downloading {count} files", "count" to 1))
        assertEquals("Stahují se 3 soubory", t("Downloading {count} files", "count" to 3))
        assertEquals("Stahuje se 5 souborů", t("Downloading {count} files", "count" to 5))
        assertEquals("Stahuje se 22 souborů", t("Downloading {count} files", "count" to 22L))
        I18n.use(en)
        assertEquals("Downloading 1 file", t("Downloading {count} files", "count" to 1))
        assertEquals("Downloading 0 files", t("Downloading {count} files", "count" to 0))
        assertEquals(Plural.Few, Plural.of("cs", 4))
        assertEquals(Plural.Other, Plural.of("en", 4))
        I18n.use(TestTexts.load("es"), en)
        assertEquals(Plural.One, Plural.of("es", 1))
        for (l in listOf("id", "zh")) for (n in listOf(0L, 1L, 2L, 5L)) assertEquals(Plural.Other, Plural.of(l, n))
    }

    /** Every text of the phone, and every one the code uses, in each language with its forms and places. */
    @Test fun everyLanguageIsWhole() {
        val used = TestTexts.used()
        assertTrue("${used.size} texts in the code", used.size > 700)
        val wanted = used + TestTexts.phone("cs").keys
        val wrong = ArrayList<String>()
        for (l in I18n.LANGUAGES - "en" - "cs") {
            val texts = TestTexts.texts(l)
            val forms = if (l == "es") setOf("one", "other") else setOf("other")
            for (key in wanted) {
                val own = texts[key]
                if (own == null) wrong += "$l: no text for \"$key\""
                else if (own.keys != setOf("") && !own.keys.containsAll(forms)) wrong += "$l: forms ${own.keys} of \"$key\""
                else if (own.any { (form, text) -> TestTexts.places(text) != TestTexts.places(key) && !(form == "one" && TestTexts.places(text) == TestTexts.places(key) - "count") } && own[""] != "") wrong += "$l: other {places} in \"$key\""
            }
        }
        assertTrue(wrong.joinToString("\n"), wrong.isEmpty())
    }

    /** The core offers the same languages, and so do the phone's settings (Android 13+). */
    @Test fun oneListOfLanguages() {
        val offered = Regex("""android:name="([^"]+)"""").findAll(TestTexts.rust("mobile/android/app/src/main/res/xml/languages.xml")).map { I18n.of(it.groupValues[1]) }.toSet()
        assertEquals(I18n.LANGUAGES.toSet(), offered)
        val core = TestTexts.rust("crates/prism-mobile/src/schema.rs")
        for (l in I18n.LANGUAGES) assertTrue(l, "(\"\\\"$l\\\"\"" in core)
        val sources = TestTexts.rust("mobile/android/buildSrc/src/main/java/prism/MergeTexts.java")
        assertTrue(I18n.LANGUAGES.all { "\"$it\"" in sources.substringAfter("LANGUAGES =").substringBefore(';') })
    }

    @Test fun places() {
        assertEquals("12 MB z 27 MB", t("{done} of {total}", "done" to "12 MB", "total" to "27 MB"))
        // A name with a brace or a dollar is only data.
        assertEquals("\$1 {total} z 2", t("{done} of {total}", "done" to "\$1 {total}", "total" to 2))
        assertEquals("{done} z 2", t("{done} of {total}", "total" to 2))
    }

    @Test fun missing() {
        val untranslated = "A text nobody translated"
        assertEquals("A text nobody translated", t(untranslated))
        I18n.use(Catalog("cs", emptyMap()), Catalog("en", mapOf("a {count}" to arrayOf("one a", null, null, "{count} as"))))
        assertEquals("one a", I18n.find("a {count}", 1))
    }

    @Test fun languages() {
        for (l in I18n.LANGUAGES) assertEquals(l, I18n.resolve(l))
        assertEquals("en", I18n.resolve("de"))
        val tags = mapOf(
            "cs-CZ" to "cs", "sk-SK" to "cs", "en-US" to "en", "es-MX" to "es", "es-419" to "es", "id-ID" to "id", "in-ID" to "id",
            "zh" to "zh", "zh-CN" to "zh", "zh-SG" to "zh", "zh-Hans-HK" to "zh", "zh-Hans-CN" to "zh",
            "zh-Hant-TW" to null, "zh-TW" to null, "zh-HK" to null, "zh-MO" to null, "zh-Hant" to null, "de-DE" to null, "" to null, "und" to null,
        )
        for ((tag, own) in tags) assertEquals(tag, own, I18n.of(tag))
    }
}
