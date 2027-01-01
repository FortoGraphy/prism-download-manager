package app.prism.mobile.feature.send

import android.content.Context
import android.net.Uri
import android.net.wifi.WifiManager
import app.prism.mobile.PrismApp
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Device
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.SendRequest
import app.prism.mobile.core.ffi.SendState
import app.prism.mobile.core.ffi.SendUpdate
import app.prism.mobile.core.ffi.Sending
import app.prism.mobile.core.ffi.Transfer
import app.prism.mobile.feature.settings.playComplete
import app.prism.mobile.format.formatBytes
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.Route
import app.prism.mobile.service.Topic
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong

/**
 * Prism Send for the whole process. It begins when its screen is first opened, goes on while the
 * app is in sight (so a request comes up anywhere in it) or something is being sent, and ends a
 * while after the app was left. Nothing is ever accepted here: only [answer] does that.
 */
class SendDesk private constructor(private val app: PrismApp) {
    private val _state = MutableStateFlow(Sent())
    val state: StateFlow<Sent> = _state.asStateFlow()

    /** Files another part of the app wants to send; the screen asks who should get them. */
    val offer = MutableStateFlow<List<String>>(emptyList())

    private val _comes = MutableSharedFlow<Transfer>(extraBufferCapacity = 64, onBufferOverflow = BufferOverflow.DROP_OLDEST)

    /** Files on their way here while the app is in sight: every step, and the end once. */
    val comes: SharedFlow<Transfer> = _comes.asSharedFlow()

    /** The screen was opened since Prism Send last ended. */
    private val asked = MutableStateFlow(false)

    /** How many of its screens are shown. Above `init`: what starts there runs at once. */
    private val looked = MutableStateFlow(0)
    private val copies = File(app.cacheDir, "send")
    private val copying = ConcurrentHashMap<Long, Job>()
    private val next = AtomicLong()

    /** What a transfer sends: to try it again, and copies to delete after it. */
    private class Load(val device: String, val items: List<Sending>, val copies: File?)

    private val loads = ConcurrentHashMap<String, Load>()

    private val lock = app.getSystemService(WifiManager::class.java)?.createMulticastLock("prism-send")?.apply { setReferenceCounted(false) }

    init {
        app.scope.launch(Dispatchers.IO) {
            // Copies left by a process the system ended.
            copies.listFiles()?.filter { f -> f.name.toLongOrNull()?.let { !copying.containsKey(it) } ?: true }?.forEach { it.deleteRecursively() }
        }
        // Listening before the start, so nothing that comes with it is missed.
        app.scope.launch(start = CoroutineStart.UNDISPATCHED) {
            app.store.events.collect { if (it is Event.Send) take(it.update) }
        }
        app.scope.launch {
            combine(app.visible, asked, _state.map { it.busy }) { visible, asked, busy -> asked && (visible || busy) }
                .distinctUntilChanged().collectLatest { on ->
                    if (on) start() else if (_state.value.phase != Sent.Phase.Off) {
                        // Picking a file or a photo also hides the app for a moment.
                        delay(LINGER)
                        stop()
                    }
                }
        }
        app.scope.launch {
            // What devices say to everybody wakes the phone all the time: it is let in only while
            // somebody looks for them or sends, and a moment after. Later the others still find it.
            combine(looked.map { it > 0 }, _state.map { it.busy }, _state.map { it.phase == Sent.Phase.On }) { looked, busy, on -> on to (looked || busy) }
                .distinctUntilChanged().collectLatest { (on, wide) ->
                    if (on && !wide) delay(QUIET)
                    runCatching { if (on && wide) lock?.acquire() else lock?.takeIf { it.isHeld }?.release() }
                }
        }
        app.scope.launch {
            // The core looks for others only while its screen is open and two minutes after.
            looked.map { it > 0 }.distinctUntilChanged().drop(1).collect { on -> app.core.told { it.sendScreen(on) } }
        }
        app.scope.launch {
            app.monitors.via.drop(1).collectLatest {
                // The new network needs a moment to give the phone its address.
                delay(1500)
                if (_state.value.phase == Sent.Phase.On || _state.value.phase == Sent.Phase.Failed) again()
            }
        }
    }

    /** One of its screens is shown, until [close]. */
    fun open() {
        asked.value = true
        looked.update { it + 1 }
    }

    fun close() = looked.update { it - 1 }

    /** Looks through the network again; after a failed start it starts. */
    fun again() {
        app.scope.launch {
            if (_state.value.phase == Sent.Phase.On) {
                _state.update { it.copy(round = it.round + 1) }
                app.core.told { it.sendRefresh() }
                reach()
            } else if (asked.value) start()
        }
    }

    // A half-started service would keep the port, so neither of these is broken off.
    private suspend fun start() = withContext(NonCancellable) {
        if (_state.value.phase == Sent.Phase.On || _state.value.phase == Sent.Phase.Starting) return@withContext
        _state.update { it.copy(phase = Sent.Phase.Starting, problem = null) }
        try {
            // Without the lock Android throws away what devices say to everybody.
            runCatching { lock?.acquire() }
            val s = withTimeout(20_000) { app.core.call { it.sendStart() } }
            // Its start counts as an open screen; the screen may be gone meanwhile.
            if (looked.value == 0) app.core.told { it.sendScreen(false) }
            _state.update { it.with(s).copy(phase = Sent.Phase.On) }
            reach()
        } catch (e: Exception) {
            runCatching { lock?.takeIf { it.isHeld }?.release() }
            _state.update { it.copy(phase = Sent.Phase.Failed, problem = Problem.of(e)) }
        }
    }

    private suspend fun stop() = withContext(NonCancellable) {
        asked.value = false
        app.core.told { it.sendStop() }
        runCatching { lock?.takeIf { it.isHeld }?.release() }
        _state.update { it.off() }
    }

    private fun take(u: SendUpdate) {
        val before = _state.value
        _state.update { it.with(u) }
        when (u) {
            is SendUpdate.Request -> if (!app.visible.value) {
                val r = u.request
                app.notices.show(
                    REQUEST, Topic.Send, if (r.text) t("{device} wants to send you a text", "device" to r.device) else t("{device} wants to send you files", "device" to r.device),
                    if (r.text) "" else t("{count} files", "count" to r.fileCount.toInt()) + " · " + formatBytes(r.total), Route("send"),
                )
            }
            is SendUpdate.RequestClosed -> app.notices.cancel(REQUEST)
            is SendUpdate.Transfer -> if (before.transfers.none { it.id == u.transfer.id && it.over } && u.transfer.id !in before.away) {
                val x = u.transfer
                if (x.incoming && x.text == null && app.visible.value) _comes.tryEmit(x)
                if (x.over) ended(x)
            }
            else -> Unit
        }
    }

    private fun ended(t: Transfer) {
        val load = loads[t.id]
        if (t.state == SendState.DONE) {
            loads.remove(t.id)
            load?.copies?.let(::drop)
            if (t.incoming && t.text == null) {
                app.playComplete()
                if (!app.visible.value) app.notices.show(t.id.hashCode(), Topic.Send, t("Files from {device} are here", "device" to t.device), t("{count} files", "count" to t.fileCount.toInt()) + " · " + formatBytes(t.total), Route("send"))
            }
            // It stays in "Recent"; here it has said all it had to.
            app.scope.launch {
                delay(5000)
                _state.update { it.put(t.id) }
            }
        }
    }

    private fun drop(dir: File) {
        app.scope.launch(Dispatchers.IO) { if (loads.values.none { it.copies == dir }) dir.deleteRecursively() }
    }

    /** Sends files that are in the phone's own folders, or a text. Throws what the core says. */
    suspend fun send(device: String, items: List<Sending>) = pass(Load(device, items, null))

    private suspend fun pass(load: Load) {
        app.core.call { it.sendItems(listOf(load.device), load.items) }.forEach { loads[it] = load }
    }

    /** Sends what the user picked in another app. It goes on when the sheet closes. */
    fun send(device: Device, picked: List<Uri>) {
        val id = System.currentTimeMillis() * 1000 + next.incrementAndGet() % 1000
        val job = app.scope.launch(Dispatchers.IO, CoroutineStart.LAZY) {
            val dir = File(copies, id.toString())
            var kept = false
            try {
                val files = picked.map { describe(app, it) }
                val total = files.sumOf { it.size ?: 0 }.takeIf { files.all { f -> f.size != null } }
                _state.update { s -> s.copy(copying = s.copying + Copying(id, device.name, files.size, 0, total)) }
                val paths = bring(files, dir) { done -> _state.update { s -> s.copy(copying = s.copying.map { if (it.id == id) it.copy(done = done) else it }) } }
                pass(Load(device.id, paths.map { Sending.Path(it.path) }, dir))
                kept = true
            } catch (e: Exception) {
                app.messages.problem(Problem.of(e))
            } finally {
                copying.remove(id)
                _state.update { s -> s.copy(copying = s.copying.filter { it.id != id }) }
                if (!kept) dir.deleteRecursively()
            }
        }
        copying[id] = job
        job.start()
    }

    fun cancel(c: Copying) {
        copying[c.id]?.cancel()
    }

    fun again(t: Transfer): (() -> Unit)? {
        val load = loads[t.id]?.takeIf { t.over && !t.incoming } ?: return null
        return {
            app.scope.launch {
                try {
                    pass(load)
                    loads.remove(t.id)
                    _state.update { it.put(t.id) }
                } catch (e: Exception) {
                    app.messages.problem(Problem.of(e).copy(fix = Fix.NONE))
                }
            }
        }
    }

    /** Stops a running transfer; puts an ended one away. */
    fun close(t: Transfer) {
        if (t.over) {
            _state.update { it.put(t.id) }
            loads.remove(t.id)?.copies?.let(::drop)
        } else {
            app.core.tell { it.sendCancel(t.id) }
        }
    }

    fun answer(r: SendRequest, yes: Boolean, skip: Collection<String> = emptyList()) {
        app.notices.cancel(REQUEST)
        _state.update { it.answered("request.${r.id}") }
        app.core.tell { it.sendAnswer(r.id, yes, skip.toList()) }
    }

    fun answer(q: Question.Pin, pin: String?) {
        _state.update { it.answered(q.id) }
        app.core.tell { it.sendPin(q.transfer, pin) }
    }

    fun read(q: Question.Message) = _state.update { it.answered(q.id) }

    /** From a QR code or typed. */
    suspend fun add(address: String): Device = withTimeout(15_000) {
        app.core.call { core ->
            val plain = runCatching { core.sendAddressOf(address) }.getOrDefault(address.trim())
            core.sendAddDevice(plain)
        }.also { known(it.address, true) }
    }

    // ----- devices added by their address --------------------------------------------------------

    private val file by lazy { app.getSharedPreferences("send", Context.MODE_PRIVATE) }

    /** Prism Send only knows them while it runs, and it ends a while after the app was left. */
    private fun known(): List<String> = file.getString("addresses", null)?.split('\n').orEmpty().filter { it.isNotEmpty() }

    @Synchronized
    private fun known(address: String, on: Boolean) {
        val l = (if (on) listOf(address) else emptyList()) + known().filter { it != address }
        file.edit().putString("addresses", l.take(MOST).joinToString("\n")).apply()
    }

    /** Asks at the addresses typed or scanned before who is there now; nobody there is no news. */
    private fun reach() {
        for (address in known()) if (_state.value.devices.none { it.address == address }) app.scope.launch {
            runCatching { withTimeout(15_000) { app.core.call { it.sendAddDevice(address) } } }
        }
    }

    fun favourite(d: Device, on: Boolean) = app.actions.run { it.sendSetFavourite(d.id, on) }

    fun forget(d: Device) {
        _state.update { s -> s.copy(devices = s.devices.filter { it.id != d.id }) }
        known(d.address, false)
        app.core.tell { it.sendForgetDevice(d.id) }
    }

    fun clearHistory() {
        val before = _state.value.history
        if (before.isEmpty()) return
        _state.update { it.copy(history = emptyList()) }
        // Whatever came meanwhile stays beside what comes back.
        app.later.run("send", t("History cleared"), back = { _state.update { s -> s.copy(history = (s.history + before).distinctBy { it.id }) } }) { app.core.told { it.sendClearHistory() } }
    }

    companion object {
        private const val LINGER = 90_000L
        private const val QUIET = 120_000L

        /** So many typed addresses are remembered. */
        private const val MOST = 8

        /** The number of its notification; [app.prism.mobile.service.Notices] has the small ones. */
        private const val REQUEST = 20

        @Volatile private var one: SendDesk? = null

        fun of(app: PrismApp): SendDesk = one ?: synchronized(this) { one ?: SendDesk(app).also { one = it } }
    }
}

val PrismApp.send: SendDesk get() = SendDesk.of(this)
