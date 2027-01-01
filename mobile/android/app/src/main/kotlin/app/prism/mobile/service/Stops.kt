package app.prism.mobile.service

import android.app.ActivityManager
import android.app.AlarmManager
import android.app.ApplicationExitInfo
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import androidx.annotation.RequiresApi
import app.prism.mobile.PrismApp
import app.prism.mobile.core.Phase
import app.prism.mobile.core.ffi.appLog
import app.prism.mobile.core.ffi.appProblem
import app.prism.mobile.i18n.tk
import app.prism.mobile.prism
import java.io.File
import java.time.Instant
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Some phones end or freeze an app that works out of sight, whatever Android promises it. What was
 * downloading then stands, and nobody knows why. This finds out about it, lets the work go on where
 * the system allows it, and offers the remedy once ([card]), never before it was needed.
 */
class Stops(private val app: PrismApp) {
    private val prefs = app.getSharedPreferences("stops", Context.MODE_PRIVATE)
    private val manager = app.getSystemService(ActivityManager::class.java)
    private val alarms = app.getSystemService(AlarmManager::class.java)
    private val crash = File(app.filesDir, "crash.txt")

    /** Only Android 10: work was left and Prism hadn't said a word for a while. */
    private val quiet = CompletableDeferred<Boolean>()
    private var brought = false

    private val _card = MutableStateFlow(false)

    /** The phone stopped downloads, and the user can do something about it. */
    val card: StateFlow<Boolean> = _card.asStateFlow()

    /**
     * Prism may work out of sight as long as it needs. Before Android 12 the exemption alone is enough,
     * and the phone goes on saying "restricted".
     */
    val free: Boolean
        get() = app.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(app.packageName) && (Build.VERSION.SDK_INT < 31 || !manager.isBackgroundRestricted)

    /** At the very start of the process, before the service says anything new about its work. */
    fun begin() {
        val was = app.work.unfinished
        val now = System.currentTimeMillis()
        val alive = prefs.getLong("alive", 0)
        val swiped = prefs.getBoolean("swiped", false)
        val old = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, e ->
            runCatching { crash.writeText("${thread.name}: ${e.stackTraceToString().take(TRACE)}") }
            old?.uncaughtException(thread, e)
        }
        app.scope.launch(Dispatchers.IO) {
            try {
                look(was, now, alive, swiped)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                Log.w("Prism", "how the last run ended isn't known", e)
            } finally {
                quiet.complete(false)
            }
        }
        app.scope.launch {
            var left = 0L
            app.visible.collect { seen ->
                if (!seen) left = SystemClock.elapsedRealtime()
                else if (left > 0) back(SystemClock.elapsedRealtime() - left)
            }
        }
    }

    private fun look(was: Boolean, now: Long, alive: Long, swiped: Boolean) {
        val trace = if (crash.exists()) crash.readText().also { crash.delete() } else null
        val booted = now - SystemClock.elapsedRealtime()
        val updated = app.packageManager.getPackageInfo(app.packageName, 0).lastUpdateTime
        var silent = false
        val stopped = if (Build.VERSION.SDK_INT >= 30) {
            val last = last()?.takeIf { it.timestamp > prefs.getLong("seen", 0) }
            if (last == null) false else {
                prefs.edit().putLong("seen", last.timestamp).apply()
                val end = endOf(last.reason, last.status)
                tell(last, end, trace)
                was && endedByPhone(end, last.timestamp, now, booted, updated)
            }
        } else {
            if (trace != null) broke(trace)
            silent = was && !swiped && trace == null && now - alive >= SILENT && endedByPhone(End.Phone, alive, now, booted, updated)
            false
        }
        if (free) done() else if (stopped) offer() else _card.value = prefs.getBoolean("card", false)
        // Last: the card that comes of it would be put away again by the line above.
        quiet.complete(silent)
    }

    /**
     * The system or the alarm brought Prism back. Android 10 doesn't say who ended an app, but after
     * "Force stop" neither of them comes, so this is the sign that it was the phone.
     */
    fun broughtBack() {
        if (Build.VERSION.SDK_INT < 30 && !brought) {
            brought = true
            app.scope.launch { if (quiet.await()) offer() }
        }
    }

    @RequiresApi(30)
    private fun last(): ApplicationExitInfo? =
        manager.getHistoricalProcessExitReasons(null, 0, 0).firstOrNull { it.processName == app.packageName }

    /** For the report from Diagnostics, which people send when something is wrong. */
    @RequiresApi(30)
    private fun tell(last: ApplicationExitInfo, end: End, trace: String?) {
        val what = "the last run ended at ${Instant.ofEpochMilli(last.timestamp)}: reason ${last.reason}, status ${last.status}, importance ${last.importance}, ${last.description?.take(120) ?: "-"}"
        app.core.tell { appLog(if (end == End.Phone) "warn" else "info", what) }
        when (last.reason) {
            ApplicationExitInfo.REASON_CRASH -> broke(trace ?: what)
            ApplicationExitInfo.REASON_CRASH_NATIVE -> broke(what)
            ApplicationExitInfo.REASON_ANR -> broke(listOfNotNull(what, runCatching { mainThread(last) }.getOrNull()).joinToString("\n"))
        }
    }

    /** What the main thread was doing when it didn't answer. */
    @RequiresApi(30)
    private fun mainThread(last: ApplicationExitInfo): String? = last.traceInputStream?.bufferedReader()?.useLines { lines ->
        lines.dropWhile { !it.startsWith("\"main\"") }.takeWhile { it.isNotBlank() }.joinToString("\n").take(TRACE).ifEmpty { null }
    }

    private fun broke(what: String) = app.core.tell { appProblem("crash", tk("Prism ended unexpectedly"), withoutNames(what)) }

    /** The phone stood in the way of a running download. */
    private fun offer() {
        if (free || prefs.getInt("closed", 0) >= ENOUGH) return
        prefs.edit().putBoolean("card", true).apply()
        _card.value = true
    }

    /** The user put the card away; after the second time it isn't shown any more. */
    fun close() {
        prefs.edit().putInt("closed", prefs.getInt("closed", 0) + 1).apply()
        done()
    }

    /** Nothing is left to do about it. */
    fun done() {
        if (prefs.contains("card")) prefs.edit().remove("card").apply()
        _card.value = false
    }

    // ----- while the process lives ---------------------------------------------------------------

    /** Prism was frozen for [ms] in the middle of its work, or the processor slept although it was held awake. */
    fun held(ms: Long) {
        app.core.tell { appLog("warn", "the phone held Prism back for ${ms / 1000} s while it worked") }
        offer()
    }

    /** On the screen again after [away]. With "Restricted" in the phone's battery settings nothing went on meanwhile. */
    private fun back(away: Long) {
        if (away < GAP || !app.work.unfinished || !manager.isBackgroundRestricted) return
        // There a service that still lives worked all the time; later ones only take its rights.
        if (Build.VERSION.SDK_INT < 31 && PrismService.running) return
        app.core.tell { appLog("warn", "the phone's settings don't let Prism work in the background") }
        offer()
    }

    /**
     * The service lives and works. When it doesn't say so for a quarter of an hour, somebody ended
     * it and the system didn't start it again; then [LostReceiver] looks after the downloads.
     */
    fun alive() {
        prefs.edit().putLong("alive", System.currentTimeMillis()).remove("swiped").apply()
        try {
            alarms.setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, SystemClock.elapsedRealtime() + LOST, lost(PendingIntent.FLAG_UPDATE_CURRENT)!!)
        } catch (e: RuntimeException) {
            // Some makers limit how many alarms an app has.
            Log.w("Prism", "nothing will look after the service", e)
        }
    }

    /** The work is done and nothing has to be looked after. */
    fun rest() {
        lost(PendingIntent.FLAG_NO_CREATE)?.let {
            alarms.cancel(it)
            it.cancel()
        }
    }

    /** Prism was swiped out of the recent apps: on Android 10 an end soon after it is taken for the user's wish. */
    fun swiped() = prefs.edit().putBoolean("swiped", true).apply()

    /** The alarm came and the service isn't there: it may start unless the user or an error of Prism ended it. */
    internal fun lostNow(): Boolean {
        if (Build.VERSION.SDK_INT < 30) return !prefs.getBoolean("swiped", false)
        val last = last() ?: return true
        return endOf(last.reason, last.status).let { it != End.User && it != End.Prism }
    }

    private fun lost(flag: Int): PendingIntent? = PendingIntent.getBroadcast(app, 0, Intent(app, LostReceiver::class.java), PendingIntent.FLAG_IMMUTABLE or flag)

    private companion object {
        /** Three times as long as the service needs to say that it lives. */
        const val LOST = 15 * 60_000L
        const val SILENT = 10 * 60_000L
        const val ENOUGH = 2
        const val TRACE = 6000
    }
}

/** Who ended the process. */
internal enum class End { Phone, User, Prism, Update, Unknown }

/** A shorter break isn't worth a word: the system had started the service again, or the user came back at once. */
private const val GAP = 60_000L

/** An update ends the app too, and the clock of the two records isn't the same. */
private const val AROUND = 3 * 60_000L

private const val SIGKILL = 9

internal fun endOf(reason: Int, status: Int): End = when (reason) {
    ApplicationExitInfo.REASON_LOW_MEMORY, ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE,
    ApplicationExitInfo.REASON_FREEZER, ApplicationExitInfo.REASON_OTHER -> End.Phone
    // Phones that don't tell about low memory and the tools of their makers just kill.
    ApplicationExitInfo.REASON_SIGNALED -> if (status == SIGKILL) End.Phone else End.Prism
    ApplicationExitInfo.REASON_USER_REQUESTED, ApplicationExitInfo.REASON_USER_STOPPED, ApplicationExitInfo.REASON_PERMISSION_CHANGE -> End.User
    ApplicationExitInfo.REASON_PACKAGE_UPDATED, ApplicationExitInfo.REASON_PACKAGE_STATE_CHANGE -> End.Update
    ApplicationExitInfo.REASON_CRASH, ApplicationExitInfo.REASON_CRASH_NATIVE, ApplicationExitInfo.REASON_ANR,
    ApplicationExitInfo.REASON_INITIALIZATION_FAILURE, ApplicationExitInfo.REASON_EXIT_SELF, ApplicationExitInfo.REASON_DEPENDENCY_DIED -> End.Prism
    else -> End.Unknown
}

/** Whether the phone ended Prism at the time [at] and it stood until [now]. Turning the phone off or an update isn't that. */
internal fun endedByPhone(end: End, at: Long, now: Long, booted: Long, updated: Long): Boolean =
    end == End.Phone && now - at >= GAP && at > booted && updated - at !in -AROUND..AROUND

/** A crash without addresses, folders and quoted words: an exception can have any of them in its reason. */
internal fun withoutNames(text: String): String = NAMES.fold(text) { t, r -> t.replace(r, "…") }

private val NAMES = listOf(
    Regex("[A-Za-z][A-Za-z0-9+.-]*://[^\\s\"'`)]+"), Regex("magnet:[^\\s\"'`)]+"), Regex("/(?:data|storage|sdcard|mnt)/[^\\n\"'`):]+"),
    Regex("(?<=\")[^\"\\n]{4,}(?=\")"), Regex("(?<=`)[^`\\n]{4,}(?=`)"),
)

/**
 * Nobody heard of the service for a while, so the phone ended it. Where a hidden app may start one,
 * the downloads go on; elsewhere a notification says that they wait for Prism to be opened.
 */
class LostReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val app = context.prism
        if (PrismService.running || !app.work.unfinished || !app.stops.lostNow()) return
        app.stops.broughtBack()
        val waits = goAsync()
        app.work.start()
        app.scope.launch {
            try {
                withTimeoutOrNull(QueueClock.AWAKE) {
                    app.store.phase.first { it is Phase.Ready }
                    app.store.activity.first { it.needsService() }
                }
            } finally {
                waits.finish()
            }
        }
    }
}
