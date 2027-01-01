package app.prism.mobile.feature.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Card
import app.prism.mobile.components.Divider
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.MenuItem
import app.prism.mobile.components.Page
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.ValueMenu
import app.prism.mobile.components.press
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.core.Folders
import app.prism.mobile.core.ffi.Category
import app.prism.mobile.feature.downloads.rememberFolderPicker
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii

internal const val CATEGORY = "category"

private val ICON_NAMES = mapOf(
    "custom-folder" to tk("Folder"), "video" to tk("Video"), "music" to tk("Music"), "images" to tk("Images"), "documents" to tk("Documents"), "file-pdf" to tk("PDF"),
    "compressed" to tk("Compressed"), "programs" to tk("Programs"), "file-exe" to tk("Installer"), "disk-image" to tk("Disc image"), "file-code" to tk("Code"), "file-font" to tk("Font"),
    "torrent" to tk("Torrent"), "model" to tk("AI model"), "subtitle" to tk("Subtitles"), "hard-drive" to tk("Drive"), "globe" to tk("Web"), "star" to tk("Star"), "tag" to tk("Tag"), "other" to tk("Other"),
)

/** The categories: what belongs to each and where it is saved. */
@Composable
internal fun CategoriesScreen() {
    val app = LocalApp.current
    val nav = LocalNav.current
    val every by app.store.categories.collectAsStateWithLifecycle()
    val all = every.filter { app.later.pending != "category." + it.id }
    Page(t("Categories"), Modifier.testTag("categories"), actions = { IconButton("plus", t("New category"), { nav.open(CATEGORY) }, Modifier.testTag("category.add"), filled = true, size = 44.dp) }) {
        Text(t("Prism sorts downloads by the file's type. Each category can have its own folder."), Modifier.padding(horizontal = 20.dp, vertical = 4.dp), style = Prism.type.small, color = Prism.colors.text3)
        if (all.isEmpty()) NotReady() else Card(Modifier.padding(horizontal = EDGE, vertical = 8.dp)) {
            all.forEachIndexed { i, c ->
                if (i > 0) Divider(52.dp)
                val folder = c.saveDir?.takeIf { it.isNotEmpty() }
                ListRow(
                    displayName(c.name), Modifier.testTag("category.${c.id}"),
                    detail = listOfNotNull(c.extensions.takeIf { it.isNotEmpty() }?.let { listOfFew(it) }, folder?.let(Folders::shown)).joinToString("\n").ifEmpty { if (c.id == "other") t("Everything that doesn't belong elsewhere") else t("No file types") },
                    icon = categoryIcon(c), iconTint = Prism.colors.tint(categoryTint(c)), trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) },
                ) { nav.open(CATEGORY, "id" to c.id) }
            }
        }
    }
}

/** A category's name, icon, types and folder. Without an [id] a new one. */
@Composable
internal fun CategorySheet(id: String?) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val all by app.store.categories.collectAsStateWithLifecycle()
    val c = all.firstOrNull { it.id == id }
    if (all.isEmpty() || id != null && c == null) {
        SheetBody(t("Category"), { nav.close(entry) }) { SkeletonRows(4) }
        return
    }
    val doing = rememberDoing()
    // A built-in one is saved with its English name, so it goes on being translated.
    val given = c?.let { displayName(it.name) }.orEmpty()
    var name by rememberSaveable { mutableStateOf(given) }
    var icon by rememberSaveable { mutableStateOf(c?.let(::categoryIcon) ?: "custom-folder") }
    var types by rememberSaveable { mutableStateOf(ArrayList(c?.extensions.orEmpty())) }
    var draft by rememberSaveable { mutableStateOf("") }
    var folder by rememberSaveable { mutableStateOf(c?.saveDir.orEmpty()) }
    fun typed() = tagsOf("capture.extensions", draft, false).filter { it !in types }.distinct()
    fun add() {
        types = ArrayList(types + typed())
        draft = ""
    }
    fun save() {
        if (name.isBlank()) return
        val fresh = Category(
            c?.id.orEmpty(), if (c != null && name.trim() == given) c.name else name.trim(),
            // An own icon only when one was picked: the others keep the one that belongs to them.
            if (c != null && icon == categoryIcon(c)) c.icon else icon,
            types + typed(), folder.ifEmpty { null }, c?.builtin == true, c?.position ?: 0,
        )
        doing.run {
            app.core.call { it.saveCategory(fresh) }
            nav.close(entry)
        }
    }
    SheetBody(
        if (c == null) t("New category") else given, { nav.close(entry) },
        actions = if (c == null || c.builtin) null else ({ IconButton("delete", t("Delete category"), {
            nav.close(entry)
            // Its downloads move to "Other" and files stay where they are: nothing to ask about.
            app.later.run("category." + c.id, t("Deleted: {name}", "name" to given)) { app.core.told { it.deleteCategory(c.id) } }
        }, Modifier.testTag("category.delete")) }),
        footer = {
            doing.problem?.let { ErrorLine(it.plainAgain()) { save() } }
            PrismButton(t("Save"), { save() }, Modifier.fillMaxWidth().testTag("category.save"), enabled = name.isNotBlank(), busy = doing.busy)
        },
    ) {
        TextField(name, { name = it }, Modifier.padding(horizontal = 20.dp, vertical = 6.dp).testTag("category.name"), label = t("Name"), error = if (c != null && name.isBlank()) t("Give it a name.") else null)
        Head(t("Icon"))
        FlowRow(Modifier.padding(horizontal = EDGE), Arrangement.spacedBy(4.dp), Arrangement.spacedBy(4.dp)) {
            for (i in CATEGORY_ICONS) {
                val on = i == icon
                val say = t(ICON_NAMES.getValue(i))
                val colours = Prism.colors
                Box(
                    Modifier.size(48.dp).press(Radii.control, role = Role.RadioButton) { icon = i }.background(if (on) colours.accentSoft else colours.control, Radii.control)
                        .border(1.dp, if (on) colours.accentBorder else Color.Transparent, Radii.control).semantics { contentDescription = say; selected = on },
                    Alignment.Center,
                ) { Icon(i, null, size = 22.dp, tint = if (on) colours.accent else colours.text2) }
            }
        }
        Head(t("File types"))
        if (types.isNotEmpty()) Tags(types) { i -> types = ArrayList(types).also { it.removeAt(i) } }
        Row(Modifier.padding(horizontal = 20.dp, vertical = 6.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
            TextField(draft, { draft = it }, Modifier.weight(1f).testTag("category.types"), hint = "epub, mobi", onAction = { add() })
            PrismButton(t("Add"), { add() }, kind = ButtonKind.Secondary, enabled = draft.isNotBlank())
        }
        Head(t("Folder"))
        FolderOf(name.trim().let { if (c != null && it == given) c.name else it }, c?.id == "other", folder) { folder = it }
    }
}

@Composable
internal fun Head(text: String) = Text(text, Modifier.padding(start = 20.dp, end = 20.dp, top = 14.dp, bottom = 8.dp), style = Prism.type.smallStrong, color = Prism.colors.text2)

@Composable
private fun FolderOf(name: String, other: Boolean, now: String, onPick: (String) -> Unit) {
    val values = rememberValues()
    val pick = rememberFolderPicker(onPick)
    var open by remember { mutableStateOf(false) }
    // Without its own folder it is one with its name in the main folder, when that is on.
    val base = values?.text("downloads.defaultDir").orEmpty()
    val usual = if (base.isEmpty()) t("Default") else Folders.shown(if (values?.flag("downloads.useCategoryFolders") == true && name.isNotEmpty() && !other) "$base/$name" else base)
    Box {
        ListRow(
            if (now.isEmpty()) t("Default folder") else t("Own folder"), detail = if (now.isEmpty()) usual else Folders.shown(now), icon = "folder",
            trailing = { Icon("chevrons-up-down", null, size = 16.dp, tint = Prism.colors.text3) },
        ) { open = true }
        ValueMenu(open, { open = false }) {
            MenuItem(t("Default folder"), { open = false; onPick("") }, "folder", now.isEmpty())
            if (now.isNotEmpty()) MenuItem(Folders.shown(now), { open = false }, "folder", true)
            MenuItem(t("Choose another folder"), { open = false; pick() }, "folder-open")
        }
    }
}
