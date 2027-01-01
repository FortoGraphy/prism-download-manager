package app.prism.mobile.feature.player

import android.database.sqlite.SQLiteDatabase
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.media3.database.StandaloneDatabaseProvider
import androidx.media3.datasource.cache.NoOpCacheEvictor
import androidx.media3.datasource.cache.SimpleCache
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeFalse
import org.junit.Test
import org.junit.runner.RunWith

/** What is kept of watched videos goes with the history, also what an earlier run of the app left. */
@OptIn(UnstableApi::class)
@RunWith(AndroidJUnit4::class)
class KeptVideosTest {
    private val app = InstrumentationRegistry.getInstrumentation().targetContext
    private val dir = app.cacheDir.resolve("core/played")

    @Test fun nothingStaysOfAnEarlierRun() {
        assumeFalse("this process has it open already", SimpleCache.isCacheFolderLocked(dir))
        dir.deleteRecursively()
        app.deleteDatabase(StandaloneDatabaseProvider.DATABASE_NAME)
        val key = "aqz-KE-bpKQ/137//1/1000"
        SimpleCache(dir, NoOpCacheEvictor(), StandaloneDatabaseProvider(app)).apply {
            val hole = startReadWriteNonBlocking(key, 0, 1000)!!
            commitFile(startFile(key, 0, 1000).apply { writeBytes(ByteArray(1000)) }, 1000)
            releaseHoleSpan(hole)
            release()
        }
        assertTrue("it is kept", key in names() && pieces() == 1)
        Watched.clear(app)
        assertEquals("names", emptyList<String>(), names())
        assertEquals("pieces", 0, pieces())
        // Once more, with nothing there.
        Watched.clear(app)
        assertEquals(0, pieces())
    }

    private fun pieces() = dir.walk().count { it.name.endsWith(".exo") }

    /** The names in the list on the disk, as somebody who reads the phone's files would find them. */
    private fun names(): List<String> = SQLiteDatabase.openDatabase(app.getDatabasePath(StandaloneDatabaseProvider.DATABASE_NAME).path, null, SQLiteDatabase.OPEN_READONLY).use { db ->
        fun texts(query: String) = db.rawQuery(query, null).use { c -> buildList { while (c.moveToNext()) add(c.getString(0)) } }
        texts("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'ExoPlayerCacheIndex%'").flatMap { texts("SELECT key FROM $it") }.filter { it.isNotEmpty() }
    }
}
