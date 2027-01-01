package app.prism.mobile.feature.files

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext
import app.prism.mobile.PrismApp
import app.prism.mobile.feature.downloads.Outlet
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** Opens a file in another app. */
@Composable
fun rememberOpenElsewhere(): (String) -> Unit {
    val context = LocalContext.current
    return remember(context) { { path: String -> Outlet.open(context, path) } }
}

/** The system's sheet with the files. */
@Composable
fun rememberShare(): (List<String>) -> Unit {
    val context = LocalContext.current
    return remember(context) { { paths: List<String> -> Outlet.share(context, paths) } }
}

/**
 * Whether this file may be shown on a screen that a link from outside can open: it is there and
 * isn't one of the app's own (its database, the cookies of the browser).
 */
suspend fun PrismApp.canShow(path: String): Boolean = withContext(Dispatchers.IO) {
    runCatching {
        val file = File(path).canonicalFile
        file.isFile && file.canRead() && !file.startsWith(dataDir.canonicalFile)
    }.getOrDefault(false)
}

/** The same for a folder. Not on the main thread. */
internal fun PrismApp.canList(dir: File): Boolean = dir.canonicalFile.let { it.isDirectory && !it.startsWith(dataDir.canonicalFile) }
