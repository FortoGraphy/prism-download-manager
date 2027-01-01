package app.prism.mobile.feature.player

import android.content.Context
import android.net.Uri
import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.exoplayer.DefaultRendererCapabilitiesList
import androidx.media3.exoplayer.LoadControl
import androidx.media3.exoplayer.hls.HlsMediaSource
import androidx.media3.exoplayer.source.MediaSource
import androidx.media3.exoplayer.source.MergingMediaSource
import androidx.media3.exoplayer.source.ProgressiveMediaSource
import androidx.media3.exoplayer.source.preload.PreloadException
import androidx.media3.exoplayer.source.preload.PreloadMediaSource
import androidx.media3.exoplayer.trackselection.TrackSelector
import androidx.media3.exoplayer.upstream.BandwidthMeter
import androidx.media3.exoplayer.upstream.DefaultLoadErrorHandlingPolicy
import androidx.media3.extractor.DefaultExtractorsFactory
import androidx.media3.extractor.mp3.Mp3Extractor
import app.prism.mobile.core.ffi.PlayStream
import app.prism.mobile.core.ffi.Playback
import java.io.File

/** Makes what ExoPlayer reads: a file, separate picture and sound of an online video, a live stream. */
@OptIn(UnstableApi::class)
internal class Streams(
    private val context: Context,
    /** Whether what is watched may be kept: not while Prism Tube remembers nothing. */
    private val keeps: () -> Boolean,
) {
    private val connections = Connections()

    private fun extractors() = DefaultExtractorsFactory()
        // Old MP3 and AAC files have no table of positions; without this they couldn't be jumped in.
        .setConstantBitrateSeekingEnabled(true)
        .setMp3ExtractorFlags(Mp3Extractor.FLAG_ENABLE_CONSTANT_BITRATE_SEEKING_ALWAYS)

    /** A dropped connection is tried again for a while before the player hears of it. */
    private val patience = object : DefaultLoadErrorHandlingPolicy() {
        override fun getMinimumLoadableRetryCount(dataType: Int) = 4
    }

    fun file(path: String): MediaSource =
        ProgressiveMediaSource.Factory(DefaultDataSource.Factory(context), extractors()).createMediaSource(MediaItem.fromUri(Uri.fromFile(File(path))))

    /** @param quality an index in `qualities`, `null` = no picture. @param sound an index in `sounds`. */
    fun online(p: Playback, quality: Int?, sound: Int): MediaSource? {
        val client = connections.client(p.proxy)
        val hls = p.hls
        if (hls != null && (p.live || p.qualities.isEmpty() && p.sounds.isEmpty())) {
            return HlsMediaSource.Factory(PartSource.Factory(client, p.headers)).setLoadErrorHandlingPolicy(patience)
                .createMediaSource(MediaItem.Builder().setUri(hls).setMimeType(MimeTypes.APPLICATION_M3U8).build())
        }
        fun from(s: PlayStream): DataSource.Factory {
            val part = s.partSize?.toLong()
            val key = if (p.live || !keeps()) null else keyOf(p.id, s)
            val watched = if (key == null) null else Watched.of(context)
            return if (key == null || watched == null) PartSource.Factory(client, p.headers, part)
            else watched.over(PartSource.Factory(client, p.headers, part, steady = true), key)
        }
        fun one(s: PlayStream) = ProgressiveMediaSource.Factory(from(s), extractors()).setLoadErrorHandlingPolicy(patience)
            .createMediaSource(MediaItem.Builder().setUri(s.url).setMimeType(s.mime).build())
        val audio = p.sounds.getOrNull(sound)?.audio
        // Only the sound: the smallest joined file when there is no sound of its own.
        val picture = p.qualities.getOrNull(quality ?: if (audio == null) p.qualities.lastIndex else -1)
        return when {
            picture == null -> audio?.let(::one)
            picture.withSound || audio == null -> one(picture.video)
            else -> MergingMediaSource(true, true, one(picture.video), one(audio))
        }
    }
}

/**
 * Loads a source aside, from the place where the player is, and says when it has enough for the
 * player to change over without a gap. Used on the main thread; ExoPlayer calls it on its own.
 */
@OptIn(UnstableApi::class)
internal class Ahead(
    context: Context,
    source: MediaSource,
    selector: TrackSelector,
    bandwidth: BandwidthMeter,
    loads: LoadControl,
    looper: Looper,
    /** Milliseconds that must be ready behind the start; asked on the thread of the player. */
    private val enough: () -> Long,
    private val onReady: () -> Unit,
    private val onFailed: () -> Unit,
) {
    private val main = android.os.Handler(Looper.getMainLooper())
    private val capabilities = DefaultRendererCapabilitiesList.Factory(context).createRendererCapabilitiesList()
    private var over = false

    private val control = object : PreloadMediaSource.PreloadControl {
        override fun onSourcePrepared(source: PreloadMediaSource) = true
        override fun onTracksSelected(source: PreloadMediaSource) = true
        override fun onContinueLoadingRequested(source: PreloadMediaSource, bufferedDurationUs: Long): Boolean {
            if (bufferedDurationUs / 1000 < enough()) return true
            tell(onReady)
            return false
        }
        override fun onUsedByPlayer(source: PreloadMediaSource) = Unit
        override fun onLoadedToTheEndOfSource(source: PreloadMediaSource) = tell(onReady)
        override fun onPreloadError(error: PreloadException, source: PreloadMediaSource) = tell(onFailed)
    }

    val source: PreloadMediaSource = PreloadMediaSource.Factory(
        ProgressiveMediaSource.Factory(DefaultDataSource.Factory(context)), control, selector, bandwidth, capabilities.rendererCapabilities, loads, looper,
    ).createMediaSource(source)

    fun start(fromMs: Long) = source.preload(if (fromMs <= 0) C.TIME_UNSET else fromMs * 1000)

    /** Told once, and never after [close]. */
    private fun tell(what: () -> Unit) {
        main.post {
            if (!over) {
                over = true
                what()
            }
        }
    }

    /** @param used the player has the source now and lets go of it by itself. */
    fun close(used: Boolean) {
        over = true
        if (!used) source.releasePreloadMediaSource()
        capabilities.release()
    }
}
