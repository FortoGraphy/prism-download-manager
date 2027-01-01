package app.prism.mobile

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import app.prism.mobile.core.Phase
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull

/**
 * The way from the system's start picture to the first screen. The system takes its picture away
 * with the first one of the app and shows black until that is really drawn, and the whole screen
 * takes long. So the first one is only the same picture again; the screen comes under it, and
 * when it is drawn and the core has said what there is, it fades away.
 */
@Composable
internal fun Start(app: PrismApp, first: Boolean, content: @Composable () -> Unit) {
    var there by remember { mutableStateOf(!first) }
    var veil by remember { mutableStateOf(first) }
    if (there) content()
    if (!veil) return
    val seen = remember { Animatable(1f) }
    Box(Modifier.fillMaxSize().graphicsLayer { alpha = seen.value }.background(Prism.colors.canvas), Alignment.Center) {
        // The sizes are those the system gives it, see res/drawable/splash.xml.
        Box(Modifier.size(160.dp).clip(CircleShape).background(colorResource(R.color.splash_icon)), Alignment.Center) {
            Image(painterResource(R.drawable.ic_launcher_foreground), null, Modifier.requiredSize(177.6.dp))
        }
    }
    LaunchedEffect(Unit) {
        repeat(2) { withFrameNanos { } }
        there = true
        repeat(2) { withFrameNanos { } }
        withTimeoutOrNull(MOST) { app.store.phase.first { it !is Phase.Starting } }
        seen.animateTo(0f, tween(180))
        veil = false
    }
}

/** A slow start says "Loading" in the screen itself. */
private const val MOST = 800L
