package app.prism.mobile.feature.browser

import app.prism.mobile.core.ffi.PageLink

/**
 * What one page loads and links to. The page's script, the web view's request thread and the
 * service workers all write here, so everything is guarded.
 */
internal class PageLinks {
    private class Seen(var link: PageLink, val at: Long)

    private val all = LinkedHashMap<String, Seen>()

    /** Requests of one place whose names differ only by numbers: pieces of a stream. */
    private val rows = HashMap<String, Int>()

    /** Returns whether anything new came. */
    @Synchronized
    fun add(link: PageLink, at: Long): Boolean {
        if (link.url.length > LONGEST) return false
        val key = link.url.substringBefore('#')
        val old = all[key]
        if (old != null) {
            val was = old.link
            val now = was.copy(
                // The page's own element says more than the request it made.
                tag = if (was.tag == REQUEST) link.tag else was.tag,
                text = was.text ?: link.text, mime = was.mime ?: link.mime, size = was.size ?: link.size, duration = was.duration ?: link.duration,
            )
            if (now == was) return false
            old.link = now
            return true
        }
        if (link.tag == REQUEST) {
            if (piece(key)) return false
            val row = row(key)
            val n = (rows[row] ?: 0) + 1
            rows[row] = n
            if (n == PIECES) return all.entries.removeAll { it.value.link.tag == REQUEST && row(it.key) == row }
            if (n > PIECES) return false
        }
        if (all.size >= MOST || link.tag != REQUEST && about(key)) return false
        all[key] = Seen(link, at)
        return true
    }

    private fun row(url: String) = url.substringBefore('?').replace(NUMBERS, "#")

    /** Another page came: what was seen before [time] belonged to the last one. */
    @Synchronized
    fun forget(time: Long) {
        all.values.removeAll { it.at < time }
        rows.clear()
    }

    /**
     * The page changed its address without loading. Its new player may have asked for the video a
     * moment before; the elements of the page are told again, so those from before are the old ones.
     */
    @Synchronized
    fun turn(now: Long) {
        all.values.removeAll { it.at < now - if (it.link.tag == REQUEST) 1500 else 150 }
        rows.clear()
    }

    @Synchronized
    fun drop(urls: Set<String>) {
        all.values.removeAll { it.link.url in urls }
    }

    @Synchronized
    fun list(): List<PageLink> = all.values.map { it.link }

    companion object {
        const val REQUEST = "request"
        const val MOST = 1500
        const val LONGEST = 8_000
        private const val PIECES = 6
        private val NUMBERS = Regex("\\d+")

        private val PLAYED = setOf(
            "m3u8", "mpd", "mp4", "m4v", "webm", "mov", "mkv", "avi", "flv", "ogv", "3gp",
            "mp3", "m4a", "ogg", "oga", "opus", "flac", "wav", "weba",
        )

        /**
         * Of the streams of a page, in the order they were asked for, those that are only one
         * quality or the sound of an earlier one: a player reads the list of qualities and then
         * the playlists in it, which lie beside it or under it.
         */
        fun qualities(streams: List<String>): Set<String> {
            val lists = ArrayList<Pair<String, String>>()
            val parts = HashSet<String>()
            for (s in streams) {
                val path = s.substringBefore('#').substringBefore('?')
                val dir = path.substringBeforeLast('/') + "/"
                val name = path.substringAfterLast('/').substringBeforeLast('.').lowercase()
                val part = lists.any { (d, n) ->
                    dir != d && dir.startsWith(d) || dir == d && name != n && (n in LISTS || name.startsWith(n)) ||
                        n in LISTS && name in PARTS && Addresses.host(d) == Addresses.host(dir)
                }
                if (part) parts += s else lists += dir to name
            }
            return parts
        }

        private val LISTS = setOf("master", "main", "index", "playlist", "manifest", "stream", "hls")
        private val PARTS = setOf("media", "audio", "video", "chunklist", "variant", "rendition", "prog_index")

        /**
         * A request for a piece of a video, as players of adaptive video make them: some bytes of
         * a file ("range=1207-1718699"), or a file that only is a piece ("segment.mp4", "chunk-12.m4a").
         */
        fun piece(url: String) = BYTES.containsMatchIn(url.substringAfter('?', "")) || PIECE.matches(url.substringBefore('?').substringAfterLast('/'))

        private val PIECE = Regex("(segment|seg|chunk|fragment|frag|init)([-_.]?\\w*\\d\\w*)?\\.\\w+", RegexOption.IGNORE_CASE)

        private val BYTES = Regex("(^|&)(range|bytes|byterange)=\\d+-\\d+(&|$)|(^|&)bytestart=\\d+", RegexOption.IGNORE_CASE)

        /** A page of a wiki about a file ("/wiki/File:Song.ogg"): its name ends like a file, but it's a page. */
        fun about(url: String): Boolean {
            val path = url.substringBefore('#').substringBefore('?').substringAfter("://").substringAfter('/', "")
            val name = path.substringAfterLast('/').replace("%3A", ":", ignoreCase = true)
            return path.contains("wiki/") && name.indexOf(':') in 1 until name.length - 1 || path.endsWith("index.php") && "title=" in url.substringAfter('?', "")
        }

        /** Whether a request plays something; the page's scripts, styles and pictures don't. */
        fun played(url: String): Boolean {
            if (!Addresses.isWeb(url)) return false
            val path = url.substringBefore('#').substringBefore('?')
            val dot = path.lastIndexOf('.')
            return dot > path.lastIndexOf('/') && path.substring(dot + 1).lowercase() in PLAYED
        }
    }
}
