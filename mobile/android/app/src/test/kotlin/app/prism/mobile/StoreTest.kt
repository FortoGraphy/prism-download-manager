package app.prism.mobile

import app.prism.mobile.core.Phase
import app.prism.mobile.core.PrismStore
import app.prism.mobile.core.Problem
import app.prism.mobile.core.follow
import app.prism.mobile.core.moving
import app.prism.mobile.core.underWay
import app.prism.mobile.core.started
import app.prism.mobile.core.ffi.AppSettings
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Hold
import app.prism.mobile.core.ffi.MediaJob
import app.prism.mobile.core.ffi.MediaJobState
import app.prism.mobile.core.ffi.MobileDataQuestion
import app.prism.mobile.core.ffi.PrismException
import app.prism.mobile.core.ffi.ShareState
import app.prism.mobile.core.ffi.ShareUpdate
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.ItemKind
import app.prism.mobile.core.ffi.Progress
import app.prism.mobile.core.ffi.Snapshot
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.i18n.I18n
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test

class StoreTest {
    private fun item(id: String, status: Status = Status.DOWNLOADING, done: Long = 0) = Item(
        id, ItemKind.entries.first(), "https://example.com/$id", "example.com", "$id.zip", "/d/$id.zip", "/d", 100uL, done.toULong(), status, null, null, null, Fix.NONE,
        "compressed", null, "", null, 0, null, true, 8u, 0uL, null, false, 0, false, false, null, null, false, "file-archive", "type-archive",
    )

    private fun progress(id: String, done: Long) = Progress(id, Status.DOWNLOADING, done.toULong(), 100uL, 10uL, 9uL, 4u, null, null)

    // Only its identity matters here, and it has dozens of fields.
    private val settings: AppSettings = sun.misc.Unsafe::class.java.getDeclaredField("theUnsafe").run {
        isAccessible = true
        (get(null) as sun.misc.Unsafe).allocateInstance(AppSettings::class.java) as AppSettings
    }

    private fun snapshot(vararg items: Item) = Snapshot(items.toList(), emptyList(), emptyList(), settings, emptyList(), emptyList(), emptyList(), PrismStore.IDLE)

    private fun TestScope.store(first: Snapshot, next: () -> Snapshot = { first }): PrismStore {
        val store = PrismStore(now = { testScheduler.currentTime + 10_000 })
        var started = false
        backgroundScope.launch { store.run { if (started) next() else first.also { started = true } } }
        runCurrent()
        return store
    }

    /** Its file was just deleted and can still come back: no list, count or detail knows it meanwhile. */
    @Test fun hiddenOnesAreNowhereUntilTheyComeBack() = runTest {
        val s = store(snapshot(item("a", Status.COMPLETED), item("b")))
        s.hide("files") { it.id == "a" }
        runCurrent()
        assertEquals(listOf("b"), s.items.value.all.map { it.id })
        assertNull(s.items.value["a"])
        s.onEvent(Event.ItemsAdded(listOf(item("c"))))
        runCurrent()
        assertEquals("also in what comes later", listOf("b", "c"), s.items.value.all.map { it.id })
        s.hide("files", null)
        runCurrent()
        assertEquals(listOf("a", "b", "c"), s.items.value.all.map { it.id })
        // The end of one deleting says nothing about the next one.
        s.hide("later.1") { it.id == "a" }
        s.hide("later.2") { it.id == "b" }
        s.hide("later.1", null)
        runCurrent()
        assertEquals(listOf("a", "c"), s.items.value.all.map { it.id })
    }

    @Test fun startsWithTheSnapshot() = runTest {
        val s = store(snapshot(item("a"), item("b")))
        assertEquals(Phase.Ready, s.phase.value)
        assertEquals(listOf("a", "b"), s.items.value.all.map { it.id })
    }

    @Test fun unchangedRowsStayTheSame() = runTest {
        val s = store(snapshot(item("a"), item("b")))
        val a = s.items.value["a"]
        s.onEvent(Event.ItemsChanged(listOf(item("a"), item("b", Status.PAUSED))))
        runCurrent()
        assertSame(a, s.items.value["a"])
        assertEquals(Status.PAUSED, s.items.value["b"]!!.status)
        // Nothing new: not even the list changes.
        val list = s.items.value
        s.onEvent(Event.ItemsChanged(listOf(item("a"))))
        runCurrent()
        assertSame(list, s.items.value)
    }

    /** The core counts them all as running: it keeps a place for each. */
    @Test fun whatOnlyTriesAgainDoesNotRun() = runTest {
        val s = store(snapshot(item("a"), item("b", Status.RETRYING), item("c")).copy(activity = PrismStore.IDLE.copy(downloading = 3u)))
        assertEquals(2, s.activity.value.moving(s.trying.value))
        // Only the progress says that this one tries again; the item stays as it was.
        s.onEvent(Event.Progress(listOf(progress("a", 5).copy(status = Status.RETRYING))))
        advanceTimeBy(1000)
        assertEquals(1, s.activity.value.moving(s.trying.value))
        s.onEvent(Event.Progress(listOf(progress("a", 6), progress("b", 6))))
        advanceTimeBy(1000)
        assertEquals(3, s.activity.value.moving(s.trying.value))
        assertEquals("nothing runs", 0, PrismStore.IDLE.moving(1))
    }

    /** The icon says the number of the head and of the rows: one that tries again has its row too. */
    @Test fun theNumberIsTheSameWhileOneTriesAgain() {
        I18n.use(TestTexts.load("en"), TestTexts.load("en"))
        val three = PrismStore.IDLE.copy(downloading = 3u)
        assertEquals("Downloading 3 files", three.underWay(0))
        assertEquals("Downloading 3 files", three.underWay(1))
        assertEquals("Retrying", three.underWay(3))
        assertNull(PrismStore.IDLE.underWay(0))
    }

    @Test fun aLateItemDoesNotBringBackItsWaiting() = runTest {
        val waiting = item("a").copy(hold = Hold.WIFI)
        val s = store(snapshot(waiting, item("b")))
        assertEquals(Hold.WIFI, s.items.value["a"]!!.hold)
        // Wi-Fi is back, and then comes what was read before it.
        s.onEvent(Event.HoldsChanged(emptyMap()))
        s.onEvent(Event.ItemsChanged(listOf(waiting.copy(downloaded = 5uL))))
        runCurrent()
        assertEquals(null, s.items.value["a"]!!.hold)
        assertEquals(5uL, s.items.value["a"]!!.downloaded)
        // The other way round: it waits before the list knows it.
        s.onEvent(Event.HoldsChanged(mapOf("c" to Hold.POWER)))
        s.onEvent(Event.ItemsAdded(listOf(item("c"))))
        runCurrent()
        assertEquals(Hold.POWER, s.items.value["c"]!!.hold)
    }

    /** A link shared offline is only a row: its waiting comes with it, and no news about holds knows it. */
    @Test fun aLinkThatIsNotReadYetKeepsItsOwnWaiting() = runTest {
        val link = item("s", Status.QUEUED).copy(path = "", position = Long.MAX_VALUE, hold = Hold.OFFLINE)
        val s = store(snapshot(link, item("a").copy(hold = Hold.WIFI)))
        s.onEvent(Event.HoldsChanged(emptyMap()))
        s.onEvent(Event.ItemsAdded(listOf(link.copy(id = "t"))))
        runCurrent()
        assertEquals(listOf(Hold.OFFLINE, null, Hold.OFFLINE), s.items.value.all.map { it.hold })
        // It is read, and then the core has a download of the same id: that one doesn't wait.
        s.onEvent(Event.ItemsChanged(listOf(link.copy(status = Status.CONNECTING, hold = null))))
        runCurrent()
        assertNull(s.items.value["s"]!!.hold)
        s.onEvent(Event.ItemsChanged(listOf(item("s"), item("t"))))
        runCurrent()
        assertEquals(listOf(null, null, null), s.items.value.all.map { it.hold })
    }

    @Test fun progressComesAtMostTwiceASecond() = runTest {
        val s = store(snapshot(item("a")))
        val seen = ArrayList<ULong?>()
        backgroundScope.launch { s.progress("a").collect { seen += it?.downloaded } }
        runCurrent()
        repeat(100) {
            s.onEvent(Event.Progress(listOf(progress("a", it.toLong()))))
            runCurrent()
            advanceTimeBy(10)
        }
        advanceTimeBy(600)
        assertEquals(99uL, seen.last())
        assert(seen.size in 3..5) { "${seen.size} updates in a second" }
    }

    @Test fun speedWaitsForTheOtherNumbersButACountDoesNot() = runTest {
        val s = store(snapshot(item("a")).copy(activity = PrismStore.IDLE.copy(downloading = 1u)))
        fun say(count: UInt, speed: ULong) = s.onEvent(Event.Activity(PrismStore.IDLE.copy(downloading = count, speed = speed))).also { runCurrent() }
        advanceTimeBy(600)
        say(1u, 10uL)
        advanceTimeBy(100)
        say(1u, 20uL)
        assertEquals(10uL, s.activity.value.speed)
        advanceTimeBy(500)
        runCurrent()
        assertEquals(20uL, s.activity.value.speed)
        advanceTimeBy(600)
        say(1u, 30uL)
        advanceTimeBy(100)
        say(1u, 40uL)
        assertEquals(30uL, s.activity.value.speed)
        say(2u, 50uL)
        assertEquals(50uL, s.activity.value.speed)
        assertEquals(2u, s.activity.value.downloading)
        advanceTimeBy(600)
        // The older number doesn't come back.
        assertEquals(50uL, s.activity.value.speed)
    }

    /** While something runs, the summary comes with the progress and only so. */
    @Test fun theSummaryComesWithTheProgress() = runTest {
        val one = PrismStore.IDLE.copy(downloading = 1u)
        val s = store(snapshot(item("a")).copy(activity = one))
        advanceTimeBy(600)
        s.onEvent(Event.Progress(listOf(progress("a", 5)), one.copy(speed = 10uL, etaSecs = 7uL)))
        runCurrent()
        assertEquals(5uL, s.progress("a").value!!.downloaded)
        assertEquals(10uL, s.activity.value.speed)
        assertEquals(7uL, s.activity.value.etaSecs)
        // Only the speed moved, no row did.
        advanceTimeBy(600)
        s.onEvent(Event.Progress(emptyList(), one.copy(speed = 0uL)))
        runCurrent()
        assertEquals(0uL, s.activity.value.speed)
        assertEquals("what isn't in it still holds", 5uL, s.progress("a").value!!.downloaded)
        // Without a summary the last one holds.
        advanceTimeBy(600)
        s.onEvent(Event.Progress(listOf(progress("a", 6)), one.copy(speed = 20uL)))
        s.onEvent(Event.Progress(listOf(progress("a", 7))))
        runCurrent()
        assertEquals(20uL, s.activity.value.speed)
        assertEquals(7uL, s.progress("a").value!!.downloaded)
    }

    @Test fun anEmptyQuestionTakesTheOldOneAway() = runTest {
        val s = store(snapshot(item("a"), item("b")))
        s.onEvent(Event.HoldsChanged(mapOf("a" to Hold.WIFI, "b" to Hold.WIFI)))
        s.onEvent(Event.MobileDataQuestion(listOf("a", "b"), 70uL))
        runCurrent()
        assertEquals("what is left, as the core says it", 70uL, s.mobileDataQuestion.value!!.size)
        s.onEvent(Event.MobileDataQuestion(listOf("a", "b"), 60uL))
        runCurrent()
        assertEquals(60uL, s.mobileDataQuestion.value!!.size)
        s.onEvent(Event.MobileDataQuestion(emptyList(), null))
        runCurrent()
        assertNull(s.mobileDataQuestion.value)
        // "No", and then a tap on "Continue": the same question comes again and is shown again.
        s.onEvent(Event.MobileDataQuestion(listOf("a"), 50uL))
        runCurrent()
        s.answered(listOf("a"))
        runCurrent()
        assertNull(s.mobileDataQuestion.value)
        s.onEvent(Event.MobileDataQuestion(listOf("a"), 50uL))
        runCurrent()
        assertEquals(listOf("a"), s.mobileDataQuestion.value!!.ids)
    }

    @Test fun lastNumbersGoAwayWhenItEnds() = runTest {
        val s = store(snapshot(item("a")))
        s.onEvent(Event.Progress(listOf(progress("a", 50))))
        runCurrent()
        assertEquals(50uL, s.progress("a").value!!.downloaded)
        s.onEvent(Event.Progress(listOf(progress("a", 60))))
        s.onEvent(Event.ItemsChanged(listOf(item("a", Status.PAUSED, 60))))
        runCurrent()
        assertNull(s.progress("a").value)
        // Late news of a paused download changes nothing.
        s.onEvent(Event.Progress(listOf(progress("a", 61))))
        advanceTimeBy(500)
        assertNull(s.progress("a").value)
    }

    @Test fun holdsAndRemovals() = runTest {
        val s = store(snapshot(item("a", Status.QUEUED), item("b")))
        s.onEvent(Event.HoldsChanged(mapOf("a" to Hold.WIFI)))
        runCurrent()
        assertEquals(Hold.WIFI, s.items.value["a"]!!.hold)
        assertNull(s.items.value["b"]!!.hold)
        s.onEvent(Event.HoldsChanged(emptyMap()))
        s.onEvent(Event.ItemsRemoved(listOf("b", "never")))
        runCurrent()
        assertNull(s.items.value["a"]!!.hold)
        assertEquals(1, s.items.value.size)
    }

    @Test fun theMobileDataQuestionGoesAwayByItself() = runTest {
        val s = store(snapshot(item("a"), item("b"), item("c")))
        fun hold(vararg ids: String) = s.onEvent(Event.HoldsChanged(ids.associateWith { Hold.WIFI }))
        hold("a")
        s.onEvent(Event.MobileDataQuestion(listOf("a"), 100uL))
        runCurrent()
        assertEquals(100uL, s.mobileDataQuestion.value!!.size)
        // A new question is about all that wait and replaces the old one.
        hold("a", "b")
        s.onEvent(Event.MobileDataQuestion(listOf("a", "b"), 200uL))
        runCurrent()
        assertEquals(listOf("a", "b"), s.mobileDataQuestion.value!!.ids)
        assertEquals(200uL, s.mobileDataQuestion.value!!.size)
        // Wi-Fi is back.
        hold()
        runCurrent()
        assertNull(s.mobileDataQuestion.value)
        // A "no" stays a no while the file goes on waiting.
        hold("c")
        s.onEvent(Event.MobileDataQuestion(listOf("c"), null))
        runCurrent()
        s.answered(listOf("c"))
        assertNull(s.mobileDataQuestion.value)
        s.onEvent(Event.ItemsChanged(listOf(item("a", Status.PAUSED))))
        runCurrent()
        assertNull(s.mobileDataQuestion.value)
    }

    @Test fun anAnswerAboutOneLeavesTheOthersAsked() = runTest {
        val s = store(snapshot(item("a"), item("b")))
        s.onEvent(Event.HoldsChanged(mapOf("a" to Hold.WIFI, "b" to Hold.WIFI)))
        s.onEvent(Event.MobileDataQuestion(listOf("a", "b"), 200uL))
        runCurrent()
        s.answered(listOf("b"))
        runCurrent()
        assertEquals(listOf("a"), s.mobileDataQuestion.value!!.ids)
        assertEquals(100uL, s.mobileDataQuestion.value!!.size)
    }

    @Test fun aQuestionThatComesBeforeItsDownloadIsAsked() = runTest {
        val s = store(snapshot(item("a").copy(hold = Hold.WIFI)))
        s.onEvent(Event.HoldsChanged(mapOf("a" to Hold.WIFI, "b" to Hold.WIFI)))
        s.onEvent(Event.MobileDataQuestion(listOf("a", "b"), 200uL))
        runCurrent()
        assertEquals(listOf("a"), s.mobileDataQuestion.value!!.ids)
        s.onEvent(Event.ItemsAdded(listOf(item("b").copy(hold = Hold.WIFI))))
        runCurrent()
        assertEquals(listOf("a", "b"), s.mobileDataQuestion.value!!.ids)
    }

    /** After a restart nothing is sent again; what is open is in the snapshot. */
    @Test fun openQuestionsComeWithTheSnapshot() = runTest {
        val share = ShareUpdate("s1", "https://example.com/", ShareState.Working)
        val s = store(snapshot(item("a").copy(hold = Hold.WIFI), item("b")).copy(shares = listOf(share), mobileDataQuestion = MobileDataQuestion(listOf("a"), 100uL)))
        assertEquals(listOf("a"), s.mobileDataQuestion.value!!.ids)
        assertEquals(listOf(share), s.shares.value)
        s.onEvent(Event.SharesChanged(emptyList()))
        runCurrent()
        assertEquals(emptyList<ShareUpdate>(), s.shares.value)
    }

    @Test fun reloadReadsEverythingAgain() = runTest {
        val s = store(snapshot(item("a"), item("b"))) { snapshot(item("a"), item("c")) }
        val a = s.items.value["a"]
        s.onEvent(Event.Reload)
        runCurrent()
        assertEquals(listOf("a", "c"), s.items.value.all.map { it.id })
        assertSame(a, s.items.value["a"])
    }

    @Test fun onceEventsComeAfterTheState() = runTest {
        val s = store(snapshot(item("a")))
        var statusThen: Status? = null
        backgroundScope.launch { s.events.collect { if (it is Event.Completed) statusThen = s.items.value["a"]!!.status } }
        runCurrent()
        s.onEvent(Event.ItemsChanged(listOf(item("a", Status.COMPLETED, 100))))
        s.onEvent(Event.Completed(item("a", Status.COMPLETED, 100)))
        runCurrent()
        assertEquals(Status.COMPLETED, statusThen)
    }

    @Test fun oneBrokenReadDoesNotStopTheRest() = runTest {
        var reads = 0
        val s = store(snapshot(item("a"))) {
            if (++reads == 1) error("broken") else snapshot(item("a"), item("b"))
        }
        s.onEvent(Event.Reload)
        runCurrent()
        assertEquals(1, s.items.value.all.size)
        // It tries again by itself, and later events still come.
        advanceTimeBy(1500)
        runCurrent()
        assertEquals(2, s.items.value.all.size)
        s.onEvent(Event.ItemsChanged(listOf(item("a", Status.PAUSED))))
        runCurrent()
        assertEquals(Status.PAUSED, s.items.value["a"]!!.status)
    }

    /** What the user did must not wait without a word for a core that can't start. */
    @Test fun aCoreThatCannotStartSaysWhy() = runTest {
        val core = MutableStateFlow<String?>(null)
        val phase = MutableStateFlow<Phase>(Phase.Starting)
        val why = Problem(Problem.plain("The disk is full."), Fix.FREE_SPACE)
        // The first start is only slow: it waits for it.
        val patient = async { started(core, phase) { error("it starts already") } }
        runCurrent()
        assertEquals(false, patient.isCompleted)
        core.value = "core"
        assertEquals("core", patient.await())
        // A failed one is tried again, and only then the reason is said.
        core.value = null
        phase.value = Phase.Failed(why)
        var tries = 0
        val again = {
            tries++
            phase.value = Phase.Starting
            backgroundScope.launch {
                delay(100)
                if (tries == 1) phase.value = Phase.Failed(why) else core.value = "core"
            }
            Unit
        }
        val said = runCatching { started(core, phase, again) }.exceptionOrNull() as PrismException.Failed
        assertEquals(why, Problem.of(said))
        assertEquals("core", started(core, phase, again))
        assertEquals(2, tries)
    }

    private val working = ShareUpdate("s", "example.com", ShareState.Working)

    @Test fun aShareIsFollowedToItsEnd() = runTest {
        val s = store(snapshot())
        val seen = ArrayList<ShareState>()
        val job = backgroundScope.launch {
            follow(s) {
                // Known before the call even returns.
                s.onEvent(Event.Share(working.copy(id = "other", state = ShareState.Page("https://o.example"))))
                s.onEvent(Event.Share(working.copy(state = ShareState.Started(listOf(item("a"))))))
                kotlinx.coroutines.delay(50)
                working
            }.collect { seen += it.state }
        }
        advanceTimeBy(100)
        runCurrent()
        assertEquals(listOf(ShareState.Working, ShareState.Started(listOf(item("a")))), seen)
        assertEquals(true, job.isCompleted)
    }

    /** The call answers after a minute, but its download is in the list under the same id at once. */
    @Test fun aShareIsKnownBeforeItIsRead() = runTest {
        val s = store(snapshot())
        s.onEvent(Event.SharesChanged(listOf(working.copy(id = "older"))))
        runCurrent()
        val seen = ArrayList<ShareUpdate>()
        backgroundScope.launch {
            follow(s) {
                s.onEvent(Event.Share(working.copy(id = "older")))
                s.onEvent(Event.Share(working))
                delay(60_000)
                working.copy(state = ShareState.Started(listOf(item("s"))))
            }.collect { seen += it }
        }
        advanceTimeBy(1000)
        assertEquals(listOf(working), seen)
        advanceTimeBy(60_000)
        runCurrent()
        assertEquals(ShareState.Started(listOf(item("s"))), seen.last().state)
        assertEquals(2, seen.size)
    }

    /** No event tells that a conversion was put away. What runs meanwhile stays as the events say. */
    @Test fun aConversionThatWasPutAwayIsGone() = runTest {
        fun job(id: String, state: MediaJobState, progress: Double? = null) = MediaJob(id, "gif", "$id.mp4", listOf("/d/$id.mp4"), null, state, progress, null, 1uL, null, 0)
        val s = store(snapshot())
        val runs = job("b", MediaJobState.RUNNING, 0.5)
        for (j in listOf(job("a", MediaJobState.FAILED), runs, job("c", MediaJobState.DONE))) s.onEvent(Event.MediaJob(j))
        runCurrent()
        // The answer was made before the last news of the one that runs, and before a new one began.
        s.onEvent(Event.MediaJob(job("d", MediaJobState.QUEUED)))
        s.mediaLeft(listOf(job("b", MediaJobState.QUEUED), job("c", MediaJobState.DONE)))
        runCurrent()
        assertEquals(listOf("b", "c", "d"), s.mediaJobs.value.map { it.id })
        assertSame(runs, s.mediaJobs.value[0])
        s.mediaLeft(listOf(job("b", MediaJobState.QUEUED)))
        runCurrent()
        assertEquals(listOf("b", "d"), s.mediaJobs.value.map { it.id })
    }

    @Test fun aShareWhoseEventGotLostStillEnds() = runTest {
        val s = store(snapshot())
        val seen = ArrayList<ShareState>()
        s.onEvent(Event.SharesChanged(listOf(working)))
        runCurrent()
        val asked = backgroundScope.launch { follow(s) { working }.collect { seen += it.state } }
        advanceTimeBy(60_000)
        assertEquals(false, asked.isCompleted)
        val failed = ShareState.Page("https://example.com/")
        s.onEvent(Event.SharesChanged(listOf(working.copy(state = failed))))
        runCurrent()
        assertEquals(failed, seen.last())
        // And one that somebody put away meanwhile ends without an answer.
        val away = backgroundScope.launch { follow(s) { working.copy(id = "t") }.collect { seen += it.state } }
        advanceTimeBy(5000)
        runCurrent()
        assertEquals(true, away.isCompleted)
        assertEquals(ShareState.Working, seen.last())
    }
}
