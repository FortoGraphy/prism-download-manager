package app.prism.mobile.feature.browser

import app.prism.mobile.nav.Kind
import app.prism.mobile.nav.Screens
import app.prism.mobile.nav.Tab

/**
 * The browser: its start page (`url` opens a page), one page with its own bars, the tabs,
 * bookmarks with history, and sheets over them. Others may open `browser` with `url` and
 * `browser.clear`, the sheet that deletes browsing data.
 */
fun Screens.browserScreens() {
    add("browser", Kind.Page) { StartScreen() }
    add(Browser.PAGE, Kind.Page, Tab.Browser) { PageScreen() }
    add(TABS, Kind.Page, Tab.Browser) { TabsScreen() }
    // `at`: "history" or nothing for bookmarks.
    add(LIBRARY, Kind.Page, Tab.Browser) { route -> LibraryScreen(route["at"] == "history") }
    add(MENU, Kind.Sheet) { MenuSheet() }
    add(FINDS, Kind.Sheet) { FindsSheet() }
    add(HELD, Kind.Sheet) { HeldSheet() }
    add(ANSWER, Kind.Sheet) { BrowserAnswer() }
    add(OFFER, Kind.Sheet) { OfferSheet() }
    add("browser.clear", Kind.Sheet) { ClearSheet() }
    add(ACCOUNT, Kind.Sheet) { AccountSheet() }
}

internal const val TABS = "browser.tabs"
internal const val ACCOUNT = "browser.account"
internal const val LIBRARY = "browser.library"
internal const val MENU = "browser.menu"
internal const val FINDS = "browser.finds"
