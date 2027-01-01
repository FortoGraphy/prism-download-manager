package app.prism.mobile.feature.onboarding

import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.Text
import app.prism.mobile.feature.send.RadarPicture
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.nav.Tab
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.delay

internal class Skill(val icon: String, val title: String, val detail: String)

/** What a part of the app is for. Downloads have the first steps, so they need none. */
internal enum class Intro(val tab: Tab, val title: String, val lead: String, val skills: List<Skill>) {
    Files(
        Tab.Files, tk("Files"), tk("Everything you've downloaded, sorted and at hand."), listOf(
            Skill("video", tk("Play it right here"), tk("Videos, music and pictures, also without internet")),
            Skill("convert", tk("Cut, convert or make a GIF"), tk("Hold a file, or tap its three dots")),
            Skill("file-archive", tk("Open archives"), tk("ZIP, 7z and RAR, also with a password")),
            Skill("share", tk("Pass it on"), tk("To another app, to your photos or to another device")),
        ),
    ),
    Browser(
        Tab.Browser, tk("Prism Browser"), tk("Open a page and take what's on it."), listOf(
            Skill("download", tk("Download right from the page"), tk("When there is a video or a file, a button shows up at the bottom")),
            Skill("play", tk("Prism Tube"), tk("Search, play and download videos and music, no account needed")),
            Skill("private", tk("Private tabs"), tk("Nothing you open in them stays in the history")),
            Skill("star", tk("Tabs, bookmarks and history"), tk("Everything you know from other browsers")),
        ),
    ),
    Send(
        Tab.Send, tk("Prism Send"), tk("Send files between your devices over the home network."), listOf(
            Skill("phone", tk("Phone, tablet and computer"), tk("With Prism, or with the free LocalSend app")),
            Skill("shield", tk("Encrypted and without the internet"), tk("Straight from one device to the other")),
            Skill("check", tk("You confirm everything"), tk("Without you nothing is saved")),
        ),
    );

    companion object {
        fun of(tab: Tab): Intro? = entries.firstOrNull { it.tab == tab }
    }
}

/**
 * The first time somebody taps a tab, the whole window says what is done there: the light of that
 * tab falls on a picture of it, under it is what it can do. Back and the button both end it.
 */
@Composable
internal fun IntroScreen(intro: Intro) {
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val low = LocalWindow.current.low
    // Kept, so nothing plays again when the phone turns.
    var there by rememberSaveable { mutableStateOf(false) }
    var lit by rememberSaveable { mutableIntStateOf(0) }
    val moves = Prism.motion.moves
    LaunchedEffect(moves) {
        there = true
        if (!moves) lit = intro.skills.size
        if (lit == 0) delay(260)
        while (lit < intro.skills.size) {
            lit++
            delay(70)
        }
    }
    Column(Modifier.fillMaxSize().testTag("intro").windowInsetsPadding(WindowInsets.safeDrawing), horizontalAlignment = Alignment.CenterHorizontally) {
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth()) {
            Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).heightIn(min = maxHeight), Arrangement.Center, Alignment.CenterHorizontally) {
                // A phone on its side has room beside the picture and none under it.
                if (low) Row(Modifier.widthIn(max = 860.dp).fillMaxWidth().padding(horizontal = 20.dp), Arrangement.spacedBy(28.dp), Alignment.CenterVertically) {
                    Column(Modifier.weight(1f), horizontalAlignment = Alignment.CenterHorizontally) {
                        Stage(intro, there)
                        Words(intro)
                    }
                    Skills(intro, lit, Modifier.weight(1f).padding(vertical = 12.dp))
                } else Column(Modifier.widthIn(max = 460.dp).fillMaxWidth().padding(horizontal = 24.dp).padding(bottom = 20.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    Stage(intro, there)
                    Words(intro)
                    Skills(intro, lit, Modifier.padding(top = 26.dp))
                }
            }
        }
        PrismButton(
            t("Get started"), { nav.close(entry) },
            Modifier.widthIn(max = 460.dp).fillMaxWidth().padding(horizontal = 20.dp).padding(top = 8.dp, bottom = if (low) 10.dp else 16.dp).testTag("intro.done"),
        )
    }
}

@Composable
private fun Words(intro: Intro) {
    Text(t(intro.title).tied(), Modifier.padding(top = 16.dp).semantics { heading() }, style = Prism.type.h1, align = TextAlign.Center)
    Text(t(intro.lead).tied(), Modifier.padding(top = 6.dp), style = Prism.type.body, color = Prism.colors.text2, align = TextAlign.Center)
}

@Composable
private fun Skills(intro: Intro, lit: Int, modifier: Modifier) = Column(modifier.fillMaxWidth(), Arrangement.spacedBy(16.dp)) {
    intro.skills.forEachIndexed { i, s ->
        val shown = animateFloatAsState(if (i < lit) 1f else 0f, if (Prism.motion.moves) tween(300) else tween(0), label = "row")
        Row(Modifier.fillMaxWidth().graphicsLayer { alpha = shown.value }.semantics(mergeDescendants = true) {}, Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
            Box(Modifier.size(44.dp).background(Prism.colors.ray(i).copy(alpha = if (Prism.colors.dark) 0.18f else 0.15f), Radii.control), Alignment.Center) {
                Icon(s.icon, null, size = 22.dp, tint = Prism.colors.rayInk(i))
            }
            Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
                Text(t(s.title).tied(), style = Prism.type.bodyStrong)
                Text(t(s.detail).tied(), style = Prism.type.small, color = Prism.colors.text2)
            }
        }
    }
}

// ----- the picture -------------------------------------------------------------------------------

/** The light of the tab, as in the bar but large, and the picture it falls on. */
@Composable
private fun Stage(intro: Intro, there: Boolean) {
    val d = LocalDensity.current
    val c = Prism.colors
    val ray = c.ray(intro.tab.ordinal)
    val shines = Prism.motion.shadows
    val light = animateFloatAsState(if (there) 1f else 0f, if (Prism.motion.moves) tween(420, easing = LinearOutSlowInEasing) else tween(0), label = "light")
    // A picture: its words don't grow with the text size.
    CompositionLocalProvider(LocalDensity provides Density(d.density, d.fontScale.coerceAtMost(1.1f))) {
        Box(Modifier.clearAndSetSemantics { }.size(320.dp, 252.dp)) {
            Box(Modifier.fillMaxSize().graphicsLayer { alpha = light.value }.drawBehind {
                val x = center.x
                val cone = Path().apply {
                    moveTo(x - 44.dp.toPx(), 2.dp.toPx())
                    lineTo(x + 44.dp.toPx(), 2.dp.toPx())
                    lineTo(size.width, size.height)
                    lineTo(0f, size.height)
                    close()
                }
                drawPath(cone, Brush.verticalGradient(listOf(ray.copy(alpha = if (c.dark) 0.4f else 0.32f), ray.copy(alpha = 0f))))
                val middle = Offset(x, 4.dp.toPx())
                val r = 84.dp.toPx()
                if (shines) scale(1f, 0.3f, middle) { drawCircle(Brush.radialGradient(0f to ray.copy(alpha = 0.6f), 0.55f to ray.copy(alpha = 0.24f), 1f to ray.copy(alpha = 0f), center = middle, radius = r), r, middle) }
                drawRoundRect(ray, Offset(x - 48.dp.toPx(), 0f), Size(96.dp.toPx(), 5.dp.toPx()), CornerRadius(3.dp.toPx()))
            })
            Box(Modifier.align(Alignment.BottomCenter).size(300.dp, 214.dp), Alignment.Center) {
                when (intro) {
                    Intro.Files -> FilesPicture(there)
                    Intro.Browser -> PagePicture(there)
                    Intro.Send -> RadarPicture()
                }
            }
        }
    }
}

/** Something of the picture comes: 0 to 1, without movement at once. */
@Composable
private fun coming(there: Boolean, after: Int = 0): State<Float> =
    animateFloatAsState(if (there) 1f else 0f, if (!Prism.motion.moves) tween(0) else if (after == 0) spring(Spring.DampingRatioNoBouncy, 170f) else tween(320, after, LinearOutSlowInEasing), label = "picture")

@Composable
private fun Line(width: Dp) = Box(Modifier.size(width, 7.dp).background(Prism.colors.track, CircleShape))

/** What can be played: the colours of the prism and a play sign. */
@Composable
private fun Film(sign: Dp, modifier: Modifier) {
    val c = Prism.colors
    val a = if (c.dark) 0.75f else 0.85f
    Box(modifier.background(Brush.linearGradient(List(3) { c.ray(it).copy(alpha = a) })), Alignment.Center) {
        Box(Modifier.size(sign).background(Color.Black.copy(alpha = 0.38f), CircleShape), Alignment.Center) { Icon("play", null, size = sign * 0.5f, tint = Color.White) }
    }
}

@Composable
private fun Modifier.plate(shape: RoundedCornerShape, edge: Color): Modifier {
    val c = Prism.colors
    return (if (Prism.motion.shadows) shadow(16.dp, shape, clip = false) else this).background(if (c.dark) c.overlay else c.raised, shape).border(1.dp, edge, shape)
}

/** Three files that fan out. */
@Composable
private fun BoxScope.FilesPicture(there: Boolean) {
    val c = Prism.colors
    val out = coming(there)
    File("file-audio", c.tint("type-audio"), -1, out)
    File("file-document", c.tint("type-document"), 1, out)
    val ink = c.tint("type-video")
    val shape = RoundedCornerShape(22.dp)
    Column(Modifier.size(126.dp, 150.dp).plate(shape, ink.copy(alpha = 0.5f)).background(ink.copy(alpha = if (c.dark) 0.13f else 0.09f), shape).padding(11.dp), Arrangement.spacedBy(10.dp)) {
        Film(40.dp, Modifier.fillMaxWidth().height(88.dp).clip(RoundedCornerShape(13.dp)))
        Line(78.dp)
        Line(48.dp)
    }
}

@Composable
private fun File(icon: String, ink: Color, side: Int, out: State<Float>) {
    val c = Prism.colors
    val shape = RoundedCornerShape(22.dp)
    Column(
        Modifier.graphicsLayer {
            rotationZ = 12f * side * out.value
            translationX = 88.dp.toPx() * side * out.value
            translationY = 14.dp.toPx() * out.value
        }.size(98.dp, 122.dp).plate(shape, ink.copy(alpha = 0.5f)).background(ink.copy(alpha = if (c.dark) 0.13f else 0.09f), shape),
        Arrangement.spacedBy(10.dp, Alignment.CenterVertically), Alignment.CenterHorizontally,
    ) {
        Icon(icon, null, Modifier.padding(vertical = 8.dp), size = 38.dp, tint = ink)
        Line(56.dp)
        Line(36.dp)
    }
}

/** A page with a video, and the button that comes with it. */
@Composable
private fun PagePicture(there: Boolean) {
    val c = Prism.colors
    val found = coming(there, after = 520)
    val shape = RoundedCornerShape(24.dp)
    Box(Modifier.size(264.dp, 204.dp)) {
        Column(Modifier.fillMaxSize().plate(shape, c.line2).padding(13.dp), Arrangement.spacedBy(11.dp)) {
            Row(Modifier.fillMaxWidth().height(32.dp).background(c.control, CircleShape).padding(horizontal = 13.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                Icon("lock-closed", null, size = 13.dp, tint = c.text3)
                Line(96.dp)
            }
            Film(44.dp, Modifier.fillMaxWidth().height(104.dp).clip(RoundedCornerShape(15.dp)))
            Line(120.dp)
            Line(72.dp)
        }
        Row(
            Modifier.align(Alignment.BottomEnd).offset(18.dp, 6.dp).graphicsLayer { alpha = found.value }
                .then(if (Prism.motion.shadows) Modifier.shadow(12.dp, Radii.pill, clip = false) else Modifier).background(c.accentSolid, Radii.pill).height(42.dp).padding(start = 17.dp, end = 14.dp),
            Arrangement.spacedBy(9.dp), Alignment.CenterVertically,
        ) {
            Text(t("Download video"), style = Prism.type.buttonSmall, color = c.onAccent, maxLines = 1)
            Icon("download", null, size = 17.dp, tint = c.onAccent)
        }
    }
}
