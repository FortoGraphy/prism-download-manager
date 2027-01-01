package app.prism.mobile.core

import android.app.Application
import android.content.res.Configuration
import android.os.Build
import android.provider.Settings
import app.prism.mobile.BuildConfig
import app.prism.mobile.PrismApp
import app.prism.mobile.PrismNative
import app.prism.mobile.core.ffi.Os
import app.prism.mobile.core.ffi.Prism
import app.prism.mobile.core.ffi.PrismException
import app.prism.mobile.core.ffi.StartConfig
import app.prism.mobile.core.ffi.startPrism
import app.prism.mobile.i18n.phoneLanguages
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * The Rust core: started once per process, off the main thread. What the user does goes through
 * [call], the news of the system through [tell]; both wait for the start and never run on the
 * main thread.
 */
class PrismCore(private val app: Application, private val scope: CoroutineScope, private val store: PrismStore) {
    private val prism = MutableStateFlow<Prism?>(null)
    private var starting = false

    /** Reading the downloads broke after a good start. */
    @Volatile private var retry: (() -> Unit)? = null

    /** Starts the core; after a failed start it may be called again ("Try again"). */
    @Synchronized
    fun start() {
        if (starting) return
        if (prism.value != null) {
            retry?.let {
                retry = null
                store.starting()
                it()
            }
            return
        }
        starting = true
        store.starting()
        scope.launch(Dispatchers.IO) {
            try {
                PrismNative.load(app)
                val started = startPrism(config(), store)
                prism.value = started
                // In the app's scope: it lives as long as the process, not as this start.
                scope.launch(Dispatchers.Default) { watch(started) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Throwable) {
                // Also an Error: a missing library must show a sentence, not end the app.
                android.util.Log.e("Prism", "the core didn't start", e)
                store.failed(Problem.of(e))
            } finally {
                synchronized(this@PrismCore) { starting = false }
            }
        }
    }

    private suspend fun watch(core: Prism) {
        try {
            store.run { core.snapshot() }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            android.util.Log.e("Prism", "the downloads can't be read", e)
            // "Try again" reads them again; the core itself runs.
            retry = { scope.launch(Dispatchers.Default) { watch(core) } }
            store.failed(Problem.of(e))
        }
    }

    /** The core when it runs already. */
    val now: Prism? get() = prism.value

    /** The core once it runs, however long that takes. */
    suspend fun get(): Prism = prism.value ?: prism.filterNotNull().first()

    /**
     * Calls the core off the main thread. Throws `PrismException`; see [Problem.of]. Also when the
     * core can't start, after trying it once more: what the user did must not wait without a word.
     */
    suspend fun <T> call(block: suspend (Prism) -> T): T =
        withContext(Dispatchers.Default) { block(prism.value ?: started(prism, store.phase, ::start)) }

    /**
     * Tells the core something the user didn't ask for: an error only goes to the log, and it
     * waits until the core runs.
     */
    fun tell(block: suspend (Prism) -> Unit) {
        scope.launch { told(block) }
    }

    /** Like [tell], but ends when the core knows it: for news that must come in their order. */
    suspend fun told(block: suspend (Prism) -> Unit) {
        try {
            withContext(Dispatchers.Default) { block(get()) }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            android.util.Log.w("Prism", "a call to the core failed", e)
        }
    }

    private fun config(): StartConfig {
        (app as? PrismApp)?.asks?.begin()
        val c = app.resources.configuration
        return StartConfig(
            dataDir = app.filesDir.resolve("core").path,
            cacheDir = app.cacheDir.resolve("core").path,
            downloadDir = Folders.default(app).path,
            toolsDir = app.applicationInfo.nativeLibraryDir,
            os = Os.ANDROID,
            osVersion = "${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT})",
            deviceModel = "${Build.MANUFACTURER} ${Build.MODEL}",
            deviceName = deviceName(),
            tablet = c.smallestScreenWidthDp >= 600 && c.screenLayout and Configuration.SCREENLAYOUT_SIZE_MASK >= Configuration.SCREENLAYOUT_SIZE_LARGE,
            appVersion = BuildConfig.VERSION_NAME,
            appBuild = BuildConfig.VERSION_CODE.toString(),
            // All of the phone's languages: the core takes the first one it knows.
            locale = phoneLanguages(app).toLanguageTags(),
        )
    }

    /** The name the owner gave the phone, else its model. */
    private fun deviceName(): String =
        runCatching { Settings.Global.getString(app.contentResolver, Settings.Global.DEVICE_NAME) }.getOrNull()
            ?.takeIf { it.isNotBlank() } ?: Build.MODEL
}

/** Waits for the [core]; when it can't start, [again] tries it and the reason is thrown. */
internal suspend fun <T : Any> started(core: StateFlow<T?>, phase: StateFlow<Phase>, again: () -> Unit): T {
    if (phase.value is Phase.Failed) again()
    combine(core, phase) { c, p -> c != null || p is Phase.Failed }.first { it }
    core.value?.let { return it }
    val why = (phase.value as? Phase.Failed)?.problem ?: return core.filterNotNull().first()
    throw PrismException.Failed(why.text, why.detail, why.fix)
}
