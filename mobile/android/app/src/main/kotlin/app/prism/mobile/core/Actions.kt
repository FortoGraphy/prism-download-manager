package app.prism.mobile.core

import android.content.Intent
import android.net.Uri
import app.prism.mobile.PrismApp
import app.prism.mobile.components.openSettings
import app.prism.mobile.core.ffi.Ask
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.MediaJob
import app.prism.mobile.core.ffi.MediaJobState
import app.prism.mobile.core.ffi.Prism
import app.prism.mobile.core.ffi.PrismException
import app.prism.mobile.core.ffi.ShareState
import app.prism.mobile.core.ffi.ShareUpdate
import app.prism.mobile.core.ffi.Start
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.feature.downloads.link
import app.prism.mobile.feature.files.Library
import app.prism.mobile.feature.player.player
import app.prism.mobile.format.Tone
import app.prism.mobile.format.title
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.Links
import app.prism.mobile.nav.Route
import app.prism.mobile.service.Topic
import app.prism.mobile.share.Given
import app.prism.mobile.share.SharedFiles
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.channelFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * What the user does with downloads from any screen. It goes on when the screen closes, and what
 * doesn't work is said at the bottom of the screen.
 */
class Actions(private val app: PrismApp) {
    /** A tap that needs no answer when it works. */
    fun run(block: suspend (Prism) -> Unit) {
        app.scope.launch {
            try {
                app.core.call(block)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                val p = Problem.of(e)
                if (p.proxy) app.messages.toast(p.text.tr(), "status-error", Tone.Danger, t("Open settings")) { Links.proxy(app) }
                else app.messages.problem(p.let { if (it.fix in HERE) it else it.copy(fix = Fix.RETRY) }) { fix ->
                    if (!app.openSettings(fix)) run(block)
                }
            }
        }
    }

    fun pause(vararg ids: String) = run { it.pauseItems(ids.toList()) }

    fun resume(vararg ids: String) = run { it.startItems(ids.toList()) }

    private var deletions = 0

    /**
     * Before something new is downloaded. What was deleted a moment ago can still come back, so the core
     * has it in its list yet: it would only start that one again, and lose it with the rest.
     */
    suspend fun settle() = withContext(Dispatchers.Main) {
        app.later.now(DELETED)
        Library.settle()
    }

    /**
     * The downloads and their files. The core can't give them back, so it happens a while later:
     * the list is without them at once, those that run stop, and Undo puts all of it back.
     */
    fun deleteWithFiles(items: List<Item>) {
        if (items.isEmpty()) return
        val ids = items.mapTo(HashSet()) { it.id }
        val ran = items.filter { it.status.isActive() }.map { it.id }
        if (ran.isNotEmpty()) run { it.pauseItems(ran) }
        app.player.filesChanged(items.mapTo(HashSet()) { it.path }, forget = false)
        // Of its own: the end of one that was deleted before must not show these again.
        val mine = "later." + ++deletions
        app.store.hide(mine) { it.id in ids }
        val text = items.singleOrNull()?.let { t("Deleted with files: {name}", "name" to it.title) } ?: t("{count} downloads deleted with files", "count" to items.size)
        app.later.run(DELETED, text, back = {
            app.store.hide(mine, null)
            if (ran.isNotEmpty()) run { it.startItems(ran) }
        }) {
            try {
                app.core.call { it.deleteItems(ids.toList(), true, false) }
            } catch (e: Exception) {
                app.messages.problem(Problem.of(e))
            } finally {
                app.store.hide(mine, null)
            }
        }
    }

    /**
     * Takes downloads off the list. The core says whether it can bring them back: only then Undo
     * is offered. Ask first (see [deletesForGood]) when it can't.
     */
    fun delete(items: List<Item>, files: Boolean = false, permanent: Boolean = false) = run { core ->
        val ids = items.map { it.id }
        val undo = core.deleteItems(ids, files, permanent)
        // Of a link that wasn't read yet the core may keep nothing: then it is shared once more.
        val unread = items.filter { it.unread }
        val links = if (undo && unread.size == items.size) emptyList() else unread.mapNotNull { it.link }
        val back = undo || links.size == items.size
        val text = items.singleOrNull()?.let { t("Removed: {name}", "name" to it.title) } ?: t("{count} downloads removed", "count" to items.size)
        app.scope.launch {
            if (back) app.messages.undo(text) {
                run { c ->
                    if (undo) c.restoreItems(ids)
                    for (l in links) c.share(l, null)
                }
            } else app.messages.toast(text, "trash")
        }
    }

    /**
     * Begins a conversion of [paths]. One of the same files that failed before is no news any more,
     * so it goes from the list.
     */
    suspend fun media(paths: List<String>, begin: (Prism) -> List<MediaJob>): List<MediaJob> {
        val old = app.store.mediaJobs.value.filter { it.state == MediaJobState.FAILED && it.inputs.any { p -> p in paths } }
        return app.core.call { core ->
            begin(core).also { for (j in old) app.store.mediaLeft(core.mediaDismiss(j.id)) }
        }
    }

    /** The cross of a conversion: one that still goes on is stopped, one that is over is put away. */
    fun close(job: MediaJob) = run { core -> if (job.state.isOver()) app.store.mediaLeft(core.mediaDismiss(job.id)) else core.mediaCancel(job.id) }

    /**
     * Gives the core what was shared or pasted, and follows it until it's clear what it is. The core
     * gets it also when nobody follows any more: a sheet can be closed before the core has started.
     *
     * @param storage Whether to ask first for the right to save files.
     */
    fun share(text: String, title: String? = null, storage: Boolean = false): Flow<ShareUpdate> = follow(app.store) {
        app.scope.async {
            if (storage) app.asks.storage()
            settle()
            app.core.call { it.share(text, title) }
        }.await()
    }

    /** What came of files another app shared: the answer, and how many of them were of no use. */
    class FromFiles(val updates: Flow<ShareUpdate>, val left: Int)

    /**
     * Files from another app: torrents start, texts are read for their links. When only some of them
     * are of use, those are taken. The work goes on without the caller: a sheet closed while another
     * app still hands its files over must not lose them. What needs a person is then said elsewhere.
     */
    suspend fun shareFiles(files: List<Uri>): FromFiles {
        // The right to read them ends with the sheet, so Prism gives it to itself for as long as it reads.
        val mine = files.take(SharedFiles.MOST).filter { runCatching { app.grantUriPermission(app.packageName, it, Intent.FLAG_GRANT_READ_URI_PERMISSION) }.isSuccess }
        fun over() = mine.forEach { runCatching { app.revokeUriPermission(app.packageName, it, Intent.FLAG_GRANT_READ_URI_PERMISSION) } }
        val work = app.scope.async {
            app.asks.storage()
            takeFiles(files)
        }
        val got = try {
            work.await()
        } catch (e: CancellationException) {
            app.scope.launch {
                alone(work.await(), files.size)
                over()
            }
            throw e
        }
        over()
        val texts = got.texts.joinToString("\n")
        fun said(state: ShareState) = flowOf(ShareUpdate("", "", state))
        val updates = when {
            got.began.isNotEmpty() -> said(ShareState.Started(got.began))
            got.asks != null -> said(ShareState.Asking(Ask.Torrent(got.asks.toString())))
            texts.isNotEmpty() -> return FromFiles(share(texts), got.left)
            got.here != null -> said(ShareState.Already(got.here))
            else -> throw got.wrong ?: PrismException.Failed(Problem.unknown, null, Fix.RETRY)
        }
        // Beside torrents the links are a share of their own, among the cards at home.
        if (texts.isNotEmpty()) run { it.share(texts, null) }
        return FromFiles(updates, got.left)
    }

    private class Taken(val began: List<Item>, val texts: List<String>, val asks: Uri?, val here: Item?, val wrong: Exception?, val left: Int)

    private suspend fun takeFiles(files: List<Uri>): Taken {
        val torrents = ArrayList<Uri>()
        val texts = ArrayList<String>()
        val began = ArrayList<Item>()
        var here: Item? = null
        var wrong: Exception? = null
        var left = (files.size - SharedFiles.MOST).coerceAtLeast(0)
        suspend fun each(uri: Uri, take: suspend (Uri) -> Unit) = try {
            take(uri)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            wrong = e
            left++
        }
        for (uri in files.take(SharedFiles.MOST)) each(uri) {
            when (val given = SharedFiles.read(app, it)) {
                is Given.Links -> texts += given.text
                is Given.Torrent -> torrents += it
            }
        }
        // One torrent can be asked about; several at once were meant to be downloaded, and the
        // sheet says how many there are and has "Cancel" for all of them.
        val asks = torrents.singleOrNull()?.takeIf { app.core.call { it.settings().askBeforeDownload } }
        if (asks == null) for (uri in torrents) each(uri) {
            val path = Torrents.copy(app, it.toString())
            try {
                settle()
                val offer = app.core.call { c -> c.torrentOpen(path) }
                val known = offer.already?.let { id -> app.store.items.value[id] }
                if (known != null) here = known
                else began += app.core.call { c -> c.torrentAdd(offer.id, offer.files.map { f -> f.index }, null, Start.Now, null) }
            } finally {
                Torrents.forget(path)
            }
        }
        return Taken(began, texts, asks, here, wrong, left)
    }

    /** The sheet was closed before its files were read: nothing of them is lost, and what went wrong is said. */
    private suspend fun alone(got: Taken, count: Int) {
        settle()
        if (got.texts.isNotEmpty()) run { it.share(got.texts.joinToString("\n"), null) }
        if (got.asks != null) try {
            // Nobody is there to ask: it waits in the list.
            val path = Torrents.copy(app, got.asks.toString())
            try {
                val offer = app.core.call { it.torrentOpen(path) }
                val item = offer.already?.let { app.store.items.value[it] }
                    ?: app.core.call { it.torrentAdd(offer.id, offer.files.map { f -> f.index }, null, Start.Later, null) }
                app.work.aside(Topic.Question, item.title, t("Paused"), Route("item", "id" to item.id))
            } finally {
                Torrents.forget(path)
            }
        } catch (e: Exception) {
            app.work.aside(Topic.Problem, t("{count} files", "count" to count), Problem.of(e).text.tr(), Route("downloads"))
        }
        if (got.left > 0) app.work.aside(
            Topic.Problem, t("{count} files", "count" to count),
            got.wrong?.takeIf { got.left == count }?.let { Problem.of(it).text.tr() } ?: t("{count} files couldn't be used", "count" to got.left), Route("downloads"),
        )
    }

    /** "Try again" of a share that failed. */
    fun shareAgain(id: String): Flow<ShareUpdate> = follow(app.store, id) { app.core.call { it.shareRetry(id) } }

    /** "Cancel" of what was only just shared: nothing of it stays, but a finished file does. */
    fun cancel(items: List<Item>) = run { core ->
        val coming = items.map(Item::id).filter { app.store.items.value[it]?.status != Status.COMPLETED }
        if (coming.isNotEmpty()) core.deleteItems(coming, true, true)
    }

    /** Whether [delete] can't be taken back: a finished file goes with it, or the trash is off. */
    fun deletesForGood(files: Boolean): Boolean = files || app.store.settings.value?.useTrash == false

    private companion object {
        /** What the message at the bottom can repair; for the rest it offers "Try again". */
        val HERE = setOf(Fix.NONE, Fix.FREE_SPACE, Fix.NETWORK_SETTINGS)

        /** Downloads deleted with their files, in [Later]. */
        const val DELETED = "downloads"
    }
}

/**
 * Ends with the first answer that isn't "working"; without one when the share is gone.
 *
 * @param known The share it is about, when there is one already.
 */
internal fun follow(store: PrismStore, known: String? = null, ask: suspend () -> ShareUpdate?): Flow<ShareUpdate> = channelFlow {
    // Listens before it asks, so the answer can't slip by between the two.
    val news = Channel<ShareUpdate?>(Channel.UNLIMITED)
    val before = store.shares.value.mapTo(HashSet()) { it.id }
    var asking = true
    val listening = launch(start = CoroutineStart.UNDISPATCHED) {
        store.events.collect {
            if (it !is Event.Share) return@collect
            news.trySend(it.update)
            // The call answers when all is known, and that takes a site its time. That it is being
            // read, and with which id its download stands in the list, is news right away.
            if (asking && it.update.state is ShareState.Working && (if (known != null) it.update.id == known else it.update.id !in before)) {
                asking = false
                trySend(it.update)
            }
        }
    }
    var last = ask()
    asking = false
    while (last != null) {
        send(last)
        if (last.state !is ShareState.Working) break
        val id = last.id
        // An event can get lost when the core tells the app to read everything anew.
        val watching = launch {
            store.shares.map { l -> l.firstOrNull { it.id == id } }.collectLatest { s ->
                if (s == null) delay(3000)
                if (s?.state !is ShareState.Working) news.send(s)
            }
        }
        last = news.receiveAsFlow().first { it == null || it.id == id }
        watching.cancel()
    }
    listening.cancel()
}
