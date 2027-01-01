package app.prism.mobile.feature.browser

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import app.prism.mobile.components.ConfirmDialog
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.Switch
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.i18n.t
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii

/** The question that waits: of the page on the screen, then of the browser. One at a time. */
@Composable
internal fun AskHost(browser: Browser) {
    val tab = browser.current
    val ask = tab?.asks?.firstOrNull() ?: browser.asks.firstOrNull() ?: return
    val done = {
        tab?.asks?.remove(ask)
        browser.asks.remove(ask)
        Unit
    }
    key(ask) {
        when (ask) {
            is PageAsk.Script -> ScriptDialog(ask, done) { tab?.guard?.quiet = true }
            is PageAsk.Leave -> ConfirmDialog(
                t("Leave this page?"), t("Leave"), onConfirm = ask::yes, onDismiss = done, onCancel = ask::no,
                detail = t("What you entered on {site} may be lost.", "site" to ask.host), cancel = t("Stay"),
            )
            is PageAsk.Permit -> ConfirmDialog(
                permitTitle(ask), t("Allow"), onConfirm = ask::yes, onDismiss = done, onCancel = ask::no,
                detail = t("It applies until you close Prism."), cancel = t("Block"),
            )
            is PageAsk.Outside -> ConfirmDialog(
                if (ask.app != null) t("Open in {app}?", "app" to ask.app) else t("Open in another app?"), t("Open"), onConfirm = ask::yes, onDismiss = done, onCancel = ask::no,
                detail = if (ask.host.isEmpty()) ask.target else t("{site} wants to open {target}", "site" to ask.host, "target" to ask.target),
            )
            is PageAsk.SignIn -> SignInDialog(ask, done)
            is PageAsk.Tube -> TubeDialog(ask, done)
        }
    }
}

@Composable
private fun permitTitle(ask: PageAsk.Permit): String = when {
    Site.Camera in ask.what && Site.Microphone in ask.what -> t("Let {site} use the camera and microphone?", "site" to ask.host)
    Site.Camera in ask.what -> t("Let {site} use the camera?", "site" to ask.host)
    Site.Microphone in ask.what -> t("Let {site} use the microphone?", "site" to ask.host)
    Site.Location in ask.what -> t("Let {site} know where you are?", "site" to ask.host)
    else -> t("Let {site} play protected videos?", "site" to ask.host)
}

@Composable
private fun ScriptDialog(ask: PageAsk.Script, done: () -> Unit, quiet: () -> Unit) {
    var text by rememberSaveable { mutableStateOf(ask.start) }
    var enough by rememberSaveable { mutableStateOf(false) }
    val title = t("{site} says", "site" to ask.host)
    val end = {
        if (enough) quiet()
        done()
    }
    if (ask.kind == PageAsk.Script.Kind.Alert) {
        val ok = {
            end()
            ask.no()
        }
        Frame(title, ask.text, ok) {
            if (ask.tiring) Enough(enough) { enough = it }
            PrismButton(t("OK (button)"), ok, Modifier.align(Alignment.End), small = true)
        }
    } else ConfirmDialog(
        title, t("OK (button)"), onConfirm = { ask.yes(text) }, onDismiss = end, onCancel = ask::no, detail = ask.text.ifEmpty { null },
        extra = if (ask.kind == PageAsk.Script.Kind.Confirm && !ask.tiring) null else {
            {
                if (ask.kind == PageAsk.Script.Kind.Prompt) TextField(text, { text = it }, label = null)
                if (ask.tiring) Enough(enough) { enough = it }
            }
        },
    )
}

/** For pages that ask again and again. */
@Composable
private fun Enough(on: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.testTag("browser.enough").toggleable(on, role = Role.Switch, onValueChange = onChange).defaultMinSize(minHeight = 48.dp),
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Text(t("Don't let this page ask again"), Modifier.weight(1f), style = Prism.type.small, color = Prism.colors.text2)
        Switch(on, null)
    }
}

@Composable
private fun SignInDialog(ask: PageAsk.SignIn, done: () -> Unit) {
    var user by rememberSaveable { mutableStateOf("") }
    // Not saved with the screen: a password stays only in memory.
    var password by androidx.compose.runtime.remember { mutableStateOf("") }
    val go = {
        done()
        ask.yes(user, password)
    }
    ConfirmDialog(
        t("Sign in to {site}", "site" to ask.host), t("Sign in"), onConfirm = { ask.yes(user, password) }, onDismiss = done, onCancel = ask::no,
        detail = if (ask.again) t("The name or password isn't right.") else t("The server wants a user name and password."),
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            TextField(user, { user = it }, label = t("User name"), action = ImeAction.Next)
            TextField(password, { password = it }, label = t("Password"), password = true, onAction = go)
        }
    }
}

@Composable
private fun TubeDialog(ask: PageAsk.Tube, done: () -> Unit) = ConfirmDialog(
    t("Open YouTube in Prism Tube?"), t("Prism Tube"), onConfirm = { ask.choose(true) }, onDismiss = done, onCancel = {},
    detail = t("Prism Tube plays videos and music and downloads them. Prism remembers what you choose; the browser's menu can change it."),
    cancel = t("Cancel"),
) {
    PrismButton(t("Stay on the web"), {
        done()
        ask.choose(false)
    }, kind = app.prism.mobile.components.ButtonKind.Ghost, small = true)
}

/** A dialog with its own buttons; back and a tap beside it mean [onDismiss]. */
@Composable
internal fun Frame(title: String, detail: String?, onDismiss: () -> Unit, content: @Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit) {
    val c = Prism.colors
    Dialog(onDismiss) {
        Column(
            Modifier.widthIn(max = 420.dp).fillMaxWidth().clip(Radii.dialog).background(c.overlay).border(1.dp, c.line, Radii.dialog).verticalScroll(rememberScrollState()).padding(24.dp),
            Arrangement.spacedBy(12.dp),
        ) {
            Text(title, Modifier.semantics { heading() }, style = Prism.type.h2)
            if (!detail.isNullOrEmpty()) Text(detail, style = Prism.type.body, color = c.text2)
            content()
        }
    }
}
