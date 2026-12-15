package site.prism.downloadmanager

import java.net.URI

/** Validates a user-supplied URL before handing it to Android's DownloadManager. */
internal fun validateDownloadUrl(rawUrl: String): String? {
    val candidate = rawUrl.trim()
    if (candidate.isEmpty() || candidate.any { it.isWhitespace() || it.isISOControl() }) return null

    return runCatching {
        val uri = URI(candidate)
        val scheme = uri.scheme?.lowercase()
        if (scheme !in setOf("http", "https") || uri.host.isNullOrBlank()) null
        else uri.toASCIIString()
    }.getOrNull()
}

/** Converts a server-suggested filename into a safe single path component. */
internal fun sanitizeDownloadFileName(suggestedName: String): String {
    val leaf = suggestedName.replace('\\', '/').substringAfterLast('/')
    val safe = leaf
        .filterNot { it.isISOControl() }
        .replace(Regex("[<>:\"|?*]"), "_")
        .trim()
        .trim('.')
    return safe.ifBlank { "download" }
}
