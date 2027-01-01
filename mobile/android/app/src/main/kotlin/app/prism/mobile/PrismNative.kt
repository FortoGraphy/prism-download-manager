package app.prism.mobile

import android.content.Context
import android.system.Os

/** The library's own entry points that UniFFI doesn't cover (`crates/prism-mobile/src/android.rs`). */
object PrismNative {
    /** Gives the core's certificate check the app's context. Before the first connection. */
    @JvmStatic
    private external fun init(context: Context)

    /** Loads the core's library. Slow (tens of milliseconds), so never on the main thread. */
    fun load(context: Context) {
        folders(context.applicationContext)
        System.loadLibrary("prism_mobile")
        init(context.applicationContext)
    }

    /**
     * Libraries inside the core and the programs it runs ask the system for a home and a temporary
     * folder. An app has no home (torrents wouldn't start at all), and on older Androids no
     * temporary folder either. Before anything of the core runs: it is read by every thread.
     */
    private fun folders(context: Context) {
        val home = context.filesDir.resolve("home").apply { mkdirs() }
        Os.setenv("HOME", home.path, true)
        if (System.getenv("TMPDIR").isNullOrEmpty()) Os.setenv("TMPDIR", context.cacheDir.path, true)
    }
}
