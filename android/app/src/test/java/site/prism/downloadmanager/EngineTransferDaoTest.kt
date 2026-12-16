package site.prism.downloadmanager

import androidx.room.Room
import androidx.test.core.app.ApplicationProvider
import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.coroutineScope
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class EngineTransferDaoTest {
    private lateinit var database: PrismDatabase
    private lateinit var dao: EngineTransferDao

    @Before
    fun setUp() {
        database = Room.inMemoryDatabaseBuilder(
            ApplicationProvider.getApplicationContext<Context>(),
            PrismDatabase::class.java
        ).allowMainThreadQueries().build()
        dao = database.engineTransferDao()
    }

    @After
    fun tearDown() {
        database.close()
    }

    @Test
    fun concurrentClaimsAreUniqueAndFollowFifoOrder() = runBlocking {
        listOf(13L, 11L, 12L).forEachIndexed { index, id ->
            dao.upsert(transfer(id = id, createdAt = (index + 1).toLong()))
        }

        val claimedIds = coroutineScope {
            (1..3).map {
                async(Dispatchers.IO) { dao.claimNextQueued()?.id }
            }.awaitAll()
        }

        assertEquals(setOf(11L, 12L, 13L), claimedIds.toSet())
        assertEquals(emptyList<EngineTransfer>(), dao.getAll().filter { it.state == "Queued" })
    }

    @Test
    fun sequentialClaimsFollowCreationTimeThenId() = runBlocking {
        dao.upsert(transfer(id = 13L, createdAt = 1L))
        dao.upsert(transfer(id = 11L, createdAt = 1L))
        dao.upsert(transfer(id = 12L, createdAt = 2L))

        assertEquals(11L, dao.claimNextQueued()?.id)
        assertEquals(13L, dao.claimNextQueued()?.id)
        assertEquals(12L, dao.claimNextQueued()?.id)
        assertEquals(null, dao.claimNextQueued())
    }

    @Test
    fun conditionalWritesCannotOverwritePausedOrCancelledTransfers() = runBlocking {
        dao.upsert(transfer(id = 21L, state = "Paused"))
        dao.upsert(transfer(id = 22L, state = "Cancelled"))

        for (id in listOf(21L, 22L)) {
            assertEquals(0, dao.updateProgress(id, 100L, 200L))
            assertEquals(0, dao.completeTransfer(id, 200L, 200L))
            assertEquals(0, dao.finishTransferWithError(id, "Failed", "late failure"))
            assertEquals(0, dao.requeueInterrupted(id))
        }

        assertEquals("Paused", dao.findById(21L)?.state)
        assertEquals("Cancelled", dao.findById(22L)?.state)
    }

    @Test
    fun downloadingTransferAcceptsProgressAndOnlyOneTerminalTransition() = runBlocking {
        dao.upsert(transfer(id = 31L, state = "Downloading"))

        assertEquals(1, dao.updateProgress(31L, 50L, 100L))
        assertEquals(1, dao.completeTransfer(31L, 100L, 100L))
        assertEquals(0, dao.finishTransferWithError(31L, "Failed", "late error"))
        assertEquals(0, dao.requeueInterrupted(31L))
        assertEquals("Completed", dao.findById(31L)?.state)
        assertNotEquals("Failed", dao.findById(31L)?.state)
    }

    @Test
    fun renameOnlyChangesCompletedTransfers() = runBlocking {
        dao.upsert(transfer(id = 41L, state = "Queued"))
        dao.upsert(transfer(id = 42L, state = "Completed"))

        assertEquals(0, dao.renameCompleted(41L, "queued-renamed.bin", "/tmp/queued-renamed.bin"))
        assertEquals(1, dao.renameCompleted(42L, "finished-renamed.bin", "/tmp/finished-renamed.bin"))
        assertEquals("finished-renamed.bin", dao.findById(42L)?.fileName)
        assertEquals("/tmp/finished-renamed.bin", dao.findById(42L)?.destinationPath)
    }


    @Test
    fun queuedTransfersAreClaimedByPriorityThenFifoOrder() = runBlocking {
        dao.upsert(transfer(id = 51L, createdAt = 1L))
        dao.upsert(transfer(id = 52L, createdAt = 2L))
        dao.upsert(transfer(id = 53L, createdAt = 3L).copy(priority = PrismDownloadService.PRIORITY_HIGH))
        dao.upsert(transfer(id = 54L, createdAt = 4L).copy(priority = PrismDownloadService.PRIORITY_LOW))

        assertEquals(53L, dao.claimNextQueued()?.id)
        assertEquals(51L, dao.claimNextQueued()?.id)
        assertEquals(52L, dao.claimNextQueued()?.id)
        assertEquals(54L, dao.claimNextQueued()?.id)
    }

    @Test
    fun priorityCanOnlyChangeWhileTransferIsQueued() = runBlocking {
        dao.upsert(transfer(id = 61L, state = "Queued"))
        dao.upsert(transfer(id = 62L, state = "Downloading"))

        assertEquals(1, dao.updatePriority(61L, PrismDownloadService.PRIORITY_HIGH))
        assertEquals(0, dao.updatePriority(62L, PrismDownloadService.PRIORITY_HIGH))
        assertEquals(PrismDownloadService.PRIORITY_HIGH, dao.findById(61L)?.priority)
        assertEquals(PrismDownloadService.PRIORITY_NORMAL, dao.findById(62L)?.priority)
    }


    @Test
    fun foregroundServiceTimeoutPauseCannotBeOverwrittenByWorkerCancellation() = runBlocking {
        dao.upsert(
            transfer(id = 70L, state = "Downloading").copy(
                downloadedBytes = 256L,
                totalBytes = 1024L
            )
        )

        // Android 15 dataSync timeout first persists the transfer as Paused.
        assertEquals(1, dao.updateActiveState(70L, "Paused"))
        // The worker may observe cancellation after the service has paused the row.
        assertEquals(0, dao.finishTransferWithError(70L, "Cancelled", "Download cancelled."))

        val saved = dao.findById(70L)
        assertEquals("Paused", saved?.state)
        assertEquals(256L, saved?.downloadedBytes)
        assertEquals(1024L, saved?.totalBytes)
    }

    @Test
    fun foregroundServiceTimeoutAtomicallyPausesOnlyDownloadingTransfers() = runBlocking {
        dao.upsert(transfer(id = 81L, state = "Downloading"))
        dao.upsert(transfer(id = 82L, state = "Downloading"))
        dao.upsert(transfer(id = 83L, state = "Queued"))
        dao.upsert(transfer(id = 84L, state = "Completed"))

        assertEquals(2, dao.pauseAllDownloading())
        assertEquals("Paused", dao.findById(81L)?.state)
        assertEquals("Paused", dao.findById(82L)?.state)
        assertEquals("Queued", dao.findById(83L)?.state)
        assertEquals("Completed", dao.findById(84L)?.state)
    }

    @Test
    fun interruptedTransferRecoveryPreservesPartialProgressAndPriority() = runBlocking {
        dao.upsert(
            transfer(id = 71L, state = "Downloading").copy(
                downloadedBytes = 2_000_000_000L,
                totalBytes = 5_000_000_000L,
                priority = PrismDownloadService.PRIORITY_HIGH,
                errorMessage = "process stopped"
            )
        )

        assertEquals(1, dao.requeueInterrupted(71L))
        val recovered = dao.findById(71L)
        assertEquals("Queued", recovered?.state)
        assertEquals(2_000_000_000L, recovered?.downloadedBytes)
        assertEquals(5_000_000_000L, recovered?.totalBytes)
        assertEquals(PrismDownloadService.PRIORITY_HIGH, recovered?.priority)
        assertEquals(null, recovered?.errorMessage)
    }

    private fun transfer(
        id: Long,
        createdAt: Long = id,
        state: String = "Queued"
    ) = EngineTransfer(
        id = id,
        sourceUrl = "https://example.com/$id.bin",
        fileName = "$id.bin",
        destinationPath = "/tmp/$id.bin",
        state = state,
        downloadedBytes = 0L,
        totalBytes = null,
        createdAtEpochMs = createdAt
    )
}
