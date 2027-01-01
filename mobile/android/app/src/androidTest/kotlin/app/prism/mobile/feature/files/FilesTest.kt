package app.prism.mobile.feature.files

import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Color
import android.net.Uri
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.UiObject2
import androidx.test.uiautomator.Until
import app.prism.mobile.core.Phase
import app.prism.mobile.feature.player.player
import app.prism.mobile.i18n.t
import app.prism.mobile.prism
import java.io.File
import kotlinx.coroutines.Dispatchers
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
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The main ways through Files with real files in the real download folder. Every name begins with
 * "zz prism test", and only such files are deleted.
 */
@RunWith(AndroidJUnit4::class)
class FilesTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val device = UiDevice.getInstance(instrumentation)
    private val app = instrumentation.targetContext.prism
    private val dir: File by lazy { File(app.store.settings.value!!.downloadDir) }

    @Before fun open() {
        // The keyboard and the bars of the phone must not hide what a test looks for.
        device.setOrientationNatural()
        app.startActivity(app.packageManager.getLaunchIntentForPackage(app.packageName)!!.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TASK or Intent.FLAG_ACTIVITY_NEW_TASK))
        runBlocking { withTimeout(30_000) { app.store.phase.first { it == Phase.Ready } } }
        clean()
        dir.mkdirs()
        picture("$NAME red.png", Color.RED)
        picture("$NAME blue.png", Color.BLUE)
        File(dir, "$NAME text.txt").writeText("text")
        File(dir, "$NAME film.mkv").writeBytes(instrumentation.context.assets.open("player/two.mkv").use { it.readBytes() })
        app.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("prism://files")).setPackage(app.packageName).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        find("files")
        app.library.refresh()
    }

    @After fun end() {
        runBlocking { withContext(Dispatchers.Main) { app.player.stop() } }
        device.setOrientationNatural()
        device.unfreezeRotation()
        clean()
    }

    private fun clean() {
        dir.listFiles { f -> f.name.startsWith(NAME) }.orEmpty().forEach { it.deleteRecursively() }
    }

    private fun picture(name: String, color: Int) {
        val b = Bitmap.createBitmap(400, 300, Bitmap.Config.ARGB_8888).apply { eraseColor(color) }
        File(dir, name).outputStream().use { b.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    private fun find(tag: String, seconds: Int = 10): UiObject2 = device.wait(Until.findObject(By.res(tag)), seconds * 1000L) ?: throw AssertionError("$tag isn't on the screen")

    private fun gone(tag: String) = assertTrue("$tag is still there", device.wait(Until.gone(By.res(tag)), 10_000))

    private fun file(name: String) = "file.$NAME $name"

    private fun until(what: String, seconds: Int = 30, test: () -> Boolean) {
        val end = System.nanoTime() + seconds * 1_000_000_000L
        while (!test()) {
            if (System.nanoTime() > end) throw AssertionError(what)
            Thread.sleep(100)
        }
    }

    private fun keyboard() = "mInputShown=true" in device.executeShellCommand("dumpsys input_method")

    /** The field itself: the tag is on the frame around it, which takes no text. */
    private fun query(): UiObject2 = find("files.query").let { it.findObject(By.clazz("android.widget.EditText")) ?: it }

    private fun type(text: String) {
        query().text = text
        until("$text is in the field") { query().text == text }
    }

    /** Finds one of the files; with a whole name nothing stands before it on the screen. */
    private fun search(name: String = "") {
        find("files.search").click()
        type("$NAME $name")
        // The keyboard would lie over the rows.
        until("the keyboard") { keyboard() }
        device.pressBack()
        find(file(name.ifEmpty { "red.png" }))
    }

    private fun menu(name: String) {
        find(file(name)).longClick()
        find("files.act.more")
    }

    /** An action from the menu of the chosen files, by its English name. */
    private fun choose(action: String) {
        find("files.act.more").click()
        (device.wait(Until.findObject(By.text(t(action))), 5_000) ?: throw AssertionError("$action isn't in the menu")).click()
    }

    @Test fun searchRenameAndDelete() {
        search("text.txt")
        menu("text.txt")
        choose("Rename")
        // Dialogs and menus are windows of their own, without the tags.
        val field = device.wait(Until.findObject(By.clazz("android.widget.EditText")), 5_000)
        assertEquals("the ending stands beside it", "$NAME text", field.text)
        field.text = "$NAME renamed"
        // The second one is the button, the first the title.
        device.findObjects(By.text(t("Rename"))).last().click()
        until("renamed") { File(dir, "$NAME renamed.txt").exists() }
        // The search was for the old name.
        type("$NAME renamed")
        find(file("renamed.txt"))
        assertEquals("text", File(dir, "$NAME renamed.txt").readText())
        assertFalse(File(dir, "$NAME text.txt").exists())
        menu("renamed.txt")
        // Nobody asks: it can be taken back, and the file stays until that is over.
        find("files.act.Delete").click()
        gone(file("renamed.txt"))
        assertTrue(File(dir, "$NAME renamed.txt").exists())
        device.wait(Until.findObject(By.text(t("Undo"))), 3_000).click()
        find(file("renamed.txt"))
        assertTrue(File(dir, "$NAME renamed.txt").exists())
        menu("renamed.txt")
        find("files.act.Delete").click()
        until("deleted") { !File(dir, "$NAME renamed.txt").exists() }
        gone(file("renamed.txt"))
        gone("files.actions")
    }

    @Test fun choosesAndPacks() {
        search()
        find(file("red.png")).longClick()
        find("files.actions")
        find(file("blue.png")).click()
        choose("Pack into ZIP")
        until("the archive") { dir.listFiles { f -> f.name.startsWith(NAME) && f.name.endsWith(".zip") }.orEmpty().isNotEmpty() }
    }

    @Test fun convertsAPicture() {
        search()
        menu("red.png")
        choose("Convert")
        find("convert.jpg").click()
        find("convert.go").click()
        gone("convert.sheet")
        until("the new picture") { File(dir, "$NAME red.jpg").length() > 0 }
        find(file("red.jpg"), 20)
        assertTrue("the original stays", File(dir, "$NAME red.png").exists())
    }

    @Test fun picturesOpenAndClose() {
        search()
        find(file("red.png")).click()
        find("picture")
        device.pressBack()
        find(file("red.png"))
    }

    @Test fun aVideoPlaysOnInTheSmallPlayer() {
        search()
        find(file("film.mkv")).click()
        find("player")
        until("plays") { runBlocking { withContext(Dispatchers.Main) { app.player.position > 0 } } }
        device.pressBack()
        find("mini")
        assertNotNull(app.player.state.value)
        find("mini.close").click()
        gone("mini")
        assertNull(app.player.state.value)
    }

    @Test fun turningThePhoneKeepsTheSearchAndTheChoice() {
        search()
        find(file("red.png")).longClick()
        find("files.actions")
        device.setOrientationLeft()
        find("files.actions")
        device.setOrientationNatural()
        find("files.actions")
        assertEquals("$NAME ", query().text)
        find(file("red.png"))
        // The field may have its keyboard again after a turn: the first Back is for that one.
        if (keyboard()) device.pressBack()
        device.pressBack()
        gone("files.actions")
        assertNotNull("only the choice ended", device.findObject(By.res("files.query")))
    }

    private companion object {
        const val NAME = "zz prism test"
    }
}
