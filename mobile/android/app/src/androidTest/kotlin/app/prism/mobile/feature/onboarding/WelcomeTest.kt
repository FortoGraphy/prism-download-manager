package app.prism.mobile.feature.onboarding

import android.content.Intent
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import app.prism.mobile.core.Phase
import app.prism.mobile.feature.settings.SettingsState
import app.prism.mobile.prism
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/** The first steps come once, on the first start, and every way out of them ends them for good. A tab says once what it is for. */
@RunWith(AndroidJUnit4::class)
class WelcomeTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val device = UiDevice.getInstance(instrumentation)
    private val app = instrumentation.targetContext.prism

    private fun start() = app.startActivity(app.packageManager.getLaunchIntentForPackage(app.packageName)!!.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TASK or Intent.FLAG_ACTIVITY_NEW_TASK))

    @Before fun fresh() = runBlocking {
        device.setOrientationNatural()
        withTimeout(20_000) { app.store.phase.first { it == Phase.Ready } }
        SettingsState.of(app).write("onboardingDone", false)
        WelcomeMemory(app).done = false
    }

    @After fun done() = runBlocking {
        SettingsState.of(app).write("onboardingDone", true)
        WelcomeMemory(app).done = true
        for (i in Intro.entries) WelcomeMemory(app).introduces(i.tab)
    }

    @Test fun aTabSaysOnceWhatItIsFor() {
        WelcomeMemory(app).done = true
        WelcomeMemory(app).again()
        start()
        for ((i, tab) in listOf("tab.files", "tab.browser", "tab.send").withIndex()) {
            device.wait(Until.findObject(By.res(tab)), 15_000).click()
            assertNotNull("$tab says nothing", device.wait(Until.findObject(By.res("intro.done")), 5_000))
            // It has to stand first: a page that comes in doesn't take a tap yet.
            Thread.sleep(700)
            // The button and Back are the same.
            if (i == 0) device.pressBack() else device.findObject(By.res("intro.done")).click()
            assertTrue("$tab still talks", device.wait(Until.gone(By.res("intro")), 5_000))
            device.wait(Until.findObject(By.res(tab)), 5_000).click()
            Thread.sleep(700)
            assertNull("$tab says it again", device.findObject(By.res("intro")))
        }
    }

    @Test fun threeStepsAndNeverAgain() {
        start()
        repeat(3) {
            assertNotNull("step ${it + 1}", device.wait(Until.findObject(By.res("welcome.next")), 15_000))
            device.findObject(By.res("welcome.next")).click()
            Thread.sleep(700)
        }
        assertNotNull("home", device.wait(Until.findObject(By.res("home")), 5_000))
        for (i in 0..40) if (app.store.settings.value?.onboardingDone != true) Thread.sleep(50)
        assertTrue("saved in the core", app.store.settings.value!!.onboardingDone)
        start()
        assertNotNull(device.wait(Until.findObject(By.res("home")), 10_000))
        assertNull("it came again", device.findObject(By.res("welcome")))
    }

    @Test fun skipEndsIt() {
        start()
        device.wait(Until.findObject(By.res("welcome.skip")), 15_000).click()
        assertNotNull("home", device.wait(Until.findObject(By.res("home")), 5_000))
        assertTrue(WelcomeMemory(app).done)
    }
}
