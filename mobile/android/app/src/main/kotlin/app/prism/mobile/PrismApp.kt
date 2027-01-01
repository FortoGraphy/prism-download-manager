package app.prism.mobile

import android.app.Activity
import android.app.Application
import android.app.UiModeManager
import android.content.ComponentCallbacks2
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import app.prism.mobile.components.Messages
import app.prism.mobile.components.readingTime
import app.prism.mobile.core.Actions
import app.prism.mobile.core.Asks
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Later
import app.prism.mobile.core.Monitors
import app.prism.mobile.core.PrismCore
import app.prism.mobile.core.PrismStore
import app.prism.mobile.feature.downloads.Slips
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.Theme as ThemeSetting
import app.prism.mobile.feature.files.Library
import app.prism.mobile.feature.settings.watchSettings
import app.prism.mobile.i18n.I18n
import app.prism.mobile.i18n.SystemLanguage
import app.prism.mobile.service.BackgroundWork
import app.prism.mobile.service.Notices
import app.prism.mobile.service.QueueClock
import app.prism.mobile.service.Stops
import app.prism.mobile.theme.Look
import app.prism.mobile.theme.LookMemory
import coil3.ImageLoader
import coil3.SingletonImageLoader
import coil3.disk.DiskCache
import coil3.disk.directory
import coil3.memory.MemoryCache
import kotlinx.coroutines.CoroutineExceptionHandler
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch

/**
 * Everything that lives as long as the process: the core, the state, the monitors, the
 * notifications. Screens get it from [LocalApp], services and receivers from `Context.prism`.
 */
class PrismApp : Application(), SingletonImageLoader.Factory {
    /** Work that must finish even when its screen closes. What breaks in it is said, not a crash. */
    val scope = CoroutineScope(
        SupervisorJob() + Dispatchers.Main.immediate + CoroutineExceptionHandler { _, e ->
            Log.e("Prism", "work of the app broke", e)
            // The handler runs on any thread; a second one must not break in it.
            Handler(Looper.getMainLooper()).post { messages.problem(Problem.of(e)) }
        },
    )
    val store = PrismStore()
    val core by lazy { PrismCore(this, scope, store) }
    val monitors by lazy { Monitors(this, scope, core) }
    val messages = Messages()
    val notices by lazy { Notices(this) }
    val work by lazy { BackgroundWork(this) }
    val clock by lazy { QueueClock(this) }
    val stops by lazy { Stops(this) }
    val asks by lazy { Asks(this) }
    val actions by lazy { Actions(this) }
    val later by lazy { Later(scope, messages) { readingTime(Messages.UNDO) } }
    val slips by lazy { Slips(this) }

    private val systemLanguage by lazy { SystemLanguage(this) }
    private val lookMemory by lazy { LookMemory(this) }
    private val _look by lazy { MutableStateFlow(lookMemory.read()) }

    /** How the app looks: right from the first frame, then as the settings say. */
    val look: StateFlow<Look> get() = _look

    /** What the card of "Share to Prism" asked the app to show of one download: the file itself, or the choice of its files. */
    class Wish(val id: String, val files: Boolean)

    val wish = MutableStateFlow<Wish?>(null)

    /** One step with every second of the clock, for all that count down, and none while nobody looks. */
    val second: StateFlow<Long> = flow {
        while (true) {
            val now = System.currentTimeMillis()
            emit(now / 1000)
            delay(1000 - now % 1000)
        }
    }.stateIn(scope, SharingStarted.WhileSubscribed(), 0)

    /** Some screen of the app is visible. The core hears it too, see [onCreate]. */
    val visible = MutableStateFlow(false)

    /**
     * As [visible], but false the moment the last screen is gone: the core then writes everything
     * down, and [visible] says it only 700 ms later.
     */
    private val shown = MutableStateFlow(false)

    override fun onCreate() {
        super.onCreate()
        I18n.use(assets, systemLanguage.first(look.value.language))
        notices.createChannels()
        core.start()
        stops.begin()
        monitors
        work.watch()
        clock.watch()
        slips
        watchSettings()
        systemLanguage.watch()
        scope.launch {
            store.settings.filterNotNull().map(Look::of).distinctUntilChanged().collect {
                if (it != _look.value) {
                    if (it.theme != _look.value.theme) tellSystem(it.theme)
                    lookMemory.write(it)
                    I18n.use(assets, it.language)
                    _look.value = it
                    // The names of channels are in the app's language.
                    notices.createChannels()
                }
            }
        }
        scope.launch {
            store.events.collect { e ->
                // Pictures and videos: "Show in Gallery" decides, see watchSettings.
                if (e is Event.Completed && !Folders.isForGallery(e.item.path)) Folders.announce(this@PrismApp, e.item.path)
            }
        }
        registerActivityLifecycleCallbacks(object : Started() {
            override fun changed(some: Boolean) {
                shown.value = some
            }
        })
        ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) {
                visible.value = true
                language()
            }

            override fun onStop(owner: LifecycleOwner) {
                visible.value = false
                Library.left()
                later.left()
            }
        })
        scope.launch {
            combine(visible, monitors.lit) { seen, lit -> if (seen) PrismStore.PROGRESS_EVERY else if (lit) PrismStore.UNSEEN_EVERY else PrismStore.ASLEEP_EVERY }.collect(store::pace)
        }
        scope.launch {
            // One after another: while the core starts, "hidden" could otherwise come before
            // "visible" and the core would take a hidden app for a visible one.
            shown.drop(1).collect { on -> core.told { if (on) it.enteredForeground() else it.enteredBackground() } }
        }
    }

    /** The start screen is drawn by the system before the app runs: it must know the theme too. */
    private fun tellSystem(theme: ThemeSetting) {
        if (Build.VERSION.SDK_INT < 31) return
        getSystemService(UiModeManager::class.java).setApplicationNightMode(
            when (theme) {
                ThemeSetting.DARK -> UiModeManager.MODE_NIGHT_YES
                ThemeSetting.LIGHT -> UiModeManager.MODE_NIGHT_NO
                ThemeSetting.SYSTEM -> UiModeManager.MODE_NIGHT_AUTO
            },
        )
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        language()
    }

    /**
     * The language "as the system" follows the system at once. While Prism starts, Android may tell
     * only the activity about a change, so it asks here too.
     */
    fun language() {
        I18n.use(assets, systemLanguage.first(look.value.language))
        systemLanguage.changed()
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND) SingletonImageLoader.get(this).memoryCache?.clear()
    }

    override fun newImageLoader(context: android.content.Context): ImageLoader = ImageLoader.Builder(context)
        .memoryCache { MemoryCache.Builder().maxSizePercent(context, 0.15).build() }
        .diskCache { DiskCache.Builder().directory(cacheDir.resolve("pictures")).maxSizeBytes(64L shl 20).build() }
        .build()
}

/** Counts the screens that are started. One that is only made anew (a turn of the phone) isn't gone. */
internal abstract class Started : Application.ActivityLifecycleCallbacks {
    private var count = 0

    abstract fun changed(some: Boolean)

    override fun onActivityStarted(activity: Activity) {
        count++
        changed(true)
    }

    override fun onActivityStopped(activity: Activity) {
        count--
        if (count == 0 && !activity.isChangingConfigurations) changed(false)
    }

    override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) = Unit
    override fun onActivityResumed(activity: Activity) = Unit
    override fun onActivityPaused(activity: Activity) = Unit
    override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) = Unit
    override fun onActivityDestroyed(activity: Activity) = Unit
}

val android.content.Context.prism: PrismApp get() = applicationContext as PrismApp

val LocalApp = staticCompositionLocalOf<PrismApp> { error("no app here (a preview?)") }
