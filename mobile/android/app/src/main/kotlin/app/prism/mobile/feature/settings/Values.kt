package app.prism.mobile.feature.settings

import androidx.compose.runtime.Immutable
import app.prism.mobile.core.ffi.Row
import app.prism.mobile.core.ffi.RowKind
import app.prism.mobile.core.ffi.Section
import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener
import java.text.Normalizer

/**
 * The settings as the core wrote them, read by the path of a row ("mobile.network.policy").
 * [waiting] are values just picked that the core is still saving.
 */
@Immutable
class Values private constructor(private val root: JSONObject, private val waiting: Map<String, Any?>) {
    constructor(json: String) : this(if (json.isBlank()) JSONObject() else JSONObject(json), emptyMap())

    fun with(waiting: Map<String, Any?>): Values = if (waiting.isEmpty()) this else Values(root, waiting)

    operator fun get(path: String): Any? {
        if (path in waiting) return waiting[path]
        var at: Any? = root
        for (key in path.split('.')) at = (at as? JSONObject)?.opt(key)
        return at.takeIf { it != JSONObject.NULL }
    }

    fun flag(path: String): Boolean = get(path) == true
    fun text(path: String): String = get(path)?.toString().orEmpty()
    fun number(path: String): Double = (get(path) as? Number)?.toDouble() ?: 0.0
    fun list(path: String): List<Any> = when (val v = get(path)) {
        is JSONArray -> List(v.length()) { v.get(it) }
        is List<*> -> v.filterNotNull()
        else -> emptyList()
    }

    fun texts(path: String): List<String> = list(path).map(Any::toString)

    /** Whether the value is the one written as [json]: `1.0` and `1` are the same. */
    fun isAt(path: String, json: String): Boolean = same(get(path), JSONTokener(json).nextValue())

    fun shows(row: Row): Boolean = row.showIf?.let { c -> c.anyOf.any { isAt(c.path, it) } } ?: true

    private fun same(a: Any?, b: Any?): Boolean = when {
        a is Number && b is Number -> a.toDouble() == b.toDouble()
        a == null -> b == null || b == JSONObject.NULL
        else -> a.toString() == b?.toString()
    }
}

/** A value as `set_setting` wants it. */
fun jsonOf(value: Any?): String = when (value) {
    null -> "null"
    is String -> JSONObject.quote(value)
    is Boolean, is Number -> value.toString()
    is List<*> -> JSONArray().apply { value.forEach { put(it) } }.toString()
    else -> error("not a setting: $value")
}

/** One row found in the settings, or a whole section. */
data class Hit(val section: Section, val row: Row?)

/** Lower case without accents, so "prehravac" finds "Přehrávač". */
internal fun fold(text: String): String =
    Normalizer.normalize(text, Normalizer.Form.NFD).replace(MARKS, "").lowercase()

private val MARKS = Regex("\\p{M}+")

/**
 * What the settings have for [query]: every word must be in the title, the hint, the choices or
 * the names above the row. Best titles first. [tr] gives the texts as they are on the screen.
 */
fun find(schema: List<Section>, query: String, tr: (String) -> String): List<Hit> {
    val words = fold(query).split(Regex("\\s+")).filter { it.isNotEmpty() }
    if (words.isEmpty()) return emptyList()
    val found = ArrayList<Pair<Int, Hit>>()
    for (s in schema) {
        val section = fold(tr(s.title))
        if (words.all { it in section }) found += rank(section, words) to Hit(s, null)
        for (g in s.groups) for (r in g.rows) {
            // The section itself already leads there.
            if (s.onlyScreen() != null) continue
            val title = fold(tr(r.title))
            val choices = when (val k = r.kind) {
                is RowKind.Choices -> k.choices
                is RowKind.Segments -> k.choices
                else -> emptyList()
            }
            val all = buildString {
                append(title).append(' ').append(section).append(' ')
                g.title?.let { append(fold(tr(it))).append(' ') }
                r.hint?.let { append(fold(tr(it))).append(' ') }
                choices.forEach { append(fold(if (it.verbatim) it.title else tr(it.title))).append(' ') }
            }
            if (words.all { it in all }) found += rank(title, words) to Hit(s, r)
        }
    }
    return found.sortedBy { it.first }.map { it.second }
}

private fun rank(title: String, words: List<String>): Int = when {
    title.startsWith(words[0]) && words.all { it in title } -> 0
    words.all { it in title } -> 1
    words.any { it in title } -> 2
    else -> 3
}

/** A section that only leads to a screen: the list opens that screen right away. */
fun Section.onlyScreen(): String? = (groups.singleOrNull()?.rows?.singleOrNull()?.kind as? RowKind.Screen)?.screen

/** Where a link into the settings leads: a section, and in it a row. */
data class Place(val section: String, val row: String?)

/**
 * [at] is a section ("mobile"), the start of a path ("network", as help texts write it) or a
 * whole path ("mobile.network.policy", "network.policy").
 */
fun placeOf(schema: List<Section>, at: String): Place? {
    schema.firstOrNull { it.id == at }?.let { return Place(it.id, null) }
    val paths = schema.flatMap { s -> s.groups.flatMap { g -> g.rows.filter { it.path.isNotEmpty() }.map { s to it } } }
    for (want in listOf(at, "mobile.$at")) {
        paths.firstOrNull { it.second.path == want }?.let { return Place(it.first.id, it.second.path) }
        paths.firstOrNull { it.second.path.startsWith("$want.") }?.let { return Place(it.first.id, null) }
    }
    return null
}

/** The row itself, or the switch that hides it now. */
fun visibleRow(section: Section, values: Values, path: String): String {
    val row = section.groups.firstNotNullOfOrNull { g -> g.rows.firstOrNull { it.path == path } } ?: return path
    return if (values.shows(row)) path else row.showIf?.path ?: path
}
