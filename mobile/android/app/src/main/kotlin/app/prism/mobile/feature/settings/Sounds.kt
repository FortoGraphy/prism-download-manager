package app.prism.mobile.feature.settings

import android.content.Context
import android.media.AudioAttributes
import android.media.MediaPlayer
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import android.util.Log
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Spinner
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.PrismException
import app.prism.mobile.core.ffi.RowKind
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.io.IOException

internal const val SOUND = "settings.sound"

/** The sounds of a finished download, as on the PC; `null` is a name nobody translates. */
internal val COMPLETE_SOUNDS = listOf(
    "classic" to tk("Classic"), "prism" to null, "pop" to tk("Pop"), "kalimba" to tk("Kalimba"), "snap" to tk("Snap"), "cascade" to tk("Cascade"),
    "glide" to tk("Glide"), "harp" to tk("Harp"), "droplet" to tk("Droplet"), "music-box" to tk("Music box"), "sparkle" to tk("Sparkle"),
)

/** What plays for [kind]: one of Prism's sounds ([id]) or a file of the user. */
internal data class SoundChoice(val kind: String, val id: String, val file: String?) {
    fun name(): String = when {
        file != null -> shown(File(file).name)
        kind != "complete" -> t("Prism's sound")
        else -> COMPLETE_SOUNDS.firstOrNull { it.first == id }?.let { (_, n) -> if (n == null) "Prism" else t(n) } ?: t("Classic")
    }

    /** The file among the app's own ones, named as on the PC. */
    fun asset(): String = "sounds/" + when (kind) {
        "failed" -> "failed"
        "queue" -> "queue"
        "added" -> "complete-pop"
        else -> if (id == "classic" || COMPLETE_SOUNDS.none { it.first == id }) "complete" else "complete-$id"
    } + ".wav"

    companion object {
        fun of(kind: String, v: Values): SoundChoice {
            val path = when (kind) {
                "failed" -> "sounds.customFailed"
                "queue" -> "sounds.customQueue"
                "added" -> "sounds.customAdded"
                else -> "sounds.customComplete"
            }
            val id = v.text("sounds.completeSound").ifEmpty { "classic" }
            val own = v.text(path).ifEmpty { null }
            return SoundChoice(kind, if (kind == "complete") id else "default", own.takeIf { kind != "complete" || id == "custom" })
        }
    }
}

/**
 * Plays the short sounds the core asks for (it knows which ones are on). They go with the
 * notifications of the phone, so its silent mode silences them; a sound tried in Settings plays
 * as media, so the user hears it.
 */
internal class Sounds private constructor(private val app: PrismApp) {
    private val main = Handler(Looper.getMainLooper())
    private var player: MediaPlayer? = null
    private val stop = Runnable { release() }

    fun watch() {
        app.scope.launch {
            app.store.events.collect { e ->
                if (e is Event.PlaySound) app.store.settings.value?.let { play(SoundChoice.of(e.kind, Values(it.json)), it.sounds.volume.toFloat(), false) }
            }
        }
    }

    fun preview(choice: SoundChoice, volume: Float = app.store.settings.value?.sounds?.volume?.toFloat() ?: 1f) = play(choice, volume, true)

    /** The last sound asked for, for the tests. */
    @Volatile var last: SoundChoice? = null
        private set

    fun play(choice: SoundChoice, volume: Float, preview: Boolean) {
        release()
        last = choice
        val p = MediaPlayer()
        player = p
        try {
            p.setAudioAttributes(
                AudioAttributes.Builder().setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                    .setUsage(if (preview) AudioAttributes.USAGE_MEDIA else AudioAttributes.USAGE_NOTIFICATION_EVENT).build(),
            )
            val own = choice.file?.let(::File)?.takeIf { it.isFile }
            if (own != null) p.setDataSource(own.path) else app.assets.openFd(choice.asset()).use { p.setDataSource(it.fileDescriptor, it.startOffset, it.length) }
            p.setVolume(volume, volume)
            p.setOnPreparedListener { if (player === it) it.start() }
            p.setOnCompletionListener { if (player === it) release() }
            p.setOnErrorListener { _, what, _ ->
                Log.w("Prism", "a sound can't be played: $what")
                release()
                true
            }
            p.prepareAsync()
            // A whole song as "own sound" ends too.
            main.postDelayed(stop, LONGEST)
        } catch (e: Exception) {
            Log.w("Prism", "a sound can't be played", e)
            release()
        }
    }

    private fun release() {
        main.removeCallbacks(stop)
        player?.release()
        player = null
    }

    companion object {
        private const val LONGEST = 5_000L
        private var one: Sounds? = null

        /** Only from the main thread. */
        fun of(app: PrismApp): Sounds = one ?: Sounds(app).also { one = it }
    }
}

/** Plays what the core asks for from the start of the app on. */
fun PrismApp.watchSounds() = Sounds.of(this).watch()

/** The same as in the core (`SOUND_FILE_EXTENSIONS`). */
private val TYPES = listOf("wav", "mp3", "ogg", "oga", "flac", "m4a", "aac", "opus")
private const val BIGGEST = 30L shl 20
private val WRONG = tk("This file can't be played as a sound.")
private val BIG = tk("This file is too big for a sound. Choose one under 30 MB.")

/** Keeps a copy: the picked file may move, and the right to read it ends with the app. */
private fun keepSound(context: Context, kind: String, from: Uri): File {
    fun no(key: String): Nothing = throw PrismException.Failed(Problem.plain(key), null, Fix.NONE)
    var name = "sound"
    context.contentResolver.query(from, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) name = it.getString(0) ?: name }
    if (name.substringAfterLast('.', "").lowercase() !in TYPES) no(WRONG)
    val dir = context.filesDir.resolve("sounds/$kind").apply { mkdirs() }
    val part = File(dir, ".part")
    try {
        (context.contentResolver.openInputStream(from) ?: throw IOException("gone")).use { input ->
            part.outputStream().use { out ->
                val buf = ByteArray(1 shl 16)
                var all = 0L
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    all += n
                    if (all > BIGGEST) no(BIG)
                    out.write(buf, 0, n)
                }
            }
        }
        val plays = runCatching { MediaPlayer().run { try { setDataSource(part.path); prepare(); duration != 0 } finally { release() } } }.getOrDefault(false)
        if (!plays) no(WRONG)
        dir.listFiles()?.forEach { if (it != part) it.delete() }
        val to = File(dir, name.replace(Regex("[/\\\\:\\x00-\\x1f]"), "_").takeLast(80))
        if (!part.renameTo(to)) throw IOException("the sound can't be saved")
        return to
    } finally {
        part.delete()
    }
}

/** A sound to pick: each plays when it is chosen. */
@Composable
internal fun SoundSheet(path: String) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val state = rememberSettings()
    val values = rememberValues()
    val row = if (state.schema.isEmpty()) null else state.row(path)
    val kind = (row?.kind as? RowKind.Sound)?.kind
    val doing = rememberDoing()
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null || kind == null) return@rememberLauncherForActivityResult
        doing.run {
            val file = withContext(Dispatchers.IO) { keepSound(app, kind, uri) }
            state.write(if (kind == "complete") "sounds.customComplete" else path, file.path)
            if (kind == "complete") state.write(path, "custom")
            Sounds.of(app).preview(SoundChoice(kind, "custom", file.path))
        }
    }
    SheetBody(row?.let { t(it.title) } ?: t("Sounds"), { nav.close(entry) }) {
        if (row == null || values == null || kind == null) {
            SkeletonRows(4)
            return@SheetBody
        }
        Hint(row.hint?.let { t(it) })
        val now = SoundChoice.of(kind, values)
        val own = values.text(if (kind == "complete") "sounds.customComplete" else path).ifEmpty { null }
        val standard = if (kind == "complete") COMPLETE_SOUNDS.map { SoundChoice(kind, it.first, null) } else listOf(SoundChoice(kind, "default", null))
        Column(Modifier.padding(horizontal = 10.dp).selectableGroup()) {
            for (c in standard) PickRow(c.name(), now.file == null && now.id == c.id, Modifier.testTag("sound.${c.id}"), trailing = { Play(c) }) {
                state.set(path, if (kind == "complete") c.id else "")
                Sounds.of(app).preview(c)
            }
            if (own != null) {
                val c = SoundChoice(kind, "custom", own)
                PickRow(c.name(), now.file != null, trailing = { Play(c) }) {
                    if (kind == "complete") state.set(path, "custom")
                    Sounds.of(app).preview(c)
                }
            }
        }
        ListRow(t("Choose a file…"), icon = "folder-open", trailing = { if (doing.busy) Spinner() }) { if (!doing.busy) app.launch(pick, arrayOf("audio/*", "application/ogg")) }
        doing.problem?.let { ErrorLine(it, Modifier.padding(horizontal = 20.dp, vertical = 8.dp)) }
    }
}

@Composable
private fun Play(c: SoundChoice) {
    val app = LocalApp.current
    IconButton("play", t("Play {name}", "name" to c.name()), { Sounds.of(app).preview(c) }, iconSize = 18.dp)
}

/** The sound of a finished download for files that came another way (Prism Send). */
fun PrismApp.playComplete() {
    scope.launch {
        val s = store.settings.value ?: return@launch
        val v = Values(s.json)
        if (v.flag("sounds.enabled") && v.flag("sounds.onComplete")) Sounds.of(this@playComplete).play(SoundChoice.of("complete", v), s.sounds.volume.toFloat(), false)
    }
}
