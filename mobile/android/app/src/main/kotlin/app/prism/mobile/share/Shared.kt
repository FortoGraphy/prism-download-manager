package app.prism.mobile.share

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.util.Log
import androidx.core.content.IntentCompat
import app.prism.mobile.core.isOwn

/** What another app shared: text with links, or files. It is data; the core decides what it is. */
data class Shared(val text: String?, val title: String?, val files: List<Uri>) {
    companion object {
        /**
         * More than this isn't links with sentences around them. The system also ends an app that
         * keeps twice as much with its screen.
         */
        private const val LONGEST = 200_000

        /** As much of a text from outside as is taken, up to a gap: half a link leads elsewhere. */
        fun capped(text: String): String {
            if (text.length <= LONGEST) return text
            val part = text.take(LONGEST)
            return part.take(part.indexOfLast(Char::isWhitespace).takeIf { it > 0 } ?: LONGEST)
        }

        /** Whether there is an address in it: beside files a text is often only their name. */
        fun hasLink(text: String?): Boolean = text != null && ("://" in text || text.contains("magnet:", ignoreCase = true))

        fun of(activity: Activity, i: Intent): Shared {
            val text = part { i.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()?.let(::capped) }
                ?: i.dataString?.takeIf { i.data?.scheme in setOf("http", "https", "magnet") }
            val title = part { i.getStringExtra(Intent.EXTRA_SUBJECT) ?: i.getStringExtra(Intent.EXTRA_TITLE) }?.take(500)
            val files = part {
                when (i.action) {
                    Intent.ACTION_SEND_MULTIPLE -> IntentCompat.getParcelableArrayListExtra(i, Intent.EXTRA_STREAM, Uri::class.java)
                    else -> listOfNotNull(IntentCompat.getParcelableExtra(i, Intent.EXTRA_STREAM, Uri::class.java))
                }
            }.orEmpty()
            val foreign = files.filter { it.scheme == "content" && !isOwn(it.authority, activity.packageName) }
            return Shared(text, title, foreign)
        }

        /** Reading what another app put in can throw: it may be of a class only that app has. */
        private fun <T> part(read: () -> T?): T? = try {
            read()
        } catch (e: RuntimeException) {
            Log.w("Prism", "a part of what was shared can't be read", e)
            null
        }
    }
}
