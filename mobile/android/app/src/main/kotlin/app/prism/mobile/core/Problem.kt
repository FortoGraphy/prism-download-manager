package app.prism.mobile.core

import androidx.compose.runtime.Immutable
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.PrismException
import app.prism.mobile.core.ffi.Text
import app.prism.mobile.format.formatBytes
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException

/** What went wrong, ready for a person, and the one button that helps. */
@Immutable
data class Problem(val text: Text, val fix: Fix = Fix.RETRY, val detail: String? = null) {
    /** Nothing gets through the user's own proxy: only Prism's settings can help, and no [Fix] leads there. */
    val proxy: Boolean get() = text.key == PROXY

    companion object {
        private val PROXY = tk("Prism can't connect through your proxy. Check its address, name and password in Settings › Connection & proxy.")
        private val UNKNOWN = tk("Something went wrong. Try it again.")
        private val SLOW = tk("This is taking too long. Try it again.")

        /** Any exception as a [Problem]. A cancelled coroutine isn't a problem: it is thrown on. */
        fun of(e: Throwable): Problem = when (e) {
            is PrismException.Failed -> Problem(e.text, e.fix, e.detail)
            is TimeoutCancellationException -> Problem(plain(SLOW))
            is CancellationException -> throw e
            else -> Problem(plain(UNKNOWN), Fix.RETRY, e.toString())
        }

        /** For a failure without a reason. */
        val unknown get() = plain(UNKNOWN)

        fun plain(key: String) = Text(key, emptyMap(), null)
    }
}

/** A text of the core in the app's language. */
fun Text.tr(): String {
    val n = count
    // The core writes a size in English and its bytes beside it, for "1,5 GB" in Czech.
    val size = args["sizeBytes"]?.toLongOrNull()?.let { formatBytes(it) }
    val vars = args.entries.map { it.key to ((if (it.key == "size") size else null) ?: it.value as Any) }
    // The count picks the plural form; the core also gives it among the arguments when shown.
    return if (n == null || "count" in args) {
        t(key, *vars.toTypedArray(), count = n)
    } else {
        t(key, *vars.toTypedArray(), "count" to n, count = n)
    }
}

/** What the button of a [Fix] says; `null` when there is nothing to press. */
fun Fix.label(): String? = when (this) {
    Fix.NONE -> null
    Fix.RETRY -> t("Try again")
    Fix.FREE_SPACE -> t("Free up space")
    Fix.SIGN_IN -> t("Sign in")
    Fix.OPEN_BROWSER -> t("Open in Prism Browser")
    Fix.CHANGE_ADDRESS -> t("Change address")
    Fix.RESTART -> t("Download again")
    Fix.CHOOSE_FOLDER -> t("Choose another folder")
    Fix.CHOOSE_QUALITY -> t("Choose quality")
    Fix.NETWORK_SETTINGS -> t("Network settings")
    Fix.ARCHIVE_PASSWORD -> t("Enter password")
}
