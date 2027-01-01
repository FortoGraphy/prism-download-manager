package app.prism.mobile.feature.tube

import app.prism.mobile.nav.Kind
import app.prism.mobile.nav.Screens
import app.prism.mobile.nav.Tab

/**
 * Prism Tube: YouTube without an account. `tube` is its first page (`url` opens what an address
 * leads to), the rest are pages over it and two sheets. A video is `tube.video` with `id`.
 */
fun Screens.tubeScreens() {
    add("tube", Kind.Page, Tab.Browser) { route -> TubeScreen(route["url"]) }
    add(SEARCH, Kind.Page, Tab.Browser) { route -> SearchScreen(route["q"], route["music"] != null) }
    add(VIDEO, Kind.Stage, Tab.Browser) { route -> VideoScreen(route) }
    add(CHANNEL, Kind.Page, Tab.Browser) { route -> ChannelScreen(route["id"].orEmpty(), route["name"]) }
    add(PLAYLIST, Kind.Page, Tab.Browser) { route -> PlaylistScreen(route["id"].orEmpty(), route["name"], route["music"] != null) }
    add(OWN, Kind.Page, Tab.Browser) { route -> OwnPlaylistScreen(route["id"].orEmpty()) }
    add(ALBUM, Kind.Page, Tab.Browser) { route -> AlbumScreen(route["id"].orEmpty(), route["name"]) }
    add(ARTIST, Kind.Page, Tab.Browser) { route -> ArtistScreen(route["id"].orEmpty(), route["name"]) }
    add(GENRE, Kind.Page, Tab.Browser) { route -> GenreScreen(route["id"].orEmpty(), route["name"]) }
    add(IMPORT, Kind.Page, Tab.Browser) { ImportScreen() }
    add(ACTIONS, Kind.Sheet) { route -> ActionsSheet(route) }
    add(SAVE, Kind.Sheet) { route -> SaveSheet(route) }
}

internal const val SEARCH = "tube.search"
internal const val VIDEO = "tube.video"
internal const val CHANNEL = "tube.channel"
internal const val PLAYLIST = "tube.playlist"
internal const val OWN = "tube.own"
internal const val ALBUM = "tube.album"
internal const val ARTIST = "tube.artist"
internal const val GENRE = "tube.genre"
internal const val IMPORT = "tube.import"
internal const val ACTIONS = "tube.actions"
internal const val SAVE = "tube.save"
