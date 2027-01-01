package app.prism.mobile.feature.player

import android.app.NotificationManager
import android.content.Intent
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import app.prism.mobile.core.Phase as CorePhase
import app.prism.mobile.core.ffi.PlayQuality
import app.prism.mobile.core.ffi.PlaySound
import app.prism.mobile.core.ffi.PlayStream
import app.prism.mobile.core.ffi.Playback
import app.prism.mobile.prism
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/** The real player with small files and a server on the phone itself. */
@RunWith(AndroidJUnit4::class)
class PlayerTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val app = instrumentation.targetContext.prism
    private val server = LocalServer()
    private val player by lazy { app.player }
    private val dir = File(app.cacheDir, "player-test")

    @Before fun open() {
        for (name in listOf("v360.mp4", "v144.mp4", "a.m4a")) server.files[name] = asset(name)
        app.startActivity(app.packageManager.getLaunchIntentForPackage(app.packageName)!!.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TASK or Intent.FLAG_ACTIVITY_NEW_TASK))
        run {
            withTimeout(30_000) {
                app.store.phase.first { it == CorePhase.Ready }
                app.visible.first { it }
            }
            player.stop()
        }
    }

    @After fun end() {
        run { player.stop() }
        server.close()
        dir.deleteRecursively()
    }

    // ----- help ---------------------------------------------------------------------------------

    private fun <T> run(what: suspend () -> T): T = runBlocking { withContext(Dispatchers.Main) { what() } }

    private fun asset(name: String) = instrumentation.context.assets.open("player/$name").use { it.readBytes() }

    private fun file(name: String, asName: String = name) = File(dir, asName).also {
        it.parentFile!!.mkdirs()
        it.writeBytes(asset(name))
    }

    private suspend fun until(what: String, seconds: Int = 20, test: () -> Boolean) {
        val end = System.nanoTime() + seconds * 1_000_000_000L
        while (!test()) {
            if (System.nanoTime() > end) fail("$what: ${player.state.value?.let { "${it.phase} at ${player.position} of ${it.length}, ${it.problem?.text}" }}")
            delay(30)
        }
    }

    private suspend fun playing(seconds: Int = 20) = until("plays", seconds) { player.state.value?.phase == Phase.Playing && player.position > 0 }

    private fun stream(url: String, part: Int?) = PlayStream(url, if (url.endsWith("m4a")) "audio/mp4" else "video/mp4", "x", null, null, part?.toULong())

    private fun playback(dir: String = "x", part: Int? = 20_000, expires: Long? = null, start: Int? = null) = Playback(
        "v", "Video", false, 60.0,
        listOf("v360.mp4" to 360u, "v144.mp4" to 144u).map { (f, l) -> PlayQuality(l, null, l, 12u, false, "${l}p", stream(server.url("$dir/$f"), part), false) },
        0u, listOf(PlaySound(null, true, stream(server.url("$dir/a.m4a"), part))), null, mapOf("X-Prism-Test" to "1"), null, emptyList(), null, expires, start?.toUInt(),
    )

    private val questions = CopyOnWriteArrayList<Boolean>()

    private fun online(id: String = "v", music: Boolean = false, listener: TrackListener? = null, answer: (fresh: Boolean) -> Playback) =
        Track(id, "Video $id", Source.Online { _, fresh -> questions += fresh; answer(fresh) }, music = music, listener = listener)

    private suspend fun play(vararg t: Track, at: Int = 0, from: Int? = null) {
        player.play(t.toList(), at, from)
        player.mute(true)
    }

    // ----- online -------------------------------------------------------------------------------

    @Test fun picturesAndSoundApartPlayTogether() = run {
        play(online { playback() })
        playing()
        until("the picture") { player.state.value!!.ratio != null }
        val s = player.state.value!!
        assertTrue(s.hasPicture)
        assertEquals(16f / 9, s.ratio!!, 0.02f)
        assertEquals(60_000.0, s.length.toDouble(), 500.0)
        assertEquals(listOf(360, 144, 0), s.qualities.map { it.lines })
        assertEquals("360p", s.shown)
        assertTrue("both were read", server.asked.any { it.path.endsWith("v360.mp4") } && server.asked.any { it.path.endsWith("a.m4a") })
        for (a in server.asked) {
            assertEquals("1", a.headers["x-prism-test"])
            assertTrue("${a.from}-${a.to}", a.to != null && a.to - (a.from ?: 0) + 1 <= 20_000)
        }
        assertEquals(listOf(false), questions)
    }

    @Test fun anotherQualityComesWithoutAGap() = run {
        play(online { playback() })
        playing()
        until("a bit of playing") { player.position > 1500 }
        player.quality(1)
        assertTrue(player.state.value!!.changing)
        var last = player.position
        var worst = 0L
        val began = System.nanoTime()
        while (player.state.value!!.changing || player.state.value!!.shown != "144p") {
            assertTrue("never ends", System.nanoTime() - began < 20_000_000_000)
            assertTrue("the picture stopped: ${player.state.value!!.phase}", player.state.value!!.phase.let { it == Phase.Playing || it == Phase.Buffering })
            val now = player.position
            assertTrue("back from $last to $now", now >= last - 250)
            worst = maxOf(worst, now - last)
            last = now
            delay(20)
        }
        assertTrue("jumped $worst ms", worst < 1500)
        assertEquals(1, player.state.value!!.quality)
        // Only the sound.
        player.quality(2)
        until("no picture") { !player.state.value!!.changing && !player.state.value!!.hasPicture }
        playing()
        assertTrue("from the same place", player.position >= last - 250 && player.position < last + 15_000)
        assertEquals("nobody asked the site again", listOf(false), questions)
    }

    @Test fun anAddressThatStoppedWorkingIsAskedForAgain() = run {
        server.refuse = { if (it.path.startsWith("old/") && (it.from ?: 0) >= 60_000) 403 else null }
        play(online { fresh -> playback(if (fresh) "new" else "old") })
        // Where it stops depends on how soon the decoder of this device begins: it only must not go back.
        var before = 0L
        until("goes on with new addresses", 40) {
            if (questions.size == 1) before = maxOf(before, player.position)
            server.asked.any { it.path.startsWith("new/") } && player.state.value?.phase == Phase.Playing
        }
        assertEquals(listOf(false, true), questions)
        val at = player.position
        android.util.Log.i("PrismTest", "stopped at $before, goes on at $at")
        assertTrue("from where it was ($before), not from the start: $at", at >= before - 500)
        until("and on") { player.position > at + 1000 }
    }

    @Test fun aRefusalForGoodEndsWithWordsAndAWayOut() = run {
        server.refuse = { 403 }
        play(online { playback() })
        until("an end") { player.state.value?.phase == Phase.Failed }
        assertNotNull(player.state.value!!.problem)
        assertEquals("one new question, not a storm of them", listOf(false, true), questions)
        delay(1500)
        assertEquals(2, questions.size)
        server.refuse = { null }
        player.retry()
        playing()
        assertNull(player.state.value!!.problem)
    }

    @Test fun withoutTheServerItWaitsAndGoesOnByItself() = run {
        var down = true
        server.refuse = { if (down && (it.from ?: 0) >= 40_000) LocalServer.DROP else null }
        play(online { playback() })
        playing()
        until("says it has no connection", 60) { player.state.value?.phase == Phase.Offline }
        val at = player.position
        assertTrue("$at", at > 1000)
        down = false
        until("goes on by itself", 40) { player.state.value?.phase == Phase.Playing && player.position > at + 500 }
        assertEquals("the same addresses still work", listOf(false), questions)
    }

    @Test fun aPauseLongerThanTheAddressesAsksForNewOnes() = run {
        var expires = System.currentTimeMillis() + 8_000
        play(online { fresh -> playback(if (fresh) "new" else "old", expires = expires) })
        playing()
        until("a while") { player.position > 1200 }
        player.pause()
        val at = player.position
        delay(4_000)
        expires = System.currentTimeMillis() + 3_600_000
        player.resume()
        until("plays again") { player.state.value?.phase == Phase.Playing && server.asked.any { it.path.startsWith("new/") } }
        assertEquals(listOf(false, true), questions)
        assertTrue("${player.position} after $at", player.position in at - 300..at + 6000)
    }

    @Test fun startsWhereTheCoreSaysAndTellsItWhereItIs() = run {
        val told = CopyOnWriteArrayList<Int>()
        play(online(listener = object : TrackListener { override fun onPosition(track: Track, seconds: Int) { told += seconds } }) { playback(start = 30) })
        playing()
        assertTrue("${player.position}", player.position in 29_500..36_000)
        player.pause()
        assertTrue("$told", told.last() in 29..36)
        player.seek(10_000)
        assertEquals(10, told.last())
    }

    @Test fun marksAreJumpedOverOnlyOnce() = run {
        play(online { playback() })
        player.skips("v", listOf(SkipPart(1.0, 20.0, "Sponsor")))
        until("jumped") { player.position >= 20_000 }
        val part = player.jumped.value!!
        assertEquals("Sponsor", part.label)
        player.unjump(part)
        delay(1500)
        assertTrue("the user wants to see it: ${player.position}", player.position < 6_000)
    }

    @Test fun theNextOneIsAskedForOnceAndPlays() = run {
        play(online("one", music = true) { playback() }, online("two", music = true) { playback() }, from = 52)
        until("the second one", 40) { player.state.value?.track?.id == "two" && player.state.value?.phase == Phase.Playing }
        assertEquals(listOf(false, false), questions)
        assertFalse("music needs no picture", server.asked.any { it.path.endsWith("v360.mp4") })
    }

    // ----- files --------------------------------------------------------------------------------

    private fun local(f: File, music: Boolean = false) = Track(f.path, f.name, Source.File(f.path), music = music)

    @Test fun aFileWithTwoSoundsAndSubtitles() = run {
        play(local(file("two.mkv")))
        playing()
        until("its tracks") { player.state.value!!.sounds.size == 2 && player.state.value!!.captions.size == 1 }
        assertEquals(listOf("cs", "en"), player.state.value!!.sounds.map { it.language })
        player.sound(1)
        assertEquals(1, player.state.value!!.sound)
        player.caption(0)
        player.seek(1500)
        until("the subtitle") { (player.lines.value as? Lines.Now)?.cues?.any { it.text.toString() == "Inside" } == true }
        player.caption(-1)
        assertEquals(Lines.None, player.lines.value)
        player.speed(2f)
        player.seek(10_500)
        until("the end") { player.state.value!!.phase == Phase.Ended }
        player.resume()
        until("from the start again") { player.state.value!!.phase == Phase.Playing && player.position in 1..5000 }
    }

    @Test fun subtitlesBesideAFileAreFound() = run {
        val f = file("two.mkv", "film.mkv")
        File(dir, "film.cs.srt").writeText("1\n00:00:00,000 --> 00:00:09,000\nVedle\n")
        play(local(f))
        until("both") { player.state.value!!.captions.size == 2 }
        val i = player.state.value!!.captions.indexOfFirst { it.from is CaptionChoice.From.File }
        player.caption(i)
        until("read by the core") { (player.lines.value as? Lines.Timed)?.at(1000) == "Vedle" }
    }

    @Test fun longFilesGoOnWhereTheUserStopped() = run {
        val f = file("long.mp4")
        play(local(f))
        playing()
        player.seek(120_000)
        until("there") { player.position >= 120_000 }
        player.stop()
        assertEquals(120, player.positions[f.path]!!.at)
        play(local(f))
        playing()
        assertTrue("${player.position}", player.position in 119_000..126_000)
        // Renamed while it plays.
        val new = File(dir, "renamed.mp4")
        f.renameTo(new)
        player.filesChanged(emptySet(), mapOf(f.path to local(new)))
        assertEquals(new.path, player.state.value!!.track.id)
        assertNotNull(player.positions[new.path])
        assertNull(player.positions[f.path])
        // Deleted while it plays.
        player.filesChanged(setOf(new.path))
        assertNull(player.state.value)
        assertNull(player.positions[new.path])
    }

    @Test fun brokenAndMissingFilesSayWhy() = run {
        dir.mkdirs()
        val broken = File(dir, "broken.mp4").apply { writeBytes(ByteArray(200_000) { (it * 7).toByte() }) }
        play(local(broken))
        until("words") { player.state.value!!.phase == Phase.Failed }
        // The core can't read it either: it's damaged, and not only a kind this device doesn't play.
        assertNull(player.state.value!!.lack)
        play(local(File(dir, "nothing.mp4")))
        until("words") { player.state.value!!.phase == Phase.Failed }
        // The next one in the same player is fine.
        play(local(file("two.mkv")))
        playing()
    }

    @Test fun theQueueKeepsItsOrder() = run {
        val l = List(5) { local(file("a.m4a", "$it.m4a"), music = true) }
        play(*l.toTypedArray(), at = 2)
        playing()
        fun ids() = player.state.value!!.queue.map { File(it.id).nameWithoutExtension }.joinToString("")
        player.move(0, 4)
        assertEquals("12340", ids())
        assertEquals(1, player.state.value!!.at)
        player.remove(0)
        assertEquals("2340", ids())
        assertEquals(0, player.state.value!!.at)
        player.addNext(l[0])
        assertEquals("2034", ids())
        player.shuffle(true)
        assertEquals("2", ids().take(1))
        assertEquals(setOf('0', '2', '3', '4'), ids().toSet())
        player.shuffle(false)
        assertEquals("what plays stays", l[2].id, player.state.value!!.track.id)
        assertEquals(4, player.state.value!!.queue.size)
        player.repeat(Repeat.All)
        player.jump(3)
        playing()
        player.next()
        assertEquals(0, player.state.value!!.at)
        until("plays the first") { player.state.value!!.phase == Phase.Playing }
        // Music goes on by itself.
        player.seek(59_000)
        until("the next one") { player.state.value!!.at == 1 && player.state.value!!.phase == Phase.Playing }
    }

    @Test fun changingTheTrackIsNoEnd() = run {
        val told = CopyOnWriteArrayList<String>()
        val listener = object : TrackListener {
            override fun onEnd(track: Track) { told += "end of ${track.id}" }
            override fun onPosition(track: Track, seconds: Int) { told += "${track.id} $seconds" }
        }
        val l = List(4) { online("$it", music = true, listener = listener) { playback() } }
        play(*l.toTypedArray())
        playing()
        for (i in 1..3) {
            player.next()
            assertEquals(i, player.state.value!!.at)
            playing()
            assertEquals(i, player.state.value!!.at)
        }
        assertTrue("$told", told.none { it.startsWith("end") || it.endsWith(" 60") })
    }

    @Test fun sleepsAfterTheTrack() = run {
        val l = List(2) { local(file("a.m4a", "$it.m4a"), music = true) }
        play(*l.toTypedArray())
        playing()
        player.sleepAfterTrack()
        player.seek(58_500)
        until("the end") { player.state.value!!.phase == Phase.Ended }
        delay(1500)
        assertEquals("the second one didn't start", 0, player.state.value!!.at)
        assertNull(player.state.value!!.sleep)
    }

    // ----- the phone around ---------------------------------------------------------------------

    @Test fun anotherSoundPausesIt() = run {
        play(local(file("two.mkv")))
        playing()
        val audio = app.getSystemService(AudioManager::class.java)
        fun request(gain: Int) = AudioFocusRequest.Builder(gain).setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANT).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
            .setOnAudioFocusChangeListener {}.build()
        val call = request(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_EXCLUSIVE)
        audio.requestAudioFocus(call)
        until("silent during a call") { player.state.value!!.phase == Phase.Paused }
        assertTrue("it will go on by itself", player.state.value!!.wants)
        audio.abandonAudioFocusRequest(call)
        until("goes on after it") { player.state.value!!.phase == Phase.Playing }
        val other = request(AudioManager.AUDIOFOCUS_GAIN)
        audio.requestAudioFocus(other)
        until("another player took over") { player.state.value!!.phase == Phase.Paused && !player.state.value!!.wants }
        audio.abandonAudioFocusRequest(other)
        delay(800)
        assertEquals(Phase.Paused, player.state.value!!.phase)
    }

    @Test fun theSystemShowsItAndItGoesAway() = run {
        val notes = app.getSystemService(NotificationManager::class.java)
        fun media() = notes.activeNotifications.any { it.notification.extras.containsKey(android.app.Notification.EXTRA_MEDIA_SESSION) }
        play(local(file("a.m4a"), music = true))
        playing()
        until("the notification") { media() }
        player.stop()
        until("gone") { !media() }
        assertNull(player.state.value)
        assertNull(player.video)
    }

    @Test fun openingAndClosingLeavesNothingBehind() = run {
        val f = file("two.mkv")
        // ExoPlayer has one helper for the whole process; the threads of each player have to end.
        fun threads() = Thread.getAllStackTraces().keys.map { it.name }.filter { it.startsWith("ExoPlayer") && it != "ExoPlayer:BackgroundExecutor" }
        repeat(25) {
            play(local(f))
            if (it % 5 == 0) playing() else delay(it * 12L)
            player.stop()
        }
        delay(3000)
        assertEquals(emptyList<String>(), threads())
        play(local(f))
        playing()
    }
}
