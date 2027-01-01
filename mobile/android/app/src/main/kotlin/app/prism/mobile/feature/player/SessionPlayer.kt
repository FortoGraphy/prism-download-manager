package app.prism.mobile.feature.player

import android.graphics.Bitmap
import android.net.Uri
import android.os.Looper
import androidx.annotation.OptIn
import androidx.core.net.toUri
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackParameters
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer
import androidx.media3.common.util.BitmapLoader
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.CommandButton
import androidx.media3.session.MediaSession
import app.prism.mobile.PrismApp
import app.prism.mobile.feature.files.thumbnail
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.Links
import app.prism.mobile.nav.Route
import coil3.SingletonImageLoader
import coil3.request.ErrorResult
import coil3.request.ImageRequest
import coil3.request.SuccessResult
import coil3.request.allowHardware
import coil3.toBitmap
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.SettableFuture
import kotlinx.coroutines.launch

/**
 * The player as the system sees it: the lock screen, the notification, headset buttons, a watch.
 * It shows the state of [PrismPlayer] also while the next video is only being found, so the
 * notification never disappears between two of them.
 */
@OptIn(UnstableApi::class)
internal class SessionPlayer(private val player: PrismPlayer) : SimpleBasePlayer(Looper.getMainLooper()) {
    fun refresh() = invalidateState()

    override fun getState(): State {
        val s = player.state.value ?: return State.Builder().setAvailableCommands(Player.Commands.EMPTY).build()
        val commands = Player.Commands.Builder().addAll(
            COMMAND_PLAY_PAUSE, COMMAND_PREPARE, COMMAND_STOP, COMMAND_RELEASE, COMMAND_GET_CURRENT_MEDIA_ITEM, COMMAND_GET_TIMELINE, COMMAND_GET_METADATA, COMMAND_GET_AUDIO_ATTRIBUTES, COMMAND_SET_SPEED_AND_PITCH,
        ).apply {
            if (!s.live) addAll(COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM, COMMAND_SEEK_BACK, COMMAND_SEEK_FORWARD)
            addAll(COMMAND_SEEK_TO_PREVIOUS)
            if (s.hasNext) addAll(COMMAND_SEEK_TO_NEXT, COMMAND_SEEK_TO_NEXT_MEDIA_ITEM)
        }.build()
        val exo = player.video
        val at = player.position
        val runs = s.phase == Phase.Playing
        val meta = MediaMetadata.Builder().setTitle(shown(s.track.called)).setArtist(s.track.by?.let(::shown))
            // Only a name for the picture; [Covers] knows which one it is.
            .setArtworkUri("prism:cover?of=${s.track.id.hashCode()}".toUri()).build()
        val item = MediaItemData.Builder(s.track.id).setMediaItem(MediaItem.Builder().setMediaId(s.track.id.hashCode().toString()).setMediaMetadata(meta).build()).setMediaMetadata(meta)
            .setIsSeekable(!s.live && s.length > 0).setIsDynamic(s.live).setDurationUs(if (s.live || s.length <= 0) C.TIME_UNSET else s.length * 1000).build()
        return State.Builder().setAvailableCommands(commands)
            .setPlaylist(listOf(item)).setCurrentMediaItemIndex(0)
            .setPlayWhenReady(s.wants && s.phase != Phase.Failed, PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
            .setPlaybackState(
                when (s.phase) {
                    Phase.Playing, Phase.Paused -> STATE_READY
                    Phase.Loading, Phase.Buffering, Phase.Offline -> STATE_BUFFERING
                    Phase.Ended -> STATE_ENDED
                    Phase.Failed -> STATE_IDLE
                },
            )
            .setPlaybackSuppressionReason(exo?.playbackSuppressionReason ?: PLAYBACK_SUPPRESSION_REASON_NONE)
            .setPlaybackParameters(PlaybackParameters(s.speed)).setSeekBackIncrementMs(player.skipSeconds * 1000L).setSeekForwardIncrementMs(player.skipSeconds * 1000L)
            .setContentPositionMs(if (runs) PositionSupplier.getExtrapolating(at, s.speed) else PositionSupplier.getConstant(at))
            .setContentBufferedPositionMs { maxOf(player.buffered, player.position) }
            .apply { exo?.let { setAudioAttributes(it.audioAttributes) } }
            .build()
    }

    override fun handleSetPlayWhenReady(playWhenReady: Boolean): ListenableFuture<*> = done { if (playWhenReady) player.resume() else player.pause() }

    override fun handlePrepare(): ListenableFuture<*> = done { if (player.state.value?.phase == Phase.Failed) player.retry() }

    override fun handleStop(): ListenableFuture<*> = done { player.pause() }

    override fun handleRelease(): ListenableFuture<*> = done { }

    override fun handleSetPlaybackParameters(p: PlaybackParameters): ListenableFuture<*> = done { player.speed(p.speed) }

    override fun handleSeek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int): ListenableFuture<*> = done {
        when (seekCommand) {
            COMMAND_SEEK_TO_NEXT, COMMAND_SEEK_TO_NEXT_MEDIA_ITEM -> player.next()
            COMMAND_SEEK_TO_PREVIOUS, COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM -> player.previous()
            else -> if (positionMs != C.TIME_UNSET) player.seek(positionMs)
        }
    }

    private inline fun done(what: () -> Unit): ListenableFuture<*> {
        what()
        return Futures.immediateVoidFuture()
    }
}

/** The cover for the notification and the lock screen, from the same place as on the screens. */
@OptIn(UnstableApi::class)
private class Covers(private val app: PrismApp) : BitmapLoader {
    override fun supportsMimeType(mimeType: String) = false

    override fun decodeBitmap(data: ByteArray): ListenableFuture<Bitmap> = Futures.immediateFailedFuture(UnsupportedOperationException())

    override fun loadBitmap(uri: Uri): ListenableFuture<Bitmap> {
        val out = SettableFuture.create<Bitmap>()
        app.scope.launch {
            val track = app.player.state.value?.track
            val picture = track?.let { it.picture ?: (it.source as? Source.File)?.let { f -> thumbnail(app, f.path) } }
            // Asked for a track that is gone already: a new question comes for the new one.
            if (picture == null || uri.getQueryParameterOrNull("of") != track.id.hashCode().toString()) {
                out.setException(java.io.FileNotFoundException())
                return@launch
            }
            val request = if (picture is ImageRequest) picture.newBuilder() else ImageRequest.Builder(app).data(picture)
            when (val r = SingletonImageLoader.get(app).execute(request.size(512).allowHardware(false).build())) {
                is SuccessResult -> out.set(r.image.toBitmap())
                is ErrorResult -> out.setException(r.throwable)
            }
        }
        return out
    }

    private fun Uri.getQueryParameterOrNull(name: String) = schemeSpecificPart.substringAfter("$name=", "").ifEmpty { null }
}

@OptIn(UnstableApi::class)
internal fun mediaSession(app: PrismApp, p: SessionPlayer): MediaSession = MediaSession.Builder(app, p).setId("prism")
    .setSessionActivity(Links.pending(app, Route("player"))).setBitmapLoader(Covers(app)).setMediaButtonPreferences(buttons(app.player.state.value)).build()

/** For music the neighbours in the queue, for videos jumps of a few seconds; the system adds play. */
@OptIn(UnstableApi::class)
internal fun buttons(s: Playing?): List<CommandButton> {
    fun button(icon: Int, command: Int, name: String, slot: Int) = CommandButton.Builder(icon).setPlayerCommand(command).setDisplayName(name).setSlots(slot).build()
    return if (s == null || s.live) emptyList() else if (s.track.music || s.queue.size > 1) listOf(
        button(CommandButton.ICON_PREVIOUS, Player.COMMAND_SEEK_TO_PREVIOUS, t("Previous"), CommandButton.SLOT_BACK),
        button(CommandButton.ICON_NEXT, Player.COMMAND_SEEK_TO_NEXT, t("Next"), CommandButton.SLOT_FORWARD),
    ) else listOf(
        button(CommandButton.ICON_SKIP_BACK, Player.COMMAND_SEEK_BACK, t("Skip back"), CommandButton.SLOT_BACK),
        button(CommandButton.ICON_SKIP_FORWARD, Player.COMMAND_SEEK_FORWARD, t("Skip forward"), CommandButton.SLOT_FORWARD),
    )
}
