package app.prism.mobile.feature.player

import android.app.ActivityManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.SystemClock
import android.util.Log
import androidx.annotation.OptIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.Format
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.TrackSelectionOverride
import androidx.media3.common.Tracks
import androidx.media3.common.VideoSize
import androidx.media3.common.text.CueGroup
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.HttpDataSource
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.SeekParameters
import androidx.media3.exoplayer.analytics.PlayerId
import androidx.media3.exoplayer.source.MediaSource
import androidx.media3.exoplayer.trackselection.DefaultTrackSelector
import androidx.media3.exoplayer.upstream.DefaultBandwidthMeter
import androidx.media3.session.MediaController
import androidx.media3.session.MediaSession
import androidx.media3.session.SessionToken
import app.prism.mobile.PrismApp
import app.prism.mobile.core.Problem
import app.prism.mobile.core.Via
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.Playback
import app.prism.mobile.i18n.I18n
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.prism
import com.google.common.util.concurrent.ListenableFuture
import java.io.File
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout

/** The player of the app, see `README.md` of this folder. Everything on the main thread. */
val Context.player: PrismPlayer get() = PrismPlayer.of(prism)

val LocalPlayer: PrismPlayer @Composable get() = LocalContext.current.player

@OptIn(UnstableApi::class)
class PrismPlayer private constructor(private val app: PrismApp) {
    private val scope = app.scope
    private val _state = MutableStateFlow<Playing?>(null)

    /** What is being played; `null` = nothing, and nothing is kept in the memory then. */
    val state: StateFlow<Playing?> = _state.asStateFlow()

    private val _lines = MutableStateFlow<Lines>(Lines.None)

    /** The chosen captions. */
    val lines: StateFlow<Lines> = _lines.asStateFlow()

    private val _jumped = MutableStateFlow<SkipPart?>(null)

    /** A part that was just jumped over, for a few seconds. */
    val jumped: StateFlow<SkipPart?> = _jumped.asStateFlow()

    /** Where the user stopped in files. */
    val positions = Positions(File(app.filesDir, "player/positions").also { it.parentFile?.mkdirs() }, scope)
    val prefs = PlayerPrefs(app)

    /** Draws the picture; screens only give it a surface. */
    var video by mutableStateOf<ExoPlayer?>(null)
        private set

    /** How many screens show the whole player now; the small one hides then. */
    var views by mutableIntStateOf(0)
        internal set

    /** The touch lock of the full screen. */
    var locked by mutableStateOf(false)
        internal set

    val look: StateFlow<PlayerLook> = app.store.settings.map { PlayerLook.of(it) }.stateIn(scope, SharingStarted.Eagerly, PlayerLook())

    private class Engine(val exo: ExoPlayer, val selector: DefaultTrackSelector, val bandwidth: DefaultBandwidthMeter, val loads: DefaultLoadControl)

    private val streams = Streams(app) { app.store.settings.value?.mobile?.tube?.history != false }
    private val caps = Caps(app)
    private var engine: Engine? = null
    private val exo: ExoPlayer? get() = engine?.exo
    private var session: Pair<MediaSession, SessionPlayer>? = null
    private var controller: ListenableFuture<MediaController>? = null

    private var playback: Playback? = null
    private var opening: Job? = null
    private var ticking: Job? = null
    private var captioning: Job? = null
    private var waiting: Job? = null
    private var sleeping: Job? = null
    private var changing: Job? = null
    private var ahead: Ahead? = null

    /** One question about addresses at a time; the core and the video site are asked gently. */
    private val asking = Mutex()
    private var soon: Pair<String, Deferred<Playback>>? = null

    /** Where to start once it can; until then the screen shows this position. */
    private var startAt = 0L
    private var fresh = false
    private var tries = 0
    private var goodSince = 0L
    private var savedAt = 0L
    private var askedMore: String? = null

    /** The user came into this part on purpose: it isn't jumped over. */
    private var allowed: SkipPart? = null

    /** Where the file that plays was when it was opened. */
    private var reading: String? = null

    /** The order before shuffling. */
    private var ordered: List<Track>? = null
    private val lowered = HashSet<Int>()

    init {
        scope.launch { app.visible.collect(::seen) }
        scope.launch(Dispatchers.Default) { follow() }
    }

    // ----- playing ------------------------------------------------------------------------------

    /**
     * Plays [tracks] from the one [at]. The one that is playing already goes on, only its queue
     * changes. @param from seconds; without them it goes on where the user stopped last time.
     */
    fun play(tracks: List<Track>, at: Int = 0, from: Int? = null, start: Boolean = true) {
        val track = tracks.getOrNull(at) ?: return
        val now = _state.value
        ordered = null
        if (now != null && now.track.id == track.id && from == null && now.phase != Phase.Failed && now.phase != Phase.Ended) {
            update { copy(queue = tracks, at = at, shuffled = false) }
            if (start) resume()
            return
        }
        go(tracks, at, from?.let { it * 1000L }, start)
    }

    private fun go(queue: List<Track>, at: Int, from: Long?, start: Boolean) {
        remember()
        val old = _state.value
        val track = queue[at]
        quiet()
        playback = null
        fresh = false
        tries = 0
        askedMore = null
        allowed = null
        lowered.clear()
        startAt = from ?: 0
        _lines.value = Lines.None
        _state.value = Playing(
            track, queue, at, wants = start, length = ((track.seconds ?: 0.0) * 1000).toLong(), speed = old?.speed ?: 1f, muted = old?.muted == true,
            repeat = old?.repeat ?: Repeat.Off, shuffled = old?.shuffled == true && ordered != null, sleep = old?.sleep,
        )
        val e = engine()
        // The picture of the last one must not stand under the name of this one.
        e.exo.clearMediaItems()
        e.exo.setScrubbingModeEnabled(false)
        e.exo.trackSelectionParameters = e.exo.trackSelectionParameters.buildUpon().clearOverrides()
            .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true).setTrackTypeDisabled(C.TRACK_TYPE_VIDEO, track.music || !app.visible.value).build()
        e.exo.setAudioAttributes(attributes(track.music), true)
        connect()
        tellSystem()
        open(from)
    }

    /** Stops what still runs for the track before. */
    private fun quiet() {
        opening?.cancel()
        captioning?.cancel()
        waiting?.cancel()
        dropAhead()
        _jumped.value = null
    }

    private fun open(from: Long?) {
        val track = _state.value?.track ?: return
        opening?.cancel()
        opening = scope.launch {
            try {
                when (val s = track.source) {
                    is Source.File -> openFile(track, s.path, from)
                    is Source.Online -> openOnline(track, s, from)
                }
            } catch (e: CancellationException) {
                // A time limit is also a cancellation, but this one is ours to say.
                if (e is TimeoutCancellationException) fail(Problem.of(e)) else throw e
            } catch (e: Exception) {
                fail(Problem.of(e))
            }
        }
    }

    private suspend fun openFile(track: Track, path: String, from: Long?) {
        val there = withContext(Dispatchers.IO) { File(path).let { it.isFile && it.canRead() } }
        if (!there) return fail(Problem(Problem.plain(GONE), Fix.NONE))
        val known = if (from != null || !remembers) null else {
            positions.ready()
            positions[path]
        }
        startAt = from ?: known?.let { it.at * 1000L } ?: 0
        reading = path
        start(streams.file(path))
        // Subtitles beside the video; the file plays without waiting for them.
        captioning = scope.launch {
            val files = try {
                app.core.call { it.subtitleFiles(path) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                Log.i("Prism", "subtitles beside the file can't be read", e)
                return@launch
            }
            if (files.isEmpty()) return@launch
            val found = files.map { f ->
                CaptionChoice(languageName(f.language) ?: File(f.path).name, languageName(f.language)?.let { File(f.path).name }, f.language, CaptionChoice.From.File(f.path))
            }
            update { copy(captions = found + captions.filter { it.from !is CaptionChoice.From.File }) }
            chooseCaptionOfFile()
        }
    }

    private suspend fun openOnline(track: Track, source: Source.Online, from: Long?) {
        val again = fresh
        val p = ask(track, source, again)
        val old = playback
        playback = p
        // Its page may be gone before it could say the name.
        if (track.title.isBlank()) named(Track(track.id, p.title, source, page = track.page))
        startAt = from ?: p.start?.let { it.toLong() * 1000 } ?: 0
        val now = _state.value ?: return
        // After a new question everything stays as the user chose it; 0 lines are only the sound.
        val chosen = if (old == null) null else now.qualities.getOrNull(now.quality)?.lines
        val quality = if (track.music || chosen == 0 && p.sounds.isNotEmpty()) null else {
            chosen?.let { l -> p.qualities.indexOfFirst { it.lines.toInt() <= l }.takeIf { it >= 0 } } ?: p.preferred.toInt().takeIf { it in p.qualities.indices }
        }
        val language = now.sounds.getOrNull(now.sound)?.language
        val sound = if (old == null) 0 else p.sounds.indexOfFirst { it.language == language }.coerceAtLeast(0)
        val streams = withContext(Dispatchers.IO) { streams.online(p, quality, sound) }
            ?: return fail(Problem(Problem.plain(NOTHING), Fix.NONE))
        val stream = p.hls != null && (p.live || p.qualities.isEmpty() && p.sounds.isEmpty())
        val onlySound = p.sounds.isNotEmpty() && !stream
        update {
            copy(
                notice = p.notice, live = p.live, length = p.duration?.let { (it * 1000).toLong() }?.takeIf { it > 0 && !p.live } ?: length,
                qualities = if (stream) qualities else p.qualities.map { QualityChoice(it.label, it.lines.toInt()) } + if (onlySound) listOf(QualityChoice("", 0)) else emptyList(),
                quality = if (stream) maxOf(0, this.quality) else quality ?: if (onlySound) p.qualities.size else 0,
                sounds = if (stream) sounds else p.sounds.mapIndexed { i, s ->
                    SoundChoice(languageName(s.language).orEmpty(), s.language, SoundChoice.From.Core(i))
                },
                sound = if (stream) this.sound else sound,
                captions = p.captions.mapIndexed { i, c -> CaptionChoice(c.name?.takeIf { it.isNotBlank() } ?: languageName(c.language) ?: c.language, if (c.auto) AUTO else null, c.language, CaptionChoice.From.Core(i)) },
            )
        }
        start(streams)
        if (old == null) p.caption?.toInt()?.let(::caption)
    }

    /** The addresses of a track: what was asked for ahead, or a new question. */
    private suspend fun ask(track: Track, source: Source.Online, fresh: Boolean): Playback {
        soon?.let { (id, answer) ->
            soon = null
            if (id == track.id && !fresh) {
                try {
                    return answer.await()
                } catch (e: CancellationException) {
                    // Cancelled is this coroutine, or only the question ahead: then ask anew.
                    if (!answer.isCancelled) throw e
                } catch (_: Exception) {
                    // A new question may do better.
                }
            } else answer.cancel()
        }
        return load(source, fresh)
    }

    private suspend fun load(source: Source.Online, fresh: Boolean): Playback = asking.withLock {
        withTimeout(LOAD_LIMIT) { source.load(caps.read(), fresh) }
    }

    private fun start(source: MediaSource) {
        val exo = exo ?: return
        val s = _state.value ?: return
        exo.setWakeMode(if (s.track.source is Source.File) C.WAKE_MODE_LOCAL else C.WAKE_MODE_NETWORK)
        exo.setSeekParameters(SeekParameters.EXACT)
        exo.setMediaSource(source, startAt)
        exo.setPlaybackSpeed(s.speed)
        exo.volume = if (s.muted) 0f else 1f
        exo.playWhenReady = s.wants
        exo.prepare()
    }

    fun toggle() {
        val s = _state.value ?: return
        if (s.running || s.wants && (s.phase == Phase.Loading || s.phase == Phase.Offline)) pause() else resume()
    }

    fun pause() {
        update { copy(wants = false, phase = if (phase == Phase.Playing || phase == Phase.Buffering) Phase.Paused else phase) }
        exo?.pause()
        remember()
    }

    fun resume() {
        val s = _state.value ?: return
        val exo = exo ?: return
        update { copy(wants = true) }
        when (s.phase) {
            Phase.Failed -> retry()
            Phase.Ended -> {
                exo.seekTo(0)
                exo.play()
            }
            Phase.Loading, Phase.Offline -> exo.playWhenReady = true
            else -> if (expired()) renew() else exo.play()
        }
    }

    /** "Try again" after an error. */
    fun retry() {
        val s = _state.value ?: return
        val at = position
        update { copy(phase = Phase.Loading, problem = null, lack = null, wants = true) }
        tries = 0
        fresh = s.track.source is Source.Online && playback != null
        open(at.takeIf { it > 0 })
    }

    private fun expired(): Boolean = _state.value?.track?.source is Source.Online && (playback?.expiresAt ?: Long.MAX_VALUE) < System.currentTimeMillis() + 5_000

    /** The addresses don't work any more: new ones, and on from the same place. */
    private fun renew() {
        val at = position
        dropAhead()
        fresh = true
        startAt = at
        update { copy(phase = Phase.Loading, problem = null) }
        open(if (_state.value?.live == true) null else at)
    }

    /** Ends playing and gives everything back; the small player goes away too. */
    fun stop() {
        remember()
        quiet()
        ticking?.cancel()
        sleeping?.cancel()
        soon?.second?.cancel()
        soon = null
        _state.value = null
        _lines.value = Lines.None
        locked = false
        playback = null
        ordered = null
        controller?.let(MediaController::releaseFuture)
        controller = null
        session?.let { (s, p) ->
            s.release()
            p.release()
        }
        session = null
        app.stopService(Intent(app, PlaybackService::class.java))
        video = null
        engine?.exo?.release()
        engine = null
    }

    // ----- moving in it -------------------------------------------------------------------------

    /** Milliseconds from the start. */
    val position: Long
        get() {
            val exo = exo ?: return 0
            return if (exo.mediaItemCount == 0) startAt else exo.currentPosition.coerceAtLeast(0)
        }

    val buffered: Long get() = exo?.takeIf { it.mediaItemCount > 0 }?.bufferedPosition ?: 0

    fun seek(ms: Long) {
        val s = _state.value ?: return
        val exo = exo ?: return
        val to = ms.coerceIn(0, if (s.length > 0) s.length else Long.MAX_VALUE)
        allowed = s.skips.firstOrNull { to >= it.start * 1000 - 200 && to < it.end * 1000 }
        _jumped.value = null
        if (exo.mediaItemCount == 0) {
            startAt = to
            opening?.takeIf { it.isActive && s.phase == Phase.Loading }?.let { open(to) }
        } else {
            exo.seekTo(to)
            if (s.phase == Phase.Ended && s.wants) exo.play()
        }
        remember(to)
        tellSystem()
    }

    /** A live stream from the present again. */
    fun live() {
        exo?.seekToDefaultPosition()
        resume()
    }

    fun skip(seconds: Int) = seek(position + seconds * 1000L)

    /** While a finger holds the bar over a file, the picture follows it. */
    fun scrubbing(on: Boolean) {
        if (!on || _state.value?.track?.source is Source.File) exo?.setScrubbingModeEnabled(on)
    }

    fun speed(to: Float) {
        val speed = to.coerceIn(SPEEDS.first(), SPEEDS.last())
        exo?.setPlaybackSpeed(speed)
        update { copy(speed = speed) }
    }

    /** Faster while a finger holds the picture; `null` = as it was. Doesn't change the chosen speed. */
    fun hold(speed: Float?) {
        exo?.setPlaybackSpeed(speed ?: _state.value?.speed ?: 1f)
    }

    fun mute(on: Boolean) {
        exo?.volume = if (on) 0f else 1f
        update { copy(muted = on) }
    }

    // ----- the queue ----------------------------------------------------------------------------

    fun next() {
        val s = _state.value ?: return
        val to = if (s.at < s.queue.lastIndex) s.at + 1 else if (s.repeat == Repeat.All && s.queue.size > 1) 0 else return
        jump(to)
    }

    /** To the start; from its first seconds to the one before. */
    fun previous() {
        val s = _state.value ?: return
        if (position > 4000 || !s.hasPrevious) return seek(0)
        jump(if (s.at > 0) s.at - 1 else s.queue.lastIndex)
    }

    fun jump(index: Int) {
        val s = _state.value ?: return
        if (index in s.queue.indices) go(s.queue, index, null, true)
    }

    fun add(track: Track) = insert(track, last = true)

    fun addNext(track: Track) = insert(track, last = false)

    private fun insert(track: Track, last: Boolean) {
        val s = _state.value ?: return play(listOf(track))
        if (track.id == s.track.id) return
        // Once in the queue is enough: it moves to its new place.
        val rest = s.queue.filterIndexed { i, x -> i <= s.at || x.id != track.id }
        ordered = ordered?.let { it.filter { x -> x.id != track.id } + track }
        update { copy(queue = if (last) rest + track else rest.toMutableList().apply { add(s.at + 1, track) }) }
        unask()
    }

    /** What stands around a file that was opened alone; what is playing doesn't notice. */
    fun around(tracks: List<Track>) {
        val s = _state.value ?: return
        val at = tracks.indexOfFirst { it.id == s.track.id }
        if (at >= 0 && s.queue.size == 1) update { copy(queue = tracks.toMutableList().also { it[at] = track }, at = at) }
    }

    fun remove(index: Int) {
        val s = _state.value ?: return
        if (index == s.at || index !in s.queue.indices) return
        val gone = s.queue[index]
        ordered = ordered?.filter { it.id != gone.id }
        update { copy(queue = queue.filterIndexed { i, _ -> i != index }, at = if (index < at) at - 1 else at) }
        unask()
    }

    fun move(from: Int, to: Int) {
        val s = _state.value ?: return
        if (from !in s.queue.indices || to !in s.queue.indices || from == to) return
        val list = s.queue.toMutableList()
        list.add(to, list.removeAt(from))
        update { copy(queue = list, at = list.indexOfFirst { it === s.track }) }
        unask()
    }

    fun repeat(how: Repeat) = update { copy(repeat = how) }

    fun shuffle(on: Boolean) {
        val s = _state.value ?: return
        if (on == s.shuffled) return
        if (on) {
            ordered = s.queue
            update { copy(queue = listOf(track) + (queue - track).shuffled(), at = 0, shuffled = true) }
        } else {
            val old = ordered ?: s.queue
            ordered = null
            update { copy(queue = old, at = old.indexOfFirst { it.id == track.id }.coerceAtLeast(0), shuffled = false) }
        }
        unask()
    }

    /**
     * Files that were deleted or renamed can't stay in the queue.
     *
     * @param forget Also where they were stopped; not while the deleted ones can still come back.
     */
    fun filesChanged(gone: Set<String>, renamed: Map<String, Track> = emptyMap(), forget: Boolean = true) {
        // Before their places are forgotten, or the end of playing would remember this one again.
        if (_state.value?.track?.id in gone) stop()
        if (forget) gone.forEach(positions::forget)
        renamed.forEach { (old, new) -> positions.moved(old, new.id) }
        val s = _state.value ?: return
        if (s.queue.none { it.id in gone || it.id in renamed }) return
        fun List<Track>.changed() = filter { it.id !in gone }.map { renamed[it.id] ?: it }
        ordered = ordered?.changed()
        val list = s.queue.changed()
        val track = renamed[s.track.id] ?: s.track
        // The opened file goes on playing under its new name.
        update { copy(queue = list, track = track, at = list.indexOfFirst { it.id == track.id }.coerceAtLeast(0)) }
    }

    /**
     * What the list knows of the files in the queue: one that is renamed or moved there is called so
     * at once, on every screen and in the notification.
     */
    private suspend fun follow() = state.map { it?.queue }.distinctUntilChanged { a, b -> a === b }.collectLatest { queue ->
        val files = queue.orEmpty().mapNotNullTo(HashSet()) { (it.source as? Source.File)?.path }
        if (files.isEmpty()) return@collectLatest
        var known = emptyList<Item>()
        app.store.items.collect { items ->
            if (known.isEmpty()) known = items.all.filter { it.path in files }
            else {
                val new = known.mapNotNull { was -> items[was.id]?.takeIf { it !== was && (it.path != was.path || it.media?.title != was.media?.title) }?.let { was.path to it } }
                if (new.isNotEmpty()) withContext(Dispatchers.Main) { renamed(new.toMap()) }
            }
        }
    }

    /** @param files what the list says now about the files that were at these paths. */
    private fun renamed(files: Map<String, Item>) {
        fun Track.now(): Track {
            val path = (source as? Source.File)?.path
            val item = files[path] ?: return this
            val to = fileTrack(item.path, item.media?.title)
            return Track(if (id == path) to.id else id, to.title, to.source, by, picture, seconds, music, page, listener)
        }
        files.forEach { (old, item) -> if (old != item.path) positions.moved(old, item.path) }
        ordered = ordered?.map { it.now() }
        update {
            val list = queue.map { it.now() }
            copy(queue = list, track = list.getOrNull(at) ?: track.now())
        }
    }

    /** What is kept of watched videos goes; one that plays goes on. */
    suspend fun forgetWatched() = withContext(Dispatchers.IO) { Watched.clear(app) }

    /** A video opened by its address alone gets its name and picture once they are known; it plays on. */
    fun named(known: Track) {
        val s = _state.value ?: return
        if (s.track.id != known.id || known.title.isBlank() || s.track.title.isNotBlank() && (s.track.by != null || known.by == null)) return
        val new = Track(known.id, known.title, s.track.source, known.by, known.picture ?: s.track.picture, known.seconds ?: s.track.seconds, s.track.music, known.page, s.track.listener)
        ordered = ordered?.map { if (it.id == known.id) new else it }
        update { copy(queue = queue.map { if (it.id == known.id) new else it }, track = new) }
    }

    /** What was asked for ahead isn't the next one any more. */
    private fun unask() {
        val (id, answer) = soon ?: return
        if (_state.value?.nextTrack?.id != id) {
            answer.cancel()
            soon = null
        }
    }

    // ----- quality, sound, captions -------------------------------------------------------------

    /** @param index in [Playing.qualities]. */
    fun quality(index: Int) {
        val s = _state.value ?: return
        val choice = s.qualities.getOrNull(index) ?: return
        if (index == s.quality && !s.changing) return
        val p = playback
        if (p != null && s.sounds.firstOrNull()?.from !is SoundChoice.From.Inside && (p.qualities.isNotEmpty() || p.sounds.isNotEmpty()) && !p.live) {
            change(index, s.sound)
        } else {
            val exo = exo ?: return
            val b = exo.trackSelectionParameters.buildUpon().clearOverridesOfType(C.TRACK_TYPE_VIDEO)
            if (choice.lines != null) {
                exo.currentTracks.groups.filter { it.type == C.TRACK_TYPE_VIDEO }.firstNotNullOfOrNull { g ->
                    (0 until g.length).filter { lines(g.getTrackFormat(it)) == choice.lines && g.isTrackSupported(it) }.maxByOrNull { g.getTrackFormat(it).bitrate }?.let { TrackSelectionOverride(g.mediaTrackGroup, it) }
                }?.let(b::setOverrideForType)
            }
            exo.trackSelectionParameters = b.build()
            update { copy(quality = index) }
        }
    }

    fun sound(index: Int) {
        val s = _state.value ?: return
        val choice = s.sounds.getOrNull(index) ?: return
        if (index == s.sound) return
        when (val from = choice.from) {
            is SoundChoice.From.Core -> change(s.quality, index)
            is SoundChoice.From.Inside -> {
                override(C.TRACK_TYPE_AUDIO, from.group, from.track)
                update { copy(sound = index) }
            }
        }
    }

    /** Loads the other streams aside and changes to them when they are ready. */
    private fun change(quality: Int, sound: Int) {
        val e = engine ?: return
        val p = playback ?: return
        dropAhead()
        fun source() = streams.online(p, quality.takeIf { it in p.qualities.indices }, sound)
        update { copy(quality = quality, sound = sound) }
        // Not opened yet, or broken: it opens with the new choice.
        if (_state.value?.phase == Phase.Loading && opening?.isActive == true || expired()) return renewWith()
        val exo = e.exo
        fun plain() {
            dropAhead()
            exo.setMediaSource(source() ?: return, position)
            exo.prepare()
        }
        if (exo.playbackState == Player.STATE_IDLE || exo.playbackState == Player.STATE_ENDED) return plain()
        update { copy(changing = true) }
        val from = position
        val began = SystemClock.elapsedRealtime()
        val runs = exo.isPlaying
        val speed = _state.value?.speed ?: 1f
        fun gone() = if (runs) ((SystemClock.elapsedRealtime() - began) * speed).toLong() else 0
        ahead = Ahead(
            app, source() ?: return dropAhead(), e.selector, e.bandwidth, e.loads, exo.playbackLooper, enough = { gone() + 2500 },
            onReady = {
                val a = ahead
                val now = position
                if (a == null || now < from || now > from + gone() + 2500) plain()
                else {
                    ahead = null
                    changing?.cancel()
                    exo.setMediaSource(a.source, now)
                    if (exo.playbackState == Player.STATE_IDLE) exo.prepare()
                    a.close(used = true)
                    update { copy(changing = false) }
                }
            },
            onFailed = ::plain,
        ).also { it.start(from) }
        changing = scope.launch {
            delay(12_000)
            plain()
        }
    }

    private fun renewWith() {
        // The choice is in the state already; a new question keeps it.
        fresh = expired()
        open(position)
    }

    private fun dropAhead() {
        changing?.cancel()
        ahead?.close(used = false)
        ahead = null
        if (_state.value?.changing == true) update { copy(changing = false) }
    }

    /** @param index in [Playing.captions], -1 = none. */
    fun caption(index: Int) {
        val s = _state.value ?: return
        captioning?.cancel()
        val choice = s.captions.getOrNull(index)
        update { copy(caption = if (choice == null) -1 else index) }
        val inside = choice?.from as? CaptionChoice.From.Inside
        exo?.let {
            it.trackSelectionParameters = it.trackSelectionParameters.buildUpon().clearOverridesOfType(C.TRACK_TYPE_TEXT).setTrackTypeDisabled(C.TRACK_TYPE_TEXT, inside == null).build()
        }
        _lines.value = Lines.None
        when (val from = choice?.from) {
            null -> Unit
            is CaptionChoice.From.Inside -> override(C.TRACK_TYPE_TEXT, from.group, from.track)
            is CaptionChoice.From.File -> read(index) { it.subtitleCues(from.path) }
            is CaptionChoice.From.Core -> playback?.captions?.getOrNull(from.index)?.let { c -> read(index) { it.captionCues(c) } }
        }
    }

    private fun read(index: Int, how: suspend (app.prism.mobile.core.ffi.Prism) -> List<app.prism.mobile.core.ffi.Cue>) {
        captioning = scope.launch {
            try {
                val cues = withTimeout(CAPTION_LIMIT) { app.core.call(how) }
                _lines.value = Lines.Timed(cues)
            } catch (e: Exception) {
                if (e is CancellationException && e !is kotlinx.coroutines.TimeoutCancellationException) throw e
                if (_state.value?.caption == index) update { copy(caption = -1) }
                app.messages.problem(Problem.of(e))
            }
        }
    }

    /** What the user chose himself stays for the next files. */
    fun chooseCaption(index: Int) {
        val s = _state.value ?: return
        caption(index)
        if (s.file != null) prefs.change { copy(captionsOff = index < 0, captionLanguage = s.captions.getOrNull(index)?.language ?: captionLanguage) }
    }

    /** A subtitle file the user picked, already copied where the app can read it. */
    fun addCaption(path: String, name: String) {
        val file = CaptionChoice(name, null, null, CaptionChoice.From.File(path))
        update { copy(captions = captions + file) }
        caption((_state.value ?: return).captions.lastIndex)
    }

    private fun chooseCaptionOfFile() {
        val s = _state.value ?: return
        val choices = prefs.now.value
        if (s.caption >= 0 || choices.captionsOff || s.captions.isEmpty()) return
        val wanted = listOfNotNull(choices.captionLanguage, I18n.language).map { it.substringBefore('-') }
        val best = wanted.firstNotNullOfOrNull { w -> s.captions.indexOfFirst { it.language?.substringBefore('-') == w }.takeIf { it >= 0 } }
            // Subtitles without a language lie beside the video on purpose; those inside a file are often foreign.
            ?: s.captions.indexOfFirst { it.from is CaptionChoice.From.File && it.language == null }.takeIf { it >= 0 }
        if (best != null) caption(best)
    }

    private fun override(type: Int, group: Int, track: Int) {
        val exo = exo ?: return
        val g = exo.currentTracks.groups.getOrNull(group) ?: return
        exo.trackSelectionParameters = exo.trackSelectionParameters.buildUpon().setTrackTypeDisabled(type, false)
            .setOverrideForType(TrackSelectionOverride(g.mediaTrackGroup, track)).build()
    }

    fun skips(id: String, parts: List<SkipPart>) = update { if (track.id == id) copy(skips = parts.sortedBy { it.start }) else this }

    fun chapters(id: String, chapters: List<Chapter>) = update { if (track.id == id) copy(chapters = chapters.sortedBy { it.start }) else this }

    /** Back into a part that was jumped over. */
    fun unjump(part: SkipPart) {
        seek((part.start * 1000).toLong())
        allowed = part
    }

    // ----- the sleep timer ----------------------------------------------------------------------

    fun sleep(minutes: Int?) {
        sleeping?.cancel()
        if (minutes == null) return update { copy(sleep = null) }
        val at = SystemClock.elapsedRealtime() + minutes * 60_000L
        update { copy(sleep = Sleep.At(at)) }
        sleeping = scope.launch {
            delay(at - SystemClock.elapsedRealtime())
            pause()
            update { copy(sleep = null) }
        }
    }

    fun sleepAfterTrack() {
        sleeping?.cancel()
        update { copy(sleep = Sleep.EndOfTrack) }
    }

    // ----- what ExoPlayer says ------------------------------------------------------------------

    private val listener = object : Player.Listener {
        override fun onPlaybackStateChanged(state: Int) {
            // Emptied for another track it also says "ended", but nothing was played to its end.
            if (state == Player.STATE_ENDED && exo?.mediaItemCount == 0) return
            if (state == Player.STATE_ENDED) return ended()
            sync()
        }

        override fun onIsPlayingChanged(isPlaying: Boolean) {
            sync()
            ticking?.cancel()
            if (isPlaying) {
                goodSince = SystemClock.elapsedRealtime()
                ticking = scope.launch {
                    while (true) {
                        tick()
                        delay(if (_state.value?.skips.isNullOrEmpty()) 500 else 200)
                    }
                }
            } else remember()
        }

        override fun onPlayWhenReadyChanged(on: Boolean, reason: Int) {
            // A call, unplugged headphones, another app: the user sees it paused.
            if ((exo?.mediaItemCount ?: 0) > 0) update { copy(wants = on) }
            sync()
        }

        override fun onPlaybackSuppressionReasonChanged(reason: Int) = sync()

        override fun onPlayerError(error: PlaybackException) = broke(error)

        override fun onVideoSizeChanged(size: VideoSize) {
            if (size.width > 0 && size.height > 0) {
                val shown = "${minOf(size.width, size.height)}p"
                update { copy(ratio = size.width * size.pixelWidthHeightRatio / size.height, shown = shown) }
            }
        }

        override fun onTracksChanged(tracks: Tracks) = tracks(tracks)

        override fun onCues(group: CueGroup) {
            if (_state.value?.let { it.captions.getOrNull(it.caption)?.from is CaptionChoice.From.Inside } == true) _lines.value = if (group.cues.isEmpty()) Lines.None else Lines.Now(group.cues)
        }

        override fun onTimelineChanged(timeline: androidx.media3.common.Timeline, reason: Int) = length()

        override fun onPositionDiscontinuity(old: Player.PositionInfo, new: Player.PositionInfo, reason: Int) {
            tellSystem()
        }
    }

    private fun length() {
        val exo = exo ?: return
        val d = exo.duration
        if (d != C.TIME_UNSET && d > 0) update { if (live) this else copy(length = d) }
    }

    /** The phase from ExoPlayer; its idle state has several meanings, and those are set where they come. */
    private fun sync() {
        val exo = exo ?: return
        if (exo.mediaItemCount == 0) return
        val phase = when (exo.playbackState) {
            Player.STATE_READY -> if (exo.isPlaying) Phase.Playing else Phase.Paused
            Player.STATE_BUFFERING -> if (exo.playWhenReady) Phase.Buffering else Phase.Paused
            Player.STATE_ENDED -> Phase.Ended
            else -> return
        }
        length()
        update { copy(phase = phase, problem = null) }
    }

    private fun tracks(tracks: Tracks) {
        val exo = exo ?: return
        val s = _state.value ?: return
        if (tracks.isEmpty) return
        val groups = tracks.groups
        val picture = tracks.containsType(C.TRACK_TYPE_VIDEO)
        val sees = picture && tracks.isTypeSupported(C.TRACK_TYPE_VIDEO, true)
        val sound = tracks.containsType(C.TRACK_TYPE_AUDIO)
        val hears = sound && tracks.isTypeSupported(C.TRACK_TYPE_AUDIO, true)
        val file = s.track.source is Source.File
        if ((picture || sound) && !sees && !hears) {
            exo.stop()
            return if (file) fail(Problem(Problem.plain(FORMAT), Fix.NONE), Lack.Both) else decode()
        }
        fun name(f: Format, n: Int) = listOfNotNull(languageName(f.language), f.label?.takeIf { it.isNotBlank() }).distinct().joinToString(" · ").ifEmpty { t("Track {n}", "n" to n) }
        val inside = playback?.let { it.sounds.isEmpty() || it.live } != false
        val sounds = if (!inside) s.sounds else groups.withIndex().filter { it.value.type == C.TRACK_TYPE_AUDIO && it.value.isSupported(true) }.mapIndexed { n, (i, g) ->
            // Versions of the same sound for slow connections are one choice.
            val best = (0 until g.length).filter { g.isTrackSupported(it, true) }.maxBy { g.getTrackFormat(it).bitrate }
            SoundChoice(name(g.getTrackFormat(best), n + 1), g.getTrackFormat(best).language, SoundChoice.From.Inside(i, best))
        }
        val selected = if (!inside) s.sound else sounds.indexOfFirst { c -> groups[(c.from as SoundChoice.From.Inside).group].isSelected }.coerceAtLeast(0)
        val lineup = if (playback != null && !(playback?.live == true || playback?.qualities.isNullOrEmpty())) s.qualities else {
            val sizes = groups.filter { it.type == C.TRACK_TYPE_VIDEO }.flatMap { g -> (0 until g.length).filter { g.isTrackSupported(it) }.map { lines(g.getTrackFormat(it)) } }.filter { it > 0 }.distinct().sortedDescending()
            if (sizes.size < 2) emptyList() else listOf(QualityChoice("", null)) + sizes.map { QualityChoice("${it}p", it) }
        }
        val texts = if (!file) emptyList() else groups.withIndex().filter { it.value.type == C.TRACK_TYPE_TEXT && it.value.isSupported }.mapIndexed { n, (i, g) ->
            CaptionChoice(name(g.getTrackFormat(0), n + 1), null, g.getTrackFormat(0).language, CaptionChoice.From.Inside(i, 0))
        }
        val before = s.captions.count { it.from is CaptionChoice.From.Inside }
        // The shape is known before the first picture; of several sizes in turn only the picture tells it.
        val size = groups.firstOrNull { it.type == C.TRACK_TYPE_VIDEO && it.isSelected }?.let { g -> (0 until g.length).filter(g::isTrackSelected).singleOrNull()?.let(g::getTrackFormat) }
            ?.takeIf { it.width > 0 && it.height > 0 }
        update {
            copy(
                known = true, hasPicture = sees, ratio = if (!sees) null else size?.let(::shape) ?: ratio, shown = size?.let { "${lines(it)}p" } ?: shown, sounds = sounds, sound = selected, qualities = lineup, quality = if (lineup === qualities) quality else quality.coerceIn(0, maxOf(0, lineup.lastIndex)),
                captions = if (file) captions.filter { it.from !is CaptionChoice.From.Inside } + texts else captions,
                lack = when {
                    !file -> null
                    picture && !sees -> Lack.Picture
                    sound && !hears -> Lack.Sound
                    else -> null
                },
            )
        }
        if (file && texts.size != before) chooseCaptionOfFile()
    }

    /** Width by height as it is seen: some phones write a video on its side with a note to turn it. */
    private fun shape(f: Format): Float = (f.width * f.pixelWidthHeightRatio / f.height).let { if (f.rotationDegrees % 180 == 90) 1 / it else it }

    private fun lines(f: Format) = if (f.width > 0 && f.height > 0) minOf(f.width, f.height) else f.height

    private fun tick() {
        val s = _state.value ?: return
        val at = position
        val now = SystemClock.elapsedRealtime()
        if (now - goodSince > 20_000) {
            fresh = false
            tries = 0
        }
        val part = s.skips.firstOrNull { at >= it.start * 1000 && at < it.end * 1000 - 300 }
        if (part == null) allowed = null
        else if (part != allowed && s.track.source is Source.Online) {
            exo?.seekTo(minOf((part.end * 1000).toLong(), if (s.length > 0) s.length else Long.MAX_VALUE))
            _jumped.value = part
            scope.launch {
                delay(5000)
                _jumped.compareAndSet(part, null)
            }
        }
        if (now - savedAt > 10_000) remember()
        if (s.length > 0 && !s.live && s.repeat != Repeat.One && s.sleep != Sleep.EndOfTrack && s.length - at < 45_000 * s.speed) lookAhead(s)
    }

    /** Close to the end: what comes next is found out now, so it starts at once. */
    private fun lookAhead(s: Playing) {
        val next = s.nextTrack
        if (next == null) {
            val more = s.track.listener ?: return
            if (askedMore == s.track.id || !continues(s.track)) return
            askedMore = s.track.id
            scope.launch {
                try {
                    val found = more.next(s.track) ?: return@launch
                    if (_state.value?.track?.id != s.track.id || _state.value?.nextTrack != null) return@launch
                    add(found)
                    if (_state.value?.phase == Phase.Ended) next()
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    Log.i("Prism", "nothing more to play", e)
                }
            }
            return
        }
        val source = next.source as? Source.Online ?: return
        if (soon != null || !continues(next)) return
        soon = next.id to scope.async { load(source, false) }
    }

    /** Whether the next one starts by itself: music always, videos as the settings say, files of videos never. */
    private fun continues(next: Track): Boolean =
        next.music || next.source is Source.Online && look.value.autoplay

    private fun ended() {
        val s = _state.value ?: return
        update { copy(phase = Phase.Ended) }
        when (val src = s.track.source) {
            is Source.File -> positions.forget(src.path)
            is Source.Online -> if (!s.live) s.track.listener?.onPosition(s.track, (s.length / 1000).toInt())
        }
        s.track.listener?.onEnd(s.track)
        ticking?.cancel()
        when {
            s.sleep == Sleep.EndOfTrack -> {
                exo?.pause()
                update { copy(sleep = null, wants = false) }
            }
            s.repeat == Repeat.One || s.repeat == Repeat.All && s.queue.size == 1 -> {
                exo?.seekTo(0)
                exo?.play()
            }
            s.nextTrack?.let(::continues) == true -> next()
            else -> exo?.pause()
        }
    }

    // ----- errors -------------------------------------------------------------------------------

    private fun broke(e: PlaybackException) {
        val s = _state.value ?: return
        val exo = exo ?: return
        Log.i("Prism", "playing broke: ${e.errorCodeName}")
        dropAhead()
        val causes = generateSequence<Throwable>(e) { it.cause }.take(12).toList()
        val http = causes.filterIsInstance<HttpDataSource.InvalidResponseCodeException>().firstOrNull()?.responseCode
        when {
            e.errorCode == PlaybackException.ERROR_CODE_BEHIND_LIVE_WINDOW -> {
                exo.seekToDefaultPosition()
                exo.prepare()
            }
            // Another app took the decoder; there will be one again when the user comes back.
            e.errorCode == PlaybackException.ERROR_CODE_DECODING_RESOURCES_RECLAIMED -> {
                update { copy(phase = Phase.Paused, wants = false) }
                exo.pause()
                exo.prepare()
            }
            s.track.source is Source.Online -> when {
                http != null || e.errorCode in PlaybackException.ERROR_CODE_PARSING_CONTAINER_MALFORMED..PlaybackException.ERROR_CODE_PARSING_MANIFEST_UNSUPPORTED ->
                    if (!fresh) renew() else fail(Problem(Problem.plain(REFUSED)))
                causes.any { it is IOException } -> offline()
                e.errorCode in DECODER -> decode()
                else -> if (!fresh) renew() else fail(Problem(Problem.plain(FORMAT)))
            }
            // Renamed or moved while it played: a jump opens it anew, and it is under its new name.
            e.errorCode == PlaybackException.ERROR_CODE_IO_FILE_NOT_FOUND && (s.track.source as? Source.File)?.path != reading -> open(position)
            e.errorCode == PlaybackException.ERROR_CODE_IO_FILE_NOT_FOUND || e.errorCode == PlaybackException.ERROR_CODE_IO_NO_PERMISSION -> fail(Problem(Problem.plain(GONE), Fix.NONE))
            e.errorCode in DECODER -> fail(Problem(Problem.plain(FORMAT), Fix.NONE, e.errorCodeName), Lack.Both)
            // What isn't recognised can be damaged as well as only unknown here.
            e.errorCode == PlaybackException.ERROR_CODE_PARSING_CONTAINER_UNSUPPORTED || e.errorCode == PlaybackException.ERROR_CODE_PARSING_CONTAINER_MALFORMED -> unreadable(s.track, e)
            tries < 2 -> {
                tries++
                exo.prepare()
            }
            else -> unreadable(s.track, e)
        }
    }

    /** Converting helps only when the media tools can read the file; a damaged one has to come again. */
    private fun unreadable(track: Track, e: PlaybackException) {
        val path = (track.source as? Source.File)?.path ?: return fail(Problem(Problem.plain(BROKEN), Fix.RETRY, e.errorCodeName))
        opening?.cancel()
        opening = scope.launch {
            val good = try {
                withTimeout(20_000) { app.core.call { it.mediaInspect(listOf(path)) } }.any { it.problem == null && it.targets.isNotEmpty() }
            } catch (x: TimeoutCancellationException) {
                false
            } catch (x: CancellationException) {
                throw x
            } catch (x: Exception) {
                false
            }
            if (_state.value?.track?.id != track.id) return@launch
            if (good) fail(Problem(Problem.plain(UNREADABLE), Fix.NONE, e.errorCodeName), Lack.Both)
            else fail(Problem(Problem.plain(BROKEN), Fix.NONE, e.errorCodeName))
        }
    }

    /** The decoder didn't manage this size: a smaller one, then an end with words. */
    private fun decode() {
        val s = _state.value ?: return
        val p = playback ?: return fail(Problem(Problem.plain(FORMAT)))
        lowered += s.quality
        val smaller = (s.quality + 1..p.qualities.lastIndex).firstOrNull { it !in lowered && s.quality >= 0 && (p.qualities[it].lines < p.qualities[s.quality].lines) }
            ?: return fail(Problem(Problem.plain(FORMAT)))
        change(smaller, s.sound)
    }

    private fun offline() {
        update { copy(phase = Phase.Offline) }
        waiting?.cancel()
        waiting = scope.launch {
            if (app.monitors.via.value == Via.None) {
                app.monitors.via.first { it != Via.None }
                delay(700)
            } else {
                if (tries >= WAITS.size) return@launch fail(Problem(Problem.plain(NO_SERVER), Fix.RETRY))
                delay(WAITS[tries++])
            }
            exo?.prepare()
        }
    }

    private fun fail(problem: Problem, lack: Lack? = null) {
        remember()
        update { copy(phase = Phase.Failed, problem = problem, lack = lack, changing = false) }
        exo?.stop()
        tellSystem()
    }

    // ----- the app around -----------------------------------------------------------------------

    /** Out of sight only the sound goes on, or nothing. In picture in picture the app is still seen. */
    private fun seen(on: Boolean) {
        val s = _state.value ?: return
        val exo = exo ?: return
        val allowed = if (s.track.source is Source.File) look.value.background else look.value.tubeBackground
        if (!on && !allowed) return pause()
        if (s.track.music) return
        exo.trackSelectionParameters = exo.trackSelectionParameters.buildUpon().setTrackTypeDisabled(C.TRACK_TYPE_VIDEO, !on).build()
    }

    private val remembers get() = look.value.remember

    private fun remember(at: Long = position) {
        val s = _state.value ?: return
        savedAt = SystemClock.elapsedRealtime()
        if (s.live || s.length <= 0 || (exo?.mediaItemCount ?: 0) == 0 || s.phase == Phase.Ended) return
        when (val src = s.track.source) {
            is Source.File -> if (remembers && !s.track.music) positions.set(src.path, (at / 1000).toInt(), (s.length / 1000).toInt())
            is Source.Online -> s.track.listener?.onPosition(s.track, (at / 1000).toInt())
        }
    }

    private fun update(how: Playing.() -> Playing) {
        val old = _state.value ?: return
        val new = old.how()
        if (new == old) return
        _state.value = new
        tellSystem()
    }

    private fun tellSystem() {
        val (session, player) = session ?: return
        player.refresh()
        val s = _state.value ?: return
        val now = Triple(s.track.music || s.queue.size > 1, s.live, app.look.value.language)
        if (now != told) {
            told = now
            session.setMediaButtonPreferences(buttons(s))
        }
    }

    /** What the buttons of the notification were made for. */
    private var told: Any? = null

    /** How far one skip goes, from the settings. */
    val skipSeconds: Int get() = look.value.skip

    private fun attributes(music: Boolean) = AudioAttributes.Builder().setUsage(C.USAGE_MEDIA)
        .setContentType(if (music) C.AUDIO_CONTENT_TYPE_MUSIC else C.AUDIO_CONTENT_TYPE_MOVIE).build()

    private fun engine(): Engine = engine ?: run {
        val heap = app.getSystemService(ActivityManager::class.java).memoryClass
        // A quarter of the memory the app may have; large pictures would otherwise take it all.
        val bytes = (heap / 4).coerceIn(24, 96) shl 20
        val loads = DefaultLoadControl.Builder().setBufferDurationsMs(25_000, 60_000, 700, 1500).setTargetBufferBytes(bytes)
            .setPlayerTargetBufferBytes(PlayerId.PRELOAD.name, bytes / 2).setPrioritizeTimeOverSizeThresholds(false).setBackBuffer(10_000, true).build()
        val selector = DefaultTrackSelector(app)
        val bandwidth = DefaultBandwidthMeter.Builder(app).build()
        val exo = ExoPlayer.Builder(app, DefaultRenderersFactory(app).setEnableDecoderFallback(true)).setTrackSelector(selector).setLoadControl(loads).setBandwidthMeter(bandwidth)
            .setAudioAttributes(attributes(false), true).setHandleAudioBecomingNoisy(true).setWakeMode(C.WAKE_MODE_NETWORK).setUsePlatformDiagnostics(false).build()
        exo.addListener(listener)
        Engine(exo, selector, bandwidth, loads).also {
            engine = it
            video = exo
        }
    }

    /** The session of the system (lock screen, headset, watch) and the service that keeps it alive. */
    private fun connect() {
        if (session == null) {
            val p = SessionPlayer(this)
            session = mediaSession(app, p) to p
        }
        if (controller == null) {
            controller = MediaController.Builder(app, SessionToken(app, ComponentName(app, PlaybackService::class.java))).buildAsync().also { f ->
                f.addListener({ runCatching { f.get() }.onFailure { Log.w("Prism", "the service of the player didn't start", it) } }, app.mainExecutor)
            }
        }
    }

    internal fun mediaSession(): MediaSession? = session?.first

    companion object {
        /** From a quarter to four times. */
        val SPEEDS = listOf(0.25f, 0.5f, 0.75f, 1f, 1.25f, 1.5f, 1.75f, 2f, 2.5f, 3f, 4f)

        /** Set as the detail of captions a machine made; the screen says it in words. */
        internal const val AUTO = "auto"

        private const val LOAD_LIMIT = 75_000L
        private const val CAPTION_LIMIT = 20_000L

        /** How long to wait before each new try when the phone is online but the server isn't there. */
        private val WAITS = listOf(1_000L, 3_000L, 8_000L, 15_000L)

        private val DECODER = PlaybackException.ERROR_CODE_DECODER_INIT_FAILED..PlaybackException.ERROR_CODE_DECODING_FORMAT_UNSUPPORTED
        private val GONE = tk("The file isn’t there any more.")
        private val FORMAT = tk("This device can't play this format.")
        private val UNREADABLE = tk("This file can't be played here. It is damaged, or this device doesn't know its format.")
        private val BROKEN = tk("This file can't be played. It may be damaged or incomplete.")
        private val NOTHING = tk("This video can't be played here.")
        private val REFUSED = tk("The site refused to play the video. Try it again in a while.")
        private val NO_SERVER = tk("The server doesn't answer.")

        @Volatile private var one: PrismPlayer? = null

        fun of(app: PrismApp): PrismPlayer = one ?: PrismPlayer(app).also { one = it }
    }
}
