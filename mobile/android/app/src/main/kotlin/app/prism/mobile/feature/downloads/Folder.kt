package app.prism.mobile.feature.downloads

import android.content.ActivityNotFoundException
import android.content.Context
import android.net.Uri
import android.provider.DocumentsContract
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.LifecycleResumeEffect
import app.prism.mobile.components.ConfirmDialog
import app.prism.mobile.icons.Icon
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.MenuItem
import app.prism.mobile.components.MenuLine
import app.prism.mobile.components.ValueMenu
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.prism
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

private val STRANGE = tk("Prism can only save into the storage of this device or a memory card.")

/** The folders chosen last, newest first, as on the PC. */
internal object Recent {
    private const val MOST = 5
    private fun prefs(context: Context) = context.getSharedPreferences("downloads", Context.MODE_PRIVATE)
    fun read(context: Context): List<String> = prefs(context).getString("folders", null).orEmpty().split('\n').filter { it.isNotEmpty() }
    fun add(context: Context, path: String) =
        prefs(context).edit().putString("folders", (listOf(path) + read(context).filter { it != path }).take(MOST).joinToString("\n")).apply()
}

/**
 * Opens the system's picker of folders. What the app can't write to without "All files access"
 * is explained and led to its switch; the choice goes on by itself when the user comes back.
 */
@Composable
fun rememberFolderPicker(onPick: (String) -> Unit): () -> Unit {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var waiting by rememberSaveable { mutableStateOf<String?>(null) }
    var asked by rememberSaveable { mutableStateOf(false) }
    fun take(path: String) {
        waiting = null
        asked = false
        Recent.add(context, path)
        onPick(path)
    }
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri: Uri? ->
        if (uri == null) return@rememberLauncherForActivityResult
        val dir = Folders.ofTree(uri)
        if (dir == null) context.prism.messages.problem(Problem(Problem.plain(STRANGE), Fix.NONE))
        else scope.launch { if (withContext(Dispatchers.IO) { Folders.canWrite(dir) }) take(dir.path) else waiting = dir.path }
    }
    LifecycleResumeEffect(waiting, asked) {
        val path = waiting
        if (asked && path != null && Folders.hasAllFiles(context)) scope.launch { if (withContext(Dispatchers.IO) { Folders.canWrite(File(path)) }) take(path) }
        onPauseOrDispose { }
    }
    waiting?.let { path ->
        val allow = Folders.allFilesIntent(context)
        ConfirmDialog(
            t("Allow access to files?"), if (allow == null) t("Close") else t("Open settings"),
            onConfirm = { if (allow == null) waiting = null else { asked = true; runCatching { context.startActivity(allow) } } },
            // The dialog closes itself before it confirms; the folder is still needed then.
            onDismiss = {}, onCancel = { waiting = null },
            detail = if (allow == null) t("Prism can't write into {folder}. Choose another folder.", "folder" to shown(Folders.shown(path)))
            else t("To save into {folder}, Android wants you to allow Prism access to all files. Without it Prism can save into Download and Documents.", "folder" to shown(Folders.shown(path))),
        )
    }
    return {
        val at = context.prism.store.settings.value?.downloadDir?.let(::File) ?: Folders.public
        // The picker opens at the folder that is used now.
        val rel = Folders.shown(at.path)
        val start = if (rel.startsWith("/")) null else DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", "primary:$rel")
        try {
            launcher.launch(start)
        } catch (_: ActivityNotFoundException) {
            context.prism.messages.problem(Problem(Problem.plain(STRANGE), Fix.NONE))
        }
    }
}

/**
 * "Save to": where the file goes. [folder] is the user's choice, `null` the folder from Settings,
 * which [usual] shows when it's known.
 */
@Composable
fun FolderRow(folder: String?, usual: String?, onPick: (String?) -> Unit, modifier: Modifier = Modifier, standard: String = t("Category folders (default)")) {
    val context = LocalContext.current
    var open by remember { mutableStateOf(false) }
    val pick = rememberFolderPicker { onPick(it) }
    Box(modifier) {
        ListRow(
            t("Save to"), detail = shown(Folders.shown(folder ?: usual ?: standard)), icon = "folder", detailLines = 3,
            trailing = { Icon("chevrons-up-down", null, tint = Prism.colors.text3) },
        ) { open = true }
        ValueMenu(open, { open = false }) {
            MenuItem(standard, { open = false; onPick(null) }, "folder", folder == null)
            val recent = remember(open) { Recent.read(context) }
            if (recent.isNotEmpty()) MenuLine()
            recent.forEach { path -> MenuItem(shown(Folders.shown(path)), { open = false; onPick(path) }, "history", folder == path) }
            MenuLine()
            MenuItem(t("Choose another folder"), { open = false; pick() }, "folder-open")
        }
    }
}
