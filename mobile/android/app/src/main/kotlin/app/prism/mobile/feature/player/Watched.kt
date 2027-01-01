package app.prism.mobile.feature.player

import android.content.Context
import android.util.Log
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.media3.database.StandaloneDatabaseProvider
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.cache.CacheDataSource
import androidx.media3.datasource.cache.ContentMetadataMutations
import androidx.media3.datasource.cache.LeastRecentlyUsedCacheEvictor
import androidx.media3.datasource.cache.SimpleCache
import app.prism.mobile.core.ffi.PlayStream
import java.io.File
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull

/**
 * What was read of the videos of Prism Tube, so that "Play again" and going back cost no data.
 * It only helps: whatever is wrong with it, a video plays straight from the site.
 */
@OptIn(UnstableApi::class)
internal class Watched private constructor(private val place: File, private val cache: SimpleCache) {
    /** Reads what is here and takes the rest [from] the site. */
    fun over(from: DataSource.Factory, key: String): DataSource.Factory =
        CacheDataSource.Factory().setCache(cache).setUpstreamDataSourceFactory(from).setCacheKeyFactory { key }
            .setFlags(CacheDataSource.FLAG_IGNORE_CACHE_ON_ERROR)
            // The phone is nearly full: what is here still serves, nothing more is added.
            .apply { if (place.usableSpace < ROOM) setCacheWriteDataSinkFactory(null) }

    companion object {
        private const val MOST = 256L shl 20
        private const val LEAST = 16L shl 20
        private const val ROOM = 512L shl 20

        /** A twentieth of what is free (and of what it has already), so nobody misses it. */
        private const val SHARE = 20

        private var one: Watched? = null
        private var tried = false

        /** The only one of the process, `null` when the phone has no room for it. It reads a folder the first time: not on the main thread. */
        @Synchronized
        fun of(context: Context): Watched? {
            if (!tried) {
                tried = true
                one = try {
                    make(context.applicationContext)
                } catch (e: Exception) {
                    Log.w("Prism", "videos aren't kept for playing again", e)
                    null
                }
            }
            return one
        }

        private fun make(context: Context): Watched? {
            val place = context.cacheDir
            val dir = folder(context)
            val most = minOf(MOST, (place.usableSpace + dir.walk().filter { it.isFile }.sumOf { it.length() }) / SHARE)
            if (most < LEAST) return null
            // Emptied by the core or by the system: its list is about nothing then.
            if (dir.list().orEmpty().none { it.endsWith(".uid") }) context.deleteDatabase(StandaloneDatabaseProvider.DATABASE_NAME)
            fun open() = SimpleCache(dir, LeastRecentlyUsedCacheEvictor(most), StandaloneDatabaseProvider(context)).also {
                try {
                    it.checkInitialization()
                } catch (e: Exception) {
                    it.release()
                    throw e
                }
            }
            val cache = try {
                open()
            } catch (e: Exception) {
                Log.w("Prism", "the kept videos are damaged and go", e)
                forget(context)
                open()
            }
            return Watched(place, cache)
        }

        /** In the folder of the core, which counts and empties it with its own. */
        private fun folder(context: Context) = context.cacheDir.resolve("core/played")

        /**
         * Nothing stays, neither the pieces nor the names of the videos, also of an earlier run of the
         * app. Also while something plays: what is being read stays readable until it is closed.
         */
        fun clear(context: Context) {
            val now = synchronized(this) {
                if (one == null && folder(context).list().isNullOrEmpty()) return forget(context)
                // Without room for it nobody has it open, and what is left goes as it is.
                of(context) ?: return forget(context)
            }
            for (key in now.cache.keys.toList()) runCatching { now.cache.removeResource(key) }
            // Its list is written only with the next change: without one the names would stay in it.
            runCatching { now.cache.applyContentMetadataMutations("", ContentMetadataMutations()) }
        }

        private fun forget(context: Context) {
            folder(context).deleteRecursively()
            context.deleteDatabase(StandaloneDatabaseProvider.DATABASE_NAME)
        }
    }
}

/**
 * The name of a stream that stays when its address runs out: the video, the format, the language of
 * the sound and which copy of the file it is. `null` = not from YouTube, so nothing to go by.
 */
internal fun keyOf(id: String, s: PlayStream): String? {
    val url = s.url.toHttpUrlOrNull() ?: return null
    if (!VIDEO.matches(id) || !url.host.endsWith(".googlevideo.com")) return null
    val format = url.queryParameter("itag") ?: return null
    val copy = url.queryParameter("lmt") ?: return null
    return listOf(id, format, url.queryParameter("xtags").orEmpty(), copy, url.queryParameter("clen") ?: s.size?.toString().orEmpty()).joinToString("/")
}

private val VIDEO = Regex("[A-Za-z0-9_-]{11}")
