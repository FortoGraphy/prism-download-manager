package app.prism.mobile

import android.Manifest
import android.app.NotificationManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.Parcel
import android.os.Parcelable
import android.os.SystemClock
import android.view.KeyEvent
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Phase
import app.prism.mobile.core.PrismStore
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.ShareState
import app.prism.mobile.core.ffi.Start
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.i18n.t
import app.prism.mobile.service.Notices
import app.prism.mobile.service.PrismService
import app.prism.mobile.share.ShareActivity
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import java.security.MessageDigest
import kotlin.concurrent.thread

/**
 * What other apps send in, and the service that keeps the work alive. The tests run inside the
 * app: when it crashes, so do they.
 */
@RunWith(AndroidJUnit4::class)
class OutsideTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val device = UiDevice.getInstance(instrumentation)
    private val app = instrumentation.targetContext.prism

    @Before fun open(): Unit = runBlocking {
        // Without the first the system keeps the running notification to itself; the second is asked
        // for at the first download on Android 10.
        if (Build.VERSION.SDK_INT >= 33) instrumentation.uiAutomation.grantRuntimePermission(app.packageName, Manifest.permission.POST_NOTIFICATIONS)
        if (Build.VERSION.SDK_INT <= 29) instrumentation.uiAutomation.grantRuntimePermission(app.packageName, Manifest.permission.WRITE_EXTERNAL_STORAGE)
        app.startActivity(app.packageManager.getLaunchIntentForPackage(app.packageName)!!.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TASK or Intent.FLAG_ACTIVITY_NEW_TASK))
        assertNotNull("the first screen", device.wait(Until.findObject(By.res("home")), 15_000))
        withTimeout(20_000) { app.store.phase.first { it == Phase.Ready } }
    }

    @Test fun strangeLinksOnlyOpenTheApp() {
        fun link(to: String) = Intent(Intent.ACTION_VIEW, Uri.parse(to))
        fun screen(name: String) = Intent(SCREEN).putExtra(SCREEN, name)
        val strange = listOf(
            link("prism://player"), link("prism://storage/x"), link("prism://nothing"), link("prism:"), link("magnet:"),
            screen("player").putExtra("arg.path", "/a.mp4"), screen("storage"), screen("item"),
            screen("add").putExtra("arg.url", "https://example.com/" + "a".repeat(300_000)),
            screen("add").let { it.replaceExtras(foreign("arg.url")) }, Intent(SCREEN).replaceExtras(foreign(SCREEN)),
        )
        for (i in strange) {
            app.startActivity(i.setClass(app, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            device.waitForIdle()
            SystemClock.sleep(300)
        }
        // A good one still gets through after them: the sheet looks it up at once and shows the file.
        app.startActivity(screen("add").putExtra("arg.url", "https://example.com/b.zip").setClass(app, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        assertTrue("the sheet with the file", device.wait(Until.hasObject(By.text("b.zip")), 8_000))
    }

    @Test fun whatCannotBeReadIsNoShare() {
        val i = Intent(Intent.ACTION_SEND).setType("text/plain").replaceExtras(foreign(Intent.EXTRA_STREAM))
        app.startActivity(i.setClass(app, ShareActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        val said = By.text(t("There is no link in what was shared."))
        assertTrue("the sheet says so", device.wait(Until.hasObject(said), 8_000))
        device.pressBack()
        assertTrue(device.wait(Until.gone(said), 5_000))
    }

    /** A server that says nothing: the sheet says what it waits for. */
    @Test fun aSlowLinkHasWords() {
        try {
            // Not the loopback address by its name: on Android that is ::1.
            ServerSocket(0, 5, InetAddress.getByName("127.0.0.1")).use { server ->
                app.startActivity(
                    Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, "http://127.0.0.1:${server.localPort}/slow")
                        .setClass(app, ShareActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                )
                val said = By.text(t("Finding out what it is…"))
                assertTrue("it says so", device.wait(Until.hasObject(said), 8_000))
                device.pressBack()
                // Only the sheet: the card at home goes on saying the same.
                assertTrue("it can be closed", device.wait(Until.gone(By.text(t("Open Prism"))), 5_000))
            }
        } finally {
            // Without the server the core gives up and puts the link in the list, where it would be
            // tried again and again: nothing may stay for the other tests.
            fun slow() = app.store.items.value.all.filter { it.url.endsWith("/slow") }.map { it.id }
            until(40_000) { slow().isNotEmpty() && app.store.shares.value.none { it.state is ShareState.Working } }
            runBlocking {
                app.core.call { core ->
                    app.store.shares.value.forEach { core.shareDone(it.id) }
                    core.deleteItems(slow(), true, true)
                }
            }
            until { slow().isEmpty() }
        }
    }

    /** "Cancel" on the sheet is for what still comes: a finished file is nobody's to delete there. */
    @Test fun cancelLeavesAFinishedFile() {
        val bytes = "A small file.".toByteArray()
        ServerSocket(0, 20, InetAddress.getByName("127.0.0.1")).use { server ->
            thread {
                // Ends with the server.
                runCatching {
                    while (true) server.accept().use { c ->
                        val head = c.getInputStream().bufferedReader().run { generateSequence(::readLine).takeWhile { it.isNotEmpty() }.toList() }
                        c.getOutputStream().write("HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: ${bytes.size}\r\nConnection: close\r\n\r\n".toByteArray())
                        if (head.firstOrNull()?.startsWith("HEAD") != true) c.getOutputStream().write(bytes)
                    }
                }
            }
            val url = "http://127.0.0.1:${server.localPort}/finished.zip"
            app.startActivity(
                Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, url)
                    .setClass(app, ShareActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            )
            fun item() = app.store.items.value.all.firstOrNull { it.url == url }
            assertTrue("it is finished", until(20_000) { item()?.status == Status.COMPLETED })
            val item = item()!!
            try {
                val opens = device.wait(Until.hasObject(By.res("share.file")), 2_500)
                val cancels = device.hasObject(By.res("share.cancel"))
                // Also when it finishes just before the tap.
                app.actions.cancel(listOf(item))
                SystemClock.sleep(2_000)
                assertTrue("the file is there", File(item.path).length() == bytes.size.toLong() && item() != null)
                assertTrue("the button opens it", opens)
                assertFalse("nothing is left to cancel", cancels)
            } finally {
                runBlocking { app.core.call { it.deleteItems(listOf(item.id), true, true) } }
            }
        }
    }

    /** Android 10: a no to the question, and a yes later in the system's settings. */
    @Test fun aLaterYesOpensThePublicFolder() = runBlocking {
        assumeTrue(Build.VERSION.SDK_INT <= 29)
        val asks = app.getSharedPreferences("asks", Context.MODE_PRIVATE)
        suspend fun choose(folder: File) = app.core.call { it.setSetting("downloads.defaultDir", JSONObject.quote(folder.path)) }
        suspend fun chosen() = app.core.call { it.settings().downloadDir }
        try {
            asks.edit().remove("public").putBoolean("storage", true).commit()
            choose(Folders.private(app))
            app.asks.storage()
            // A yes given while the app runs may open the folder only with its next start (`pm grant`
            // before the test shows the other half): until then nothing may go where it can't be written.
            val open = Folders.canWrite(Folders.public)
            assertEquals((if (open) Folders.public else Folders.private(app)).path, chosen())
            if (!open) return@runBlocking
            // From now on it's the user's choice, also when it's Prism's own folder.
            choose(Folders.private(app))
            app.asks.storage()
            assertEquals(Folders.private(app).path, chosen())
            choose(Folders.public)
        } finally {
            asks.edit().remove("storage").commit()
        }
    }

    @Test fun pasteWithNothingCopiedSaysSo() {
        instrumentation.runOnMainSync { app.getSystemService(ClipboardManager::class.java).clearPrimaryClip() }
        device.wait(Until.findObject(By.res("add")), 5_000).click()
        device.wait(Until.findObject(By.res("add.paste")), 5_000).click()
        assertTrue(device.wait(Until.hasObject(By.text(t("There is nothing to paste. Copy a link first."))), 5_000))
    }

    /** The system ends an app that keeps too much when it leaves the screen. */
    @Test fun aLongPasteSurvivesLeaving() {
        val links = "https://example.com/a.zip\n".repeat(18_500)
        instrumentation.runOnMainSync { app.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("links", links)) }
        // The system's own preview of what was copied lies over the buttons for a while.
        SystemClock.sleep(8_000)
        device.wait(Until.findObject(By.res("add")), 5_000).click()
        device.wait(Until.findObject(By.res("add.way.list")), 5_000).click()
        // Past our button, the way a keyboard does it.
        device.wait(Until.findObject(By.res("add.list")), 5_000).click()
        device.pressKeyCode(KeyEvent.KEYCODE_PASTE)
        device.waitForIdle()
        device.pressHome()
        SystemClock.sleep(3_000)
        app.startActivity(app.packageManager.getLaunchIntentForPackage(app.packageName)!!)
        assertTrue("the text is still there", device.wait(Until.hasObject(By.res("add.list").hasDescendant(By.textContains("https://example.com/a.zip"))), 8_000))
    }

    /** A conversion or a link being read is work as well: the processor must not sleep. */
    @Test fun theProcessorStaysAwakeForAllWork() {
        app.store.onEvent(Event.Activity(PrismStore.IDLE.copy(needsBackground = true)))
        assertTrue("awake", until { PrismService.running && awake() })
        // The system may keep a notification without a button back for 10 seconds.
        assertTrue("shown", until(15_000) { shown() })
        app.store.onEvent(Event.Activity(PrismStore.IDLE))
        assertTrue("and free again", until { !PrismService.running && !awake() })
        assertTrue(until { !shown() })
    }

    /** What only waits needs the service, so it notices Wi-Fi, but not the processor. */
    @Test fun waitingLetsTheProcessorSleep() {
        app.store.onEvent(Event.Activity(PrismStore.IDLE.copy(waiting = 1u)))
        assertTrue(until { PrismService.running })
        SystemClock.sleep(1_000)
        assertFalse(awake())
        app.store.onEvent(Event.Activity(PrismStore.IDLE))
        assertTrue(until { !PrismService.running })
    }

    /** A start in the service's last moments must not leave its notification there for good. */
    @Test fun aLateStartDoesNotKeepTheService() {
        app.store.onEvent(Event.Activity(PrismStore.IDLE.copy(needsBackground = true)))
        assertTrue(until(15_000) { PrismService.running && shown() })
        SystemClock.sleep(500)
        app.store.onEvent(Event.Activity(PrismStore.IDLE))
        // It stops two seconds later. The app's thread is busy just then, so the stop and a start
        // that came after it wait there together.
        SystemClock.sleep(1_700)
        Handler(Looper.getMainLooper()).post { SystemClock.sleep(1_000) }
        SystemClock.sleep(700)
        app.startForegroundService(Intent(app, PrismService::class.java))
        SystemClock.sleep(1_000)
        assertTrue("it ends by itself", until { !PrismService.running && !shown() })
    }

    /** The file is here already, so the torrent is finished at once and only uploads. */
    @Test fun theNotificationCanStopSeeding() = runBlocking {
        val bytes = "Prism is a prism.".toByteArray()
        val piece = MessageDigest.getInstance("SHA-1").digest(bytes)
        val folder = File(app.core.call { it.settings().downloadDir }).apply { mkdirs() }
        val file = File(folder, "prism-seed.bin").apply { writeBytes(bytes) }
        val torrent = File(app.cacheDir, "seed.torrent")
        torrent.writeBytes("d4:infod6:lengthi${bytes.size}e4:name14:prism-seed.bin12:piece lengthi16384e6:pieces20:".toByteArray() + piece + "ee".toByteArray())
        val offer = withTimeout(60_000) { app.core.call { it.torrentOpen(torrent.path) } }
        val id = app.core.call { it.torrentAdd(offer.id, listOf(0u), null, Start.Now, null) }.id
        try {
            withTimeout(60_000) { app.store.items.first { it[id]?.status == Status.COMPLETED } }
            app.core.call { it.startSeeding(id) }
            fun button() = notification()?.actions?.singleOrNull()
            assertTrue("it uploads and says so", until(30_000) { app.store.activity.value.seeding > 0u && button()?.title == t("Stop") })
            button()!!.actionIntent.send()
            assertTrue("it stopped", until { id !in app.store.seeding.value && !PrismService.running })
        } finally {
            app.core.call { it.deleteItems(listOf(id), true, true) }
            torrent.delete()
            file.delete()
        }
    }

    /** Among the locks held now; the report also has a history of all. */
    private fun awake() = device.executeShellCommand("dumpsys power").lines().any { "PARTIAL_WAKE_LOCK" in it && "'Prism:download'" in it }

    private fun notification() = app.getSystemService(NotificationManager::class.java).activeNotifications.firstOrNull { it.id == Notices.RUNNING }?.notification

    private fun shown() = notification() != null

    private fun until(millis: Long = 10_000, done: () -> Boolean): Boolean {
        val end = SystemClock.uptimeMillis() + millis
        while (!done()) if (SystemClock.uptimeMillis() > end) return false else SystemClock.sleep(100)
        return true
    }

    /** Extras with a thing of a class that only their sender has. */
    private fun foreign(key: String): Bundle {
        val p = Parcel.obtain()
        p.writeBundle(Bundle().apply { putParcelable(key, Known()) })
        val known = Known::class.java.name.toByteArray(Charsets.UTF_16LE)
        val gone = Known::class.java.name.replace("Known", "Other").toByteArray(Charsets.UTF_16LE)
        val bytes = p.marshall()
        val at = (0..bytes.size - known.size).first { from -> known.indices.all { bytes[from + it] == known[it] } }
        gone.copyInto(bytes, at)
        p.recycle()
        val changed = Parcel.obtain()
        changed.unmarshall(bytes, 0, bytes.size)
        changed.setDataPosition(0)
        return changed.readBundle(null)!!.also { changed.recycle() }
    }

    class Known : Parcelable {
        override fun describeContents() = 0
        override fun writeToParcel(dest: Parcel, flags: Int) = dest.writeInt(1)

        companion object CREATOR : Parcelable.Creator<Known> {
            override fun createFromParcel(source: Parcel) = Known().also { source.readInt() }
            override fun newArray(size: Int) = arrayOfNulls<Known>(size)
        }
    }

    private companion object {
        const val SCREEN = "app.prism.mobile.SCREEN"
    }
}
