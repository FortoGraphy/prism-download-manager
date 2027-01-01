package app.prism.mobile.service

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import android.util.Log
import app.prism.mobile.PrismApp
import app.prism.mobile.core.Phase
import app.prism.mobile.core.ffi.Schedule
import app.prism.mobile.prism
import java.time.Instant
import java.time.ZoneId
import java.time.ZonedDateTime
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Starts the queues with a schedule at their time. The core has a clock of its own, but that one
 * stands still while the system has Prism frozen and is gone with its process. So the system wakes
 * Prism, and what should have begun by then begins.
 */
class QueueClock(private val app: PrismApp) {
    private val prefs = app.getSharedPreferences("work", Context.MODE_PRIVATE)
    private val alarms = app.getSystemService(AlarmManager::class.java)
    private val one = Mutex()

    /** The start the system was asked to wake Prism for, 0 without one. */
    private var next: Long
        get() = prefs.getLong("next", 0)
        set(v) = prefs.edit().putLong("next", v).apply()

    fun watch() {
        app.scope.launch {
            app.store.phase.first { it is Phase.Ready }
            // Also when Prism opens or closes: the right to exact alarms may have changed meanwhile.
            combine(app.store.queues, app.visible, ::Pair).collect { look() }
        }
    }

    /** What was due begins, also when the core missed it; then the next start is planned. */
    suspend fun look() = one.withLock {
        try {
            val now = System.currentTimeMillis()
            val at = next
            if (at in now - CATCH_UP..now) {
                val time = Instant.ofEpochMilli(at).atZone(ZoneId.systemDefault())
                val due = app.store.queues.value.filter { !it.running && it.schedule.startsAt(time) }
                if (due.isNotEmpty()) app.work.byClock = true
                // Remembered as done first: a start tells about the queues again and leads here.
                next = 0
                app.core.call { core -> due.forEach { core.startQueue(it.id) } }
            }
            plan(app.core.call { it.nextScheduledStart() })
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            Log.w("Prism", "the next start of a queue can't be planned", e)
        }
    }

    private fun plan(at: Long?) {
        val wake = PendingIntent.getBroadcast(app, 0, Intent(app, WakeReceiver::class.java), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        next = at ?: 0
        if (at == null) return alarms.cancel(wake)
        // To the minute only where the system lets Prism: before Android 12, and later with
        // unrestricted battery use. Such an alarm may also start the service.
        if (Build.VERSION.SDK_INT < 31 || alarms.canScheduleExactAlarms()) alarms.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, wake)
        else alarms.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, wake)
    }

    internal companion object {
        /** What was missed for longer waits for its next time. An alarm that isn't exact may come an hour late. */
        const val CATCH_UP = 90 * 60_000L

        /** Enough to read the downloads and to start; a receiver may not take longer. */
        const val AWAKE = 8_000L
    }
}

/** Whether this is one of the moments at which the schedule starts its queue. */
internal fun Schedule.startsAt(time: ZonedDateTime): Boolean {
    if (!enabled || startTime?.take(5) != "%02d:%02d".format(java.util.Locale.ROOT, time.hour, time.minute)) return false
    val day = time.toLocalDate()
    onceDate?.let { return it == day.toString() }
    return days.isEmpty() || day.dayOfWeek.value.toByte() in days
}

/** The time of a queue has come. */
class WakeReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val app = context.prism
        val waits = goAsync()
        // Now or never: a hidden app may start its service only while the alarm is being handled.
        // Without that right the queue still begins, and a notification asks to open Prism.
        app.work.start(quiet = true)
        app.scope.launch {
            try {
                withTimeoutOrNull(QueueClock.AWAKE) {
                    app.store.phase.first { it is Phase.Ready }
                    app.clock.look()
                    app.store.activity.first { it.needsService() }
                }
            } finally {
                waits.finish()
            }
        }
    }
}
