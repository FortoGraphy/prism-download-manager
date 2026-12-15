package site.prism.downloadmanager

import android.content.Context
import androidx.room.Dao
import androidx.room.Database
import androidx.room.Entity
import androidx.room.Insert
import androidx.room.OnConflictStrategy
import androidx.room.PrimaryKey
import androidx.room.Room
import androidx.room.RoomDatabase
import androidx.room.Query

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

    @Query("DELETE FROM download_metadata WHERE downloadId = :downloadId")
    suspend fun deleteById(downloadId: Long)

    @Query("DELETE FROM download_metadata")
    suspend fun deleteAll()
}

@Database(
    entities = [DownloadMetadata::class],
    version = 1,
    exportSchema = false
)
abstract class PrismDatabase : RoomDatabase() {
    abstract fun downloadMetadataDao(): DownloadMetadataDao

    companion object {
        @Volatile
        private var INSTANCE: PrismDatabase? = null

        fun getInstance(context: Context): PrismDatabase =
            INSTANCE ?: synchronized(this) {
                INSTANCE ?: Room.databaseBuilder(
                    context.applicationContext,
                    PrismDatabase::class.java,
                    "prism-downloads.db"
                ).build().also { INSTANCE = it }
            }
    }
}
