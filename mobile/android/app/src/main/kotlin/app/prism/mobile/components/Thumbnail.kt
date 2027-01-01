package app.prism.mobile.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import coil3.request.crossfade

/**
 * The picture of a file: a video's or image's own picture when there is one, else its icon on a
 * tile of its colour. [model] is an address or a file; a picture that can't load leaves the icon.
 */
@Composable
fun Thumbnail(
    model: Any?,
    icon: String,
    tint: String,
    modifier: Modifier = Modifier,
    width: Dp = 48.dp,
    height: Dp = 48.dp,
    shape: Shape = Radii.control,
    /** "4:05" of a video. */
    badge: String? = null,
) {
    val c = Prism.colors
    val colour = c.tint(tint)
    var loaded by remember(model) { mutableStateOf(false) }
    Box(modifier.size(width, height).clip(shape).background(c.raised).background(colour.copy(alpha = 0.14f)).border(1.dp, c.line, shape), Alignment.Center) {
        // A torrent has one sign everywhere, however it came.
        if (!loaded) Icon(if (icon == "magnet") "torrent" else icon, null, size = (minOf(width, height) * 0.46f).coerceAtMost(40.dp), tint = colour)
        if (model != null) {
            val context = LocalContext.current
            val request = remember(model) { ImageRequest.Builder(context).data(model).crossfade(150).build() }
            AsyncImage(request, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop, onSuccess = { loaded = true })
        }
        if (!badge.isNullOrEmpty()) {
            Text(
                badge,
                Modifier.align(Alignment.BottomEnd).padding(if (width < 80.dp) 3.dp else 4.dp).background(Color.Black.copy(alpha = 0.72f), Radii.small).padding(horizontal = 5.dp, vertical = 1.dp),
                style = Prism.type.caption, color = Color.White, maxLines = 1,
            )
        }
    }
}
