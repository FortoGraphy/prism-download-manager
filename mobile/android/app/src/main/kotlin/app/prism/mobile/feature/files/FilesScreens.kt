package app.prism.mobile.feature.files

import app.prism.mobile.nav.Kind
import app.prism.mobile.nav.Screens
import app.prism.mobile.nav.Tab

/** The files that Prism made on this phone: their list, pictures, tools and the space they take. */
fun Screens.filesScreens() {
    // `category`: shows only this one; `path`: a folder of a download (a torrent, an unpacked archive).
    add("files", Kind.List) { FilesScreen() }
    // Everything of one kind: `id`, a category; without it all files.
    add(KIND, Kind.Page, Tab.Files) { route -> FilesScreen(route["id"], whole = true) }
    add("folder", Kind.Page) { route -> FolderScreen(route["path"].orEmpty()) }
    add("storage", Kind.Page) { StorageScreen() }
    // One file and all that can be done with it: `path`.
    add("file", Kind.Sheet) { route -> FileSheet(route["path"].orEmpty()) }
    // An archive: what is inside, and "Extract": `path`; with `go` it begins at once.
    add("archive", Kind.Sheet) { route -> ArchiveSheet(route["path"].orEmpty(), route["go"] != null) }
    // Several files: `path`, or `paths`, one on a line.
    add("moveFiles", Kind.Sheet) { route -> MoveSheet(route) }
    add("convert", Kind.Sheet) { route -> ConvertSheet(route) }
    add("shrink", Kind.Sheet) { route -> ShrinkSheet(route) }
    // A picture on the whole screen: `path`.
    add("picture", Kind.Full) { route -> PictureScreen(route["path"].orEmpty()) }
}
