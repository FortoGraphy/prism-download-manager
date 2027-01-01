package app.prism.mobile.feature.player

import app.prism.mobile.feature.downloads.isTorrent
import app.prism.mobile.feature.files.rememberOpenElsewhere
import app.prism.mobile.feature.downloads.Several
import app.prism.mobile.core.ffi.ItemKind
import app.prism.mobile.LocalApp
import android.content.Context
import android.graphics.Rect
import android.media.AudioManager
import android.view.accessibility.AccessibilityManager
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.annotation.OptIn
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.spring
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.systemGestures
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.media3.common.util.UnstableApi
import androidx.media3.common.Player
import androidx.media3.ui.compose.PlayerSurface
import androidx.media3.ui.compose.SURFACE_TYPE_SURFACE_VIEW
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.Text
import app.prism.mobile.components.press
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.label
import app.prism.mobile.core.tr
import app.prism.mobile.feature.files.FileThumbnail
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import coil3.compose.AsyncImage
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * The whole player in one place of a screen: see `README.md`. It gives the player a surface,
 * and on it gestures, controls, captions and errors.
 */
@Composable
fun PlayerView(
    modifier: Modifier = Modifier,
    /** The arrow in the corner and a swipe down: the video goes on in the small player. */
    onLeave: (() -> Unit)? = null,
    /** It covers the whole window; [onFull] leaves that. */
    full: Boolean = false,
    /** What the button of the full screen does; by default it opens the full screen of the player. */
    onFull: (() -> Unit)? = null,
    /** In picture in picture the screen shows only this view. */
    alone: Boolean = false,
    /** The controls stand elsewhere (under the fold), here is only the picture with its gestures. */
    bare: Boolean = false,
) {
    val player = LocalPlayer
    val nav = LocalNav.current
    val now by player.state.collectAsStateWithLifecycle()
    val s = now
    DisposableEffect(player) {
        player.views++
        onDispose { player.views-- }
    }
    if (s == null) {
        Box(modifier.background(Color.Black).testTag("player"))
        return
    }
    val look by player.look.collectAsStateWithLifecycle()
    val activity = LocalActivity.current
    val bounds = remember { arrayOf<Rect?>(null) }
    val pip by rememberPip(player, s.ratio ?: (16 / 9f), auto = s.running && s.hasPicture && look.pip(s), { bounds[0] }, alone)
    val view = LocalView.current
    DisposableEffect(s.running && s.hasPicture) {
        view.keepScreenOn = s.running && s.hasPicture
        onDispose { view.keepScreenOn = false }
    }
    val goFull = onFull ?: { nav.open("player", "full" to "button") }
    // A phone turned on its side means the full screen; the page of the player does it by itself.
    val low = LocalWindow.current.low
    if (onFull == null && !full && s.hasPicture) LaunchedEffect(low) { if (low && !pip) nav.open("player", "full" to "turned") }

    val controls = rememberControls(s, player.locked)
    val brightness = rememberBrightness(full)
    val choices by player.prefs.now.collectAsStateWithLifecycle()
    val pull = remember { Animatable(0f) }
    val focus = remember { FocusRequester() }
    if (full) LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }

    BoxWithConstraints(
        modifier.background(Color.Black).clipToBounds().testTag("player")
            .onGloballyPositioned { val b = it.boundsInWindow(); bounds[0] = Rect(b.left.toInt(), b.top.toInt(), b.right.toInt(), b.bottom.toInt()) }
            .focusRequester(focus).focusable().onKeyEvent { e -> e.type == KeyEventType.KeyDown && key(e.key, player, controls, if (full) goFull else null, goFull) },
        Alignment.Center,
    ) {
        val big = full || maxWidth >= 600.dp
        Box(
            Modifier.fillMaxSize().graphicsLayer { translationY = pull.value },
            Alignment.Center,
        ) {
            if (s.picture) Picture(player, fill = full && choices.fill) else Still(s)
        }
        if (pip) return@BoxWithConstraints
        if (!bare) CaptionLayer(player, s.running, big, lift = if (controls.shown && !player.locked) (if (big) 92.dp else 32.dp) else 0.dp)

        Gestures(player, s, controls, brightness, pull, full, swipe = look.swipe, holdSpeed = look.hold, leave = if (full) goFull else onLeave, goFull = if (full) null else goFull)

        if (player.locked) Locked(player, controls)
        else if (s.phase == Phase.Failed || s.lack != null && s.phase != Phase.Loading && !controls.shown) Trouble(player, s, onLeave.takeIf { !full }, compact = maxHeight < 260.dp)
        else if (!bare) AnimatedVisibility(controls.shown, enter = fadeIn(Prism.motion.fade()), exit = fadeOut(Prism.motion.fade())) {
            Overlay(player, s, controls, full, big, narrow = maxWidth < 380.dp, onLeave = if (full) goFull else onLeave, goFull)
        }
        if (s.phase == Phase.Offline && !player.locked) Hint(t("No connection. The video goes on by itself."), Modifier.align(Alignment.TopCenter).padding(top = 56.dp))
        s.notice?.let { notice ->
            var told by remember(s.track.id, notice) { mutableStateOf(true) }
            LaunchedEffect(s.track.id, notice, s.running) {
                if (!s.running) return@LaunchedEffect
                delay(8000)
                told = false
            }
            if (told && s.phase != Phase.Failed && s.phase != Phase.Offline) Hint(notice.tr(), Modifier.align(Alignment.TopCenter).padding(top = 56.dp, start = 16.dp, end = 16.dp))
        }
        val jumped by player.jumped.collectAsStateWithLifecycle()
        jumped?.let { part ->
            Row(
                Modifier.align(Alignment.BottomEnd).padding(end = 14.dp, bottom = if (controls.shown) 60.dp else 14.dp).background(Color.Black.copy(alpha = 0.78f), Radii.pill).padding(start = 14.dp).semantics { liveRegion = LiveRegionMode.Polite },
                Arrangement.spacedBy(2.dp), Alignment.CenterVertically,
            ) {
                Text(t("Skipped: {what}", "what" to part.label), style = Prism.type.small, color = INK, maxLines = 1)
                PrismButton(t("Undo"), { player.unjump(part) }, kind = ButtonKind.Ghost, small = true)
            }
        }
    }
    if (player.locked) BackHandler { controls.touch() }
}

/** The picture itself in its shape; [fill] cuts its edges off so that nothing stays black. */
@OptIn(UnstableApi::class)
@Composable
internal fun Picture(player: PrismPlayer, fill: Boolean) {
    val s by player.state.collectAsStateWithLifecycle()
    val exo = player.video
    BoxWithConstraints(Modifier.fillMaxSize(), Alignment.Center) {
        val ratio = s?.ratio ?: (16 / 9f)
        val wide = maxWidth / maxHeight > ratio
        val (w, h) = if (wide != fill) maxHeight * ratio to maxHeight else maxWidth to maxWidth / ratio
        if (exo != null) PlayerSurface(exo, Modifier.requiredSize(w, h), SURFACE_TYPE_SURFACE_VIEW)
        // A new window (another screen, a turned phone) is black until the next frame, and after the
        // end none comes any more: the thumbnail stands in for it.
        val now = s
        var drawn by remember(exo, now?.track?.id) { mutableStateOf(false) }
        DisposableEffect(exo, now?.track?.id) {
            val listener = object : Player.Listener {
                override fun onRenderedFirstFrame() {
                    drawn = true
                }
            }
            exo?.addListener(listener)
            onDispose { exo?.removeListener(listener) }
        }
        if (!drawn && now != null && now.phase != Phase.Playing) {
            val file = now.file
            if (now.track.picture != null) AsyncImage(now.track.picture, null, Modifier.requiredSize(w, h))
            else if (file != null) FileThumbnail(file, 0, null, Modifier.requiredSize(w, h), RectangleShape, fit = true)
        }
    }
}

/** In place of a picture: the cover of a song. */
@Composable
private fun Still(s: Playing) = Box(Modifier.fillMaxSize(), Alignment.Center) {
    val file = s.file
    when {
        s.track.picture != null -> AsyncImage(s.track.picture, null, Modifier.fillMaxSize())
        file != null -> FileThumbnail(file, 0, null, Modifier.fillMaxHeight(0.72f).widthIn(max = 420.dp), fit = true)
        else -> Icon(if (s.track.music) "music" else "video", null, size = 56.dp, tint = INK.copy(alpha = 0.5f))
    }
}

/** When the controls show and when they go away by themselves. */
internal class ControlsState {
    var shown by mutableStateOf(true)
    var touches by mutableIntStateOf(0)
        private set
    var busy by mutableStateOf(false)

    /** The controls show (again) and their time starts anew. */
    fun touch() {
        shown = true
        touches++
    }
}

@Composable
private fun rememberControls(s: Playing, locked: Boolean): ControlsState {
    val state = remember { ControlsState() }
    val context = LocalContext.current
    val covered = LocalNav.current.sheets.isNotEmpty()
    LaunchedEffect(state.shown, state.touches, s.running, state.busy, covered, locked) {
        if (!state.shown || state.busy || covered || !s.running && !locked) return@LaunchedEffect
        val system = context.getSystemService(Context.ACCESSIBILITY_SERVICE) as? AccessibilityManager
        // With a screen reader they stay: what disappears can't be found.
        if (system?.isTouchExplorationEnabled == true) return@LaunchedEffect
        delay((if (android.os.Build.VERSION.SDK_INT >= 29) system?.getRecommendedTimeoutMillis(3000, AccessibilityManager.FLAG_CONTENT_CONTROLS) else null)?.toLong() ?: 3000)
        state.shown = false
    }
    // The end and a pause show what can be done now.
    LaunchedEffect(s.phase == Phase.Ended) { if (s.phase == Phase.Ended) state.touch() }
    return state
}

private fun key(key: Key, player: PrismPlayer, controls: ControlsState, leaveFull: (() -> Unit)?, full: () -> Unit): Boolean {
    when (key) {
        Key.Spacebar, Key.K, Key.MediaPlayPause -> player.toggle()
        Key.DirectionLeft, Key.J -> player.skip(-player.skipSeconds)
        Key.DirectionRight, Key.L -> player.skip(player.skipSeconds)
        Key.F -> full()
        Key.M -> player.mute(player.state.value?.muted != true)
        Key.Escape -> (leaveFull ?: return false)()
        else -> return false
    }
    controls.touch()
    return true
}

@Composable
private fun Overlay(player: PrismPlayer, s: Playing, controls: ControlsState, full: Boolean, big: Boolean, narrow: Boolean, onLeave: (() -> Unit)?, onFull: () -> Unit) {
    val nav = LocalNav.current
    val activity = LocalActivity.current
    val touch = controls::touch
    // On the full screen away from the camera and from the edges the system watches for its gestures.
    val edges = if (full) Modifier.windowInsetsPadding(WindowInsets.displayCutout.union(WindowInsets.systemGestures.only(WindowInsetsSides.Bottom))) else Modifier
    Box(Modifier.fillMaxSize()) {
        Shades()
        Row(edges.fillMaxWidth().padding(horizontal = 4.dp), Arrangement.spacedBy(0.dp), Alignment.CenterVertically) {
            if (onLeave != null) OverButton("arrow-left", if (full) t("Leave the full screen") else t("Back"), onLeave, Modifier.testTag("player.leave"))
            if (full) Column(Modifier.weight(1f).padding(horizontal = 6.dp)) {
                Text(shown(s.track.title), style = Prism.type.bodyStrong, color = INK, maxLines = 1)
                s.track.by?.let { Text(shown(it), style = Prism.type.small, color = INK.copy(alpha = 0.75f), maxLines = 1) }
            } else Spacer(Modifier.weight(1f))
            if (s.captions.isNotEmpty()) OverButton("subtitle", t("Subtitles"), { touch(); if (s.captions.size == 1) player.chooseCaption(if (s.caption < 0) 0 else -1) else nav.open("player.options", "at" to "captions") }, on = s.caption >= 0, size = 40.dp, modifier = Modifier.padding(4.dp))
            if (!s.live) OverPill(speedName(s.speed), t("Playback speed: {speed}", "speed" to speedName(s.speed)), { touch(); nav.open("player.options", "at" to "speed") })
            if (!narrow && s.hasPicture && activity?.canPip() == true) OverButton("picture-in-picture", t("Picture in picture"), { activity.enterPip(s.ratio ?: (16 / 9f), null) })
            if (full) OverButton("lock-closed", t("Lock the screen against touches"), { player.locked = true; controls.shown = false })
            OverButton("options", t("Player options"), { touch(); nav.open("player.options") }, Modifier.testTag("player.options"))
        }
        MainButtons(player, s, big && full, Modifier.align(Alignment.Center), touch)
        Column(edges.align(Alignment.BottomCenter).fillMaxWidth().padding(horizontal = if (full) 12.dp else 0.dp)) {
            Row(Modifier.fillMaxWidth().padding(start = 14.dp, end = 4.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                if (s.live) {
                    LiveMark(player)
                    Spacer(Modifier.weight(1f))
                } else {
                    Clock(player, s, INK, end = false)
                    SeekBar(player, s, Modifier.weight(1f)) { held ->
                        controls.busy = held
                        touch()
                    }
                    Clock(player, s, INK, end = true)
                }
                if (s.hasPicture) OverButton(if (full) "full-screen-exit" else "full-screen", if (full) t("Leave the full screen") else t("Full screen"), onFull, Modifier.testTag("player.full"))
                else Spacer(Modifier.size(8.dp))
            }
        }
    }
}

/** The touch lock: nothing reacts but this button, and that only when it's held. */
@Composable
private fun Locked(player: PrismPlayer, controls: ControlsState) = Box(Modifier.fillMaxSize(), Alignment.TopCenter) {
    AnimatedVisibility(controls.shown, enter = fadeIn(Prism.motion.fade()), exit = fadeOut(Prism.motion.fade())) {
        val label = t("Unlock")
        Row(
            Modifier.padding(top = 24.dp).testTag("player.unlock").press(Radii.pill, label = label, onLongClick = { player.locked = false; controls.touch() }, longLabel = label) { controls.touch() }
                .background(Color.Black.copy(alpha = 0.72f), Radii.pill).padding(horizontal = 18.dp, vertical = 13.dp),
            Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
        ) {
            Icon("lock-closed", null, size = 20.dp, tint = INK)
            Text(t("Locked. Hold to unlock."), style = Prism.type.bodyMedium, color = INK, maxLines = 2)
        }
    }
}

/** What helps with a track that can't play: another format, the file once more, or another try. */
@Composable
internal fun Ways(player: PrismPlayer, s: Playing, modifier: Modifier = Modifier) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val open = rememberOpenElsewhere()
    val file = s.file
    val items by app.store.items.collectAsStateWithLifecycle()
    Row(modifier, Arrangement.spacedBy(8.dp)) {
        if (s.lack != null && file != null) {
            PrismButton(t("Convert"), { nav.open("convert", "path" to file) }, small = true, icon = "convert")
            PrismButton(t("Open in…"), { open(file) }, small = true, kind = ButtonKind.Secondary, icon = "external")
        } else if (file != null && s.problem?.fix == Fix.NONE) {
            val item = remember(items, file) { items.all.firstOrNull { it.path == file && it.kind != ItemKind.RECEIVED && !it.isTorrent } }
            val here = remember(file) { java.io.File(file).exists() }
            if (item != null) PrismButton(t("Download again"), { nav.open("act", "do" to "again", "ids" to Several.put(listOf(item.id))) }, small = true, icon = "download-again")
            if (here) PrismButton(t("Open in…"), { open(file) }, small = true, kind = ButtonKind.Secondary, icon = "external")
            else if (item == null) PrismButton(t("Close"), { player.stop() }, small = true, kind = ButtonKind.Secondary)
        // An online video that is gone or only for those signed in: another try ends the same.
        } else if (s.problem?.fix == Fix.NONE) PrismButton(t("Close"), { player.stop() }, small = true, kind = ButtonKind.Secondary)
        else PrismButton(Fix.RETRY.label().orEmpty(), { player.retry() }, small = true, icon = "retry")
    }
}

/** An error, or a file whose picture or sound this phone can't decode. Always with a way on. */
@Composable
private fun Trouble(player: PrismPlayer, s: Playing, onLeave: (() -> Unit)?, compact: Boolean) {
    val failed = s.phase == Phase.Failed
    val text = if (failed) s.problem?.text?.tr().orEmpty() else when (s.lack) {
        Lack.Picture -> t("This device can't show the picture of this video, only its sound.")
        else -> t("This device can't play the sound of this video.")
    }
    Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = if (failed) 0.94f else 0f)), if (failed) Alignment.Center else Alignment.BottomCenter) {
        Column(
            Modifier.padding(horizontal = 20.dp, vertical = 8.dp).then(if (failed) Modifier else Modifier.background(Color.Black.copy(alpha = 0.78f), Radii.row).padding(12.dp)).semantics { liveRegion = LiveRegionMode.Polite },
            Arrangement.spacedBy(if (compact) 8.dp else 14.dp), Alignment.CenterHorizontally,
        ) {
            if (failed && !compact) Icon("status-error", null, size = 32.dp, tint = Prism.colors.danger)
            Text(text, style = Prism.type.bodyMedium, color = INK, align = androidx.compose.ui.text.style.TextAlign.Center, maxLines = 4)
            Ways(player, s)
        }
        if (failed && onLeave != null) OverButton("arrow-left", t("Back"), onLeave, Modifier.align(Alignment.TopStart).padding(4.dp))
    }
}

/** A short word in the middle of the edge: the speed, the volume, no connection. */
@Composable
internal fun Hint(text: String, modifier: Modifier = Modifier, icon: String? = null) = Row(
    modifier.background(Color.Black.copy(alpha = 0.72f), Radii.pill).padding(horizontal = 16.dp, vertical = 9.dp).semantics { liveRegion = LiveRegionMode.Polite },
    Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
) {
    if (icon != null) Icon(icon, null, size = 18.dp, tint = INK)
    Text(text, style = Prism.type.smallStrong, color = INK, maxLines = 2)
}

/** "1.5×" with the comma of the language. */
internal fun speedName(speed: Float): String {
    val n = java.text.DecimalFormat("0.##", java.text.DecimalFormatSymbols(app.prism.mobile.i18n.I18n.locale)).format(speed)
    return "$n×"
}

// ----- gestures ----------------------------------------------------------------------------------

/** What a drag or a hold on the picture is doing right now. */
private sealed interface Doing {
    class Light(val level: Float) : Doing
    class Loud(val level: Float) : Doing
    class Fast(val speed: Float) : Doing
    class Skip(val seconds: Int) : Doing
}

@Composable
private fun Gestures(
    player: PrismPlayer,
    s: Playing,
    controls: ControlsState,
    brightness: Brightness,
    pull: Animatable<Float, androidx.compose.animation.core.AnimationVector1D>,
    full: Boolean,
    swipe: Boolean,
    holdSpeed: Float,
    leave: (() -> Unit)?,
    goFull: (() -> Unit)?,
) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val audio = remember { context.getSystemService(AudioManager::class.java) }
    var doing by remember { mutableStateOf<Doing?>(null) }
    val g = rememberUpdatedState(
        object : Touches {
            override val locked get() = player.locked
            override val drags get() = full && swipe
            override fun toggle() = if (controls.shown && !player.locked) controls.shown = false else controls.touch()
            override fun skip(count: Int) {
                if (player.state.value?.live == true) return
                val step = player.skipSeconds
                player.skip(if (count > 0) step else -step)
                doing = Doing.Skip(count * step)
            }
            override fun hold(on: Boolean): Boolean {
                if (on && (holdSpeed <= 0f || player.state.value?.running != true || player.state.value?.live == true)) return false
                player.hold(if (on) holdSpeed else null)
                doing = if (on) Doing.Fast(holdSpeed) else null
                return true
            }
            private var from = 0f
            override fun drag(left: Boolean, by: Float, first: Boolean) {
                if (left) {
                    if (first) from = brightness.start()
                    brightness.set(from + by)
                    doing = Doing.Light(brightness.level ?: 0f)
                } else {
                    val most = audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC)
                    if (first) from = audio.getStreamVolume(AudioManager.STREAM_MUSIC).toFloat() / most
                    val to = (from + by).coerceIn(0f, 1f)
                    // Do not disturb may refuse it.
                    runCatching { audio.setStreamVolume(AudioManager.STREAM_MUSIC, (to * most).roundToInt(), 0) }
                    if (to > 0 && player.state.value?.muted == true) player.mute(false)
                    doing = Doing.Loud(to)
                }
            }
            override fun pull(by: Float) {
                if (leave != null) scope.launch { pull.snapTo(by.coerceAtLeast(0f) * 0.7f) }
            }
            override fun pulled(by: Float, speed: Float) {
                if (by > 0 && leave != null && (by > 260 || speed > 1800)) leave()
                else if (by < 0 && goFull != null && s.hasPicture && (by < -160 || speed < -1800)) goFull()
                scope.launch { pull.animateTo(0f, spring(1f, 520f)) }
            }
            override fun zoom(fill: Boolean) {
                if (full) player.prefs.change { copy(fill = fill) }
            }
            override fun over() {
                if (doing !is Doing.Skip) doing = null
            }
        },
    )
    LaunchedEffect(doing) {
        if (doing is Doing.Skip) {
            delay(700)
            doing = null
        }
    }
    val label = t("Video")
    val action = if (controls.shown) t("Hide the controls") else t("Show the controls")
    Box(
        Modifier.fillMaxSize().pointerInput(player) { touches { g.value } }.semantics {
            contentDescription = label
            onClick(action) { g.value.toggle(); true }
        },
    ) {
        when (val d = doing) {
            is Doing.Skip -> {
                val back = d.seconds < 0
                Hint(
                    (if (back) "−" else "+") + t("{count} s", "count" to abs(d.seconds)),
                    Modifier.align(if (back) Alignment.CenterStart else Alignment.CenterEnd).padding(horizontal = 44.dp), if (back) "skip-back" else "skip-forward",
                )
            }
            is Doing.Fast -> Hint(speedName(d.speed), Modifier.align(Alignment.TopCenter).padding(top = 18.dp), "speed")
            is Doing.Light -> Level(d.level, "sun", Modifier.align(Alignment.CenterStart).padding(start = 36.dp))
            is Doing.Loud -> Level(d.level, if (d.level <= 0f) "sound-off" else "sound", Modifier.align(Alignment.CenterEnd).padding(end = 36.dp))
            null -> Unit
        }
    }
}

@Composable
private fun Level(level: Float, icon: String, modifier: Modifier) = Column(
    modifier.background(Color.Black.copy(alpha = 0.72f), Radii.pill).padding(horizontal = 12.dp, vertical = 14.dp), Arrangement.spacedBy(10.dp), Alignment.CenterHorizontally,
) {
    Box(Modifier.size(5.dp, 110.dp).background(Color.White.copy(alpha = 0.25f), CircleShape), Alignment.BottomCenter) {
        Box(Modifier.fillMaxWidth().fillMaxHeight(level.coerceIn(0f, 1f)).background(INK, CircleShape))
    }
    Icon(icon, null, size = 20.dp, tint = INK)
}

internal interface Touches {
    val locked: Boolean

    /** Drags at the sides change the brightness and the volume. */
    val drags: Boolean
    fun toggle()

    /** Two and more quick taps at a side: 1, 2, 3… to the right, -1, -2… to the left. */
    fun skip(count: Int)
    fun hold(on: Boolean): Boolean
    fun drag(left: Boolean, by: Float, first: Boolean)
    fun pull(by: Float)
    fun pulled(by: Float, speed: Float)
    fun zoom(fill: Boolean)
    fun over()
}

private enum class Way { Tap, Hold, Drag, Zoom, None }

/** Reads the fingers on the picture. One tap waits a moment at the sides, whether it's the first of two. */
internal suspend fun PointerInputScope.touches(g: () -> Touches) {
    kotlinx.coroutines.coroutineScope {
        var single: Job? = null
        var lastTap = 0L
        var lastSide = 0
        var count = 0
        awaitEachGesture {
            val down = awaitFirstDown()
            val start = down.position
            val slop = viewConfiguration.touchSlop
            var moved = Offset.Zero
            val way = withTimeoutOrNull(viewConfiguration.longPressTimeoutMillis) {
                while (true) {
                    val e = awaitPointerEvent()
                    if (e.changes.count { it.pressed } > 1) return@withTimeoutOrNull Way.Zoom
                    val c = e.changes.firstOrNull { it.id == down.id } ?: return@withTimeoutOrNull Way.None
                    if (c.isConsumed) return@withTimeoutOrNull Way.None
                    if (!c.pressed) return@withTimeoutOrNull Way.Tap
                    moved = c.position - start
                    if (abs(moved.y) > slop && abs(moved.y) > abs(moved.x) * 1.3f) return@withTimeoutOrNull Way.Drag
                    if (moved.getDistance() > slop * 1.5f) return@withTimeoutOrNull Way.None
                }
                @Suppress("UNREACHABLE_CODE") Way.None
            } ?: Way.Hold
            val t = g()
            val side = if (start.x < size.width * 0.36f) -1 else if (start.x > size.width * 0.64f) 1 else 0
            if (t.locked) {
                if (way == Way.Tap) t.toggle()
                return@awaitEachGesture
            }
            when (way) {
                Way.Tap -> {
                    val now = down.uptimeMillis
                    val again = side != 0 && side == lastSide && now - lastTap < (if (count == 0) viewConfiguration.doubleTapTimeoutMillis else 700L)
                    lastTap = now
                    lastSide = side
                    single?.cancel()
                    if (again) {
                        count += 1
                        t.skip(count * side)
                    } else {
                        count = 0
                        if (side == 0) t.toggle() else single = launch {
                            delay(viewConfiguration.doubleTapTimeoutMillis)
                            t.toggle()
                        }
                    }
                }
                Way.Hold -> if (t.hold(true)) {
                    // However it ends, also when the system takes the finger away, the speed goes back.
                    try {
                        while (true) {
                            val e = awaitPointerEvent()
                            e.changes.forEach { it.consume() }
                            if (e.changes.none { it.pressed }) break
                        }
                    } finally {
                        t.hold(false)
                    }
                }
                Way.Drag -> {
                    // From the very edge it's the system's own gesture.
                    if (start.y < 28.dp.toPx() && t.drags) return@awaitEachGesture
                    val levels = t.drags && side != 0
                    var first = true
                    var time = down.uptimeMillis
                    var speed = 0f
                    val zero = moved.y
                    while (true) {
                        val e = awaitPointerEvent()
                        val c = e.changes.firstOrNull { it.id == down.id } ?: break
                        if (!c.pressed) break
                        val step = c.positionChange().y
                        if (c.uptimeMillis > time) speed = step * 1000f / (c.uptimeMillis - time)
                        time = c.uptimeMillis
                        moved = c.position - start
                        c.consume()
                        if (levels) t.drag(side < 0, -(moved.y - zero) / (size.height * 0.7f), first) else t.pull(moved.y)
                        first = false
                    }
                    if (levels) t.over() else t.pulled(moved.y, speed)
                }
                Way.Zoom -> {
                    var zoom = 1f
                    while (true) {
                        val e = awaitPointerEvent()
                        zoom *= e.calculateZoom()
                        e.changes.forEach { it.consume() }
                        if (e.changes.none { it.pressed }) break
                    }
                    if (zoom > 1.15f) t.zoom(true) else if (zoom < 0.87f) t.zoom(false)
                }
                Way.None -> Unit
            }
        }
    }
}
