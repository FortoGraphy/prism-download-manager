package app.prism.mobile.share

import android.content.Intent
import android.os.Bundle
import android.view.Menu
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.SheetFrame
import app.prism.mobile.core.ffi.ShareUpdate
import app.prism.mobile.nav.Links
import app.prism.mobile.nav.Route
import app.prism.mobile.prism
import app.prism.mobile.theme.PrismTheme

/**
 * "Share to Prism" from another app: a small sheet over that app, in its own task, so the other
 * app stays where it was. The service starts before anything else: what was shared goes on
 * downloading after this sheet, and that app, are closed.
 */
class ShareActivity : ComponentActivity() {
    private val model: ShareModel by viewModels { ShareModel.Factory }
    private val visible = MutableTransitionState(false).apply { targetState = true }

    @OptIn(ExperimentalComposeUiApi::class)
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val app = prism
        app.asks.attach(this)
        // Not after a rotation. After the end of the app only what didn't reach the core: the rest
        // would be downloaded again.
        if (model.empty) {
            if (savedInstanceState?.getBoolean(REACHED) == true) model.over()
            else {
                // Now, while this activity is visible: later the system wouldn't allow it.
                app.work.start()
                model.take(Shared.of(this, intent))
            }
        }
        setContent {
            val look by app.look.collectAsStateWithLifecycle()
            CompositionLocalProvider(LocalApp provides app) {
                PrismTheme(look) {
                    val close = { visible.targetState = false }
                    LaunchedEffect(visible.isIdle, visible.currentState) { if (visible.isIdle && !visible.currentState && !visible.targetState) finish() }
                    BoxWithConstraints(Modifier.fillMaxSize().semantics { testTagsAsResourceId = true }) {
                        SheetFrame(visible, dialog = maxWidth >= 600.dp, onClose = close) {
                            ShareSheet(model, onClose = close, onOpen = { route ->
                                openApp(route)
                                close()
                            })
                        }
                    }
                }
            }
        }
    }

    /** No menu of the system: the Menu key would open an empty one, unseen, and it would take the keys and Back. */
    override fun onCreatePanelMenu(featureId: Int, menu: Menu) = false

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        prism.work.start()
        // The sheet of the share before may be just closing, or it was closed out of sight.
        visible.targetState = true
        model.take(Shared.of(this, intent))
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putBoolean(REACHED, model.reached)
    }

    private fun openApp(route: Route) = Links.start(this, Links.intent(this, route))

    private companion object {
        const val REACHED = "reached"
    }
}
