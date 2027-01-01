package app.prism.mobile.feature.settings

import android.content.Intent
import android.os.Environment
import android.os.Process
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import app.prism.mobile.MainActivity
import app.prism.mobile.core.Phase
import app.prism.mobile.core.ffi.Row
import app.prism.mobile.core.ffi.RowKind
import app.prism.mobile.core.ffi.Section
import app.prism.mobile.nav.Screens
import app.prism.mobile.prism
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** The whole schema of this system: everything is drawn, does something, and stays saved. */
@RunWith(AndroidJUnit4::class)
class SettingsTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val device = UiDevice.getInstance(instrumentation)
    private val app = instrumentation.targetContext.prism
    private val schema: List<Section> = runBlocking {
        withTimeout(20_000) { app.store.phase.first { it == Phase.Ready } }
        app.core.call { it.settingsSchema() }
    }
    private val rows get() = schema.flatMap { s -> s.groups.flatMap { it.rows } }

    private fun values() = Values(runBlocking { app.core.call { it.settings() }.json })

    private fun open(screen: String, vararg args: Pair<String, String>) {
        val i = Intent("app.prism.mobile.SCREEN").setClass(app, MainActivity::class.java).putExtra("app.prism.mobile.SCREEN", screen)
            .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TASK or Intent.FLAG_ACTIVITY_NEW_TASK)
        for ((k, v) in args) i.putExtra("arg.$k", v)
        app.startActivity(i)
    }

    @Before fun natural() = device.setOrientationNatural()

    /** An id nobody knows would be a dead button. */
    @Test fun everythingInTheSchemaIsConnected() {
        val screens = Screens.app()
        val dead = rows.mapNotNull { r ->
            when (val k = r.kind) {
                is RowKind.Action -> k.action.takeIf { it !in ACTIONS }
                is RowKind.Screen -> k.screen.takeIf { !screens.has(it) }
                is RowKind.Info -> k.id.takeIf { it !in setOf("version", "ytdlp", "ffmpeg") }
                is RowKind.Sound -> k.kind.takeIf { it !in setOf("complete", "failed", "queue", "added") }
                is RowKind.Link -> k.url.takeIf { !it.startsWith("https://") }
                else -> r.title.takeIf { r.path.isEmpty() || values()[r.path] == null && r.kind !is RowKind.Text && r.kind !is RowKind.Folder && r.kind !is RowKind.Sound }
            }
        }
        assertEquals("not connected", emptyList<String>(), dead)
        // The screens the sections open lead somewhere too, and so do the actions with a screen of their own.
        for (name in listOf("browser.clear", "welcome")) assertTrue("no screen $name", screens.has(name))
    }

    /** Every row that applies now is really on the screen of its section, also behind "More settings". */
    @Test fun everyRowIsDrawn() {
        val v = values()
        val missing = ArrayList<String>()
        for (s in schema) {
            if (s.onlyScreen() != null) continue
            open("settings", "at" to s.id)
            assertNotNull("section ${s.id}", device.wait(Until.findObject(By.res("settings.page")), 15_000))
            val want = s.groups.flatMap { it.rows }.filter(v::shows).mapTo(LinkedHashSet()) { "setting." + it.path.ifEmpty { idOf(it.kind) } }
            for (turn in 0 until 24) {
                device.waitForIdle()
                // An open one has another name. Lower on the screen the bar would take the tap.
                repeat(4) {
                    device.findObject(By.res("settings.more"))?.takeIf { it.visibleBounds.centerY() < device.displayHeight * 0.85 }?.click()?.also { Thread.sleep(500) }
                }
                want.removeAll { device.hasObject(By.res(it)) }
                if (want.isEmpty()) break
                device.swipe(device.displayWidth / 2, device.displayHeight * 3 / 4, device.displayWidth / 2, device.displayHeight / 3, 110)
            }
            missing += want.map { "${s.id}: $it" }
        }
        assertEquals("not on the screen", emptyList<String>(), missing)
    }

    /** Another value than now, one the core takes. */
    private fun other(r: Row, v: Values): Any? = when (val k = r.kind) {
        is RowKind.Switch -> !v.flag(r.path)
        is RowKind.Segments -> valueOf(k.choices.first { !v.isAt(r.path, it.value) }.value)
        is RowKind.Choices -> valueOf(k.choices.first { !v.isAt(r.path, it.value) }.value)
        is RowKind.Number -> v.number(r.path).toLong().let { if (it < k.max) step(it, 1, k.min, k.max, k.step) else step(it, -1, k.min, k.max, k.step) }
        RowKind.Rate -> v.number(r.path).toLong() + 1_000_000
        RowKind.Rates -> listOf(1_000_000L, 2_000_000L, 3_000_000L)
        is RowKind.Slider -> if (v.number(r.path) > 0.5) 0.25 else 0.75
        is RowKind.Text -> TEXTS[r.path] ?: "test"
        is RowKind.Tags -> v.texts(r.path) + (TAGS[r.path] ?: "example.com")
        RowKind.Folder -> File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "Prism/Test").path
        RowKind.Accent -> if (v.text(r.path) == "rose") "cyan" else "rose"
        is RowKind.Sound -> if (r.path == "sounds.completeSound") "harp" else File(app.filesDir, "sound.wav").apply { writeText("x") }.path
        else -> null
    }

    /**
     * Changes everything and reads it back. For the test of a restart run it twice, each time in
     * a new process, with `-e phase change` and then `-e phase check`; that puts the old values back.
     */
    @Test fun everySettingIsKept() = runBlocking {
        val phase = InstrumentationRegistry.getArguments().getString("phase")
        val note = File(app.filesDir, "settings-test.json")
        val before = values()
        val state = SettingsState.of(app)
        if (phase == "check") {
            val kept = JSONObject(note.readText())
            assertTrue("the same process", kept.getInt("pid") != Process.myPid())
            val now = kept.getJSONObject("now")
            // "Start with the limiter off" was on too, so the limiter is off now: that is right.
            val lost = now.keys().asSequence().filter { it != "downloads.speedLimiterEnabled" && !before.isAt(it, now.getString(it)) }.map { "$it: ${before[it]} and not ${now.getString(it)}" }.toList()
            restore(state, kept.getJSONObject("before"))
            note.delete()
            assertEquals("lost by the restart", emptyList<String>(), lost)
            return@runBlocking
        }
        val old = JSONObject()
        val now = JSONObject()
        val wrong = ArrayList<String>()
        for (r in rows) {
            if (r.path.isEmpty()) continue
            val v = values()
            val value = other(r, v) ?: continue
            old.put(r.path, jsonOf(v[r.path].let { if (it is org.json.JSONArray) v.list(r.path) else it }))
            try {
                state.write(r.path, value)
                val after = values()
                // What the core tidied up on the way counts; staying as it was doesn't.
                if (after.isAt(r.path, old.getString(r.path))) wrong += "${r.path} stayed ${v[r.path]}"
                else if (after[r.path] !is org.json.JSONArray) assertTrue("${r.path}: ${after[r.path]} and not $value", after.isAt(r.path, jsonOf(value)))
                now.put(r.path, jsonOf(after[r.path].let { if (it is org.json.JSONArray) after.list(r.path) else it }))
            } catch (e: Exception) {
                wrong += "${r.path} = $value: $e"
            }
        }
        // One setting may change another (a new limit switches it on), so only the end counts.
        val end = values()
        for (k in now.keys().asSequence().toList()) now.put(k, jsonOf(end[k].let { if (it is org.json.JSONArray) end.list(k) else it }))
        if (phase == "change") note.writeText(JSONObject().put("pid", Process.myPid()).put("before", old).put("now", now).toString()) else restore(state, old)
        assertEquals("not taken", emptyList<String>(), wrong)
        assertTrue("too few: ${now.length()}", now.length() > 100)
    }

    private suspend fun restore(state: SettingsState, old: JSONObject) {
        for (k in old.keys()) runCatching { state.write(k, valueOf(old.getString(k)).let { v -> if (v is org.json.JSONArray) List(v.length()) { v.get(it) } else if (v == JSONObject.NULL) null else v }) }
    }

    /** The look changes at once, on the screen where it was picked. */
    @Test fun aSwitchOnTheScreenChangesTheSetting() {
        open("settings", "at" to "appearance.showCategories")
        val row = device.wait(Until.findObject(By.res("setting.appearance.showCategories")), 15_000)
        assertNotNull(row)
        val was = values().flag("appearance.showCategories")
        row.click()
        for (i in 0..40) if (values().flag("appearance.showCategories") == was) Thread.sleep(50)
        assertEquals(!was, values().flag("appearance.showCategories"))
        device.findObject(By.res("setting.appearance.showCategories")).click()
        for (i in 0..40) if (values().flag("appearance.showCategories") != was) Thread.sleep(50)
        assertEquals(was, values().flag("appearance.showCategories"))
    }

    private companion object {
        val TEXTS = mapOf(
            "video.fileTemplate" to "%(title)s.%(ext)s", "video.subtitleLangs" to "de", "proxy.address" to "127.0.0.1:9", "connection.userAgent" to "Test/1.0",
            "mobile.browser.customSearch" to "https://example.com/?q=%s", "mobile.browser.home" to "https://example.com/", "mobile.tube.captionsLanguage" to "de",
            "mobile.tube.region" to "DE", "mobile.tube.language" to "de", "huggingFace.endpoint" to "https://hf-mirror.com", "send.pin" to "4321", "send.alias" to "Tester",
        )
        val TAGS = mapOf(
            "downloads.openTypes" to "epub", "capture.extensions" to "xyz", "capture.mimeTypes" to "application/x-test",
            "connection.torrentTrackers" to "udp://tracker.example.org:1337/announce", "archives.passwords" to "secret",
        )
    }
}
