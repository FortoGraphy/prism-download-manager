package app.prism.mobile.feature.downloads

import app.prism.mobile.TestTexts
import app.prism.mobile.components.fixable
import app.prism.mobile.core.Items
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Hold
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.ItemKind
import app.prism.mobile.core.ffi.MobileData
import app.prism.mobile.core.ffi.NetworkSettings
import app.prism.mobile.core.ffi.Progress
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.feature.tube.online
import app.prism.mobile.format.finishing
import app.prism.mobile.format.looks
import app.prism.mobile.format.numbers
import app.prism.mobile.format.progressLine
import app.prism.mobile.i18n.I18n
import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ListTest {
    private fun item(id: String, status: Status = Status.PAUSED, done: Long = 0, kind: ItemKind = ItemKind.HTTP, referer: String? = null, queue: String? = null) = Item(
        id, kind, "https://cdn.example.com/$id?token=old", "example.com", "$id.zip", "/d/$id.zip", "/d", 100uL, done.toULong(), status, null, null, null, Fix.NONE,
        "compressed", queue, "", referer, 0, null, true, 8u, 0uL, null, false, 0, false, false, null, null, false, "file-archive", "type-archive",
    )

    private fun progress(id: String, speed: Long, done: Long = 1) = Progress(id, Status.DOWNLOADING, done.toULong(), 100uL, speed.toULong(), 9uL, 4u, null, null)

    /** The speeds change with every look, as they do while the list is being sorted. */
    @Test
    fun sorting_by_speed_takes_every_number_once() {
        val all = (1..200).map { item("i$it", Status.PAUSED) }
        val looks = HashMap<String, Int>()
        for (sort in listOf(Sort.Speed, Sort.Progress, Sort.Left)) {
            looks.clear()
            listing(all, Wanted(sort = sort), emptySet(), { id -> progress(id, (looks.merge(id, 1, Int::plus)!! * 7919L * id.hashCode()) and 0xffff) }, Locale.ENGLISH)
            assertEquals(sort.name, setOf(1), looks.values.toSet())
        }
    }

    /** Before the core has read the list, "nothing here" isn't known yet. */
    @Test
    fun an_unread_list_is_not_an_empty_one() {
        val make = { all: List<Item> -> listing(all, Wanted(), emptySet(), { null }, Locale.ENGLISH) }
        assertNull(listed(Items.NONE, make))
        assertEquals(0, listed(Items(emptyMap()), make)?.total)
        assertEquals(1, listed(Items(mapOf("a" to item("a"))), make)?.total)
    }

    /** "Stopped" would say that somebody stopped it. */
    @Test
    fun what_was_put_aside_was_not_stopped() {
        I18n.use(TestTexts.load("cs"), TestTexts.load("en"))
        val queued = item("a", Status.IDLE, queue = "main")
        assertEquals("Přidáno do fronty", brief(listOf(queued, item("b", Status.IDLE, queue = "main"))))
        assertEquals("Přidáno", brief(listOf(item("a", Status.IDLE))))
        assertEquals("Zastaveno", brief(listOf(item("a", Status.IDLE, done = 5))))
    }

    private fun problem(fix: Fix) = Problem(Problem.unknown, fix)

    @Test
    fun a_download_that_cannot_be_written_is_offered_another_folder() {
        assertEquals(Fix.CHOOSE_FOLDER, problem(Fix.CHOOSE_FOLDER).fixable(item("a", Status.FAILED)).fix)
        // Data on the disk are bound to their folder, and without a download there is nothing to move.
        assertEquals(Fix.RETRY, problem(Fix.CHOOSE_FOLDER).fixable(item("a", Status.FAILED, done = 5)).fix)
        assertEquals(Fix.RETRY, problem(Fix.CHOOSE_FOLDER).fixable(null).fix)
        assertEquals(Fix.CHOOSE_QUALITY, problem(Fix.CHOOSE_QUALITY).fixable(item("a", Status.FAILED, kind = ItemKind.VIDEO)).fix)
        assertEquals(Fix.RETRY, problem(Fix.CHOOSE_QUALITY).fixable(item("a", Status.FAILED)).fix)
    }

    @Test
    fun the_browser_helps_only_with_a_page_to_open() {
        assertEquals("https://example.com/page", page(item("a", referer = "https://example.com/page")))
        assertEquals(Fix.RETRY, problem(Fix.OPEN_BROWSER).online().fix)
        assertEquals(Fix.OPEN_BROWSER, problem(Fix.OPEN_BROWSER).online("https://example.com/v").fix)
        assertEquals(Fix.RETRY, problem(Fix.NETWORK_SETTINGS).online("https://example.com/v").fix)
    }

    @Test
    fun a_long_text_is_not_saved_with_the_screen() {
        assertEquals("https://example.com", Pasted.get(Pasted.put("https://example.com")))
        val long = "https://example.com/a ".repeat(9000)
        val key = Pasted.put(long)
        assertTrue(key.length < 10)
        assertEquals(long, Pasted.get(key))
        assertEquals(null, Pasted.get(null))
        assertEquals(null, Pasted.get("#999"))
    }

    /** "#0" is the key of a kept text, and people copy hashtags with links. */
    @Test
    fun a_text_that_begins_with_a_hashtag_is_not_lost() {
        for (text in listOf("#music https://example.com/a.mp3", "#", "#0")) assertEquals(text, Pasted.get(Pasted.put(text)))
    }

    @Test
    fun a_broken_proxy_leads_to_its_settings() {
        val core = java.io.File(System.getProperty("prism.repo"), "crates/prism-mobile/src/texts.rs").readText()
        val said = Regex("\"(Prism can't connect through your proxy\\.[^\"]*)\"").find(core)!!.groupValues[1]
        assertTrue(Problem(Problem.plain(said)).proxy)
        assertFalse(problem(Fix.RETRY).proxy)
    }

    @Test
    fun only_what_has_nothing_yet_is_being_looked_for() {
        assertTrue(item("a", Status.CONNECTING).looks(null))
        assertFalse(item("a", Status.DOWNLOADING).looks(null))
        assertFalse(item("a", Status.CONNECTING, done = 1).looks(null))
        assertFalse(item("a", Status.CONNECTING).looks(progress("a", 1)))
        assertFalse(item("a", Status.PAUSED).looks(null))
    }

    /** A yes for one download counts, also for a torrent that Settings keep to Wi-Fi; not when nothing may use mobile data. */
    @Test
    fun aYesIsOfferedOnlyWhereItHelps() {
        val file = item("a", Status.QUEUED).copy(hold = Hold.WIFI)
        val torrent = item("b", Status.QUEUED, kind = ItemKind.TORRENT).copy(hold = Hold.WIFI, wifiBySettings = true)
        val ask = NetworkSettings(MobileData.ASK, 100u, false, true)
        val closed = ask.copy(policy = MobileData.WIFI_ONLY)
        for (i in listOf(file, torrent)) for (act in listOf(Act.MobileData, Act.WifiOnly)) {
            assertTrue(act in acts(listOf(i), network = ask))
            assertFalse(act in acts(listOf(i), network = closed))
        }
        assertFalse(Act.MobileData in acts(listOf(item("c", Status.QUEUED)), network = ask))
        assertEquals(listOf(false, true, true), listOf(file, torrent, file.copy(wifiOnly = true)).map { it.onWifi })
    }

    /** "torrent:Holiday" isn't a link anybody could use. */
    @Test
    fun aTorrentFromAFileHasNoLink() {
        val file = item("a", kind = ItemKind.TORRENT).copy(url = "torrent:Holiday")
        assertNull(file.link)
        assertFalse(Act.CopyLink in acts(listOf(file)))
        assertEquals("magnet:?xt=1", file.copy(url = "magnet:?xt=1").link)
        assertNull(item("b", kind = ItemKind.RECEIVED).link)
    }

    /** What runs is a row here too: the beams are on the home screen. */
    @Test
    fun allDownloadsHaveARowForEverything() {
        val run = item("a", Status.DOWNLOADING)
        val done = item("b", Status.COMPLETED).copy(category = "music", tint = "type-audio")
        fun made(all: List<Item>, w: Wanted) = listing(all, w, emptySet(), { null }, Locale.ENGLISH)
        assertEquals(listOf("a", "b"), made(listOf(done, run), Wanted()).rows.map { it.id })
        assertFalse(made(listOf(run), Wanted(Shelf.Unfinished)).nothing)
        assertTrue(made(listOf(run, done), Wanted(Shelf.Unfinished, category = "music")).nothing)
        assertTrue(made(listOf(run), Wanted(search = "xyz")).nothing)
        assertFalse(made(listOf(run), Wanted(search = "a.zip")).nothing)
        assertEquals(listOf("b"), made(listOf(done, run), Wanted(kind = "type-audio")).rows.map { it.id })
        // The last of its kind was removed: all of them show again.
        assertEquals(null, made(listOf(run), Wanted(kind = "type-audio")).wanted.kind)
    }

    /** Every download has one place at home, and only one. */
    @Test
    fun theHomeScreenSaysWhatHappensNow() {
        fun at(i: Item, time: Long) = i.copy(addedAt = time, finishedAt = if (i.status == Status.COMPLETED) time else null)
        val all = listOf(
            at(item("run1", Status.DOWNLOADING), 1), at(item("run2", Status.CONNECTING), 2), at(item("run3", Status.PROCESSING), 3), at(item("run4", Status.DOWNLOADING), 4), at(item("run5", Status.RETRYING), 5),
            at(item("system", Status.QUEUED).copy(hold = Hold.SYSTEM), 6), at(item("wifi", Status.QUEUED).copy(hold = Hold.WIFI), 7), at(item("bad", Status.FAILED), 8),
            at(item("offline", Status.QUEUED).copy(hold = Hold.OFFLINE), 9), at(item("queued", Status.QUEUED), 10), at(item("paused"), 11), at(item("binned", Status.FAILED).copy(trashed = true), 12),
        ) + (1..7).map { at(item("done$it", Status.COMPLETED), 20L + it) }
        val n = now(all)
        assertEquals(listOf("run5", "run4", "run3", "run2"), n.running.map { it.id })
        assertEquals(listOf("run1", "system"), n.more.map { it.id })
        assertEquals(listOf("bad", "wifi"), n.need.map { it.id })
        assertEquals("what was paused stands under what goes on by itself", listOf("offline", "queued", "paused"), n.waiting.map { it.id })
        assertEquals(listOf("done7", "done6", "done5", "done4", "done3"), n.recent.map { it.id })
        assertEquals(listOf(18, 1, 1), listOf(n.total, n.trashed, n.stands))
        val ids = (n.running + n.rows).map { it.id }
        assertEquals(ids.size, ids.toSet().size)
        // Just finished: a beam for a moment longer, and no row meanwhile.
        val last = now(all, setOf("done7"))
        assertEquals("done7", last.running.first().id)
        assertFalse(last.recent.any { it.id == "done7" })
    }

    /** What the user has paused isn't about to begin. */
    @Test
    fun theHeadingSaysWhetherTheyWaitOrStand() {
        val queued = item("a", Status.QUEUED)
        val offline = item("b", Status.QUEUED).copy(hold = Hold.OFFLINE)
        fun heading(vararg all: Item) = now(all.toList()).standing
        assertEquals("Waiting", heading(queued, offline))
        assertEquals("Paused", heading(item("c"), item("d", Status.IDLE)))
        assertEquals("Waiting and paused", heading(queued, item("c")))
        assertEquals("the filter has both, always", "Waiting and paused", Shelf.Waiting.label)
    }

    /** One order over finished and unfinished ones; what has no number is at the end both ways. */
    @Test
    fun anAskedOrderGoesOverAllOfThem() {
        val all = listOf(
            item("small", Status.DOWNLOADING).copy(size = 5uL), item("none", Status.DOWNLOADING).copy(size = null), item("big", Status.COMPLETED).copy(size = 900uL),
            item("middle", Status.COMPLETED, done = 70).copy(size = null), item("larger").copy(size = 300uL),
        )
        val speeds = mapOf("small" to 20L, "none" to 700L)
        fun order(sort: Sort, up: Boolean) = listing(all, Wanted(sort = sort, ascending = up), emptySet(), { id -> speeds[id]?.let { progress(id, it).copy(size = null, etaSecs = if (id == "none") null else 9uL) } }, Locale.ENGLISH).rows.map { it.id }
        assertEquals(listOf("big", "larger", "middle", "small", "none"), order(Sort.Size, false))
        assertEquals(listOf("small", "middle", "larger", "big", "none"), order(Sort.Size, true))
        assertEquals(listOf("none", "small"), order(Sort.Speed, false).take(2))
        assertEquals(listOf("small", "none"), order(Sort.Speed, true).take(2))
        assertEquals("small", order(Sort.Left, true).first())
        assertEquals("small", order(Sort.Left, false).first())
        assertEquals("what ends first", true, Sort.Left.ascending)
        // As they came, what isn't finished stays on top.
        assertEquals(setOf("big", "middle"), order(Sort.Added, false).takeLast(2).toSet())
    }

    /** "Download again" is for what was downloaded at least in part. */
    @Test
    fun whatNeverStartedIsNotDownloadedAgain() {
        for (s in listOf(Status.IDLE, Status.QUEUED, Status.PAUSED)) assertFalse("$s", Act.Again in acts(listOf(item("a", s))))
        assertTrue("it was started once", Act.Again in acts(listOf(item("a", Status.PAUSED).copy(lastTryAt = 1))))
        assertTrue(Act.Again in acts(listOf(item("a", Status.PAUSED, done = 5))))
        assertTrue(Act.Again in acts(listOf(item("a", Status.FAILED))))
        assertTrue(Act.Again in acts(listOf(item("a", Status.COMPLETED))))
        assertTrue("among several one is enough", Act.Again in acts(listOf(item("a", Status.IDLE), item("b", Status.COMPLETED))))
        assertFalse(Act.Again in acts(listOf(item("a", Status.COMPLETED), item("b", Status.COMPLETED, kind = ItemKind.RECEIVED))))
    }

    /** Only the queue starts what stands in it, so the row says which one it is. */
    @Test
    fun whatStandsInAQueueSaysWhichOne() {
        I18n.use(TestTexts.load("en"), TestTexts.load("en"))
        val i = item("a", Status.IDLE, queue = "main").copy(size = 41_943_040uL)
        assertEquals("Stopped · 40.0\u00A0MB · Main queue", progressLine(i, null, queue = "Main queue"))
        assertEquals("Stopped · 40.0\u00A0MB", progressLine(i, null))
        assertEquals("Paused · 40.0\u00A0MB", progressLine(i.copy(status = Status.PAUSED), null, queue = "Main queue"))
        assertEquals("Queued · 40.0\u00A0MB", progressLine(i.copy(status = Status.QUEUED), null, queue = "Main queue"))
    }

    /** Nothing that needs a download is offered where the core has none yet. */
    @Test
    fun aLinkThatIsNotReadYetCanOnlyBeCopiedAndDeleted() {
        val link = item("s", Status.QUEUED).copy(path = "", position = Long.MAX_VALUE, hold = Hold.OFFLINE)
        assertEquals(listOf(Act.CopyLink, Act.Delete), acts(listOf(link)))
        assertEquals(Tap.Delete, link.tap(false))
        assertEquals("with one that goes, that one can be paused", listOf(Act.Pause, Act.CopyLink, Act.Delete), acts(listOf(link, item("a", Status.DOWNLOADING))))
        assertEquals("without an address there is nothing to copy", listOf(Act.Delete), acts(listOf(link.copy(url = ""))))
        assertEquals("Waiting", now(listOf(link)).standing)
        val paused = link.copy(status = Status.PAUSED, hold = null)
        assertEquals(Tap.Resume, paused.tap(false))
        assertEquals(listOf(Act.Resume, Act.CopyLink, Act.Delete), acts(listOf(paused)))
    }

    /** "All 13, Completed 13" is one thing twice. */
    @Test
    fun oneGroupNeedsNoFilters() {
        assertEquals(emptyList<Shelf>(), shelves(mapOf(Shelf.All to 13, Shelf.Completed to 13), Shelf.All))
        assertEquals(emptyList<Shelf>(), shelves(mapOf(Shelf.All to 2, Shelf.Unfinished to 2, Shelf.Waiting to 2), Shelf.All))
        assertEquals(listOf(Shelf.All, Shelf.Unfinished, Shelf.Completed), shelves(mapOf(Shelf.All to 3, Shelf.Unfinished to 1, Shelf.Completed to 2), Shelf.All))
        assertEquals("the way to the trash stays", listOf(Shelf.All, Shelf.Completed, Shelf.Trash), shelves(mapOf(Shelf.All to 3, Shelf.Completed to 3, Shelf.Trash to 1), Shelf.All))
        assertEquals("and back from what was chosen", listOf(Shelf.All, Shelf.Completed), shelves(mapOf(Shelf.All to 3, Shelf.Completed to 3), Shelf.Completed))
    }

    /** "Joining video and sound" isn't 100 % of anything. */
    @Test
    fun whatIsBeingFinishedHasNoPercent() {
        val i = item("a", Status.PROCESSING, done = 100)
        val p = progress("a", 0, 100).copy(status = Status.PROCESSING)
        assertTrue(finishing(i, p))
        assertTrue(finishing(i, null))
        assertFalse(finishing(i, p.copy(fraction = 0.4)))
        assertFalse(finishing(item("a", Status.DOWNLOADING, done = 5), progress("a", 1, 5)))
        assertFalse(finishing(item("a", Status.COMPLETED, done = 100), p))
        // Nor does it have a speed or a time left any more.
        val n = numbers(i, p.copy(speed = 2_700_000uL, etaSecs = 3uL))
        assertEquals(0L, n.speed)
        assertNull(n.etaSecs)
        assertEquals(700L, numbers(item("a", Status.DOWNLOADING, done = 5), progress("a", 700, 5)).speed)
    }

    /** One without a size or a speed stands beside those that have them, in every order. */
    @Test
    fun whatIsNotKnownCanBeSortedToo() {
        val all = listOf(item("a", Status.DOWNLOADING), item("b").copy(size = null), item("c", Status.COMPLETED).copy(size = 5uL), item("d").copy(size = 900uL))
        for (sort in Sort.entries) for (up in listOf(true, false)) {
            val rows = listing(all, Wanted(sort = sort, ascending = up), emptySet(), { id -> if (id == "a") progress(id, 700) else null }, Locale.ENGLISH).rows.map { it.id }
            assertEquals("$sort", setOf("a", "b", "c", "d"), rows.toSet())
        }
        assertEquals("a", listing(all, Wanted(sort = Sort.Speed), emptySet(), { id -> if (id == "a") progress(id, 700) else null }, Locale.ENGLISH).rows.first().id)
    }
}
