package app.prism.mobile.feature.downloads

import app.prism.mobile.nav.Kind
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Screens
import app.prism.mobile.nav.Tab

fun Screens.downloadsScreens() {
    // Tab of the bar; a wide window shows a download's detail beside it.
    add("downloads", Kind.List, empty = { DownloadsAside() }) { DownloadsScreen() }
    // All of them, with search and filters (see [AllScreen]).
    add(ALL, Kind.List, Tab.Downloads, empty = { DownloadsAside() }) { AllScreen(it) }
    add(FILTER, Kind.Sheet) { LocalEntry.current.let { e -> LocalNav.current.let { nav -> FilterSheet { nav.close(e) } } } }
    // `id`: one download. Beside the list on a wide window, a sheet on a phone.
    add("item", Kind.Detail, list = setOf("downloads", ALL)) { route -> ItemSheet(route["id"].orEmpty()) }
    // `url`: a link that comes from elsewhere; `share`: goes on with what was shared to Prism;
    // `torrent`: a .torrent file ([app.prism.mobile.core.Torrents]).
    add("add", Kind.Sheet) { route -> AddSheet(Pasted.get(route["url"]), route["share"], route["torrent"]) }
    // `id`: another quality of a video that isn't here yet.
    add("quality", Kind.Sheet) { route -> QualitySheet(route["id"].orEmpty()) }
    // `id` and `fix`: what a failed download needs from the user.
    add("repair", Kind.Sheet) { route -> RepairSheet(route["id"].orEmpty(), route["fix"].orEmpty()) }
    // `do` with `ids`: a name, a choice or a yes before something is done with downloads ([Doer]).
    add("act", Kind.Sheet) { route -> ActSheet(route["do"].orEmpty(), route["ids"].orEmpty(), route["with"]) }
}
