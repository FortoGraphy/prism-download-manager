package app.prism.mobile.feature.onboarding

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.scale
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import app.prism.mobile.R
import app.prism.mobile.components.Text
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.delay

/** Seconds one round takes, and when its parts begin. */
private const val ROUND = 6.4f
private const val PRESS_SHARE = 0.7f
private const val PANEL = 1.1f
private const val PRESS_PRISM = 2.5f
private const val ADDED = 3.0f
private const val LEAVES = 5.7f

/** How far a part that takes [length] seconds from [start] is, softly. */
private fun part(now: Float, start: Float, length: Float = 0.35f) = FastOutSlowInEasing.transform(((now - start) / length).coerceIn(0f, 1f))

/**
 * Sharing into Prism as it goes on this system: a page, its Share button, the system's panel with
 * Prism in it, and the small sheet that says it was added. Without movement the panel stands still.
 */
@Composable
internal fun ShareDemo(plays: Boolean, modifier: Modifier = Modifier) {
    val c = Prism.colors
    val moves = Prism.motion.moves
    // Seconds of the round; read only while drawing.
    val clock = remember { Animatable(0f) }
    LaunchedEffect(plays, moves) {
        if (!moves) clock.snapTo(2.2f) else while (plays) {
            clock.snapTo(0f)
            clock.animateTo(ROUND, tween((ROUND * 1000).toInt(), easing = LinearEasing))
            delay(200)
        }
    }
    val d = LocalDensity.current
    // A picture of a phone: its words don't grow with the text size.
    androidx.compose.runtime.CompositionLocalProvider(LocalDensity provides Density(d.density, d.fontScale.coerceAtMost(1.1f))) {
        Box(
            modifier.clearAndSetSemantics { }.widthIn(max = 300.dp).fillMaxWidth().height(290.dp).clip(RoundedCornerShape(30.dp))
                .background(c.base).border(1.dp, c.line2, RoundedCornerShape(30.dp)),
        ) {
            Page { clock.value }
            // Darker behind the panel.
            Box(Modifier.fillMaxSize().graphicsLayer { alpha = part(clock.value, PANEL) * (1f - part(clock.value, ADDED, 0.3f)) * 0.5f }.background(Color.Black))
            Panel { clock.value }
            Added { clock.value }
        }
    }
}

@Composable
private fun Line(share: Float, height: Int = 9) = Box(Modifier.fillMaxWidth(share).height(height.dp).background(Prism.colors.track, CircleShape))

/** A finger: a circle that comes, presses and goes. */
@Composable
private fun BoxScope.Finger(at: Float, now: () -> Float) {
    val ink = Prism.colors.text
    Box(
        Modifier.align(Alignment.Center).size(46.dp).graphicsLayer {
            val t = now()
            val s = 1.35f - 0.45f * part(t, at - 0.3f, 0.3f) + 0.3f * part(t, at + 0.12f, 0.3f)
            scaleX = s
            scaleY = s
            alpha = 0.3f * part(t, at - 0.3f, 0.25f) * (1f - part(t, at + 0.12f, 0.3f))
        }.background(ink, CircleShape),
    )
}

@Composable
private fun Page(now: () -> Float) {
    val c = Prism.colors
    Column(Modifier.fillMaxSize().padding(18.dp), Arrangement.spacedBy(11.dp)) {
        Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
            Box(Modifier.size(30.dp).background(c.track, CircleShape))
            Column(Modifier.weight(1f), Arrangement.spacedBy(6.dp)) {
                Line(0.55f)
                Line(0.35f, 7)
            }
            Box {
                Box(Modifier.size(40.dp).background(c.control, CircleShape).border(1.dp, c.line2, CircleShape), Alignment.Center) { Icon("share", null, size = 19.dp, tint = c.text) }
                Finger(PRESS_SHARE, now)
            }
        }
        Box(Modifier.fillMaxWidth().height(116.dp).background(c.track, RoundedCornerShape(16.dp)), Alignment.Center) { Icon("play", null, size = 34.dp, tint = c.text3) }
        Line(0.9f)
        Line(0.75f)
        Line(0.82f)
    }
}

@Composable
private fun BoxScope.Panel(now: () -> Float) {
    val c = Prism.colors
    Column(
        Modifier.align(Alignment.BottomCenter).fillMaxWidth().graphicsLayer {
            val t = now()
            translationY = size.height * (1f - part(t, PANEL) + part(t, ADDED - 0.1f, 0.28f))
        }.background(c.overlay, RoundedCornerShape(topStart = 26.dp, topEnd = 26.dp)).border(1.dp, c.line2, RoundedCornerShape(topStart = 26.dp, topEnd = 26.dp)).padding(18.dp),
        Arrangement.spacedBy(14.dp),
    ) {
        Text(t("Share"), style = Prism.type.bodyStrong)
        Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
            Other()
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(7.dp)) {
                Box {
                    Box(
                        Modifier.size(50.dp).graphicsLayer {
                            val s = 1f + 0.1f * part(now(), PANEL + 0.45f, 0.3f)
                            scaleX = s
                            scaleY = s
                        }.clip(CircleShape),
                        Alignment.Center,
                    ) { Launcher() }
                    Finger(PRESS_PRISM, now)
                }
                Text(t("Prism"), style = Prism.type.caption, color = c.text)
            }
            Other()
            Other()
        }
    }
}

/** Prism's own icon as on the phone's screen: both its layers, larger than the circle that shows. */
@Composable
private fun Launcher() {
    Image(painterResource(R.drawable.ic_launcher_background), null, Modifier.size(50.dp).scale(1.5f))
    Image(painterResource(R.drawable.ic_launcher_foreground), null, Modifier.size(50.dp).scale(1.5f))
}

@Composable
private fun Other() = Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(11.dp)) {
    Box(Modifier.size(50.dp).background(Prism.colors.track, CircleShape))
    Box(Modifier.size(34.dp, 7.dp).background(Prism.colors.track, CircleShape))
}

@Composable
private fun BoxScope.Added(now: () -> Float) {
    val c = Prism.colors
    Row(
        Modifier.align(Alignment.BottomCenter).padding(12.dp).fillMaxWidth().graphicsLayer {
            val t = now()
            translationY = (size.height + 24.dp.toPx()) * (1f - part(t, ADDED + 0.1f) + part(t, LEAVES, 0.3f))
        }.background(c.overlay, RoundedCornerShape(22.dp)).border(1.dp, c.accentBorder, RoundedCornerShape(22.dp)).padding(14.dp),
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Box(Modifier.size(38.dp).background(c.accentSoft, RoundedCornerShape(12.dp)), Alignment.Center) { Icon("status-downloading", null, size = 20.dp, tint = c.accent) }
        Column(Modifier.weight(1f), Arrangement.spacedBy(8.dp)) {
            Text(t("Added to downloads"), style = Prism.type.smallStrong)
            Box(Modifier.fillMaxWidth().height(5.dp).background(c.track, CircleShape)) {
                Box(Modifier.fillMaxSize().graphicsLayer {
                    transformOrigin = androidx.compose.ui.graphics.TransformOrigin(0f, 0.5f)
                    scaleX = 0.04f + 0.96f * ((now() - ADDED - 0.5f) / 2f).coerceIn(0f, 1f)
                }.background(c.ray(0), CircleShape))
            }
        }
    }
}
