package app.prism.mobile.feature.settings

import app.prism.mobile.core.ffi.Category
import app.prism.mobile.core.ffi.Queue
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk

// Built-in categories and queues come from the core with English names. They are shown
// translated while they keep that name; folders on the disk keep the real one.
private val BUILTIN = setOf(
    tk("Video"), tk("Music"), tk("Documents"), tk("Programs"), tk("Compressed"), tk("Images"), tk("Other"), tk("Main queue"), tk("One at a time"),
)

/** A category's or queue's name as people read it. */
fun displayName(name: String): String = if (name in BUILTIN) t(name) else shown(name)

/** The icons a category can have, as on the PC. */
internal val CATEGORY_ICONS = listOf(
    "custom-folder", "video", "music", "images", "documents", "file-pdf", "compressed", "programs", "file-exe", "disk-image", "file-code", "file-font",
    "torrent", "model", "subtitle", "hard-drive", "globe", "star", "tag", "other",
)

private val OWN = setOf("video", "music", "documents", "programs", "compressed", "images", "other")

/** The icon picked for a category, else its own, else a folder. */
fun categoryIcon(c: Category): String = when {
    c.icon != "custom-folder" && c.icon in CATEGORY_ICONS -> c.icon
    c.id in OWN -> c.id
    else -> "custom-folder"
}

/** The colour of a category's files ("type-video"). */
internal fun categoryTint(c: Category?): String = when (c?.id) {
    "video" -> "type-video"
    "music" -> "type-audio"
    "documents" -> "type-document"
    "programs" -> "type-program"
    "compressed" -> "type-archive"
    "images" -> "type-image"
    else -> "type-other"
}

internal fun Queue.isMain() = id == "main"
