package app.prism.mobile.feature.files

import app.prism.mobile.core.ffi.LibraryFile
import app.prism.mobile.i18n.tk
import java.text.Collator
import java.text.Normalizer
import java.util.Locale

/** The orders of Files, in the order the button goes through them. */
enum class FileSort(val label: String) { Newest(tk("Newest")), Largest(tk("Largest")), Name(tk("By name")) }

/** What the screen shows of all the files. */
data class Shown(
    /** Pictures and videos, as tiles; empty when everything is a row. */
    val tiles: List<LibraryFile> = emptyList(),
    val rows: List<LibraryFile> = emptyList(),
    /** Categories with a file in them, in the order of the app, and how many of them the search finds. */
    val categories: List<Pair<String, Int>> = emptyList(),
    val total: Int = 0,
    /** The first few in one order, whatever they are; true is a tile. Only for the first screen. */
    val front: List<Pair<LibraryFile, Boolean>> = emptyList(),
) {
    val count get() = tiles.size + rows.size

    /** In the order of the screen. */
    val all: List<LibraryFile> by lazy(LazyThreadSafetyMode.PUBLICATION) { tiles + rows }
}

private val MARKS = Regex("\\p{Mn}+")

/** Small letters without accents: "Příšera" is found by "prisera". */
internal fun plain(text: String, locale: Locale): String = MARKS.replace(Normalizer.normalize(text, Normalizer.Form.NFD), "").lowercase(locale)

/** Pure and without the phone, so it runs beside the main thread and in tests. */
fun arrange(files: List<LibraryFile>, order: List<String>, category: String?, search: String, sort: FileSort, grid: Boolean, locale: Locale): Shown {
    val words = plain(search.trim(), locale).split(' ').filter { it.isNotEmpty() }
    val matching = if (words.isEmpty()) files else files.filter { f -> plain("${f.name}\n${f.title.orEmpty()}\n${f.folder}", locale).let { text -> words.all { it in text } } }
    val counts = matching.groupingBy { it.category }.eachCount()
    // All of them stay during a search, each with the number of what was found.
    val categories = files.mapTo(LinkedHashSet()) { it.category }.sortedBy { id -> order.indexOf(id).let { if (it < 0) Int.MAX_VALUE else it } }.map { it to (counts[it] ?: 0) }
    val found = if (category == null) matching else matching.filter { it.category == category }
    val sorted = when (sort) {
        FileSort.Newest -> found.sortedWith(compareByDescending<LibraryFile> { it.changedAt }.thenBy { it.path })
        FileSort.Largest -> found.sortedWith(compareByDescending<LibraryFile> { it.size }.thenBy { it.path })
        FileSort.Name -> Collator.getInstance(locale).let { c ->
            // One key for a name, not one for each comparison: thousands of names stay quick.
            found.map { c.getCollationKey(it.shownName) to it }.sortedWith(compareBy({ it.first }, { it.second.path })).map { it.second }
        }
    }
    val (tiles, rows) = if (grid) sorted.partition { it.isPicture } else emptyList<LibraryFile>() to sorted
    return Shown(tiles, rows, categories, files.size, front(sorted.take(FRONT), grid))
}

private const val FRONT = 12

/**
 * The newest file must stand first, be it a film or a text: pictures that come one after another
 * are tiles in pairs, and one that is left alone is a row like the others.
 */
internal fun front(files: List<LibraryFile>, grid: Boolean): List<Pair<LibraryFile, Boolean>> {
    val out = ArrayList<Pair<LibraryFile, Boolean>>(files.size)
    var i = 0
    while (i < files.size) {
        var end = i
        while (grid && end < files.size && files[end].isPicture) end++
        val pairs = (end - i) / 2 * 2
        repeat(pairs) { out += files[i++] to true }
        if (i < files.size) out += files[i++] to false
    }
    return out
}

/** The name people know: of a video its title, else the file's. */
val LibraryFile.shownName: String get() = title?.takeIf { it.isNotBlank() } ?: name

val LibraryFile.kind: FileKind get() = if (isFolder) FileKind.Other else kindOf(name)

/** Shown by its picture. */
val LibraryFile.isPicture: Boolean get() = kind == FileKind.Video || kind == FileKind.Picture

/** The colour of a category, as its files have in the core. */
fun categoryTint(id: String): String = when (id) {
    "video" -> "type-video"
    "music" -> "type-audio"
    "images" -> "type-image"
    "documents" -> "type-document"
    "programs" -> "type-program"
    "compressed" -> "type-archive"
    else -> "type-other"
}

/** Shares of a bar as its parts draw them: what is there at all has at least [least] of it. */
fun shares(values: List<Double>, least: Double = 0.02): List<Float> {
    val sum = values.sum()
    if (sum <= 0) return values.map { 0f }
    val wide = values.map { if (it <= 0) 0.0 else maxOf(it / sum, least) }
    val all = wide.sum()
    return wide.map { (it / all).toFloat() }
}
