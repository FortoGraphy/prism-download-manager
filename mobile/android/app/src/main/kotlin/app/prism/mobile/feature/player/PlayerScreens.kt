package app.prism.mobile.feature.player

import app.prism.mobile.nav.Kind
import app.prism.mobile.nav.Screens

/** The player of videos and music, see `README.md` in this folder. */
fun Screens.playerScreens() {
    add("player", Kind.Stage) { route -> PlayerScreen(route) }
    add("player.options", Kind.Sheet) { route -> OptionsSheet(route["at"]) }
    add("player.queue", Kind.Sheet) { QueueSheet() }
}
