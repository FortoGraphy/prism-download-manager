package app.prism.mobile.nav

import android.app.PendingIntent
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import app.prism.mobile.MainActivity

/**
 * Ways into the app from outside: notifications, shortcuts and links other apps open. What comes
 * from other apps only ever opens a screen where the user decides; nothing starts by itself.
 */
object Links {
    private const val SCREEN = "app.prism.mobile.SCREEN"
    private const val ARG = "arg."

    /**
     * More than any address or magnet needs. A route is kept with the state of the screen, and the
     * system ends an app that keeps too much.
     */
    private const val LONGEST = 64_000

    /**
     * Screens an intent may open. The activity is exported, so the names are checked; whether this
     * version has such a screen, [Nav.visit] knows.
     */
    private val ALLOWED = setOf("downloads", "files", "browser", "send", "settings", "add", "item", "player", "tube", "storage", "quality")

    fun intent(context: Context, route: Route): Intent = Intent(context, MainActivity::class.java)
        .setAction(SCREEN).putExtra(SCREEN, route.name)
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        .also { i -> route.args.forEach { (k, v) -> i.putExtra(ARG + k, v) } }
        .also { i ->
            // A file another app shared: the right to read it goes on with it, or it would end with
            // the sheet it was shared to.
            route["torrent"]?.takeIf { it.startsWith("content:") }?.let {
                i.clipData = ClipData.newRawUri(null, Uri.parse(it))
                i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
        }

    /**
     * Opens one of Prism's own windows. Another app may have sent a file without the right to read it:
     * what Prism hasn't got it can't pass on, not even to itself. It then goes without the right, and
     * the window says that the file can't be read.
     */
    fun start(context: Context, i: Intent): Boolean = runCatching { context.startActivity(i) }.isSuccess || runCatching {
        i.flags = i.flags and (Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION).inv()
        context.startActivity(i)
    }.isSuccess

    /** Where the proxy is set, from any window of the app: also from the sheet of "Share to Prism". */
    fun proxy(context: Context) = context.startActivity(intent(context, Route(SETTINGS, "at" to "connection")))

    fun pending(context: Context, route: Route): PendingIntent = PendingIntent.getActivity(
        context, route.hashCode(), intent(context, route), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    /** `null` when there is nowhere to go: the app only opens then. */
    fun route(i: Intent): Route? = try {
        read(i)?.takeIf { r -> r.args.entries.sumOf { it.key.length + it.value.length } <= LONGEST }
    } catch (e: RuntimeException) {
        // Reading the extras of another app can throw: they may hold things only that app knows.
        Log.w("Prism", "a link into the app can't be read", e)
        null
    }

    private fun read(i: Intent): Route? = when (i.action) {
        SCREEN -> {
            val name = i.getStringExtra(SCREEN)
            if (name == null || name !in ALLOWED) null
            else Route(name, i.extras?.keySet().orEmpty().filter { it.startsWith(ARG) }.mapNotNull { k -> i.getStringExtra(k)?.let { k.removePrefix(ARG) to it } }.toMap())
        }
        // A magnet link or a .torrent opened from another app: the sheet with its files.
        Intent.ACTION_VIEW -> i.data?.let { uri ->
            when (uri.scheme) {
                "magnet" -> Route("add", mapOf("url" to uri.toString()))
                "content" -> Route("add", mapOf("torrent" to uri.toString()))
                "http", "https" -> Route("browser", mapOf("url" to uri.toString()))
                "prism" -> prism(uri)
                else -> null
            }
        }
        else -> null
    }

    /** `prism://settings/network.wifiOnly`, from the app's own help texts. */
    private fun prism(uri: Uri): Route? {
        val name = uri.host ?: return null
        if (name !in ALLOWED) return null
        val at = uri.path?.trim('/').orEmpty()
        return Route(name, if (at.isEmpty()) emptyMap() else mapOf("at" to at))
    }
}
