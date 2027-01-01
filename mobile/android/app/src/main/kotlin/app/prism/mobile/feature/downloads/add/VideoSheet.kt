package app.prism.mobile.feature.downloads

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Chip
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.ProgressBeam
import app.prism.mobile.components.SegmentedControl
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.Slider
import app.prism.mobile.components.Text
import app.prism.mobile.components.Thumbnail
import app.prism.mobile.components.fadeTop
import app.prism.mobile.components.fixable
import app.prism.mobile.components.orOffline
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.components.rememberFix
import app.prism.mobile.components.scrolled
import app.prism.mobile.core.Problem
import app.prism.mobile.core.Via
import app.prism.mobile.core.ffi.AppSettings
import app.prism.mobile.core.ffi.CaptureAnswer
import app.prism.mobile.core.ffi.Conflict
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.Quality
import app.prism.mobile.core.ffi.Start
import app.prism.mobile.core.ffi.SubtitleOffer
import app.prism.mobile.core.ffi.VideoAnswer
import app.prism.mobile.core.ffi.VideoOffer
import app.prism.mobile.core.ffi.WebSession
import app.prism.mobile.core.label
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.formatClock
import app.prism.mobile.format.shown
import app.prism.mobile.format.title
import app.prism.mobile.i18n.I18n
import app.prism.mobile.i18n.phoneLanguages
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism
import java.util.Locale
import kotlinx.coroutines.flow.drop
import org.json.JSONObject

/** The first few of what the video has and one for the sound alone; all of them on request. */
internal fun shownQualities(all: List<Quality>, picked: String?, whole: Boolean): List<Quality> {
    val videos = all.filter { !it.audio }
    val at = videos.indexOfFirst { it.id == picked }.coerceAtLeast(0)
    val rows = if (whole || videos.size <= 5) videos else videos.take(maxOf(4, minOf(at + 1, 7)))
    val sound = all.firstOrNull { it.audio && it.id == picked } ?: all.firstOrNull { it.audioFormat == "m4a" } ?: all.firstOrNull { it.audio }
    return rows + listOfNotNull(sound)
}

/** All subtitles that people made; of the machine's only the original and the user's own language. */
internal fun shownSubtitles(all: List<SubtitleOffer>, own: List<String>): List<SubtitleOffer> {
    val seen = HashSet<String>()
    val good = all.filter { !it.auto } + all.filter { s -> s.auto && (s.lang.endsWith("-orig") || own.any { it == s.lang.lowercase() }) }
    return good.filter { seen.add(it.lang.removeSuffix("-orig")) }
}

/** Those of the app and of the phone, as sites name them, and English. */
internal fun ownLanguages(vararg codes: String): List<String> =
    (codes.toList() + "en").flatMap { if (it == "zh") listOf("zh", "zh-hans", "zh-cn") else if (it == "in") listOf("id") else listOf(it) }.distinct()

private fun languageName(code: String): String {
    val base = code.removeSuffix("-orig")
    val here = I18n.locale
    return Locale.forLanguageTag(base).getDisplayName(here).ifEmpty { base }.replaceFirstChar { it.titlecase(here) }
}

/** What the user picked of a video or a playlist. */
internal class Choices(offer: VideoOffer?, height: Int, ownFolder: Boolean) {
    /** `Quality.id`; for a playlist a height, "0" (the best) or "audio". */
    var quality by mutableStateOf(if (offer == null) null else if (offer.playlist.isNotEmpty()) height.toString() else offer.preferred ?: offer.qualities.firstOrNull()?.id)
    var container by mutableStateOf<String?>(null)
    var language by mutableStateOf<String?>(null)
    var subtitles by mutableStateOf(emptySet<String>())
    var embed by mutableStateOf(true)
    var from by mutableFloatStateOf(0f)
    var to by mutableFloatStateOf(offer?.duration?.toFloat() ?: 0f)
    var picked by mutableStateOf(offer?.playlist.orEmpty().map { it.index }.toSet())
    var oneAtATime by mutableStateOf(false)
    var ownFolder by mutableStateOf(ownFolder)
    var folder by mutableStateOf<String?>(null)
    var wifi by mutableStateOf(false)
}

private fun Choices.part(o: VideoOffer?): Pair<Double, Double>? {
    val d = o?.duration ?: return null
    return if (d > 0 && (from > 0.5f || to < d - 0.5)) from.toDouble() to to.toDouble() else null
}

/** Bytes, when known. A part takes its share. */
private fun Choices.size(q: Quality, o: VideoOffer): ULong? {
    val s = q.size ?: return null
    val p = part(o) ?: return s
    return (s.toDouble() * (p.second - p.first).coerceAtLeast(0.0) / (o.duration ?: 1.0)).toULong()
}

internal fun Choices.answer(url: String, o: VideoOffer?, start: Start, replaces: String? = null, session: WebSession? = null): VideoAnswer {
    val many = o != null && o.playlist.isNotEmpty()
    val q = o?.qualities?.firstOrNull { it.id == quality }
    val audio = if (many) quality == "audio" else q?.audio == true
    val part = part(o)
    val subs = !many && part == null && !audio && subtitles.isNotEmpty()
    // The core takes the language of the sound with the quality.
    val json = q?.let { one -> language?.let { runCatching { JSONObject(one.json).put("audioLang", it).toString() }.getOrNull() } ?: one.json }
    return VideoAnswer(
        pageUrl = url, title = o?.title, thumbnail = o?.thumbnail, duration = o?.duration, quality = json, height = if (many) quality?.toUIntOrNull() else null, audio = many && audio,
        audioFormat = null, container = if (audio) null else container, embedSubtitles = if (subs) embed else null, writeSubtitles = if (subs) !embed else null,
        autoSubtitles = if (subs) o?.subtitles.orEmpty().any { it.auto && it.lang in subtitles } else null, subtitleLangs = if (subs) subtitles.sorted() else emptyList(),
        partStart = part?.first, partEnd = part?.second, fileName = null, saveDir = folder, conflict = null, playlist = o?.playlist.orEmpty().filter { it.index in picked },
        oneAtATime = many && oneAtATime, playlistFolder = if (many) ownFolder else null, start = start, wifiOnly = if (wifi) true else null, session = session, replaces = replaces,
    )
}

/**
 * "Download video": the prism whose rays are the qualities, or the videos of a playlist.
 *
 * @param replaces The download whose place the new one takes ("Change quality"). Until the core has
 * the new one, nothing happens to it; [onAdded] says that it has.
 * @param session What the page is signed in with in Prism Browser.
 */
@Composable
internal fun VideoSheet(url: String, onClose: () -> Unit, title: String? = null, replaces: String? = null, session: WebSession? = null, onAdded: () -> Unit = {}) {
    val app = LocalApp.current
    val nav = LocalNav.current
    var offer by remember(url) { mutableStateOf<VideoOffer?>(null) }
    var problem by remember(url) { mutableStateOf<Problem?>(null) }
    var turn by remember { mutableIntStateOf(0) }
    val settings by app.store.settings.collectAsStateWithLifecycle()
    val c = remember(offer) { Choices(offer, settings?.preferredHeight?.toInt() ?: 1080, settings?.at("video", "playlistFolder") as? Boolean ?: true) }
    LaunchedEffect(url, turn) {
        problem = null
        try {
            offer = app.core.call { it.videoOpen(url, session) }
        } catch (e: Exception) {
            problem = Problem.of(e)
        }
    }
    val doing = rememberDoing()
    val added = rememberAdded(onClose)
    val o = offer
    val many = o != null && o.playlist.isNotEmpty()
    val stopped = when {
        o == null -> null
        o.drm -> t("This video is protected and can't be downloaded.")
        o.live -> t("This is a live stream. It can be downloaded once it is over and stays on the page.")
        !many && o.qualities.isEmpty() -> t("The page has no video Prism could download.")
        else -> null
    }
    var at by remember(url) { mutableStateOf<Start>(Start.Now) }
    val start = { s: Start, how: How ->
        doing.run {
            app.asks.storage()
            if (how == How.Wifi) c.wifi = true
            val new = app.core.call { it.videoAdd(c.answer(url, o, s, replaces, session).copy(overMobile = how == How.Mobile)) }
            onAdded()
            added(new)
        }
    }
    // Which videos of a list are wanted isn't known before it is read.
    val blind = "list=" !in url || "v=" in url
    val chosen = o?.qualities?.firstOrNull { it.id == c.quality }
    val size = if (o != null && chosen != null) c.size(chosen, o) else null
    val over = rememberOver(size, wifiOnly = c.wifi)
    val browse = { nav.replace(Route("browser", "url" to url)) }
    var more by remember(url) { mutableStateOf(false) }
    var whole by remember(url) { mutableStateOf(false) }
    // As in the sheet of a file: without a connection the link can be kept, and it is read when that is back.
    val via by app.monitors.via.collectAsStateWithLifecycle()
    val offline = problem != null && via == Via.None && blind && replaces == null
    val back = remember(url) { Back() }
    LaunchedEffect(via, problem != null) { if (back.reads(via != Via.None, problem != null)) turn++ }
    SheetBody(title ?: if (many) t("Download playlist") else t("Download video"), onClose, scroll = !many, footer = if (stopped != null || problem != null && !offline) null else {
        {
            if (offline) StartButtons(t("Download when connected"), doing.busy, true, at, onStart = start)
            else StartButtons(
                if (many) t("Download {count} videos", "count" to c.picked.size) else size?.let { t("Download {size}", "size" to formatBytes(it)) } ?: t("Download"),
                doing.busy, if (o == null) blind else !many || c.picked.isNotEmpty(), at, over, start,
            )
        }
    }) {
        val head: @Composable () -> Unit = {
            if (o == null) Subject(if (problem == null) t("Reading the page…") else t("Video"), shown(url), "video", "type-video", wide = true)
            else Subject(shown(o.title), listOfNotNull(o.author?.let(::shown), if (many) t("{count} videos", "count" to o.playlist.size) else null).joinToString(" · "), "video", "type-video", o.thumbnail, o.duration?.let { formatClock(it) }, wide = true)
            doing.problem?.let { ErrorLine(it.fixable(null), Modifier.padding(horizontal = 20.dp, vertical = 8.dp), rememberFix(url = url) { start(at, How.Plain) }) }
        }
        if (o != null && many && stopped == null) return@SheetBody Playlist(c, o, over, at, { at = it }, head)
        head()
        val wrong = problem
        when {
            stopped != null -> ListRow(stopped, icon = "warning", iconTint = Prism.colors.warning, titleLines = 4)
            o != null -> {
                val rows = shownQualities(o.qualities, c.quality, whole)
                QualityPrism(t("Which quality?"), rows.map { q ->
                    // "1080p60 · HDR · AV1": the resolution is the name, the rest says more.
                    val parts = q.label.split(" · ")
                    QualityRow(
                        q.id, if (q.audio) t("Audio only") else parts[0],
                        listOfNotNull(if (q.audio) q.audioFormat?.uppercase() else q.subLabel.substringBefore(" · ").ifEmpty { null }, if (q.audio) null else parts.drop(1).joinToString(" · ").ifEmpty { null }).joinToString(" · "),
                        c.size(q, o)?.let { t("about {size}", "size" to formatBytes(it)) }.orEmpty(),
                    )
                }, c.quality, Modifier.padding(start = 8.dp, end = 20.dp)) { c.quality = it }
                val hidden = o.qualities.count { !it.audio } - rows.count { !it.audio }
                if (hidden > 0) PrismButton(t("{count} more qualities", "count" to hidden), { whole = true }, Modifier.padding(start = 52.dp), ButtonKind.Ghost, small = true)
                OverLine(over)
                SpaceLine(size)
                Fold(t("More options"), more, { more = it }, Modifier.testTag("add.more"))
                if (more) Options(c, o, chosen?.audio == true, settings, at, { at = it }, added)
            }
            wrong != null -> Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(10.dp)) {
                ErrorLine(wrong.fixable(null).orOffline(), onFix = rememberFix(url = url) { turn++ })
                if (wrong.fix != Fix.OPEN_BROWSER) PrismButton(t("Open the page"), browse, kind = ButtonKind.Secondary, icon = "globe", small = true)
            }
            else -> Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(10.dp)) {
                ProgressBeam(null, Prism.colors.accent)
                if (blind) Text(t("You can start right away. Prism then picks the quality from Settings."), style = Prism.type.small, color = Prism.colors.text2)
            }
        }
    }
}

@Composable
private fun Options(c: Choices, o: VideoOffer, audio: Boolean, settings: AppSettings?, at: Start, onAt: (Start) -> Unit, added: (List<Item>) -> Unit) {
    val app = LocalApp.current
    Choice(t("Format")) {
        Chips {
            if (audio) o.qualities.filter { it.audio }.forEach { q -> Chip(q.audioFormat?.uppercase() ?: q.label, c.quality == q.id, { c.quality = q.id }) }
            else {
                val now = c.container ?: settings?.at("video", "container") as? String ?: "mp4"
                listOf("mp4" to "MP4", "mkv" to "MKV", "webm" to "WebM").forEach { (id, name) -> Chip(name, now == id, { c.container = id }) }
            }
        }
    }
    if (o.audioLanguages.size > 1) Choice(t("Audio language")) {
        Chips { o.audioLanguages.forEachIndexed { i, l -> Chip(if (i == 0) "${languageName(l)} (${t("original")})" else languageName(l), (c.language ?: o.audioLanguages[0]) == l, { c.language = if (i == 0) null else l }) } }
    }
    val d = o.duration?.toFloat() ?: 0f
    if (d > 5f) Choice(t("Part of the video")) {
        Ends(t("From"), c.from, d) { c.from = it.coerceAtMost(c.to - 1f).coerceAtLeast(0f) }
        Ends(t("To"), c.to, d) { c.to = it.coerceAtLeast(c.from + 1f).coerceAtMost(d) }
        if (c.part(o) != null) Text(t("A part is saved without subtitles, chapters and SponsorBlock — they follow the whole video’s timing."), style = Prism.type.small, color = Prism.colors.text2)
    }
    if (!audio && c.part(o) == null) {
        val phone = phoneLanguages(LocalApp.current)[0].language
        val all = remember(o) { shownSubtitles(o.subtitles, ownLanguages(I18n.language, phone)) }
        Choice(t("Subtitles")) {
            if (all.isEmpty()) Text(t("This video has no subtitles."), style = Prism.type.body, color = Prism.colors.text2)
            else Chips { all.forEach { s -> Chip(if (s.auto) "${languageName(s.lang)} (${t("automatic")})" else languageName(s.lang), s.lang in c.subtitles, { c.subtitles = if (s.lang in c.subtitles) c.subtitles - s.lang else c.subtitles + s.lang }) } }
            if (c.subtitles.isNotEmpty()) {
                SegmentedControl(listOf(true to t("Into the video"), false to t("As files")), c.embed, { c.embed = it })
                val alone = all.filter { it.lang in c.subtitles && it.url != null && it.ext in setOf("srt", "vtt", "ass", "ttml") }
                if (alone.isNotEmpty()) {
                    val doing = rememberDoing()
                    PrismButton(t("Only the subtitles"), {
                        doing.run {
                            app.asks.storage()
                            added(alone.map { s ->
                                app.core.call { core ->
                                    val file = core.captureOpen(s.url!!, null)
                                    core.captureConfirm(CaptureAnswer(file.id, "${o.title}.${s.lang.removeSuffix("-orig")}.${s.ext}", c.folder, null, null, Start.Now, null, null, false, Conflict.RENAME, null, null))
                                }
                            })
                        }
                    }, kind = ButtonKind.Secondary, icon = "subtitle", small = true, busy = doing.busy)
                    doing.problem?.let { ErrorLine(it.copy(fix = Fix.NONE)) }
                }
            }
        }
    }
    FolderRow(c.folder, null, { c.folder = it })
    WhenRow(at, onAt)
    ListRow(t("Wi-Fi only"), icon = "wifi", on = c.wifi, onToggle = { c.wifi = it })
}

@Composable
private fun Ends(label: String, value: Float, whole: Float, onChange: (Float) -> Unit) = Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
    Text(label, Modifier.width(30.dp), style = Prism.type.small, color = Prism.colors.text2)
    Slider(value, 0f..whole, onChange, label, { formatClock(it.toDouble()) }, Modifier.weight(1f), 1f)
    Text(formatClock(value.toDouble()).ifEmpty { "0:00" }, Modifier.widthIn(min = 48.dp), style = Prism.type.small, align = TextAlign.End)
}

/** The videos of a playlist and one quality for all of them. */
@Composable
private fun Playlist(c: Choices, o: VideoOffer, over: Over, at: Start, onAt: (Start) -> Unit, head: @Composable () -> Unit) {
    var more by remember(o) { mutableStateOf(false) }
    val lines = rememberLazyListState()
    LazyColumn(Modifier.fillMaxWidth().fadeTop { lines.scrolled() }, lines) {
        item("head") { head() }
        item("over") { OverLine(over) }
        item("quality") {
            Choice(t("Quality for all")) {
                Chips {
                    listOf("0" to t("Best available"), "2160" to "4K", "1440" to "1440p", "1080" to "1080p", "720" to "720p", "480" to "480p", "audio" to t("Audio only")).forEach { (id, name) -> Chip(name, c.quality == id, { c.quality = id }) }
                }
                if (c.quality != "0" && c.quality != "audio") Text(t("A video that doesn't have it comes in the closest lower one."), style = Prism.type.small, color = Prism.colors.text2)
            }
        }
        item("more") { Fold(t("More options"), more, { more = it }, Modifier.testTag("add.more")) }
        if (more) {
            item("own") { ListRow(t("Own folder"), detail = shown(o.title), icon = "folder", on = c.ownFolder, onToggle = { c.ownFolder = it }) }
            item("one") { ListRow(t("One at a time"), icon = "queue", on = c.oneAtATime, onToggle = { c.oneAtATime = it }) }
            item("where") { FolderRow(c.folder, null, { c.folder = it }) }
            item("when") { WhenRow(at, onAt) }
            item("wifi") { ListRow(t("Wi-Fi only"), icon = "wifi", on = c.wifi, onToggle = { c.wifi = it }) }
        }
        item("picked") { PickedLine(c.picked.size, o.playlist.size, null) { c.picked = if (c.picked.size == o.playlist.size) emptySet() else o.playlist.map { it.index }.toSet() } }
        items(o.playlist, { it.index.toInt() }) { v ->
            PickRow(v.index in c.picked, shown(v.title ?: v.url), listOfNotNull("${v.index}", v.duration?.let { formatClock(it).ifEmpty { null } }).joinToString(" · "), { Thumbnail(v.thumbnail, "video", "type-video", width = 72.dp, height = 40.dp) }) {
                c.picked = if (v.index in c.picked) c.picked - v.index else c.picked + v.index
            }
        }
    }
}
