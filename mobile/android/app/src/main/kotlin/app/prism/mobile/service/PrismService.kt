package app.prism.mobile.service

import android.app.Notification
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import app.prism.mobile.PrismApp
import app.prism.mobile.core.Phase
import app.prism.mobile.core.ffi.Activity
import app.prism.mobile.core.ffi.AppSettings
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.NotifySettings
import app.prism.mobile.core.ffi.ShareState
import app.prism.mobile.core.ffi.ShareUpdate
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.isActive
import app.prism.mobile.core.moving
import app.prism.mobile.format.Tone
import app.prism.mobile.format.title
import app.prism.mobile.nav.Route
import app.prism.mobile.prism
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/** What the user wants to be told. With "System notifications" off that is nothing, only the service says it runs. */
internal fun AppSettings.told(): NotifySettings = mobile.notify.let { n ->
    if (notifications) n else n.copy(progress = false, completed = false, failed = false, waiting = false, queue = false, send = false)
}

/** Something would stop if the system froze the app. Held-back downloads too: they must notice Wi-Fi. */
fun Activity.needsService() = needsBackground || waiting > 0u

/**
 * Starts the service when there is work, watches for finished and failed downloads, and
 * remembers for the next start of the phone that something was unfinished.
 */
class BackgroundWork(private val app: PrismApp) {
    private val prefs = app.getSharedPreferences("work", Context.MODE_PRIVATE)

    /** Downloads were running when the process ended. */
    var unfinished: Boolean
        get() = prefs.getBoolean("unfinished", false)
        set(v) {
            if (v != unfinished) prefs.edit().putBoolean("unfinished", v).apply()
        }

    /** What waits to run was started by a schedule: then the notification says so. */
    var byClock = false

    fun watch() {
        app.scope.launch {
            combine(app.store.activity.map { it.needsService() }.distinctUntilChanged(), app.visible, ::Pair).collect { (needs, _) ->
                if (needs) start()
            }
        }
        app.scope.launch {
            // Only the service clears this, and none comes when the phone ended Prism and nothing goes on now.
            app.store.phase.first { it is Phase.Ready }
            delay(2000)
            if (!PrismService.running && !app.store.activity.value.needsService()) {
                unfinished = false
                app.stops.rest()
                app.notices.cancel(Notices.BLOCKED)
            }
        }
        app.scope.launch {
            app.store.events.collect { e ->
                val s = app.store.settings.value?.told() ?: return@collect
                if (e is Event.Share) launch { unanswered(e.update, s) }
                if (app.visible.value) return@collect
                when (e) {
                    is Event.Completed -> app.notices.finished(e.item, s)
                    is Event.Failed -> app.notices.failed(e.item, s)
                    is Event.QueueFinished -> app.notices.queueFinished(e.name, s)
                    else -> Unit
                }
            }
        }
        app.scope.launch {
            // Answered, put away, or tried again: there is nothing more to say about it.
            app.store.shares.collect { open ->
                val over = said.filter { id -> open.none { it.id == id && it.state !is ShareState.Working } }
                over.forEach { app.notices.cancel(it.hashCode()) }
                said -= over.toSet()
            }
        }
        app.scope.launch {
            combine(app.visible, app.store.activity.map { it.downloading > 0u }.distinctUntilChanged(), ::Pair).collect { (visible, runs) ->
                if (visible || runs) {
                    paused = emptyList()
                    app.notices.cancel(Notices.PAUSED)
                }
            }
        }
        app.scope.launch {
            combine(app.store.mobileDataQuestion, app.visible, ::Pair).collectLatest { (q, visible) ->
                // Wi-Fi often drops only for a moment; nobody needs a question about that.
                if (q != null && !visible) delay(6000)
                val s = app.store.settings.value?.told()
                if (q == null || visible) app.notices.cancel(Notices.QUESTION)
                else if (s != null) app.notices.mobileData(q.ids.size, q.size?.toLong(), s)
            }
        }
    }

    /** Shares a notification told about. */
    private val said = HashSet<String>()

    /** What "Pause" in the notification stopped: when the service ends, it offers to go on. */
    var paused = emptyList<String>()

    /** The sheet of "Share to Prism" is gone, and the link turned out to need the user after all. */
    private suspend fun unanswered(u: ShareUpdate, s: NotifySettings) {
        if (u.state is ShareState.Working) return
        // The sheet may be closing just now, and then the app counts as visible for a moment.
        if (app.visible.value) delay(1500)
        val open = app.store.shares.value.any { it.id == u.id && it.state !is ShareState.Working }
        if (!app.visible.value && open && app.notices.shared(u, s)) said += u.id
    }

    /** About shared files whose sheet was closed before they were read. */
    suspend fun aside(topic: Topic, title: String, text: String, to: Route) {
        // The sheet may be closing just now, and then the app counts as visible for a moment.
        if (app.visible.value) delay(1500)
        if (app.visible.value) app.messages.toast("$title: $text", if (topic == Topic.Problem) "status-error" else "info", if (topic == Topic.Problem) Tone.Danger else Tone.Neutral)
        else {
            val s = app.store.settings.value?.told() ?: return
            if (if (topic == Topic.Problem) s.failed else s.waiting) app.notices.show("$title: $text".hashCode(), topic, title, text, to)
        }
    }

    /** Shows the running notification again, e.g. right after notifications were allowed. */
    fun refresh() {
        if (PrismService.running) ContextCompat.startForegroundService(app, Intent(app, PrismService::class.java))
    }

    /**
     * Starts the service; `false` when the system doesn't allow it now (the app is hidden).
     *
     * @param quiet Whether there is any work isn't known yet, so a no isn't told to the user.
     */
    fun start(quiet: Boolean = false): Boolean {
        if (PrismService.running) return true
        val came = try {
            // Until Android 11 a no is only this null.
            app.startForegroundService(Intent(app, PrismService::class.java)) != null
        } catch (e: IllegalStateException) {
            // ForegroundServiceStartNotAllowedException is one (Android 12+).
            Log.w("Prism", "the service can't start now", e)
            false
        }
        if (came) {
            app.notices.cancel(Notices.BLOCKED)
            byClock = false
        } else if (!quiet) {
            unfinished = true
            app.notices.needsOpening(byClock)
        }
        return came
    }
}

/**
 * Keeps downloads running when the app isn't on the screen. Its type is `specialUse`: the types
 * for transfers of data may run only 6 hours a day, which is less than a big torrent needs.
 */
class PrismService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var cpu: PowerManager.WakeLock? = null
    private var wifi: WifiManager.WifiLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        show(prism.store.activity.value)
        scope.launch {
            // A second is often enough for a notification; the system drops more than that.
            prism.store.activity.collect {
                // In the last moments without work the notification stays as it was.
                if (it.needsService()) show(it)
                delay(1000)
            }
        }
        scope.launch {
            // Also for a conversion or a link being read, not for what only waits. Started again by
            // the system, the core must first read what it was doing: the phone may not sleep before that.
            val starting = prism.store.phase.map { it is Phase.Starting }
            combine(prism.store.activity.map { it.needsBackground to (it.downloading > 0u || it.seeding > 0u) }, starting) { (on, transfers), new -> (on || new) to transfers }.distinctUntilChanged().collectLatest { (on, transfers) ->
                if (!on) {
                    // Between two downloads there may be a moment without any.
                    delay(3000)
                    locks(false)
                    return@collectLatest
                }
                locks(true, transfers)
                prism.stops.alive()
                var last = SystemClock.elapsedRealtime()
                var beats = 0
                while (true) {
                    delay(BEAT)
                    val now = SystemClock.elapsedRealtime()
                    // The processor is held awake, so a step can take this long only when the phone froze Prism.
                    if (now - last > BEAT + FROZEN) prism.stops.held(now - last - BEAT)
                    last = now
                    if (++beats % 5 == 0) {
                        locks(true, transfers)
                        prism.stops.alive()
                    }
                }
            }
        }
        scope.launch {
            // With "Restricted" in the phone's battery settings the system takes the service its rights
            // whenever Prism is left, and says nothing. Only an app on the screen can take them back.
            prism.visible.drop(1).collect { if (it && running) again() }
        }
        scope.launch {
            // Each start counts too: one that came during the last moments would keep the service.
            combine(prism.store.activity.map { it.needsService() }.distinctUntilChanged(), starts, ::Pair).collectLatest { (needs, _) ->
                if (needs) prism.work.unfinished = true
                else {
                    // The core may be starting, and what was shared becomes work a moment later.
                    withTimeoutOrNull(30_000) { prism.store.phase.first { it !is Phase.Starting } }
                    delay(2000)
                    if (prism.store.phase.value is Phase.Ready) prism.work.unfinished = false
                    stop()
                }
            }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        lastStart = startId
        starts.value = startId
        running = true
        // Only the system starts it without saying what for: again after its end.
        if (intent == null) prism.stops.broughtBack()
        // Each start must be answered by going to the foreground, also when it runs already.
        show(prism.store.activity.value, first = true)
        val ids = intent?.getStringArrayExtra(IDS).orEmpty().toList()
        when (intent?.action) {
            PAUSE -> {
                prism.work.paused = prism.store.items.value.all.filter { it.status.isActive() || it.status == Status.QUEUED }.map { it.id }
                prism.core.tell { it.pauseAll() }
            }
            RESUME -> {
                prism.notices.cancel(Notices.PAUSED)
                prism.core.tell { if (ids.isEmpty()) it.resumeAll() else it.startItems(ids) }
            }
            // As "Remove" in the list: from the trash it can still be brought back.
            CANCEL -> prism.core.tell { it.deleteItems(ids, false, false) }
            MOBILE_YES, MOBILE_NO -> {
                prism.notices.cancel(Notices.QUESTION)
                val yes = intent.action == MOBILE_YES
                prism.scope.launch { withTimeoutOrNull(20_000) { prism.store.mobileDataQuestion.filterNotNull().first() }?.let { prism.asks.mobileData(it, yes) } }
            }
            STOP_SEEDING -> prism.core.tell { core -> prism.store.seeding.value.keys.forEach { core.stopSeeding(it) } }
        }
        // Killed for memory: the system starts it again and the core goes on by itself.
        return START_STICKY
    }

    private var foreground = false
    private var lastStart = 0
    private val starts = MutableStateFlow(0)

    private fun show(a: Activity, first: Boolean = false) {
        try {
            if (first || !foreground) {
                front(a)
                foreground = true
            } else {
                prism.notices.notify(Notices.RUNNING, notice(a))
            }
        } catch (e: IllegalStateException) {
            Log.w("Prism", "the service can't be in the foreground", e)
            stopSelf()
        }
    }

    private fun notice(a: Activity): Notification {
        val s = prism.store.settings.value
        val single = a.single?.let { prism.store.items.value[it] }
        return prism.notices.progress(prism.notices.now(a, a.moving(prism.store.trying.value), single, s?.told()), live = s?.mobile?.background?.liveActivity != false)
    }

    private fun front(a: Activity) =
        ServiceCompat.startForeground(this, Notices.RUNNING, notice(a), if (Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0)

    private fun again() {
        try {
            front(prism.store.activity.value)
        } catch (e: IllegalStateException) {
            // Left again meanwhile. What works, works on.
            Log.w("Prism", "the service can't come to the foreground again", e)
        }
    }

    /** Keeps the processor awake while something runs, and only then; Wi-Fi only for a transfer. */
    private fun locks(on: Boolean, transfers: Boolean = false) {
        if (on) {
            if (cpu == null) cpu = getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "Prism:download").apply { setReferenceCounted(false) }
            // Taken again long before the limit, which frees it if the app hangs.
            cpu?.acquire(LOCK)
        } else {
            cpu?.takeIf { it.isHeld }?.release()
        }
        // Since Android 14 it works only for the app on the screen, where it does nothing but heat.
        if (on && transfers && Build.VERSION.SDK_INT < 34) {
            if (wifi == null) {
                @Suppress("DEPRECATION")
                val mode = WifiManager.WIFI_MODE_FULL_HIGH_PERF
                wifi = applicationContext.getSystemService(WifiManager::class.java).createWifiLock(mode, "Prism:download").apply { setReferenceCounted(false) }
            }
            wifi?.acquire()
        } else {
            wifi?.takeIf { it.isHeld }?.release()
        }
    }

    /**
     * Ends the service unless it was started again meanwhile. From here on [running] is false, so
     * new work asks for a start of its own and never relies on a service that is going away.
     */
    private fun stop() {
        running = false
        foreground = false
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        prism.stops.rest()
        val items = prism.store.items.value
        val paused = prism.work.paused.filter { items[it]?.status == Status.PAUSED }
        prism.work.paused = emptyList()
        if (paused.isNotEmpty() && !prism.visible.value) {
            val names = prism.store.settings.value?.told()?.hideNames != true
            prism.notices.paused(paused, paused.singleOrNull()?.takeIf { names }?.let { items[it]?.title })
        }
        stopSelfResult(lastStart)
    }

    override fun onTaskRemoved(rootIntent: Intent?) = prism.stops.swiped()

    /** Some systems limit also this type; the downloads are safe, only the user must come back. */
    override fun onTimeout(startId: Int, fgsType: Int) {
        prism.notices.needsOpening()
        lastStart = startId
        stop()
    }

    override fun onDestroy() {
        running = false
        locks(false)
        scope.cancel()
        super.onDestroy()
        // The system may end it at any time; with work left it is needed again.
        if (prism.store.activity.value.needsService()) prism.work.start()
    }

    companion object {
        const val PAUSE = "app.prism.mobile.PAUSE_ALL"
        const val RESUME = "app.prism.mobile.RESUME_ALL"
        const val STOP_SEEDING = "app.prism.mobile.STOP_SEEDING"
        const val CANCEL = "app.prism.mobile.CANCEL"
        const val MOBILE_YES = "app.prism.mobile.MOBILE_YES"
        const val MOBILE_NO = "app.prism.mobile.MOBILE_NO"
        private const val IDS = "ids"

        /** Without [ids] it is about everything; so it is with more of them than an intent carries. */
        fun intent(context: Context, kind: String, ids: List<String>): Intent =
            Intent(context, PrismService::class.java).setAction(kind).putExtra(IDS, (if (ids.size > 1000) emptyList() else ids).toTypedArray())

        private const val LOCK = 10 * 60_000L
        private const val BEAT = 60_000L
        private const val FROZEN = 2 * 60_000L

        @Volatile
        var running = false
            private set
    }
}
