package app.prism.mobile.gallery

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import app.prism.mobile.components.*
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Hold
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.ffi.Theme
import app.prism.mobile.format.formatSpeed
import app.prism.mobile.format.statusView
import app.prism.mobile.hero.Beam
import app.prism.mobile.hero.BeamRow
import app.prism.mobile.hero.HeroSpeed
import app.prism.mobile.hero.PrismHero
import app.prism.mobile.icons.Icon
import app.prism.mobile.icons.PrismIcons
import app.prism.mobile.theme.ACCENTS
import app.prism.mobile.theme.Look
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.PrismTheme

private class Fake(val name: String, val percent: String, val bytes: String, val pace: String, val fraction: Float, val speed: Long)

private val FAKES = listOf(
    Fake("Cosmos Laundromat (4K).webm", "20 %", "697 MB z 3,4 GB", "14,2 MB/s, 3 min", 0.2f, 14_900_000),
    Fake("Letní playlist.zip", "42 %", "261 MB z 612 MB", "5,3 MB/s, 1 min", 0.42f, 5_600_000),
    Fake("skripta-anatomie.pdf", "57 %", "108 MB z 190 MB", "3,8 MB/s, 22 s", 0.57f, 3_900_000),
    Fake("ubuntu-26.10-desktop-amd64.iso", "", "1,2 GB", "890 KB/s", -1f, 890_000),
)

@Composable
fun HeroSample(count: Int) {
    val beams = remember(count) { FAKES.take(count).mapIndexed { i, f -> Beam(f.name, i).apply { fraction = f.fraction; speed = f.speed; flowing = true } } }
    PrismHero(
        beams, speed = { HeroSpeed(FAKES.take(count).sumOf { it.speed }, if (count == 0) "Wi-Fi" else "$count stahování · Wi-Fi", title = if (count == 0) "Připraveno" else null) },
    ) { i -> FAKES[i].run { BeamRow(name, listOf(percent, pace).filter { it.isNotEmpty() }.joinToString(" · "), "pause", "Pozastavit", {}, {}) } }
}

@Composable
fun Gallery(part: String, beams: Int) {
    val c = Prism.colors
    Box(Modifier.fillMaxSize().ambient(c.canvas, c.ambient1, c.ambient2)) {
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).systemBarsPadding().padding(vertical = 12.dp), Arrangement.spacedBy(14.dp)) {
            when (part) {
                "controls" -> Controls()
                "rows" -> Rows()
                "icons" -> FlowRow(Modifier.padding(16.dp), Arrangement.spacedBy(12.dp), Arrangement.spacedBy(12.dp)) {
                    for (name in PrismIcons.names.sorted()) Icon(name, name, size = 24.dp)
                }
                else -> {
                    HeroSample(beams)
                    SectionHeader("Pozastavené")
                    ListRow("zaznam-prednasky-05.mp4", detail = "Pozastaveno · 538 MB z 840 MB", leading = { Thumbnail(null, "file-video", "type-video") }, trailing = { IconButton("resume", "Pokračovat", {}) })
                }
            }
        }
    }
}

@Composable
private fun Controls() {
    var on by remember { mutableStateOf(true) }
    var at by remember { mutableFloatStateOf(40f) }
    var text by remember { mutableStateOf("") }
    var seg by remember { mutableStateOf(Theme.DARK) }
    var menu by remember { mutableStateOf(false) }
    var dialog by remember { mutableStateOf(false) }
    Column(Modifier.padding(horizontal = 16.dp), Arrangement.spacedBy(12.dp)) {
        PrismButton("Stáhnout 1080p", {}, Modifier.fillMaxWidth(), icon = "download")
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            PrismButton("Později", {}, kind = ButtonKind.Secondary)
            PrismButton("Smazat", { dialog = true }, kind = ButtonKind.Danger, icon = "delete")
            PrismButton("Další", {}, kind = ButtonKind.Ghost)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
            PrismButton("Pracuje", {}, busy = true, small = true)
            PrismButton("Nejde", {}, enabled = false, small = true)
            Box {
                IconButton("more-vertical", "Nabídka", { menu = true }, filled = true, size = 44.dp)
                Menu(menu, { menu = false }) {
                    MenuItem("Kopírovat odkaz", { menu = false }, "link")
                    MenuItem("Řadit podle názvu", { menu = false }, selected = true)
                    MenuLine()
                    MenuItem("Odstranit", { menu = false }, "delete", danger = true)
                }
            }
            IconButton("pin", "Připnout", {}, selected = true, size = 44.dp)
        }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Chip("Vše", true, {}, count = 12)
            Chip("Stahuje se", false, {}, count = 3)
            Chip("Video", false, {}, icon = "video", onRemove = {})
        }
        SegmentedControl(listOf(Theme.SYSTEM to "Systém", Theme.DARK to "Tmavý", Theme.LIGHT to "Světlý"), seg, { seg = it })
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Jen přes Wi-Fi", Modifier.weight(1f))
            Switch(on, { on = it }, label = "Jen přes Wi-Fi")
            Switch(false, {}, label = "Vypnuto")
        }
        Slider(at, 0f..100f, { at = it }, "Limit", { formatSpeed((it * 1_000_000).toLong()) }, step = 5f)
        TextField(text, { text = it }, label = "Odkaz", hint = "https://…", icon = "link")
        TextField("ne", {}, label = "Heslo", password = true, error = "Tohle heslo neplatí.")
        SearchField("cosmos", {}, "Hledat")
        ProgressBeam(0.42f, Prism.colors.ray(1))
        ProgressBeam(null, Prism.colors.ray(2))
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) { for (i in 0..3) Box(Modifier.weight(1f)) { ProgressBeam(0.2f + i * 0.2f, Prism.colors.ray(i)) } }
        Text(ACCENTS.joinToString(), style = Prism.type.mono, color = Prism.colors.text3)
    }
    if (dialog) ConfirmDialog("Odstranit 3 soubory?", "Odstranit", {}, { dialog = false }, "Soubory se smažou z telefonu natrvalo.", danger = true)
}

@Composable
private fun Rows() {
    Card(Modifier.padding(horizontal = 16.dp)) {
        var on by remember { mutableStateOf(true) }
        ListRow("Stahovat jen přes Wi-Fi", detail = "Mobilní data nechat na jindy", icon = "wifi", on = on, onToggle = { on = it })
        Divider()
        ListRow("Složka pro stahování", detail = "/storage/emulated/0/Download/Prism", icon = "folder", onClick = {}, trailing = { Icon("chevron-right", null, tint = Prism.colors.text3) })
        Divider()
        ListRow("Vymazat historii", icon = "delete", danger = true, onClick = {})
    }
    Column(Modifier.padding(horizontal = 20.dp), Arrangement.spacedBy(8.dp)) {
        for (s in Status.entries) StatusLabel(statusView(s))
        for (h in Hold.entries) StatusLabel(statusView(Status.QUEUED, h))
    }
    ErrorLine(Problem(Problem.plain("Something went wrong. Try it again."), Fix.RETRY), Modifier.padding(horizontal = 16.dp)) {}
    ListRow("Cosmos Laundromat", detail = "Dokončeno · 157 MB", leading = { Thumbnail(null, "file-video", "type-video", width = 96.dp, height = 56.dp, badge = "12:10") }, onClick = {})
    ListRow("Letní playlist.zip", detail = "Dokončeno · 612 MB", leading = { Thumbnail(null, "file-archive", "type-archive") }, selected = true, onClick = {})
    EmptyState("folder", "Zatím žádné soubory", detail = "Co stáhnete, najdete ve složce Download/Prism.", action = "Přidat stahování", onAction = {})
    SkeletonRows(2)
}

@Preview(widthDp = 390, heightDp = 640)
@Composable
private fun HeroDark() = PrismTheme(Look(theme = Theme.DARK)) { Gallery("hero", 3) }

@Preview(widthDp = 390, heightDp = 640)
@Composable
private fun HeroLight() = PrismTheme(Look(theme = Theme.LIGHT)) { Gallery("hero", 3) }
