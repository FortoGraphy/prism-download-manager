package site.prism.downloadmanager

import java.net.URI

/** Validates a user-supplied URL before handing it to Android's DownloadManager. */
internal fun validateDownloadUrl(rawUrl: String): String? {
    val candidate = rawUrl.trim()
    if (candidate.isEmpty() || candidate.any { it.isWhitespace() || it.isISOControl() }) return null

    return runCatching {
        val uri = URI(candidate)
        val scheme = uri.scheme?.lowercase()
        val port = uri.port
        val hasEmptyPort = uri.rawAuthority?.endsWith(':') == true
        if (
            scheme !in setOf("http", "https") ||
            uri.host.isNullOrBlank() ||
            port == 0 ||
            port > 65535 ||
            hasEmptyPort
        ) null else uri.toASCIIString()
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
    val encoded = Regex("""(?:^|;)\s*filename\*\s*=\s*UTF-8''([^;]+)""", RegexOption.IGNORE_CASE)
        .find(header)?.groupValues?.get(1)
    val extended = encoded?.let {
        runCatching {
            java.net.URLDecoder.decode(it.trim().trim('"').replace("+", "%2B"), "UTF-8")
        }.getOrNull()
    }
    if (!extended.isNullOrBlank()) return sanitizeDownloadFileName(extended)

    val plain = Regex("""(?:^|;)\s*filename\s*=\s*("([^"]*)"|([^;]*))""", RegexOption.IGNORE_CASE)
        .find(header)?.let { it.groupValues[2].ifBlank { it.groupValues[3] } }
        ?.trim()
        ?.removeSurrounding("'")
    return plain?.takeIf { it.isNotBlank() }?.let(::sanitizeDownloadFileName)
}


/** Validates a relative folder below Prism's app-specific Downloads directory. */
internal fun sanitizeDownloadSubfolder(rawFolder: String): String? {
    val normalized = rawFolder.trim().replace('\\', '/')
    if (normalized.startsWith('/') || Regex("^[A-Za-z]:").containsMatchIn(normalized)) return null
    val candidate = normalized.trim('/')
    if (candidate.isBlank()) return ""
    val segments = candidate.split('/')
    if (segments.any { it.isBlank() || it == "." || it == ".." || it.any { ch -> ch.isISOControl() } }) return null
    val safe = segments.map { segment ->
        segment.replace("<", "_").replace(">", "_").replace(":", "_")
            .replace("\"", "_").replace("|", "_").replace("?", "_").replace("*", "_")
            .trim().trim('.')
    }
    return safe.takeIf { it.isNotEmpty() && it.none(String::isBlank) }?.joinToString("/")
}

/**
 * Returns a collision-free filename while preserving its extension.
 * The caller supplies filesystem and in-flight reservations through [isUnavailable].
 */
internal fun uniqueDownloadFileName(
    suggestedName: String,
    isUnavailable: (String) -> Boolean
): String {
    val safeName = sanitizeDownloadFileName(suggestedName)
    if (!isUnavailable(safeName)) return safeName

    val original = java.io.File(safeName)
    val baseName = original.nameWithoutExtension.ifBlank { "download" }
    val extension = original.extension.takeIf { it.isNotBlank() }?.let { ".$it" }.orEmpty()
    var suffix = 1
    while (true) {
        val candidate = "$baseName ($suffix)$extension"
        if (!isUnavailable(candidate)) return candidate
        check(suffix < Int.MAX_VALUE) { "Could not find an available download filename." }
        suffix++
    }
}

/** Checks for a matching URL in the supplied active-download sources. */
internal fun isDuplicateActiveDownload(rawUrl: String, activeUrls: Iterable<String>): Boolean {
    val candidate = validateDownloadUrl(rawUrl) ?: return false
    return activeUrls.any { validateDownloadUrl(it) == candidate }
}


/** Returns whether the known remaining download size fits in available storage. */
internal fun hasSufficientDownloadSpace(usableSpaceBytes: Long, requiredBytes: Long): Boolean =
    usableSpaceBytes >= 0L && requiredBytes >= 0L && usableSpaceBytes >= requiredBytes


/** Serializes filename selection and enqueue/start across both download backends. */
internal object DownloadNameAllocationLock {
    private const val RESERVATION_TIMEOUT_MS = 30L * 60L * 1_000L
    private val reservations = mutableMapOf<String, Long>()

    fun <T> withLock(action: () -> T): T = synchronized(this, action)

    fun reserve(fileName: String) = synchronized(this) {
        pruneExpiredReservations()
        reservations[key(fileName)] = System.currentTimeMillis() + RESERVATION_TIMEOUT_MS
    }

    fun isReserved(fileName: String): Boolean = synchronized(this) {
        pruneExpiredReservations()
        key(fileName) in reservations
    }

    fun release(fileName: String) = synchronized(this) {
        reservations.remove(key(fileName))
    }

    fun releaseAll(fileNames: Iterable<String>) = synchronized(this) {
        fileNames.forEach { reservations.remove(key(it)) }
    }

    private fun key(fileName: String) = fileName.lowercase(java.util.Locale.ROOT)

    private fun pruneExpiredReservations() {
        val now = System.currentTimeMillis()
        reservations.entries.removeAll { it.value <= now }
    }
}


/** Generates unique positive IDs even when several downloads are enqueued in one millisecond. */
internal object DownloadTransferIds {
    private val lastId = java.util.concurrent.atomic.AtomicLong(System.currentTimeMillis().coerceAtLeast(1L))

    fun next(): Long = lastId.updateAndGet { previous ->
        maxOf(System.currentTimeMillis().coerceAtLeast(1L), previous + 1L)
    }
}
