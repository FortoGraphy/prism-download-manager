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

/** Extracts a safe filename from an HTTP Content-Disposition header. */
internal fun fileNameFromContentDisposition(header: String?): String? {
    if (header.isNullOrBlank()) return null
    val encoded = Regex("""(?:^|;)\\s*filename\\*\\s*=\\s*UTF-8''([^;]+)""", RegexOption.IGNORE_CASE)
        .find(header)?.groupValues?.get(1)
    val extended = encoded?.let {
        runCatching {
            java.net.URLDecoder.decode(it.trim().trim('"').replace("+", "%2B"), "UTF-8")
        }.getOrNull()
    }
    if (!extended.isNullOrBlank()) return sanitizeDownloadFileName(extended)

    val plain = Regex("""(?:^|;)\\s*filename\\s*=\\s*("([^"]*)"|([^;]*))""", RegexOption.IGNORE_CASE)
        .find(header)?.let { it.groupValues[2].ifBlank { it.groupValues[3] } }
        ?.trim()
        ?.removeSurrounding("'")
    return plain?.takeIf { it.isNotBlank() }?.let(::sanitizeDownloadFileName)
}
