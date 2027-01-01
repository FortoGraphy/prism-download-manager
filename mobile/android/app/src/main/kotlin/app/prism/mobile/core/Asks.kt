package app.prism.mobile.core

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import app.prism.mobile.PrismApp
import app.prism.mobile.core.ffi.MobileDataQuestion
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.mapLatest
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Permissions, each asked for when it is first needed and only once by itself; later the user
 * finds the switch in Settings. Everything works without them, only less comfortably.
 */
class Asks(private val app: PrismApp) {
    private val prefs = app.getSharedPreferences("asks", Context.MODE_PRIVATE)

    /** The folder of downloads was there before this installation, and the system shows its files only to whoever may see all. */
    val older get() = prefs.getBoolean("older", false)

    /** Before the core makes its folders. */
    fun begin() {
        if (!prefs.contains("older")) prefs.edit().putBoolean("older", Build.VERSION.SDK_INT >= 30 && !app.filesDir.resolve("core").exists() && Folders.public.exists()).apply()
    }

    /** The activities that can show the system's question now, the last one on top. */
    private val hosts = MutableStateFlow(emptyList<Host>())

    /** The question on the screen and the activity it belongs to. */
    private var answer: CompletableDeferred<Boolean?>? = null
    private var asker: Class<*>? = null
    private var asked: String? = null

    private class Host(val activity: Class<*>, val launcher: ActivityResultLauncher<String>)

    private val _notifications = MutableStateFlow(needsNotifications())

    /** Notifications are off and may be offered, quietly, beside a download that has just begun. */
    val notifications: StateFlow<Boolean> = _notifications.asStateFlow()

    /** Called by each activity in onCreate. */
    fun attach(activity: ComponentActivity) {
        val launcher = activity.registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            // The system also says no when its question was only closed; after a real no it wants
            // a reason the next time.
            val refused = asked?.let { activity.shouldShowRequestPermissionRationale(it) } ?: true
            finish(if (granted) true else if (refused) false else null)
        }
        val host = Host(activity.javaClass, launcher)
        activity.lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) {
                hosts.value += host
                _notifications.value = needsNotifications()
            }

            override fun onStop(owner: LifecycleOwner) {
                hosts.value -= host
            }

            // Gone for good with the question open (not a rotation): nobody would answer it.
            override fun onDestroy(owner: LifecycleOwner) {
                if (activity.isFinishing && asker == activity.javaClass) finish(null)
            }
        })
    }

    private fun finish(granted: Boolean?) {
        answer?.complete(granted)
        answer = null
        asker = null
        asked = null
    }

    /** Null when there was no window to ask from or it closed without an answer. */
    private suspend fun ask(permission: String): Boolean? {
        if (app.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED) return true
        answer?.let { return it.await() }
        // "Share to Prism" gets here before its activity has started.
        val host = withTimeoutOrNull(10_000) { hosts.first { it.isNotEmpty() }.last() } ?: return null
        val a = CompletableDeferred<Boolean?>()
        answer = a
        asker = host.activity
        asked = permission
        host.launcher.launch(permission)
        return coroutineScope {
            // Whoever went elsewhere with the question open, also to Prism itself, may never come
            // back to it. What was shared must not wait for that.
            val away = launch {
                hosts.map { l -> l.any { it.activity == host.activity } }.gone(AWAY)
                if (answer === a) finish(null)
            }
            a.await().also { away.cancel() }
        }
    }

    /**
     * Call it before starting a download from the app. Only Android 10 asks here: without the
     * permission files go to the app's own folder instead of the public Download.
     */
    suspend fun storage() {
        if (!Folders.needsPermission(app)) {
            // Allowed in the system's settings after a no here. Once: later the folder is the user's choice.
            if (Build.VERSION.SDK_INT <= 29 && !prefs.getBoolean("public", false)) storageAllowed()
            return
        }
        // Allowed before and taken back since, by the user or by the system after months without
        // Prism: nothing could be saved into the public folder any more.
        val lost = prefs.getBoolean("public", false)
        if (prefs.getBoolean("storage", false) && !lost) return
        val allowed = ask(Folders.PERMISSION)
        if (allowed == null && !lost) return
        // Only an answer counts as asked.
        prefs.edit().putBoolean("storage", allowed != null).apply()
        // After a no the files go elsewhere than people look for them, and that has to be said.
        if (allowed == false) untold(true)
        // The system opens the folder to the running app a moment after the yes.
        if (allowed == true) for (i in 1..10) if (storageAllowed()) break else delay(200)
        else if (lost) {
            app.core.call {
                if (it.settings().downloadDir == Folders.public.path) it.setSetting("downloads.defaultDir", org.json.JSONObject.quote(Folders.private(app).path))
            }
            prefs.edit().putBoolean("public", false).apply()
        }
    }

    private val _own = MutableStateFlow(prefs.getBoolean("own", false))

    /** Files go to the app's own folder since a no, and the user wasn't told yet: "Share to Prism" has no place for it. */
    val own: StateFlow<Boolean> = _own.asStateFlow()

    fun untold(yes: Boolean) {
        prefs.edit().putBoolean("own", yes).apply()
        _own.value = yes
    }

    /**
     * Also for the switch in Settings: from now on files go to the public folder. False when they
     * can't yet: a yes given outside the app may open the folder only with its next start.
     */
    suspend fun storageAllowed(): Boolean {
        val public = Folders.public
        if (Folders.needsPermission(app) || !withContext(Dispatchers.IO) { Folders.canWrite(public) }) return false
        app.core.call {
            if (it.settings().downloadDir == Folders.private(app).path) it.setSetting("downloads.defaultDir", org.json.JSONObject.quote(public.path))
        }
        prefs.edit().putBoolean("public", true).apply()
        return true
    }

    /** The answer to [PrismStore.mobileDataQuestion]: no waits for Wi-Fi and isn't asked again. */
    suspend fun mobileData(q: MobileDataQuestion, yes: Boolean) {
        app.store.answered(q.ids)
        app.core.call { it.answerMobileData(q.ids, yes) }
    }

    /** The offer was seen and nobody took it: after the second time it isn't made any more. */
    fun notificationsPassed() {
        val times = prefs.getInt("notificationsPassed", 0) + 1
        prefs.edit().putInt("notificationsPassed", times).putBoolean("notifications", times >= 2).apply()
        _notifications.value = false
    }

    private fun needsNotifications() = Build.VERSION.SDK_INT >= 33 && !prefs.getBoolean("notifications", false) &&
        app.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED

    /** The user's answer to the app's own question; only a yes goes on to the system's one. */
    suspend fun notifications(yes: Boolean) {
        prefs.edit().putBoolean("notifications", true).apply()
        _notifications.value = false
        // The running notification appears at once, not with its next change.
        if (yes && Build.VERSION.SDK_INT >= 33 && ask(Manifest.permission.POST_NOTIFICATIONS) == true) app.work.refresh()
    }

    private companion object {
        /** A turn of the phone makes the activity anew sooner than that. */
        const val AWAY = 3000L
    }
}

/** Waits until it is false for [long] ms without a break. */
@OptIn(ExperimentalCoroutinesApi::class)
internal suspend fun Flow<Boolean>.gone(long: Long) {
    mapLatest { here -> here.also { if (!it) delay(long) } }.first { !it }
}
