package app.prism.mobile.service

import android.Manifest
import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import app.prism.mobile.R
import app.prism.mobile.core.ffi.Activity
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.NotifySettings
import app.prism.mobile.core.ffi.ShareState
import app.prism.mobile.core.ffi.ShareUpdate
import app.prism.mobile.core.tr
import app.prism.mobile.feature.downloads.name
import app.prism.mobile.feature.downloads.todo
import app.prism.mobile.feature.settings.displayName
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.formatEta
import app.prism.mobile.format.formatPercent
import app.prism.mobile.format.formatSpeed
import app.prism.mobile.format.shown
import app.prism.mobile.format.title
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.nav.Links
import app.prism.mobile.nav.Route
import app.prism.mobile.prism

/** The kinds of notifications the user can switch in the system's settings. */
enum class Topic(val id: String, val label: String, val importance: Int) {
    Progress("progress", tk("Running downloads"), NotificationManager.IMPORTANCE_LOW),
    Done("done", tk("Finished downloads"), NotificationManager.IMPORTANCE_DEFAULT),
    Problem("problem", tk("Failed downloads"), NotificationManager.IMPORTANCE_DEFAULT),
    Question("question", tk("Questions and waiting"), NotificationManager.IMPORTANCE_DEFAULT),
    Send("send", tk("Prism Send"), NotificationManager.IMPORTANCE_HIGH),
}

/**
 * All notifications of the app. The running one is made by [progress]; Android 16 shows it as a
 * live update (a chip in the status bar), older systems as an ordinary bar.
 */
class Notices(private val context: Context) {
    private val manager = NotificationManagerCompat.from(context)

    fun createChannels() {
        manager.createNotificationChannels(
            Topic.entries.map { topic ->
                NotificationChannel(topic.id, t(topic.label), topic.importance).apply {
                    if (topic == Topic.Progress) setShowBadge(false)
                    // Sounds of finished downloads are the app's own (Settings > Sounds).
                    if (topic != Topic.Send) setSound(null, null)
                }
            },
        )
    }

    /** From Android 13 the user must allow notifications; the service runs without them too. */
    val allowed: Boolean
        get() = manager.areNotificationsEnabled() &&
            (Build.VERSION.SDK_INT < 33 || context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED)

    /**
     * What the running notification says. [stop] is what its button does; without one it has none.
     * [item]: the only download that runs, so a tap leads to it and it can be cancelled.
     */
    data class Now(val title: String, val text: String, val chip: String, val fraction: Float?, val running: Boolean, val stop: String? = PrismService.PAUSE, val item: String? = null)

    /**
     * @param moving How many of the running ones don't just wait to try again.
     * @param s What the user wants to be told; `null` before the core has started.
     */
    fun now(a: Activity, moving: Int, single: Item?, s: NotifySettings?): Now {
        val hideNames = s?.hideNames == true
        // Such a service has to show something; "Off" leaves only the plain sentence.
        if (s?.progress == false && (a.downloading > 0u || a.queued > 0u)) return Now(t("Prism is downloading"), "", "", null, false, null)
        val downloading = a.downloading.toInt()
        val total = a.total?.toLong()
        val done = a.done.toLong()
        val fraction = if (total != null && total > 0) (done.toDouble() / total).toFloat().coerceIn(0f, 1f) else null
        val numbers = buildList {
            if (fraction != null) add(formatPercent(fraction * 100.0))
            if (a.speed > 0uL) add(formatSpeed(a.speed))
            a.etaSecs?.takeIf { a.speed > 0uL }?.let { add(t("{time} left", "time" to formatEta(it.toLong()))) }
            if (fraction == null && done > 0) add(formatBytes(done))
        }.joinToString(" · ")
        return when {
            downloading > 0 -> Now(
                if (single != null && !hideNames) single.title else if (moving > 0) t("Downloading {count} files", "count" to downloading) else t("{count} files", "count" to downloading),
                if (moving == 0) t("Retrying") else numbers.ifEmpty { t("Connecting") }, fraction?.let { formatPercent(it * 100.0) } ?: formatSpeed(a.speed), fraction, true, item = single?.id,
            )
            a.queued > 0u -> Now(t("Starting downloads"), t("{count} in the queue", "count" to a.queued.toInt()), "", null, true)
            a.waiting > 0u -> Now(t("Downloads are waiting"), t("They go on when Wi-Fi, a connection or the battery allows it."), "", null, false)
            a.seeding > 0u -> Now(t("Seeding torrents"), "↑ ${formatSpeed(a.uploadSpeed)}", "", null, false, PrismService.STOP_SEEDING)
            // A link is read, a file converted or sent: that has its own places to stop it.
            else -> Now(t("Prism is working"), "", "", null, false, null)
        }
    }

    /** @param live Android 16 may show it as a live update; the user can switch that off. */
    fun progress(n: Now, live: Boolean): Notification = NotificationCompat.Builder(context, Topic.Progress.id)
        .setSmallIcon(R.drawable.ic_stat_prism).setContentTitle(n.title).setContentText(n.text)
        .setContentIntent(Links.pending(context, n.item?.let { Route("item", "id" to it) } ?: Route("downloads")))
        .setOngoing(true).setOnlyAlertOnce(true).setShowWhen(false).setSilent(true).setColor(ACCENT)
        .setCategory(NotificationCompat.CATEGORY_PROGRESS).setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
        .apply {
            val part = ((n.fraction ?: 0f) * WHOLE).toInt()
            if (n.running && live && Build.VERSION.SDK_INT >= 36) {
                setStyle(
                    NotificationCompat.ProgressStyle().setStyledByProgress(true).setProgressIndeterminate(n.fraction == null)
                        .setProgressSegments(listOf(NotificationCompat.ProgressStyle.Segment(WHOLE).setColor(ACCENT))).setProgress(part),
                )
                setRequestPromotedOngoing(true)
                if (n.chip.isNotEmpty() && n.chip != "—") setShortCriticalText(n.chip)
            } else if (n.running) {
                setProgress(WHOLE, part, n.fraction == null)
            }
            if (n.stop != null) addAction(if (n.running) R.drawable.ic_pause else R.drawable.ic_status_error, if (!n.running) t("Stop") else if (n.item != null) t("Pause") else t("Pause all"), action(n.stop))
            if (n.item != null) addAction(R.drawable.ic_status_error, t("Cancel"), action(PrismService.CANCEL, listOf(n.item)))
        }.build()

    /** A button of a notification. It works also when the app isn't running: the service starts it. */
    private fun action(kind: String, ids: List<String> = emptyList()): PendingIntent = PendingIntent.getForegroundService(
        context, kind.hashCode(), PrismService.intent(context, kind, ids), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    /** After "Pause" in the running notification, which goes away: from here the downloads go on. */
    fun paused(ids: List<String>, name: String?) {
        val n = base(Topic.Progress, t("Paused"), name ?: t("{count} files", "count" to ids.size), if (ids.size == 1) Route("item", "id" to ids[0]) else Route("downloads"))
            .setSilent(true).addAction(R.drawable.ic_play, t("Resume"), action(PrismService.RESUME, ids)).build()
        notify(PAUSED, n)
    }

    /** A link shared to Prism ended with a question or a failure when nobody looked any more. */
    fun shared(u: ShareUpdate, s: NotifySettings): Boolean {
        val name = if (s.hideNames) t("Shared link") else shown(u.title).ifEmpty { t("Shared link") }
        when (val state = u.state) {
            is ShareState.Asking -> if (s.waiting) show(u.id.hashCode(), Topic.Question, state.ask.name()?.takeIf { !s.hideNames } ?: name, state.ask.todo(), Route("add", "share" to u.id)) else return false
            is ShareState.Page -> if (s.waiting) show(u.id.hashCode(), Topic.Question, name, t("There is nothing to download on this page itself. Open it in Prism Browser and pick what you want."), Route("downloads")) else return false
            is ShareState.Failed -> if (s.failed) show(u.id.hashCode(), Topic.Problem, name, state.text.tr(), Route("downloads")) else return false
            else -> return false
        }
        return true
    }

    /** "Finished" and "Failed", when the app isn't in front of the user. */
    fun finished(item: Item, s: NotifySettings) {
        if (!s.completed || joined(item, Topic.Done, DONE_MANY, done)) return
        show(
            item.id.hashCode(), Topic.Done, if (s.hideNames) t("Download finished") else item.title,
            if (s.hideNames) "" else t("Finished · {size}", "size" to formatBytes(item.size ?: item.downloaded)), Route("item", "id" to item.id),
        )
    }

    fun failed(item: Item, s: NotifySettings) {
        if (!s.failed || joined(item, Topic.Problem, FAILED_MANY, problems)) return
        show(
            item.id.hashCode(), Topic.Problem, if (s.hideNames) t("A download failed") else item.title,
            item.error?.tr() ?: t("Failed"), Route("item", "id" to item.id),
        )
    }

    private val done = Together(clock = SystemClock::elapsedRealtime)
    private val problems = Together(clock = SystemClock::elapsedRealtime)

    /** From the fifth on, files that ended have one notification together with their number. */
    private fun joined(item: Item, topic: Topic, id: Int, together: Together): Boolean {
        if (!allowed) return false
        val shade = manager.activeNotifications.filter { it.notification.channelId == topic.id }.associate { it.id to it.notification.extras.getInt(COUNT, 1) }.filterValues { it > 0 }
        val many = together.add(item.id.hashCode(), id, shade) ?: return false
        many.cancel.forEach(::cancel)
        notify(
            id,
            base(topic, t(topic.label), t("{count} files", "count" to many.count), Route("downloads"))
                .addExtras(Bundle().apply { putInt(COUNT, many.count) }).setOnlyAlertOnce(true).build(),
        )
        return true
    }

    fun queueFinished(name: String, s: NotifySettings) {
        if (!s.queue) return
        val n = base(Topic.Done, t("The queue is finished"), if (s.hideNames) "" else displayName(name), Route("downloads"))
        notify(name.hashCode(), n.addExtras(Bundle().apply { putInt(COUNT, 0) }).build())
    }

    fun mobileData(count: Int, size: Long?, s: NotifySettings) {
        if (!s.waiting) return
        val files = t("{count} files", "count" to count)
        val text = if (size == null) files else "$files, ${formatBytes(size)}"
        notify(
            QUESTION,
            base(Topic.Question, t("Download over mobile data?"), text, Route("downloads"))
                .addAction(R.drawable.ic_download, t("Download now"), action(PrismService.MOBILE_YES)).addAction(R.drawable.ic_wifi, t("Wait for Wi-Fi"), action(PrismService.MOBILE_NO)).build(),
        )
    }

    /** Work came while the app may not run in the background: only the user can open it. */
    fun needsOpening(scheduled: Boolean = false) =
        if (scheduled) show(BLOCKED, Topic.Question, t("It's time for the scheduled downloads"), t("Open Prism and they start."), Route("downloads"))
        else show(BLOCKED, Topic.Question, t("Open Prism to go on"), t("Android stopped the downloads. They continue when you open Prism."), Route("downloads"))

    fun show(id: Int, topic: Topic, title: String, text: String, to: Route) {
        if (topic == Topic.Send && context.prism.store.settings.value?.told()?.send == false) return
        notify(id, base(topic, title, text, to).build())
    }

    private fun base(topic: Topic, title: String, text: String, to: Route) =
        NotificationCompat.Builder(context, topic.id).setSmallIcon(R.drawable.ic_stat_prism).setContentTitle(title).setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text)).setContentIntent(Links.pending(context, to)).setAutoCancel(true).setColor(ACCENT)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)

    @SuppressLint("MissingPermission")
    fun notify(id: Int, n: Notification) {
        if (allowed) manager.notify(id, n)
    }

    fun cancel(id: Int) = manager.cancel(id)

    companion object {
        const val RUNNING = 1
        const val QUESTION = 2
        const val BLOCKED = 3
        const val PAUSED = 4
        private const val DONE_MANY = 5
        private const val FAILED_MANY = 6

        /** For how many files a notification stands; none is the one about a queue. */
        private const val COUNT = "prism.count"
        private const val WHOLE = 1000
        private const val ACCENT = 0xFF7C78FF.toInt()
    }
}
