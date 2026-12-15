package site.prism.downloadmanager

/**
 * Shared validation for the user-selectable number of simultaneous HTTP transfers.
 * Keep this independent of Android APIs so the supported values can be unit tested.
 */
internal object DownloadSettings {
    val allowedConcurrency: Set<Int> = setOf(1, 2, 3, 5)

    fun normalizeConcurrency(value: Int): Int =
        if (value in allowedConcurrency) value else 1
}
