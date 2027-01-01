package app.prism.mobile.feature.settings

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.components.Card
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.Text
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Nav
import app.prism.mobile.theme.Prism

internal const val REPORT = "report"

/**
 * "Report a problem": the form on GitHub, with the phone, the system and Prism's version already in
 * it. What Prism wrote down about itself is offered beside it, and goes there only when the user
 * attaches it.
 */
@Composable
internal fun ReportSheet() {
    val app = LocalApp.current
    val context = LocalContext.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val opening = rememberDoing()
    SheetBody(t("Report a problem"), { nav.close(entry) }, footer = {
        PrismButton(t("Open the form"), {
            opening.run {
                context.openOutside(app.core.call { it.reportLink() }, nav)
                nav.close(entry)
            }
        }, Modifier.fillMaxWidth().testTag("report.open"), icon = "external", busy = opening.busy)
    }) {
        Column(Modifier.padding(horizontal = 20.dp).padding(bottom = 8.dp), Arrangement.spacedBy(16.dp)) {
            Text(t("Tell us in a form on GitHub what happened. Everybody can read it there, and you need a free account."), style = Prism.type.body)
            Card(padding = 16.dp) {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text(t("A report from Prism helps to find the cause. Save it and attach it to the form."), style = Prism.type.body)
                    Text(t("It has no passwords, but names of downloads and sites can be in it."), style = Prism.type.small, color = Prism.colors.text2)
                    ReportButtons(main = false)
                }
            }
            opening.problem?.let { ErrorLine(it.plainAgain()) }
        }
    }
}

/** The way to it in Diagnostics and in About. */
@Composable
internal fun ReportRow(modifier: Modifier = Modifier) {
    val nav = LocalNav.current
    Card(modifier) {
        ListRow(t("Report a problem"), Modifier.testTag("report"), trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) }) { nav.open(REPORT) }
    }
}

/** In the browser of the phone, where people are signed in. A phone without one still has Prism's. */
internal fun Context.openOutside(url: String, nav: Nav) {
    try {
        startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
    } catch (e: RuntimeException) {
        if (e !is android.content.ActivityNotFoundException && e !is SecurityException) throw e
        nav.open("browser", "url" to url)
    }
}
