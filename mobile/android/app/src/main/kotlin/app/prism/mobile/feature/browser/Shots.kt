package app.prism.mobile.feature.browser

import android.app.Activity
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Rect
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.PixelCopy
import android.view.View
import androidx.compose.runtime.mutableStateMapOf
import androidx.core.graphics.createBitmap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import java.io.File
import java.security.MessageDigest

/**
 * Previews of tabs and the icons of sites, in the cache folder. Nothing of a private tab is ever
 * written: its preview and icon are only in memory.
 */
internal class Shots(context: Context, private val scope: CoroutineScope) {
    private val tabs = context.cacheDir.resolve("browser/tabs")
    private val icons = context.cacheDir.resolve("browser/icons")
    private val disk = Dispatchers.IO.limitedParallelism(1)
    private val main = Handler(Looper.getMainLooper())
    private val PORT = Regex(":\\d+$")

    /** Icons that are on the disk, each with a number that grows when the site changes it. */
    private val kept = mutableStateMapOf<String, Int>()

    init {
        scope.launch(disk) {
            val names = icons.list()?.filter { it.endsWith(".png") }.orEmpty()
            launch(Dispatchers.Main) { names.forEach { if (it !in kept) kept[it] = 0 } }
        }
    }

    /** `null` when there is no icon to show. */
    fun iconTurn(icon: File): Int? = kept[icon.name]

    fun file(tab: BrowserTab): File = tabs.resolve(tab.id + ".webp")

    /** The icon of a site; the file may not exist. */
    fun icon(host: String): File = icons.resolve(MessageDigest.getInstance("SHA-1").digest(host.replace(PORT, "").toByteArray()).joinToString("") { "%02x".format(it) } + ".png")

    /** Takes a picture of what the web view shows right now. Quick: the copy is made by the GPU. */
    fun take(activity: Activity, tab: BrowserTab, view: View, visible: Rect) {
        if (!view.isAttachedToWindow || visible.width() < 50 || visible.height() < 50 || tab.blank || tab.error != null || tab.crashed) return
        val w = 380
        // Only the top of a tall page fits the tile.
        val rect = Rect(visible.left, visible.top, visible.right, minOf(visible.bottom, visible.top + visible.width() * 13 / 10))
        val picture = createBitmap(w, (w.toLong() * rect.height() / rect.width()).toInt().coerceAtLeast(1))
        try {
            PixelCopy.request(activity.window, rect, picture, { result -> if (result == PixelCopy.SUCCESS) keep(tab, picture) }, main)
        } catch (e: IllegalArgumentException) {
            // The window has nothing drawn (just resumed or going away).
            Log.i("Prism", "no preview: ${e.message}")
        }
    }

    private fun keep(tab: BrowserTab, picture: Bitmap) {
        if (tab.private) {
            tab.shot = picture
            tab.shotTurn++
            return
        }
        scope.launch(disk) {
            write(file(tab), picture, @Suppress("DEPRECATION") Bitmap.CompressFormat.WEBP, 82)
            launch(Dispatchers.Main) { tab.shotTurn++ }
        }
    }

    fun keepIcon(host: String, icon: Bitmap) {
        if (host.isEmpty()) return
        scope.launch(disk) {
            val file = icon(host)
            write(file, icon, Bitmap.CompressFormat.PNG, 100)
            launch(Dispatchers.Main) { kept[file.name] = (kept[file.name] ?: 0) + 1 }
        }
    }

    fun drop(tab: BrowserTab) {
        tab.shot = null
        if (!tab.private) scope.launch(disk) { file(tab).delete() }
    }

    /** Previews of tabs that are no more. */
    fun tidy(open: Set<String>) {
        scope.launch(disk) { tabs.listFiles()?.forEach { if (it.nameWithoutExtension !in open) it.delete() } }
    }

    fun clear() {
        kept.clear()
        scope.launch(disk) { icons.listFiles()?.forEach { it.delete() } }
    }

    private fun write(to: File, picture: Bitmap, format: Bitmap.CompressFormat, quality: Int) {
        try {
            to.parentFile?.mkdirs()
            val part = File(to.path + ".part")
            part.outputStream().use { picture.compress(format, quality, it) }
            part.renameTo(to)
        } catch (e: java.io.IOException) {
            // Only a picture; a full phone can do without it.
            Log.i("Prism", "a picture of the browser isn't saved: ${e.message}")
        }
    }
}
