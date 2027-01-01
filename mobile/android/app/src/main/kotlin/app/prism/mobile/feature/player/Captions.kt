package app.prism.mobile.feature.player

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.components.Text
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.delay

/**
 * The captions over the lower edge of the picture. [lift] is what stands under them (the controls).
 * A screen reader doesn't read them: it would talk over the video.
 */
@Composable
internal fun CaptionLayer(player: PrismPlayer, playing: Boolean, big: Boolean, lift: Dp, modifier: Modifier = Modifier) {
    val lines by player.lines.collectAsStateWithLifecycle()
    val choices by player.prefs.now.collectAsStateWithLifecycle()
    when (val l = lines) {
        Lines.None -> Unit
        is Lines.Timed -> {
            // Paused it still looks now and then: the user may have jumped elsewhere.
            val text by produceState<String?>(null, l, playing) {
                while (true) {
                    value = l.at(player.position)
                    delay(if (playing) 80 else 250)
                }
            }
            text?.let { Shown(it, choices.captionSize, big, lift, modifier) }
        }
        is Lines.Now -> {
            val words = l.cues.mapNotNull { it.text?.toString()?.takeIf(String::isNotBlank) }.joinToString("\n")
            if (words.isNotEmpty()) Shown(words, choices.captionSize, big, lift, modifier)
            Pictures(l.cues, modifier)
        }
    }
}

@Composable
private fun Shown(text: String, size: Int, big: Boolean, lift: Dp, modifier: Modifier) {
    val sp = (if (big) 20f else 15f) * size / 100
    Box(modifier.fillMaxSize().padding(horizontal = 16.dp).padding(bottom = lift + 10.dp).clearAndSetSemantics { }, Alignment.BottomCenter) {
        Column(Modifier.widthIn(max = 640.dp), Arrangement.spacedBy(2.dp), Alignment.CenterHorizontally) {
            Text(
                text, Modifier.background(Color.Black.copy(alpha = 0.74f), RoundedCornerShape(8.dp)).padding(horizontal = 10.dp, vertical = 4.dp),
                style = Prism.type.body.copy(fontSize = sp.sp, lineHeight = (sp * 1.35f).sp, fontWeight = FontWeight(550)), color = Color.White, align = TextAlign.Center,
            )
        }
    }
}

/** Subtitles of films on discs are pictures with their own places. */
@Composable
private fun Pictures(cues: List<androidx.media3.common.text.Cue>, modifier: Modifier) {
    val pictures = cues.filter { it.bitmap != null }
    if (pictures.isEmpty()) return
    BoxWithConstraints(modifier.fillMaxSize().clearAndSetSemantics { }) {
        for (cue in pictures) {
            val bitmap = cue.bitmap ?: continue
            if (cue.size !in 0.01f..1f) continue
            val width = maxWidth * cue.size
            val height = if (cue.bitmapHeight in 0.01f..1f) maxHeight * cue.bitmapHeight else width * bitmap.height / bitmap.width
            Image(
                bitmap.asImageBitmap(), null,
                Modifier.offset(maxWidth * cue.position.coerceIn(0f, 1f), maxHeight * cue.line.coerceIn(0f, 1f)).size(width, height),
            )
        }
    }
}


