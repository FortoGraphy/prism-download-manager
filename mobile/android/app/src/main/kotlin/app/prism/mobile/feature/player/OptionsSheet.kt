package app.prism.mobile.feature.player

import android.content.Context
import android.net.Uri
import android.os.SystemClock
import android.provider.OpenableColumns
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.Chip
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.Slider
import app.prism.mobile.components.Text
import app.prism.mobile.format.Tone
import app.prism.mobile.format.percentSign
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism
import java.io.File
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** What the player can be told, in one sheet with a page for each choice. [at] opens one of them. */
@Composable
internal fun OptionsSheet(at: String?) {
    val player = LocalPlayer
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val state by player.state.collectAsStateWithLifecycle()
    var page by rememberSaveable { mutableStateOf(at.orEmpty()) }
    val close = { nav.close(entry) }
    val s = state
    if (s == null) {
        LaunchedEffect(Unit) { close() }
        return
    }
    val back: (() -> Unit)? = if (page.isNotEmpty() && at == null) ({ page = "" }) else null
    BackHandler(back != null) { page = "" }
    val title = when (page) {
        "quality" -> t("Quality")
        "speed" -> t("Playback speed")
        "captions" -> t("Subtitles")
        "sound" -> t("Audio track")
        "sleep" -> t("Sleep timer")
        "chapters" -> t("Chapters")
        else -> t("Player options")
    }
    SheetBody(title, close, Modifier.testTag("player.sheet"), actions = back?.let { { IconButton("arrow-left", t("Back"), it) } }) {
        when (page) {
            "quality" -> s.qualities.forEachIndexed { i, q -> Option(qualityName(q, s), null, i == s.quality) { player.quality(i); close() } }
            "speed" -> SpeedPage(player, s)
            "captions" -> CaptionPage(player, s)
            "sound" -> s.sounds.forEachIndexed { i, x -> Option(soundName(x, i), null, i == s.sound) { player.sound(i); close() } }
            "sleep" -> SleepPage(player, s, close)
            "chapters" -> {
                val now by rememberPosition(player, s.running, 1000)
                val current = s.chapters.indexOfLast { it.start * 1000L <= now }
                s.chapters.forEachIndexed { i, c -> Option(shown(c.title), clock(c.start * 1000L), i == current) { player.seek(c.start * 1000L); close() } }
            }
            else -> Main(player, s, close) { page = it }
        }
    }
}

@Composable
private fun Main(player: PrismPlayer, s: Playing, close: () -> Unit, open: (String) -> Unit) {
    val nav = LocalNav.current
    val activity = LocalActivity.current
    if (s.qualities.size > 1) Entry("video", t("Quality"), s.qualities.getOrNull(s.quality)?.let { qualityName(it, s) }) { open("quality") }
    if (!s.live) Entry("speed", t("Playback speed"), speedName(s.speed)) { open("speed") }
    if (s.captions.isNotEmpty() || s.file != null && s.hasPicture) Entry("subtitle", t("Subtitles"), s.captions.getOrNull(s.caption)?.label ?: t("Off")) { open("captions") }
    if (s.sounds.size > 1) Entry("sound", t("Audio track"), s.sounds.getOrNull(s.sound)?.let { soundName(it, s.sound) }) { open("sound") }
    if (s.chapters.size > 1) Entry("list", t("Chapters"), null) { open("chapters") }
    Entry("moon", t("Sleep timer"), sleepName(s.sleep)) { open("sleep") }
    // Under a picture that isn't on the full screen the list stands already.
    val listed = nav.top.route.let { it.name == "player" && it["full"] == null }
    if (s.queue.size > 1 && !listed) Entry("queue", t("Queue"), "${s.at + 1} / ${s.queue.size}") { nav.replace(app.prism.mobile.nav.Route("player.queue")) }
    if (!s.live) ListRow(t("Repeat"), Modifier, icon = "repeat", on = s.repeat != Repeat.Off, onToggle = { player.repeat(if (it) Repeat.One else Repeat.Off) })
    ListRow(t("Mute"), Modifier, icon = "sound-off", on = s.muted, onToggle = player::mute)
    if (s.hasPicture && activity?.canPip() == true) ListRow(t("Picture in picture"), Modifier, icon = "picture-in-picture", detail = t("The video goes on in a small window over other apps")) {
        close()
        activity.enterPip(s.ratio ?: (16 / 9f), null)
    }
}

@Composable
private fun Entry(icon: String, name: String, value: String?, onClick: () -> Unit) =
    ListRow(name, Modifier, detail = value, icon = icon, trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) }, onClick = onClick)

@Composable
private fun Option(name: String, detail: String?, on: Boolean, onClick: () -> Unit) =
    ListRow(name, Modifier, detail = detail, selected = on, trailing = { if (on) Icon("check", null, size = 20.dp, tint = Prism.colors.accent) }, onClick = onClick)

@Composable
internal fun qualityName(q: QualityChoice, s: Playing): String = when (q.lines) {
    null -> s.shown?.let { t("Automatic ({quality})", "quality" to it) } ?: t("Automatic")
    0 -> t("Only the sound")
    else -> q.label
}

@Composable
private fun soundName(s: SoundChoice, i: Int): String = s.label.ifEmpty { t("Track {n}", "n" to i + 1) }

@Composable
private fun sleepName(s: Sleep?): String = when (s) {
    null -> t("Off")
    Sleep.EndOfTrack -> t("At the end of this one")
    is Sleep.At -> {
        var left by remember(s) { mutableLongStateOf(s.at - SystemClock.elapsedRealtime()) }
        LaunchedEffect(s) {
            while (true) {
                left = s.at - SystemClock.elapsedRealtime()
                delay(1000)
            }
        }
        t("In {time}", "time" to clock(left))
    }
}

@Composable
private fun SpeedPage(player: PrismPlayer, s: Playing) = Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp)) {
    Text(speedName(s.speed), style = Prism.type.display)
    val name = t("Playback speed")
    Slider(s.speed, 0.25f..4f, player::speed, name, ::speedName, step = 0.05f)
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for (x in PrismPlayer.SPEEDS) Chip(speedName(x), x == s.speed, { player.speed(x) })
    }
}

@Composable
private fun CaptionPage(player: PrismPlayer, s: Playing) {
    val app = LocalApp.current
    val context = LocalContext.current
    val choices by player.prefs.now.collectAsStateWithLifecycle()
    Option(t("Off"), null, s.caption < 0) { player.chooseCaption(-1) }
    s.captions.forEachIndexed { i, c -> Option(shown(c.label), if (c.detail == PrismPlayer.AUTO) t("Made automatically") else c.detail?.let(::shown), i == s.caption) { player.chooseCaption(i) } }
    if (s.file != null) {
        // The one who picks a file sees only its name; what's in it, the core reads.
        val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null) app.scope.launch {
                val copied = copySubtitles(context.applicationContext, uri)
                if (copied == null) app.messages.toast(t("This file with subtitles can't be read."), "status-error", Tone.Danger)
                else player.addCaption(copied.path, copied.name)
            }
        }
        ListRow(t("Choose a file…"), Modifier, icon = "folder-open", onClick = { runCatching { pick.launch(arrayOf("*/*")) } })
    }
    Column(Modifier.padding(horizontal = 20.dp, vertical = 12.dp), Arrangement.spacedBy(10.dp)) {
        Text(t("Text size"), style = Prism.type.smallStrong, color = Prism.colors.text2)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (x in PlayerPrefs.SIZES) Chip(percentSign(x), x == choices.captionSize, { player.prefs.change { copy(captionSize = x) } })
        }
    }
}

/** Subtitles picked anywhere on the phone are copied to where the core can read them. */
private suspend fun copySubtitles(context: Context, uri: Uri): File? = withContext(Dispatchers.IO) {
    try {
        val name = context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null }
            ?.substringAfterLast('/')?.takeIf { it.isNotBlank() && it != ".." && it != "." }?.take(120) ?: "subtitles.srt"
        val folder = File(context.cacheDir, "subtitles").apply { mkdirs() }
        // The last few are enough.
        folder.listFiles()?.sortedByDescending { it.lastModified() }?.drop(4)?.forEach { it.delete() }
        val to = File(folder, name)
        context.contentResolver.openInputStream(uri)?.use { from ->
            to.outputStream().use { out ->
                val buffer = ByteArray(64 * 1024)
                var total = 0
                while (true) {
                    val n = from.read(buffer)
                    if (n < 0) break
                    total += n
                    // No subtitles are this long: the user tapped another file.
                    if (total > 12 shl 20) throw IOException("too long")
                    out.write(buffer, 0, n)
                }
            }
        } ?: return@withContext null
        to
    } catch (_: IOException) {
        null
    } catch (_: RuntimeException) {
        // The app that has the file refused or broke.
        null
    }
}

@Composable
private fun SleepPage(player: PrismPlayer, s: Playing, close: () -> Unit) {
    Option(t("Off"), null, s.sleep == null) { player.sleep(null); close() }
    if (s.sleep is Sleep.At) Option(sleepName(s.sleep), null, true) { close() }
    if (!s.live) Option(t("At the end of this one"), null, s.sleep == Sleep.EndOfTrack) { player.sleepAfterTrack(); close() }
    for (m in listOf(5, 10, 15, 30, 45, 60, 90)) Option(t("{count} minutes", "count" to m), null, false) { player.sleep(m); close() }
}

/** What is played next; it can be changed here. */
@Composable
internal fun QueueSheet() {
    val player = LocalPlayer
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val state by player.state.collectAsStateWithLifecycle()
    val s = state
    if (s == null) {
        LaunchedEffect(Unit) { nav.close(entry) }
        return
    }
    val list = rememberLazyListState(maxOf(0, s.at - 1))
    SheetBody(t("Queue"), { nav.close(entry) }, scroll = false, actions = {
        IconButton("shuffle", t("Shuffle"), { player.shuffle(!s.shuffled) }, selected = s.shuffled, tint = if (s.shuffled) Prism.colors.accent else Prism.colors.text2)
        IconButton(if (s.repeat == Repeat.One) "repeat-one" else "repeat", repeatName(s.repeat), { player.repeat(Repeat.entries[(s.repeat.ordinal + 1) % 3]) }, selected = s.repeat != Repeat.Off, tint = if (s.repeat != Repeat.Off) Prism.colors.accent else Prism.colors.text2)
    }) {
        LazyColumn(Modifier.fillMaxWidth(), list) {
            itemsIndexed(s.queue, key = { i, x -> if (s.queue.size > 2000) i else "$i:${x.id}" }) { i, track ->
                QueueRow(track, i == s.at, { player.jump(i) }) {
                    if (i != s.at) IconButton("close", t("Remove from queue"), { player.remove(i) }, iconSize = 18.dp)
                }
            }
        }
    }
}
