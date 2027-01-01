package app.prism.mobile.feature.settings

import android.media.MediaScannerConnection
import android.view.WindowManager
import android.webkit.MimeTypeMap
import androidx.activity.compose.LocalActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.GalleryMode
import java.io.File
import kotlinx.coroutines.launch

/** What the settings mean outside of any screen, from the start of the app on. */
fun PrismApp.watchSettings() {
    watchSounds()
    scope.launch {
        store.events.collect { e -> if (e is Event.Completed) store.settings.value?.let { toGallery(e.item.path, it.mobile.saveToGallery) } }
    }
}

/** Android's gallery shows a file once the system knows about it. */
private fun PrismApp.toGallery(path: String, mode: GalleryMode) {
    val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(File(path).extension.lowercase()) ?: return
    if (goesToGallery(mime, mode)) MediaScannerConnection.scanFile(this, arrayOf(path), arrayOf(mime), null)
}

internal fun goesToGallery(mime: String, mode: GalleryMode): Boolean = when (mode) {
    GalleryMode.OFF -> false
    GalleryMode.IMAGES -> mime.startsWith("image/")
    GalleryMode.MEDIA -> mime.startsWith("image/") || mime.startsWith("video/")
}

/** "Keep the screen on" while something downloads; the player looks after itself. */
@Composable
fun KeepScreenOn() {
    val store = LocalApp.current.store
    val settings by store.settings.collectAsStateWithLifecycle()
    val activity by store.activity.collectAsStateWithLifecycle()
    val window = LocalActivity.current?.window
    val on = settings?.mobile?.battery?.keepScreenOn == true && activity.downloading > 0u
    DisposableEffect(window, on) {
        if (on) window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        onDispose { if (on) window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON) }
    }
}
