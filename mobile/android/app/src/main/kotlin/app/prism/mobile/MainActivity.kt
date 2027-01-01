package app.prism.mobile

import android.content.Intent
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import android.view.Menu
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.LaunchedEffect
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.components.Presence
import app.prism.mobile.feature.browser.Browser
import app.prism.mobile.feature.onboarding.WELCOME
import app.prism.mobile.nav.Links
import app.prism.mobile.nav.Nav
import app.prism.mobile.nav.Route
import app.prism.mobile.nav.Screens
import app.prism.mobile.nav.Shell
import app.prism.mobile.theme.PrismTheme
import kotlinx.coroutines.channels.Channel

/** The app's window. All of the app is one activity; other apps' sharing has its own. */
class MainActivity : ComponentActivity() {
    private val wanted = Channel<Route>(Channel.UNLIMITED)

    override fun onCreate(savedInstanceState: Bundle?) {
        installSplashScreen()
        super.onCreate(savedInstanceState)
        // The same picture already stands under the system's one, see [Start]: without this it would
        // fade away first and come back.
        if (Build.VERSION.SDK_INT >= 31 && savedInstanceState == null) splashScreen.setOnExitAnimationListener { it.remove() }
        if (savedInstanceState == null && alone()) return
        enableEdgeToEdge()
        // After a rotation the intent is the old one and its screen is already open.
        if (savedInstanceState == null) {
            Browser.anew()
            take(intent)
        }
        val app = prism
        app.asks.attach(this)
        setContent {
            // Asked for here, outside of anything that waits for its size, the places of the system's
            // bars are known before the first layout. Asked for inside, they come one frame late:
            // the header stands under the clock and jumps down.
            WindowInsets.safeDrawing
            val look by app.look.collectAsStateWithLifecycle()
            val saver by app.monitors.saver.collectAsStateWithLifecycle()
            val screens = remember { Screens.app() }
            val nav = rememberSaveable(saver = Nav.saver(screens)) { Nav(screens) }
            // What the app was opened for stands there before the first frame: neither home nor the
            // first steps flash before it.
            // Whoever comes with a wish has no time for the first steps; they show at another start.
            fun visit(route: Route) {
                nav.leave(WELCOME)
                nav.visit(route)
            }
            remember(nav) { generateSequence { wanted.tryReceive().getOrNull() }.forEach(::visit) }
            LaunchedEffect(nav) { for (route in wanted) visit(route) }
            CompositionLocalProvider(LocalApp provides app) {
                PrismTheme(look, saver) { Start(app, first = savedInstanceState == null) { Shell(nav, screens) } }
            }
        }
    }

    /**
     * Prism is always the first window of its task. When an update or "Force stop" ends it under an
     * open file picker, or Back takes it away in the moment something outside opens, only that window
     * stays there and the new one would come over it: Back from Prism would show a window that
     * belongs to nobody. Then the task begins once more without it.
     */
    private fun alone(): Boolean {
        if (isTaskRoot || intent.flags and Intent.FLAG_ACTIVITY_CLEAR_TASK != 0) return false
        val again = Intent(intent).setClass(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
        if (!Links.start(this, again)) return false
        finish()
        return true
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        prism.language()
    }

    override fun onUserInteraction() {
        super.onUserInteraction()
        Presence.touched()
    }

    /** No menu of the system: the Menu key would open an empty one, unseen, and it would take the keys and Back. */
    override fun onCreatePanelMenu(featureId: Int, menu: Menu) = false

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        take(intent)
    }

    private fun take(intent: Intent) {
        Links.route(intent)?.let { wanted.trySend(it) }
    }
}
