package site.prism.downloadmanager

import android.content.Context
import androidx.room.Dao
import androidx.room.Database
import androidx.room.ColumnInfo
import androidx.room.Entity
import androidx.room.Insert
import androidx.room.OnConflictStrategy
import androidx.room.PrimaryKey
import androidx.room.Room
import androidx.room.RoomDatabase
import androidx.room.migration.Migration
import androidx.sqlite.db.SupportSQLiteDatabase
import androidx.room.Query


@Entity(tableName = "engine_transfers")
data class EngineTransfer(
    @PrimaryKey val id: Long,
    val sourceUrl: String,
    val fileName: String,
    val destinationPath: String,
    val state: String,
    val downloadedBytes: Long,
    val totalBytes: Long?,
    val createdAtEpochMs: Long,
    @ColumnInfo(defaultValue = "1") val priority: Int = 1,
    val errorMessage: String? = null
)

@Dao
interface EngineTransferDao {
    @Insert(onConflict = OnConflictStrategy.REPLACE)
    suspend fun upsert(item: EngineTransfer)

    @Query("SELECT * FROM engine_transfers ORDER BY createdAtEpochMs DESC")
    suspend fun getAll(): List<EngineTransfer>

    @Query("SELECT * FROM engine_transfers WHERE state = 'Downloading'")
    suspend fun getDownloading(): List<EngineTransfer>

    @Query("SELECT * FROM engine_transfers WHERE id = :id LIMIT 1")
    suspend fun findById(id: Long): EngineTransfer?

    @Query("SELECT * FROM engine_transfers WHERE state = 'Queued' ORDER BY priority DESC, createdAtEpochMs ASC, id ASC LIMIT 1")
    suspend fun getNextQueued(): EngineTransfer?

    @Query("UPDATE engine_transfers SET state = 'Downloading', errorMessage = NULL WHERE id = :id AND state = 'Queued'")
    suspend fun claimQueued(id: Long): Int

    suspend fun claimNextQueued(): EngineTransfer? {
        // Another state transition may win after the candidate read (for example,
        // a simultaneous pause/cancel). Keep scanning rather than making the worker
        // exit while later FIFO entries are still runnable.
        while (true) {
            val candidate = getNextQueued() ?: return null
            if (claimQueued(candidate.id) == 1) {
                return findById(candidate.id)
            }
        }
    }

    @Query("UPDATE engine_transfers SET state = :state, errorMessage = :errorMessage WHERE id = :id AND state IN ('Queued', 'Downloading', 'Paused')")
    suspend fun updateActiveState(id: Long, state: String, errorMessage: String? = null): Int

    @Query("UPDATE engine_transfers SET priority = :priority WHERE id = :id AND state = 'Queued'")
    suspend fun updatePriority(id: Long, priority: Int): Int

    @Query("UPDATE engine_transfers SET downloadedBytes = :downloadedBytes, totalBytes = :totalBytes WHERE id = :id AND state = 'Downloading'")
    suspend fun updateProgress(id: Long, downloadedBytes: Long, totalBytes: Long?): Int

    @Query("UPDATE engine_transfers SET state = 'Completed', downloadedBytes = :downloadedBytes, totalBytes = :totalBytes, errorMessage = NULL WHERE id = :id AND state = 'Downloading'")
    suspend fun completeTransfer(id: Long, downloadedBytes: Long, totalBytes: Long?): Int

    @Query("UPDATE engine_transfers SET state = :state, errorMessage = :errorMessage WHERE id = :id AND state = 'Downloading'")
    suspend fun finishTransferWithError(id: Long, state: String, errorMessage: String): Int

    @Query("UPDATE engine_transfers SET state = 'Queued', errorMessage = NULL WHERE id = :id AND state = 'Downloading'")
    suspend fun requeueInterrupted(id: Long): Int

    @Query("UPDATE engine_transfers SET state = 'Paused' WHERE state = 'Downloading'")
    suspend fun pauseAllDownloading(): Int

    @Query("UPDATE engine_transfers SET fileName = :fileName, destinationPath = :destinationPath WHERE id = :id AND state = 'Completed'")
    suspend fun renameCompleted(id: Long, fileName: String, destinationPath: String): Int

    @Query("DELETE FROM engine_transfers WHERE id = :id")
    suspend fun deleteById(id: Long)
}

@Entity(tableName = "download_metadata")
data class DownloadMetadata(
    @PrimaryKey val downloadId: Long,
    val sourceUrl: String,
    val fileName: String,
    val createdAtEpochMs: Long
)

@Dao
interface DownloadMetadataDao {
    @Insert(onConflict = OnConflictStrategy.REPLACE)
    suspend fun upsert(item: DownloadMetadata)

    @Query("SELECT * FROM download_metadata ORDER BY createdAtEpochMs DESC")
    suspend fun getAll(): List<DownloadMetadata>

    @Query("SELECT * FROM download_metadata WHERE downloadId = :downloadId LIMIT 1")
    suspend fun findById(downloadId: Long): DownloadMetadata?

    @Query("UPDATE download_metadata SET fileName = :fileName WHERE downloadId = :downloadId")
    suspend fun renameFile(downloadId: Long, fileName: String): Int

    @Query("DELETE FROM download_metadata WHERE downloadId = :downloadId")
    suspend fun deleteById(downloadId: Long)

    @Query("DELETE FROM download_metadata")
    suspend fun deleteAll()
}

@Database(
    entities = [DownloadMetadata::class, EngineTransfer::class],
    version = 3,
    exportSchema = false
)
abstract class PrismDatabase : RoomDatabase() {
    abstract fun downloadMetadataDao(): DownloadMetadataDao
    abstract fun engineTransferDao(): EngineTransferDao

    companion object {
        private val MIGRATION_1_2 = object : Migration(1, 2) {
            override fun migrate(database: SupportSQLiteDatabase) {
                database.execSQL("""CREATE TABLE IF NOT EXISTS engine_transfers (
                    id INTEGER NOT NULL PRIMARY KEY,
                    sourceUrl TEXT NOT NULL,
                    fileName TEXT NOT NULL,
                    destinationPath TEXT NOT NULL,
                    state TEXT NOT NULL,
                    downloadedBytes INTEGER NOT NULL,
                    totalBytes INTEGER,
                    createdAtEpochMs INTEGER NOT NULL,
                    errorMessage TEXT
                )""")
            }
        }

        private val MIGRATION_2_3 = object : Migration(2, 3) {
            override fun migrate(database: SupportSQLiteDatabase) {
                database.execSQL("ALTER TABLE engine_transfers ADD COLUMN priority INTEGER NOT NULL DEFAULT 1")
            }
        }

        @Volatile
        private var INSTANCE: PrismDatabase? = null

        fun getInstance(context: Context): PrismDatabase =
            INSTANCE ?: synchronized(this) {
                INSTANCE ?: Room.databaseBuilder(
                    context.applicationContext,
                    PrismDatabase::class.java,
                    "prism-downloads.db"
                ).addMigrations(MIGRATION_1_2, MIGRATION_2_3).build().also { INSTANCE = it }
            }
    }
}
