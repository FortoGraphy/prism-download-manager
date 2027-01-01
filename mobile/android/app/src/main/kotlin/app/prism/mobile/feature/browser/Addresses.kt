package app.prism.mobile.feature.browser

import java.net.URI
import java.net.URLDecoder

/** What the browser needs to know about an address. No Android here, so it can be tested. */
internal object Addresses {
    fun scheme(url: String): String = url.substringBefore(':', "").lowercase()

    /** A page of the web, which is all that is kept in the history or opened from outside. */
    fun isWeb(url: String): Boolean = scheme(url).let { it == "http" || it == "https" }

    private fun authority(url: String): String {
        val rest = url.substringAfter("://", "")
        val end = rest.indexOfFirst { it == '/' || it == '\\' || it == '?' || it == '#' }
        return (if (end < 0) rest else rest.substring(0, end)).substringAfterLast('@').lowercase()
    }

    /**
     * The host as the server knows it, without `www.`. A name written in another alphabet stays
     * in its plain form (`xn--`), so it can't pretend to be a known one.
     */
    fun host(url: String): String = authority(url).removePrefix("www.")

    /** Scheme, host and port: what a site's permission belongs to. */
    fun origin(url: String): String = scheme(url) + "://" + authority(url)

    /** The same page: only the part after `#` may differ. */
    fun samePage(a: String, b: String): Boolean = a.substringBefore('#') == b.substringBefore('#')

    /** The name a file most likely has, for a sentence before the server says it. */
    fun fileName(url: String): String {
        val last = url.substringBefore('#').substringBefore('?').substringAfter("://", url).substringAfter('/', "").substringAfterLast('/')
        val plain = runCatching { URLDecoder.decode(last.replace("+", "%2B"), "UTF-8") }.getOrDefault(last)
        return plain.ifEmpty { host(url) }
    }

    /** A playlist or a channel of YouTube, which is taken as one. */
    fun isPlaylist(url: String): Boolean {
        val first = if (isYouTube(url)) url.substringAfter("://").substringBefore('?').substringBefore('#').substringAfter('/', "").substringBefore('/').lowercase() else return false
        return first == "playlist" || first.startsWith("@") || first == "channel" || first == "c" || first == "user"
    }

    /** What Prism Tube can show: videos, playlists, channels. */
    fun isYouTube(url: String): Boolean {
        if (!isWeb(url)) return false
        val host = host(url).removePrefix("m.")
        return host == "youtube.com" || host == "youtu.be" || host == "music.youtube.com"
    }

    /** The page an address is of: without the place in it, and a video of YouTube only by its name, whatever else its address says. */
    fun page(url: String): String {
        val plain = url.substringBefore('#')
        if (!isYouTube(plain)) return plain
        val video = plain.substringAfter('?', "").split('&').firstOrNull { it.startsWith("v=") } ?: return plain
        return plain.substringBefore('?') + "?" + video
    }

    /** The full version of a site whose phone version has an address of its own. */
    fun forDesktop(url: String): String {
        val rest = url.substringAfter("://", "")
        val host = rest.substringBefore('/')
        val plain = when {
            host.endsWith(".m.wikipedia.org") -> host.removeSuffix(".m.wikipedia.org") + ".wikipedia.org"
            host.startsWith("m.") && host.count { it == '.' } > 1 -> "www." + host.removePrefix("m.")
            else -> return url
        }
        return "${scheme(url)}://$plain${rest.removePrefix(host)}"
    }

    private val OURS = setOf("", "http", "https", "file", "content", "javascript", "data", "blob", "about", "prism", "chrome", "view-source", "android-app")

    /** Whether a link may be offered to other apps: files, scripts and Prism's own inside never are. */
    fun mayLeave(url: String): Boolean = scheme(url) !in OURS

    /** Whom or what a link of another app would open, for the question before it. */
    fun outside(url: String): String = when (val s = scheme(url)) {
        "tel", "sms", "smsto", "mailto" -> (runCatching { URI(url).schemeSpecificPart }.getOrNull() ?: url.substringAfter(':')).substringBefore('?')
        "intent" -> Regex(";package=([\\w.]+);").find(url)?.groupValues?.get(1)
            ?: Regex(";scheme=([\\w.+-]+);").find(url)?.groupValues?.get(1)?.let { "$it:" } ?: "intent:"
        else -> "$s:"
    }
}
