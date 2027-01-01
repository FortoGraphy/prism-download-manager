package app.prism.mobile.feature.files

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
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
import androidx.compose.ui.unit.dp
import app.prism.mobile.components.Text
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import coil3.request.crossfade

/** The icon of a kind of file and the name of its colour, as the core has them. */
fun FileKind.look(): Pair<String, String> = when (this) {
    FileKind.Video -> "file-video" to "type-video"
    FileKind.Music -> "file-audio" to "type-audio"
    FileKind.Picture -> "file-image" to "type-image"
    FileKind.Archive -> "file-archive" to "type-archive"
    FileKind.App -> "file-exe" to "type-program"
    FileKind.Other -> "file" to "type-other"
}

/**
 * The picture of a file on the disk (a frame of a video, the cover of a song, a photo); its icon
 * until it is there and when there is none. [changed] is the file's time, 0 when unknown.
 */
@Composable
fun FileThumbnail(path: String, changed: Long, badge: String?, modifier: Modifier = Modifier, shape: Shape = Radii.control, fit: Boolean = false, web: String? = null, icon: String? = null, tint: String? = null) {
    val kind = remember(path) { kindOf(path) }
    val look = kind.look()
    val c = Prism.colors
    val colour = c.tint(tint ?: look.second)
    val context = LocalContext.current
    var loaded by remember(path, changed) { mutableStateOf(false) }
    var none by remember(path, changed) { mutableStateOf(false) }
    val own = kind == FileKind.Video || kind == FileKind.Music || kind == FileKind.Picture
    BoxWithConstraints(modifier.clip(shape).then(if (fit) Modifier else Modifier.background(colour.copy(alpha = 0.14f)).border(1.dp, c.line, shape)), Alignment.Center) {
        if (!loaded && !fit) Icon(icon ?: look.first, null, size = (minOf(maxWidth, maxHeight) * 0.46f).coerceAtMost(48.dp), tint = colour)
        // A song without a cover in it has the one of the page it came from.
        val request = remember(path, changed, none) {
            if (own && !none) thumbnail(context, path, changed) else web?.let { ImageRequest.Builder(context).data(it).crossfade(120).build() }
        }
        if (request != null) AsyncImage(
            request, null, Modifier.fillMaxSize(), contentScale = if (fit) ContentScale.Fit else ContentScale.Crop,
            onSuccess = { loaded = true }, onError = { if (own && !none) none = true },
        )
        if (!badge.isNullOrEmpty()) Text(
            badge, Modifier.align(Alignment.BottomEnd).padding(if (maxWidth < 80.dp) 3.dp else 6.dp).background(Color.Black.copy(alpha = 0.72f), Radii.small).padding(horizontal = 5.dp, vertical = 1.dp),
            style = Prism.type.caption, color = Color.White, maxLines = 1,
        )
    }
}
