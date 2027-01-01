package app.prism.mobile.i18n

import android.content.res.AssetManager
import android.content.res.Resources
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.io.DataInputStream
import java.io.InputStream
import java.util.Locale

/** One language: plain texts, and plural texts as forms by [Plural]. */
class Catalog(val language: String, private val texts: Map<String, Array<String?>>) {
    val locale: Locale = Locale.forLanguageTag(language)
    val size get() = texts.size
    val keys get() = texts.keys

    /** The text for [key] in the form for [count]; `null` when this language doesn't have it. */
    fun find(key: String, count: Long?): String? {
        val forms = texts[key] ?: return null
        if (forms.size == 1) return forms[0]
        return forms[Plural.of(language, count ?: 0).ordinal] ?: forms[Plural.Other.ordinal]
    }

    companion object {
        val EMPTY = Catalog("en", emptyMap())

        /** Reads what `buildSrc/MergeTexts.java` wrote. */
        fun read(language: String, from: InputStream): Catalog = DataInputStream(from.buffered(1 shl 16)).use { d ->
            val n = d.readInt()
            val texts = HashMap<String, Array<String?>>(n * 2)
            repeat(n) {
                val key = d.readUTF()
                val mask = d.readUnsignedByte()
                texts[key] = if (mask == 0) arrayOf(d.readUTF()) else Array(4) { if (mask and (1 shl it) != 0) d.readUTF() else null }
            }
            Catalog(language, texts)
        }
    }
}

/** The plural forms of whole numbers. Indonesian and Chinese have only one. */
enum class Plural {
    One, Few, Many, Other;

    companion object {
        fun of(language: String, n: Long): Plural = when {
            language == "id" || language == "zh" -> Other
            n == 1L -> One
            language == "cs" && n in 2..4 -> Few
            else -> Other
        }
    }
}

/**
 * The texts of the app. A text's key is its English sentence, exactly as on the PC, so a missing
 * translation still reads as English. Switching the language redraws every screen, because [t]
 * reads the current catalog from Compose state.
 */
object I18n {
    /** Named as in the settings; "zh" is the simplified script. */
    val LANGUAGES = listOf("cs", "en", "es", "id", "zh")

    var catalog by mutableStateOf(Catalog.EMPTY)
        private set
    private var english = Catalog.EMPTY

    val language get() = catalog.language
    val locale: Locale get() = catalog.locale

    /** `""` follows the system; a language the app doesn't have is English. */
    fun resolve(setting: String): String {
        if (setting.isNotEmpty()) return of(setting) ?: "en"
        val system = Resources.getSystem().configuration.locales
        for (i in 0 until system.size()) of(system[i].toLanguageTag())?.let { return it }
        return "en"
    }

    /** The language of the app for a tag of the system ("es-MX"), `null` without one. */
    fun of(tag: String): String? {
        val parts = tag.lowercase(Locale.ROOT).split('-', '_')
        return when (val base = parts[0]) {
            // Slovak readers get Czech rather than English.
            "sk" -> "cs"
            // Its old code.
            "in" -> "id"
            // The traditional script has other characters, and Prism has no texts in it here yet.
            "zh" -> if ("hans" !in parts && parts.any { it in TRADITIONAL }) null else "zh"
            else -> base.takeIf { it in LANGUAGES }
        }
    }

    private val TRADITIONAL = setOf("hant", "tw", "hk", "mo")

    /** Loads the language of a setting. Fast (about 3 ms), so the first frame has its texts. */
    fun use(assets: AssetManager, setting: String) {
        val wanted = resolve(setting)
        if (wanted == catalog.language && catalog.size > 0) return
        try {
            fun load(l: String) = Catalog.read(l, assets.open("i18n/$l.bin"))
            if (english.size == 0) english = load("en")
            catalog = if (wanted == "en") english else load(wanted)
        } catch (e: Exception) {
            Log.e("Prism", "the texts can't be read", e)
        }
    }

    /** For tests and previews. */
    fun use(current: Catalog, fallback: Catalog = current) {
        english = fallback
        catalog = current
    }

    internal fun find(key: String, count: Long?): String {
        val c = catalog
        // Round apostrophes everywhere, however a text was typed.
        return (c.find(key, count) ?: english.find(key, count) ?: key).replace('\'', '’')
    }
}

private val PLACE = Regex("""\{(\w+)\}""")

/**
 * The text for [key] with `{name}` places filled from [vars]. `count` also picks the plural form:
 * `t("{count} files", "count" to 3)`. The build fails when a key used here has no Czech.
 */
fun t(key: String, vararg vars: Pair<String, Any?>, count: Long? = null): String {
    val n = count ?: (vars.firstOrNull { it.first == "count" }?.second as? Number)?.toLong()
        ?: vars.firstOrNull { it.first == "count" }?.second?.toString()?.toLongOrNull()
    val text = I18n.find(key, n)
    if (vars.isEmpty()) return text
    return PLACE.replace(text) { m ->
        val v = vars.firstOrNull { it.first == m.groupValues[1] } ?: return@replace m.value
        v.second.toString()
    }
}

/** Marks a text for translation where it is defined; it is shown with [t]. */
fun tk(key: String): String = key
