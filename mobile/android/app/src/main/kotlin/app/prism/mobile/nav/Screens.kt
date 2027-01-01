package app.prism.mobile.nav

import androidx.compose.runtime.Composable
import app.prism.mobile.feature.browser.browserScreens
import app.prism.mobile.feature.downloads.downloadsScreens
import app.prism.mobile.feature.files.filesScreens
import app.prism.mobile.feature.onboarding.onboardingScreens
import app.prism.mobile.feature.player.playerScreens
import app.prism.mobile.feature.send.sendScreens
import app.prism.mobile.feature.settings.settingsScreens
import app.prism.mobile.feature.tube.tubeScreens

enum class Kind {
    /** A list whose [Page]s and [Detail]s stand beside it on a wide window. */
    List,

    /** A screen of its own; beside the list under it on a wide window. */
    Page,

    /** A sheet on a phone, the second column beside its list on a wide window. */
    Detail,

    /** A sheet on a phone, a centred dialog on a wide window. */
    Sheet,

    /** A page that begins with a picture under the signs of the status bar: a video. The bar or the rail stays. */
    Stage,

    /** Over everything, bars included: a picture, the first steps. */
    Full;

    /** Has the window for itself: no list stands beside it. */
    val whole get() = this == Stage || this == Full
}

class Screen(
    val kind: Kind,
    /** The tab it belongs to: opened from elsewhere, it opens there. `null` = wherever it is asked for. */
    val tab: Tab?,
    /** What a wide window shows beside a [Kind.List] when nothing is chosen; without it the list takes the whole width. */
    val empty: (@Composable () -> Unit)?,
    /** The lists whose rows a [Kind.Detail] is about; it stands only beside those. */
    val list: Set<String>?,
    val content: @Composable (Route) -> Unit,
)

/** What can be opened. Every feature adds its screens in one function (`fun filesScreens()`). */
class Screens {
    private val all = HashMap<String, Screen>()

    fun add(name: String, kind: Kind, tab: Tab? = null, empty: (@Composable () -> Unit)? = null, list: Set<String>? = null, content: @Composable (Route) -> Unit) {
        check((kind == Kind.Detail) == (list != null)) { "$name: a detail names its list, nothing else does" }
        check(all.put(name, Screen(kind, tab, empty, list, content)) == null) { "two screens are called $name" }
    }

    fun has(name: String) = name in all

    operator fun get(name: String): Screen = all[name] ?: error("no screen is called $name")

    companion object {
        /** The whole app. A new feature adds its line here. */
        fun app() = Screens().apply {
            downloadsScreens()
            filesScreens()
            playerScreens()
            browserScreens()
            tubeScreens()
            sendScreens()
            settingsScreens()
            onboardingScreens()
        }
    }
}
