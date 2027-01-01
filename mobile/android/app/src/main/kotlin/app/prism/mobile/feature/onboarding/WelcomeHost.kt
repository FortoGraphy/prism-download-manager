package app.prism.mobile.feature.onboarding

import android.content.Context
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.nav.Nav
import app.prism.mobile.nav.Route
import app.prism.mobile.nav.Tab

/** Beside the core, like the look: the very first frame already knows whether to show the steps. */
internal class WelcomeMemory(context: Context) {
    private val prefs = context.getSharedPreferences("welcome", Context.MODE_PRIVATE)
    var done: Boolean
        get() = prefs.getBoolean("done", false)
        set(v) = prefs.edit().putBoolean("done", v).apply()

    /** Whether a tab still has to say what it is for. It says it only once. */
    fun introduces(tab: Tab): Boolean {
        if (Intro.of(tab) == null || seen(tab)) return false
        prefs.edit().putBoolean(key(tab), true).apply()
        return true
    }

    fun seen(tab: Tab) = prefs.getBoolean(key(tab), false)

    /** The first steps are opened again: the tabs say it again too. */
    fun again() = prefs.edit().apply { for (i in Intro.entries) remove(key(i.tab)) }.apply()

    private fun key(tab: Tab) = "intro." + tab.route
}

/**
 * Opens the first steps on the first start. Who came by a link or a shared file wants that done
 * and not a guide, so then they wait for another start. It stands before the frame of the app is
 * drawn, so nothing else shows for a moment before them.
 */
@Composable
fun WelcomeHost(nav: Nav) {
    val app: PrismApp = LocalApp.current
    val memory = remember(app) { WelcomeMemory(app) }
    fun home() = nav.tab == Tab.Downloads && nav.stack().size == 1 && nav.sheets.isEmpty()
    remember(nav) {
        nav.introduces = memory::introduces
        if (!memory.done && app.store.settings.value?.onboardingDone != true && home()) nav.open(Route(WELCOME))
    }
    val settings by app.store.settings.collectAsStateWithLifecycle()
    val done = settings?.onboardingDone
    LaunchedEffect(done) { if (done == true) memory.done = true }
}
