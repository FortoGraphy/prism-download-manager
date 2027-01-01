package app.prism.mobile.feature.files

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.components.Chip
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ErrorState
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SegmentedControl
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.MediaFile
import app.prism.mobile.core.ffi.MediaFileKind
import app.prism.mobile.core.ffi.MediaJob
import app.prism.mobile.core.ffi.ShrinkPlan
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.formatClock
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout

/** Megabytes as shops and mail count them, the same as in the core and on the PC. */
internal const val MB = 1_000_000L

private val NAMES = mapOf("mp3" to "MP3", "m4a" to "M4A", "wav" to "WAV", "flac" to "FLAC", "ogg" to "OGG", "jpg" to "JPG", "png" to "PNG", "webp" to "WebP", "mp4" to "MP4", "webm" to "WebM", "gif" to "GIF")

/** Formats where Standard and High quality differ. */
private val LOSSY = setOf("mp3", "m4a", "ogg", "jpg", "webp", "mp4", "webm", "gif")

/** The most useful first, as in the menu of the PC; the rest after them. */
private val FIRST = listOf("mp4", "mp3", "jpg", "png", "webp", "m4a", "webm", "wav", "flac", "gif", "ogg")

private val SOUNDS = setOf("mp3", "m4a", "wav", "flac", "ogg")

/**
 * The formats all of [files] can become. Of one video a part can be picked for a GIF; several go
 * whole, so each must be known to be no longer than [longest].
 */
internal fun targetsOf(files: List<MediaFile>, longest: Double): List<String> =
    if (files.isEmpty()) emptyList() else files.map { it.targets.toSet() }.reduce { a, b -> a intersect b }
        .filter { it != "gif" || files.size == 1 || files.all { f -> f.duration?.let { d -> d > 0 && d <= longest } == true } }
        .sortedBy { t -> FIRST.indexOf(t).let { if (it < 0) 99 else it } }

/** Why [targetsOf] has nothing for these. */
internal fun whyNone(files: List<MediaFile>): String = when {
    files.size < 2 -> NO_FORMAT
    // They do share the GIF, only it would have to be of a part, and that is picked of one at a time.
    files.all { "gif" in it.targets } -> ONLY_GIF
    else -> NO_COMMON
}

private fun hint(target: String, from: MediaFileKind): String? = when (target) {
    "mp3" -> if (from == MediaFileKind.VIDEO) tk("Sound only") else tk("Plays everywhere")
    "m4a" -> tk("Good for Apple devices")
    "wav" -> tk("Uncompressed")
    "flac" -> tk("Lossless, smaller than WAV")
    "ogg" -> tk("Open format")
    "jpg" -> tk("Opens everywhere")
    "png" -> tk("Lossless, keeps transparency")
    "webp" -> tk("Small, for the web")
    "mp4" -> tk("Plays everywhere")
    "webm" -> tk("For the web")
    "gif" -> tk("Short clips, no sound")
    else -> null
}

/** "Video · 1080p · 9:56 · 120 MB" */
@Composable
private fun describe(f: MediaFile): String {
    val w = f.width?.toInt() ?: 0
    val h = f.height?.toInt() ?: 0
    return listOfNotNull(
        when (f.kind) {
            MediaFileKind.VIDEO -> t("Video")
            MediaFileKind.AUDIO -> t("Sound")
            MediaFileKind.IMAGE -> t("Picture")
            MediaFileKind.OTHER -> null
        },
        if (w <= 0 || h <= 0) null else if (f.kind == MediaFileKind.VIDEO) "${minOf(w, h)}p" else "$w × $h",
        f.duration?.takeIf { it > 0 }?.let(::formatClock), formatBytes(f.size),
    ).joinToString(" · ")
}

private sealed interface Look {
    data object Reading : Look
    /** @param longest The longest GIF, in seconds. */
    data class Ready(val files: List<MediaFile>, val longest: Double) : Look
    data class Broken(val problem: Problem) : Look
}

@Composable
private fun inspect(paths: List<String>, again: Int): Look {
    val app = LocalApp.current
    val look by produceState<Look>(Look.Reading, paths, again) {
        value = Look.Reading
        value = try {
            // Files on a slow card take a while; never for ever.
            val (l, longest) = withTimeout(60_000) { app.core.call { it.mediaInspect(paths) to it.gifLongest() } }
            if (l.isEmpty()) Look.Broken(Problem(Problem.unknown)) else Look.Ready(l, longest)
        } catch (e: Exception) {
            Look.Broken(Problem.of(e))
        }
    }
    return look
}

@Composable
private fun About(files: List<MediaFile>) {
    val one = files.singleOrNull()
    Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
        FileThumbnail(files[0].path, 0, null, Modifier.size(56.dp))
        Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
            Text(if (one != null) shown(one.name) else t("{count} files", "count" to files.size), style = Prism.type.bodyStrong, maxLines = 2)
            Text(if (one != null) describe(one) else formatBytes(files.sumOf { it.size.toLong() }), style = Prism.type.small, color = Prism.colors.text2, maxLines = 2)
        }
    }
}

/** The part chosen last, while Prism runs: who looks at the GIF often makes it again, only a little longer. */
internal object LastPart {
    private var video: Pair<String, Double?>? = null
    private var part: Part? = null

    fun of(film: MediaFile?): Part? = part.takeIf { film != null && video == film.path to film.duration }

    fun set(film: MediaFile, part: Part) {
        video = film.path to film.duration
        this.part = part
    }
}

/** "Convert": to which format, and how good. */
@Composable
fun ConvertSheet(route: Route) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val paths = remember(route) { route.files() }
    var again by remember { mutableIntStateOf(0) }
    var target by rememberSaveable { mutableStateOf<String?>(null) }
    var high by rememberSaveable { mutableStateOf(false) }
    val look = inspect(paths, again)
    val doing = rememberDoing()
    val ready = (look as? Look.Ready)?.files
    val longest = (look as? Look.Ready)?.longest ?: 0.0
    // One that can't be read doesn't stop the others.
    val good = remember(ready) { ready.orEmpty().filter { it.targets.isNotEmpty() } }
    val targets = remember(good, longest) { targetsOf(good, longest) }
    // Of one video a GIF is made of a part; without a known length only of its beginning.
    val film = good.singleOrNull()?.takeIf { it.kind == MediaFileKind.VIDEO }
    val rule = remember(film, longest) { film?.duration?.takeIf { it > 0 }?.let { PartRule(it, longest) } }
    var from by rememberSaveable { mutableStateOf<Double?>(null) }
    var to by rememberSaveable { mutableStateOf<Double?>(null) }
    val part = from?.let { a -> to?.let { b -> Part(a, b) } } ?: rule?.let { LastPart.of(film) ?: it.first } ?: Part(0.0, PartRule.FIRST)
    val gif = film != null && target == "gif"
    // Not before the file was read: what was chosen comes back with a panel the system had closed.
    LaunchedEffect(targets) { if (targets.isNotEmpty() && target !in targets) target = targets.first() }
    // What went wrong with one choice says nothing about the next one.
    LaunchedEffect(target, high, part) { doing.problem = null }
    LaunchedEffect(paths) { if (paths.isEmpty()) nav.close(entry) }
    SheetBody(
        t("Convert"), { nav.close(entry) }, Modifier.testTag("convert.sheet"),
        footer = if (targets.isEmpty()) null else ({
            doing.problem?.let { ErrorLine(it) }
            PrismButton(if (gif) t("Create GIF") else t("Convert to {format}", "format" to (NAMES[target] ?: "")), {
                val into = target ?: return@PrismButton
                doing.run {
                    val files = good.map { it.path }
                    val jobs = app.actions.media(files) { if (gif) it.gif(files[0], part.start, part.end, high) else it.convert(files, into, high) }
                    nav.close(entry)
                    app.messages.toast(t("Converting. The new file will be in Files, the original stays."), "convert")
                    app.library.follow(jobs, app.messages.current)
                }
            }, Modifier.fillMaxWidth().testTag("convert.go"), enabled = target != null, busy = doing.busy)
        }),
    ) {
        when (look) {
            Look.Reading -> SkeletonRows(5)
            is Look.Broken -> ErrorState(look.problem, onFix = rememberFix { again++ })
            is Look.Ready -> {
                About(look.files)
                look.files.firstOrNull { it.problem != null }?.let { ErrorLine(Problem(it.problem!!, Fix.NONE), Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) }
                    ?: if (targets.isEmpty()) ErrorLine(Problem(Problem.plain(whyNone(good)), Fix.NONE), Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) else Unit
                Column(Modifier.selectableGroup()) {
                    for (x in targets) {
                        ListRow(
                            NAMES[x] ?: x.uppercase(), Modifier.testTag("convert.$x"), detail = hint(x, good[0].kind)?.let { t(it) }, icon = if (x in SOUNDS) "file-audio" else if (x == "mp4" || x == "webm") "file-video" else "file-image",
                            iconTint = Prism.colors.tint(if (x in SOUNDS) "type-audio" else if (x == "mp4" || x == "webm") "type-video" else "type-image"),
                            selected = x == target, trailing = { if (x == target) Icon("check", null, size = 20.dp, tint = Prism.colors.accent) },
                        ) { target = x }
                        if (x == "gif" && film != null) Unfold(gif) {
                            if (rule == null) Text(t("From the first 10 seconds"), Modifier.padding(horizontal = 20.dp, vertical = 10.dp).testTag("gif.first"), Prism.type.small, Prism.colors.text2)
                            else PartPicker(film, rule, part, {
                                from = it.start
                                to = it.end
                                LastPart.set(film, it)
                            })
                        }
                    }
                }
                if (target in LOSSY) Column(Modifier.padding(horizontal = 20.dp, vertical = 12.dp), Arrangement.spacedBy(8.dp)) {
                    Text(t("Quality"), style = Prism.type.smallStrong, color = Prism.colors.text2)
                    SegmentedControl(listOf(false to t("Standard"), true to t("High quality")), high, { high = it }, Modifier.fillMaxWidth())
                }
            }
        }
    }
}

/** What a conversion was to do. Beside a file that is fine, "it can't be read" alone would be about the file. */
@Composable
internal fun deed(j: MediaJob): String = when (j.op) {
    "gif" -> t("Create GIF")
    "shrink" -> t("Make smaller")
    "zip" -> t("Pack into ZIP")
    // The name of the result says into what, once there is one.
    else -> NAMES[j.output?.substringAfterLast('.')]?.let { t("Convert to {format}", "format" to it) } ?: t("Convert")
}

/** What belongs to a row comes softly right under it, and all of it into sight. */
@Composable
private fun Unfold(open: Boolean, content: @Composable () -> Unit) {
    val motion = Prism.motion
    val into = remember { BringIntoViewRequester() }
    val state = remember { MutableTransitionState(false) }
    state.targetState = open
    LaunchedEffect(open, state.isIdle) { if (open && state.isIdle && state.currentState) into.bringIntoView() }
    AnimatedVisibility(
        state, Modifier.bringIntoViewRequester(into),
        enter = fadeIn(motion.fade()) + expandVertically(motion.move()), exit = fadeOut(motion.fade()) + shrinkVertically(motion.move()),
    ) { content() }
}

/** Upload limits (October 2026), the same as in Prism on the PC. The word goes into the name of the result. */
private enum class Limit(val label: String, val mb: Int, val word: String) {
    Discord("Discord", 20, "Discord"), Mail(tk("E-mail"), 25, "E-mail"), WhatsApp("WhatsApp", 16, "WhatsApp"), Own(tk("Custom size"), 0, tk("smaller"));

    val named get() = this == Mail || this == Own
}

/** "Make smaller": under which size, and how it will come out. */
@Composable
fun ShrinkSheet(route: Route) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val paths = remember(route) { route.files() }
    var again by remember { mutableIntStateOf(0) }
    var limit by rememberSaveable { mutableStateOf(Limit.Discord) }
    var own by rememberSaveable { mutableStateOf("10") }
    val look = inspect(paths, again)
    val doing = rememberDoing()
    val files = (look as? Look.Ready)?.files
    val mb = if (limit == Limit.Own) own.replace(',', '.').toDoubleOrNull()?.takeIf { it in 0.05..100_000.0 } else limit.mb.toDouble()
    val bytes = mb?.let { (it * MB).toLong() }
    val plans by produceState<List<ShrinkPlan?>?>(null, files, bytes) {
        value = null
        if (files != null && bytes != null) value = try {
            app.core.call { core -> withContext(Dispatchers.Default) { files.map { core.shrinkPlan(it, bytes.toULong()) } } }
        } catch (_: app.prism.mobile.core.ffi.PrismException) {
            null
        }
    }
    val possible = files?.zip(plans.orEmpty())?.filter { it.second?.possible == true }?.map { it.first }.orEmpty()
    LaunchedEffect(paths) { if (paths.isEmpty()) nav.close(entry) }
    SheetBody(
        t("Make smaller"), { nav.close(entry) }, Modifier.testTag("shrink.sheet"),
        footer = if (files == null) null else ({
            doing.problem?.let { ErrorLine(it) }
            val word = if (limit.named) t(limit.word) else limit.word
            PrismButton(t("Make smaller"), {
                doing.run {
                    val files = possible.map { it.path }
                    val jobs = app.actions.media(files) { it.shrink(files, bytes!!.toULong(), word) }
                    nav.close(entry)
                    app.messages.toast(t("Making it smaller. The new file will be in Files, the original stays."), "shrink")
                    app.library.follow(jobs, app.messages.current)
                }
            }, Modifier.fillMaxWidth().testTag("shrink.go"), enabled = possible.isNotEmpty() && bytes != null, busy = doing.busy)
        }),
    ) {
        when (look) {
            Look.Reading -> SkeletonRows(4)
            is Look.Broken -> ErrorState(look.problem, onFix = rememberFix { again++ })
            is Look.Ready -> {
                About(look.files)
                Column(Modifier.padding(horizontal = 20.dp, vertical = 10.dp), Arrangement.spacedBy(10.dp)) {
                    Text(t("To fit into"), style = Prism.type.smallStrong, color = Prism.colors.text2)
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        for (x in Limit.entries) {
                            val name = if (x.named) t(x.label) else x.label
                            Chip(if (x == Limit.Own) name else "$name · ${x.mb} MB", x == limit, { limit = x }, Modifier.testTag("shrink.${x.name}"))
                        }
                    }
                    if (limit == Limit.Own) TextField(
                        own, { own = it.filter { c -> c.isDigit() || c == ',' || c == '.' }.take(8) }, Modifier.widthIn(max = 260.dp).testTag("shrink.size"), label = t("Size"),
                        error = if (own.isNotEmpty() && mb == null) t("Write a number of megabytes.") else null, keyboard = KeyboardType.Decimal, trailing = { Text("MB", Modifier.padding(end = 16.dp), style = Prism.type.body, color = Prism.colors.text2) },
                    )
                    val list = plans
                    val one = look.files.singleOrNull()
                    when {
                        bytes == null || list == null -> Text(" ", style = Prism.type.body)
                        one != null -> {
                            val p = list.firstOrNull()
                            val problem = one.problem ?: p?.problem
                            // That it fits already is good news, not a mistake.
                            if (one.problem == null && p?.possible != true && one.size <= bytes.toULong()) Text(t("The file has {size}, it already fits.", "size" to formatBytes(one.size)), Modifier.testTag("shrink.fits"), Prism.type.body, Prism.colors.text2)
                            else if (problem != null) ErrorLine(Problem(problem, Fix.NONE))
                            else if (p != null) {
                                val w = p.width?.toInt() ?: 0
                                val h = p.height?.toInt() ?: 0
                                val size = p.size?.let { t("About {size}", "size" to formatBytes(it)) }
                                Text(listOfNotNull(size, if (w > 0 && h > 0) "$w × $h" else null).joinToString(" · "), Modifier.testTag("shrink.plan"), Prism.type.body)
                            }
                        }
                        possible.size < look.files.size -> Text(t("{done} of {count} files can be made this small; the rest stays as it is.", "done" to possible.size, "count" to look.files.size), style = Prism.type.small, color = Prism.colors.warning)
                        else -> Text(t("Each file will be smaller than {size}.", "size" to formatBytes(bytes)), style = Prism.type.small, color = Prism.colors.text2)
                    }
                }
            }
        }
    }
}

private val NO_FORMAT = tk("Prism can't convert this file.")

/** Each of them alone can be converted. */
private val NO_COMMON = tk("These files can't all become the same format. Convert them one by one.")

/** Of a long video only a part becomes a GIF. */
private val ONLY_GIF = tk("The only format they share is GIF, and a GIF can be a minute long at most. Convert them one by one and pick the part.")
